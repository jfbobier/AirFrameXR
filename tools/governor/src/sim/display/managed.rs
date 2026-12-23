//! Extra receiver behavior for the closed-loop experiments.
//! Commands are attached at send. Tick measurements reach the host only via delayed pulses.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Condition {
    #[default]
    Clean,
    /// Clock error, feedback jitter/loss and a 1.5 s reverse-path outage.
    Feedback,
    /// Skipped submission opportunities with queued video retained.
    Compositor,
    /// The display and host disagree on target numbering temporarily.
    Offset,
    All,
}

#[derive(Clone, Copy, Debug)]
pub enum Directive {
    Ordered,
    Recover,
}

#[derive(Clone, Copy, Debug)]
pub struct Pulse {
    /// Last decoder callback and farthest queued target as of this poll.
    pub decoded_tick: Option<u64>,
    pub queue_tail: Option<i64>,
    pub deadline_ms: f64,
    pub tick: i64,
    pub fresh: bool,
    pub missed_submit: bool,
    pub free: usize,
    pub capacity: usize,
    pub refused: bool,
    pub forced: bool,
    // The host joins its own timing with the client report. Transit requires
    // a clock estimate. The display tail uses the predicted presentation.
    pub cost: [f64; 8],
}

#[derive(Clone, Debug, Default)]
pub struct Flow {
    pub after: resume::Aftermath,
    pub signals: lanes::Signals,
    pub audit: Audit,
    pub timing: timing::Timing,
    pub selection: selection::Decisions,
    pub ticks: u64,
    pub fresh: u64,
    pub forced: u64,
    pub missed: u64,
    pub lost: u64,
    pub old: u64,
    pub expired: u64,
    pub obsolete: u64,
    pub recovered: u64,
    pub max_pending: usize,
    pub stages: [f64; 8],
    pub measured: u64,
}

impl Condition {
    fn unreliable(self) -> bool {
        matches!(self, Self::Feedback | Self::All)
    }

    pub(super) fn offset(self, now: f64) -> i64 {
        if matches!(self, Self::Offset | Self::All) && (18_000.0..18_800.0).contains(&now) {
            7
        } else {
            0
        }
    }
}

impl Client<'_> {
    // One deterministic reverse-path disturbance per wall-time slot. Never
    // advance the game, tracking or link RNG because a policy sent more video.
    pub(super) fn return_delay(&self, now: f64) -> Option<f64> {
        let base = self.model.feedback_ms
            + self
                .model
                .lane
                .map_or(0., |l| l.jitter(self.seed, now, self.period, false));
        if !self.model.condition.unreliable() {
            return Some(base);
        }
        let slot = (now / self.period) as u64;
        let mut rng = Rng::new(self.seed ^ 0x71ca ^ slot.wrapping_mul(0x915537b1));
        if (12_000.0..13_500.0).contains(&now) || rng.chance(0.04) {
            None
        } else {
            Some(base + rng.unit() * 2.5 * self.period)
        }
    }

    pub(super) fn unavailable(&self, j: i64) -> bool {
        if !matches!(self.model.condition, Condition::Compositor | Condition::All) {
            return false;
        }
        !self.model.trial.placebo && self.model.trial.schedule.planned(j as u64, self.seed)
    }

    // No future arrivals or host state here. A ready queue must keep making
    // progress even if the host's target clock has become invalid.
    pub(super) fn governed_pick(&self, j: i64, command: Directive) -> Option<usize> {
        let first = self.ready.front()?;
        if let Some(t) = first.target {
            if t > j {
                let stranded = t - j > self.model.target_slots as i64
                    || self.empty_run >= 2
                    || self.ready.len() == self.model.target_slots;
                return stranded.then_some(0);
            }
        }
        if let Some(next) = self.ready.get(1) {
            let due = next.target.is_some_and(|t| t <= j);
            let repeat = self.last == Some(first.id);
            let prefer_real = matches!(command, Directive::Recover)
                && !first.picture.2
                && next.picture.2
                && first.target.is_some_and(|t| t < j);
            if due && (repeat || prefer_real) {
                return Some(1);
            }
        }
        Some(0)
    }
}

impl Sim<'_> {
    pub(in crate::sim) fn pulse_arrived(&mut self, pulse: Pulse) {
        let c = self.display.as_mut().unwrap();
        if c.last_pulse.is_some_and(|j| j >= pulse.tick) {
            self.stats.flow.old += 1;
            return;
        }
        c.last_pulse = Some(pulse.tick);
        self.stats.flow.timing.received(pulse.deadline_ms);
        self.policy.pulse(&pulse, &self.host);
        // A remote response is possible only after the host accepts the pulse.
        if let Some(lane) = c.model.lane.filter(|l| l.remote && pulse.missed_submit) {
            let delay = lane.reply_ms + lane.jitter(c.seed, self.now, c.period, true);
            self.push(self.now + delay, Ev::RecoverySignal(pulse.tick));
        }
    }

    pub(super) fn complete_tick(&mut self, j: i64, video: Option<Video>, missed: bool) {
        let c = self.display.as_mut().unwrap();
        let shown = self.shown.last().unwrap();
        let fresh = shown.picture.is_some();
        let flow = &mut self.stats.flow;
        let forced = video.is_some_and(|v| v.command.is_some() && v.target.is_some_and(|t| t > j));
        let refused = std::mem::take(&mut c.refused);
        if shown.t >= 5000. {
            flow.timing.tick(c, fresh, missed, video.is_some());
        }
        flow.ticks += 1;
        flow.fresh += u64::from(fresh);
        flow.forced += u64::from(forced);
        flow.missed += u64::from(missed);
        if missed && c.model.lane.is_none() {
            c.note_miss(j);
        }
        if fresh {
            c.empty_run = 0;
            let v = video.unwrap();
            if shown.t >= 5000. && v.picture.2 && v.render_stamp >= 0 {
                flow.audit.real_lag += (j - v.render_stamp) as f64 * c.period;
                flow.audit.pose_gap += (v.stamp - v.render_stamp) as f64 * c.period;
                flow.audit.measured_real += 1;
                flow.audit
                    .render_lags
                    .push((j - v.render_stamp) as f64 * c.period);
            }
            c.last_cost = v.cost;
            c.last_cost[5] = self.now - v.decoded;
            c.last_cost[6] = shown.t - self.now;
            c.last_fresh = Some(shown.t);
        } else {
            c.empty_run = c.empty_run.saturating_add(1);
        }
        if let Some(last) = c.last_fresh {
            c.last_cost[7] = shown.t - last;
            if shown.t >= 5000. {
                for (sum, cost) in flow.stages.iter_mut().zip(c.last_cost) {
                    *sum += cost;
                }
                flow.measured += 1;
            }
        }
        if !self.policy.managed() {
            return;
        }
        let detection = if missed {
            c.model.lane.map_or(0., |l| l.notice_ms)
        } else {
            0.
        };
        let observed = self.now + detection;
        let local = missed
            && c.model.lane.is_some_and(|l| !l.remote)
            && c.model.trial.action == resume::Action::Select;
        let Some(delay) = c.return_delay(observed) else {
            flow.lost += 1;
            if local {
                self.push(observed, Ev::RecoverySignal(j));
            }
            return;
        };
        let mut cost = c.last_cost;
        if c.model.condition.unreliable() {
            cost[4] = (cost[4] + 2. * (self.now / 1300.).sin()).max(0.);
        }
        let pulse = Pulse {
            tick: j,
            deadline_ms: self.p0
                + j as f64 * c.period
                + c.model.poll_ms
                + if c.model.condition.unreliable() {
                    2. * (self.now / 1300.).sin()
                } else {
                    0.
                },
            decoded_tick: c.last_decoded_tick,
            queue_tail: c.ready.iter().filter_map(|q| q.target).max(),
            fresh,
            missed_submit: missed,
            capacity: c.model.target_slots,
            free: c.model.target_slots - c.ready.len(),
            refused,
            forced,
            cost,
        };
        let pulse_delay = c
            .model
            .pulse_ms
            .map_or(delay, |d| d + (delay - c.model.feedback_ms).max(0.));
        if local {
            self.push(observed, Ev::RecoverySignal(j));
        }
        self.push(observed + pulse_delay, Ev::Pulse(pulse));
    }
}

/// Ground truth for analysis only. Decisions never read this structure.
#[derive(Clone, Debug, Default)]
pub struct Audit {
    real_lag: f64,
    pose_gap: f64,
    measured_real: u64,
    render_lags: Vec<f64>,
    forecasts: u64,
    conflicts: u64,
    capacity: u64,
    outstanding: u64,
    omits: u64,
    suppressed: u64,
    flag_sent: u64,
    flag_shown: u64,
    flag_ontime: u64,
    shown: u64,
    exact: u64,
    abs_error: u64,
    dropped: u64,
    r_shown: u64,
    r_exact: u64,
    r_abs_error: u64,
    last_flag: Option<(u64, i64)>,
    adjacent: u64,
}

impl Audit {
    pub(super) fn admission(&mut self, x: crate::governor::Decision, generated: bool) {
        self.forecasts += 1;
        self.conflicts += u64::from(x.conflict);
        self.capacity += u64::from(x.capacity);
        self.outstanding += x.in_flight as u64;
        self.omits += u64::from(x.omit);
        self.suppressed += u64::from(!generated);
        self.flag_sent += u64::from(generated && x.omit);
    }
    pub(super) fn outcome(&mut self, v: Video, shown: Option<i64>) {
        let Some(x) = v.prediction else { return };
        if v.picture.2 {
            if let Some(j) = shown {
                self.r_shown += 1;
                let expected = if x.first_tick == v.tick {
                    x.alone
                } else {
                    x.real
                };
                self.r_exact += u64::from(j == expected);
                self.r_abs_error += j.abs_diff(expected);
                self.adjacent += u64::from(self.last_flag == Some((v.id.0, j - 1)));
            }
            return;
        }
        if let Some(j) = shown {
            self.shown += 1;
            if x.omit {
                self.last_flag = Some((v.id.0, j));
            }
            self.exact += u64::from(j == x.generated);
            self.abs_error += j.abs_diff(x.generated);
            self.flag_shown += u64::from(x.omit);
            self.flag_ontime += u64::from(x.omit && v.target.is_some_and(|due| j <= due));
        } else {
            self.dropped += 1;
        }
    }
    pub fn csv(&self, align: (u64, f64, u64), period: f64, ticks: usize) -> String {
        let cnt = self.measured_real.max(1) as f64;
        let judder = crate::metrics::alternations(&self.render_lags, 0.5 * period) as f64 * 60_000.
            / (ticks as f64 * period);
        format!(
            ",{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            align.0,
            align.1,
            align.2,
            self.real_lag / cnt,
            self.pose_gap / cnt,
            judder,
            self.forecasts,
            self.conflicts,
            self.capacity,
            self.outstanding,
            self.omits,
            self.suppressed,
            self.flag_sent,
            self.flag_shown,
            self.flag_ontime,
            self.shown,
            self.exact,
            self.abs_error,
            self.dropped,
            self.r_shown,
            self.r_exact,
            self.r_abs_error,
            self.adjacent
        )
    }
}
