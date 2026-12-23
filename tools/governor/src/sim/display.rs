//! Opt-in paired lab. Simulate decode callbacks and a finite queue separately from in-flight video.
//! The two-slot baseline approximates the visionOS low-distance picker, excluding resubmission.
//! All times are ms. The caller chooses the effective polling and feedback allowances.
use super::*;
use std::collections::BTreeMap;
pub mod lanes;
mod managed;
pub mod resume;
pub mod selection;
pub mod timing;
pub use managed::{Condition, Directive, Flow, Pulse};

/// One ID per video output, including a re-send. A tracking stamp can belong to
/// multiple outputs. Host tickets and presentation ticks can be re-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct OutputId {
    epoch: u64,
    sequence: u64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Receipt {
    local: bool,
    id: OutputId,
    report: Report,
}

/// Outstanding video tickets. Matching by ID permits out-of-order feedback
/// on refused arrivals. The fault experiments also bound unanswered tickets.
struct Pending {
    epoch: u64,
    next: u64,
    sent: BTreeMap<OutputId, (u64, Option<i64>, f64)>,
}

impl Pending {
    fn new(epoch: u64) -> Self {
        Self {
            epoch,
            next: 1,
            sent: BTreeMap::new(),
        }
    }

    fn expire(&mut self, now: f64) -> u64 {
        let mut expired = 0;
        while self
            .sent
            .first_key_value()
            .is_some_and(|(_, (_, _, sent))| now - *sent >= 1000.)
        {
            self.sent.pop_first();
            expired += 1;
        }
        expired
    }

    fn issue(&mut self, tick: u64, target: Option<i64>, now: f64) -> OutputId {
        let id = OutputId {
            epoch: self.epoch,
            sequence: self.next,
        };
        self.next += 1;
        self.sent.insert(id, (tick, target, now));
        id
    }

    fn accept(&mut self, receipt: Receipt) -> Option<Report> {
        let report = receipt.report;
        if self
            .sent
            .get(&receipt.id)
            .map(|&(t, target, _)| (t, target))
            != Some((report.tick, report.target))
        {
            return None;
        }
        self.sent.remove(&receipt.id);
        Some(report)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Model {
    /// App Store FIFO and retry semantics, enabled only by the policy panel.
    pub fifo: bool,
    pub picture_kind: bool,
    /// Minimum age of the middle picture before permitting a swap.
    pub standing_ms: f64,
    /// Maximum decode-completion separation of the two possible victims.
    pub max_extra_queue_ms: f64,
    pub one_bit: bool,
    pub trial: resume::Trial,
    pub lane: Option<lanes::Lane>,
    pub poll_ms: f64,
    pub condition: Condition,
    /// At poll close, allow the next unseen picture one tick early.
    pub early_at_close: bool,
    pub selection: selection::Rule,
    /// Optional independent base delay for poll summaries. Same disturbances as receipts.
    pub pulse_ms: Option<f64>,
    pub feedback_ms: f64,
    pub skew_ppm: f64,
    /// Pair synthetic encoder noise by source and kind even if an earlier slot is skipped.
    pub source_keyed: bool,
    pub target_slots: usize,
    /// Preserve the oldest due ticket even when serving the newest eligible output.
    pub protect_target: bool,
    /// false uses the scenario's work distribution per output kind even on recorded links.
    pub profile_encode: bool,
    /// Sensitivity only. Reject a second decoded output with the same tracking stamp.
    pub unique_stamps: bool,
    /// Extra time before the next request, independent of the policy's release wait.
    pub post_submit_ms: f64,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            fifo: false,
            picture_kind: false,
            standing_ms: 0.,
            max_extra_queue_ms: f64::INFINITY,
            one_bit: false,
            trial: resume::Trial::default(),
            lane: None,
            poll_ms: 4.,
            condition: Condition::Clean,
            early_at_close: false,
            selection: selection::Rule::Original,
            pulse_ms: None,
            feedback_ms: 20.,
            skew_ppm: 0.,
            target_slots: 4,
            source_keyed: false,
            protect_target: false,
            profile_encode: false,
            unique_stamps: false,
            post_submit_ms: 0.,
        }
    }
}

/// Optional timing window. CPU and serialized tail by release, tracking by relative arrival time.
#[derive(Default)]
pub struct Trace {
    pub game: Vec<(f64, f64)>,
    /// Service by output kind, real, first synthetic, second synthetic.
    pub service: [Vec<f64>; 3],
    pub tracking: Vec<(f64, i64)>,
}

#[derive(Clone, Copy)]
struct Video {
    resend: bool,
    output_id: OutputId,
    command: Option<Directive>,
    prediction: Option<crate::governor::Decision>,
    render_stamp: i64,
    cost: [f64; 8],
    tick: u64,
    target: Option<i64>,
    stamp: i64,
    decoded: f64,
    // (right endpoint frame number, position in the adjacent pair). A re-send has the real's ID.
    id: (u64, f64),
    picture: (f64, f64, bool),
}

impl Video {
    fn from_output(output_id: OutputId, o: Output, decoded: f64) -> Self {
        let (pos, picture) = match o.kind {
            Kind::Real | Kind::Again => (1., (o.b.told, o.b.release, true)),
            Kind::Synth(t) => {
                let (c, i) = o
                    .picture()
                    .expect("generated output needs its left endpoint");
                (t, (c, i, false))
            }
        };
        Self {
            output_id,
            command: None,
            prediction: None,
            resend: o.kind == Kind::Again,
            render_stamp: o.b.stamp,
            cost: [0.; 8],
            tick: o.tick,
            target: o.target,
            stamp: o.stamp,
            decoded,
            id: (o.b.n, pos),
            picture,
        }
    }

    fn report(self, shown: Option<i64>, pick: f64, grid: f64, period: f64) -> Report {
        let deadline = self.target.map_or(pick, |k| grid + k as f64 * period);
        Report {
            tick: self.tick,
            target: self.target,
            shown_at: shown,
            slack_ms: pick - self.decoded,
            early_ms: deadline - self.decoded,
        }
    }
}

pub(super) struct Client<'a> {
    pub(super) model: Model,
    pending: Pending,
    pub(super) game: Rng,
    pub(super) encoder: Rng,
    uplink: Rng,
    seed: u64,
    start: f64,
    trace: &'a Trace,
    served: [usize; 3],
    period: f64,
    transit: VecDeque<Video>,
    ready: VecDeque<Video>,
    retry: Option<Video>,
    poll: Option<i64>,
    last_poll: i64,
    miss_at: Option<i64>,
    at_close: bool,
    last: Option<(u64, f64)>,
    distances: VecDeque<i64>,
    last_decoded_tick: Option<u64>,
    last_decoded_stamp: Option<i64>,
    pub(super) encoder_start: f64,
    empty_run: u32,
    refused: bool,
    last_cost: [f64; 8],
    last_pulse: Option<i64>,
    last_fresh: Option<f64>,
}

impl<'a> Client<'a> {
    fn new(model: Model, seed: u64, trace: &'a Trace, period: f64) -> Self {
        let fraction = Rng::new(seed ^ 0xabc).unit();
        Self {
            model,
            pending: Pending::new(1),
            game: Rng::new(seed ^ 101),
            encoder: Rng::new(seed ^ 202),
            uplink: Rng::new(seed ^ 404),
            seed,
            start: if trace.game.is_empty() {
                fraction
            } else {
                fraction * 0.15
            },
            trace,
            served: [0; 3],
            period,
            transit: VecDeque::new(),
            ready: VecDeque::new(),
            retry: None,
            poll: None,
            last_poll: -1,
            miss_at: None,
            at_close: false,
            last: None,
            distances: VecDeque::new(),
            last_decoded_tick: None,
            last_decoded_stamp: None,
            encoder_start: 0.,
            empty_run: 0,
            refused: false,
            last_cost: [0.; 8],
            last_pulse: None,
            last_fresh: None,
        }
    }

    pub(super) fn index(&self, n: usize, len: usize) -> usize {
        ((self.start * len as f64) as usize + n) % len
    }
    pub(super) fn encoder_for(&self, o: &Output) -> Rng {
        let key = match o.kind {
            Kind::Real => 0,
            Kind::Again => 0x40fe ^ o.tick,
            Kind::Synth(a) => a.to_bits(),
        };
        Rng::new(self.seed ^ 202 ^ o.b.n.wrapping_mul(0x6a09e667f3bcc909) ^ key)
    }

    pub(super) fn service(&mut self, kind: Kind) -> Option<f64> {
        let k = match kind {
            Kind::Real | Kind::Again => 0,
            Kind::Synth(t) if t <= 0.5 => 1,
            Kind::Synth(_) => 2,
        };
        let samples = &self.trace.service[k];
        if samples.is_empty() {
            return None;
        }
        let value = samples[self.index(self.served[k], samples.len())];
        self.served[k] += 1;
        Some(value)
    }
    pub(super) fn work(&self, n: u64) -> Option<(f64, f64)> {
        let a = &self.trace.game;
        (!a.is_empty()).then(|| a[self.index(n as usize - 1, a.len())])
    }
    fn admit(&mut self, v: Video, mode: Headset) -> Option<Video> {
        let duplicate = self.last_decoded_stamp.replace(v.stamp) == Some(v.stamp);
        if duplicate && self.model.unique_stamps {
            return Some(v);
        }
        let cap = if mode == Headset::Newest {
            2
        } else {
            self.model.target_slots
        };
        let protect =
            mode == Headset::InOrder || (mode == Headset::Target && self.model.protect_target);
        if self.ready.len() == cap && protect {
            if let Some(k) = self.replace_index(v) {
                let victim = self.ready.remove(k);
                self.ready.push_back(v);
                return victim;
            }
            self.refused = true;
            return Some(v);
        }
        // Only on a compulsory eviction. The one-bit control cannot distinguish
        // a real endpoint from a resend that may have been displayed already.
        if cap == 2 && self.ready.len() == cap && (self.model.picture_kind || self.model.one_bit)
            && self.ready[0].picture.2 && !self.ready[1].picture.2 && v.picture.2
            && (self.model.one_bit || (!self.ready[0].resend && !v.resend))
            && self.ready[1].decoded - self.ready[0].decoded <= self.model.max_extra_queue_ms
            && v.decoded - self.ready[1].decoded >= self.model.standing_ms
        {
            let victim = self.ready.remove(1);
            self.ready.push_back(v);
            return victim;
        }
        self.ready.push_back(v);
        if self.ready.len() > cap {
            self.ready.pop_front()
        } else {
            None
        }
    }
    fn pick(&self, mode: Headset, j: i64) -> Option<usize> {
        let first = self.ready.front()?;
        if let Some(command) = first.command {
            // Only after exhausting the existing poll budget. Preserve order,
            // report the actual pick, and let the host retire the old mapping.
            if self.model.early_at_close
                && self.at_close
                && first.target == Some(j + 1)
                && self.last.is_none_or(|last| first.id > last)
            {
                return Some(0);
            }
            return self.after_miss_pick(j, command);
        }
        if mode == Headset::Newest {
            if self.model.fifo || self.ready.len() < 2 || self.distances.len() < 20 {
                return Some(0);
            }
            let mut d: Vec<_> = self.distances.iter().copied().collect();
            d.sort_unstable();
            let lag = j - self.ready[1].stamp;
            return Some(usize::from(
                lag > 0 && lag as f64 >= 0.95 * d[d.len() / 10] as f64,
            ));
        }
        if first.target.is_some_and(|t| t > j) {
            return None;
        }
        if mode == Headset::InOrder {
            return Some(0);
        }
        self.ready
            .iter()
            .rposition(|q| q.target.is_none_or(|t| t <= j))
    }
    fn present(&mut self, v: Video, j: i64, t: f64, stats: &mut Stats) -> Shown {
        let lag = j - v.stamp;
        if lag > 0 {
            if self.distances.len() == 64 {
                self.distances.pop_front();
            }
            self.distances.push_back(lag);
        }
        let picture = if self.last.is_some_and(|last| v.id <= last) {
            if self.last != Some(v.id) {
                stats.content_reversals += 1;
            }
            None
        } else {
            self.last = Some(v.id);
            Some(v.picture)
        };
        Shown {
            t,
            picture,
            pose_ticks: Some(lag),
        }
    }
}

pub fn run(sc: &Scenario, seed: u64, policy: Box<dyn Policy>, model: Model, trace: &Trace) -> Run {
    let period = sc.period_ms * (1.0 + model.skew_ppm * 1e-6);
    assert!(period > 0. && period.is_finite() && (0.0..period).contains(&model.poll_ms));
    assert!(model.pulse_ms.is_none_or(|d| d.is_finite() && d >= 0.));
    assert!(model.feedback_ms >= 0. && model.feedback_ms.is_finite() && model.target_slots > 0);
    assert!(model.poll_ms <= sc.pick_to_display_ms);
    assert!(model.post_submit_ms.is_finite() && model.post_submit_ms >= 0.);
    let mut s = Sim::new(sc, seed, policy);
    s.display = Some(Client::new(model, seed, trace, period));
    s.run()
}

impl Sim<'_> {
    pub(super) fn feedback(&mut self, receipt: Receipt) {
        let c = self.display.as_mut().unwrap();
        if receipt.id.epoch == c.pending.epoch
            && receipt.id.sequence < c.pending.next
            && !c.pending.sent.contains_key(&receipt.id)
        {
            self.stats.flow.obsolete += 1;
            return;
        }
        if let Some(r) = c.pending.accept(receipt) {
            // Retire the exact issued ticket. A locally reassigned slot is
            // not evidence for shifting the persistent host clock.
            if receipt.local {
                self.stats.flow.after.local_acks += 1;
            } else {
                self.slide += self.policy.report(&r, &self.host);
            }
        } else {
            self.stats.unmatched_reports += 1;
        }
    }

    pub(super) fn start_trace(&mut self) {
        let Some(c) = self.display.as_ref() else {
            return;
        };
        let samples = &c.trace.tracking;
        if !samples.is_empty() {
            let offset = c.index(0, samples.len());
            let (base, id) = samples[offset];
            let mut last = -1;
            for &(at, k) in &samples[offset..] {
                if k - id > last {
                    self.push(self.p0 + 3. + at - base, Ev::SampleArrive(k - id));
                    last = k - id;
                }
            }
        }
    }

    pub(super) fn send_to_display(&mut self, o: Output) {
        let c = self.display.as_mut().unwrap();
        // Common wall-time disturbances even when one policy skips a send. Recorded
        // transit rows are treated as display-period samples, an explicit approximation.
        let slot = (self.now / self.sc.period_ms) as usize;
        let transit = if let Some(r) = &self.sc.replay {
            r.transit[c.index(slot, r.transit.len())].max(0.5)
        } else {
            let mut link =
                Rng::new(c.seed ^ 0xdec0de ^ (slot as u64).wrapping_mul(0x9e3779b97f4a7c15));
            let d = self.sc.transit.draw(&mut link);
            if link.chance(self.sc.transit_burst_p) {
                d + self.sc.transit_burst_ms
            } else {
                d
            }
        };
        let decoded = (self.now + transit).max(self.last_decoded + 0.05);
        self.last_decoded = decoded;
        let mut o = o;
        // Fault injection into the sender's target mapping, never the pose stamp.
        o.target = o.target.map(|j| j + c.model.condition.offset(self.now));
        let id = c.pending.issue(o.tick, o.target, self.now);
        if c.pending.sent.len() > 512 {
            c.pending.sent.pop_first();
            self.stats.flow.expired += 1;
        }
        self.stats.flow.max_pending = self.stats.flow.max_pending.max(c.pending.sent.len());
        let mut v = Video::from_output(id, o, decoded);
        self.policy
            .encoded(&o, self.now, self.now - c.encoder_start);
        v.prediction = self.policy.decision(&o);
        if let Some(x) = v.prediction.filter(|x| x.first_tick == o.tick) {
            self.stats.flow.audit.admission(x, !v.picture.2);
        }
        v.command = self.policy.intent(&self.host);
        v.cost = [
            o.b.release - v.picture.1,
            o.b.arrival - o.b.release,
            c.encoder_start - o.b.arrival,
            self.now - c.encoder_start,
            decoded - self.now,
            0.,
            0.,
            0.,
        ];
        c.transit.push_back(v);
        self.push(decoded, Ev::Decoded);
    }
    pub(super) fn decoded(&mut self) {
        let c = self.display.as_mut().unwrap();
        let v = c.transit.pop_front().unwrap();
        c.last_decoded_tick = Some(v.tick);
        let duplicate = c.last_decoded_stamp == Some(v.stamp);
        self.stats.duplicate_stamps += u64::from(duplicate);
        if let Some(dropped) = c.admit(v, self.policy.headset()) {
            if self.now >= 5000. && c.last.is_none_or(|id| dropped.id > id) {
                self.stats.flow.timing.unshown[usize::from(dropped.picture.2)] += 1;
            }
            if dropped.output_id != v.output_id && c.model.trial.action != resume::Action::Normal {
                self.stats.flow.after.displaced += 1;
            }
            self.stats.overflow += u64::from(!duplicate || !c.model.unique_stamps);
            self.report_pick(dropped, None);
        }
        self.try_pick();
    }

    pub(super) fn open_poll(&mut self, j: i64) {
        // Only score complete display opportunities. Otherwise the final poll contributes
        // a tick to the ready arm but not the one that was still waiting at simulation end.
        if self.now + self.sc.pick_to_display_ms >= self.sc.seconds() * 1000. {
            return;
        }
        let c = self.display.as_mut().unwrap();
        self.stats.flow.expired += c.pending.expire(self.now);
        assert!(c.poll.replace(j).is_none());
        c.last_poll = j;
        c.at_close = false;
        self.stats.head_ticks += 1;
        let period = c.period;
        let wait = c.model.poll_ms;
        if c.trace.tracking.is_empty() {
            let mut d = self.sc.uplink.draw(&mut c.uplink);
            if c.uplink.chance(self.sc.uplink_burst_p) {
                d += self.sc.uplink_burst_ms;
            }
            let at = (self.now + d).max(self.last_sample_arrive + 0.05);
            self.last_sample_arrive = at;
            self.push(at, Ev::SampleArrive(j));
        }
        self.push(self.p0 + (j + 1) as f64 * period, Ev::HeadTick(j + 1));
        if self
            .display
            .as_ref()
            .is_some_and(|c| !c.consumes(j) && c.unavailable(j))
        {
            self.close_poll(j);
            return;
        }
        // A consumed but unsubmitted picture is retried ahead of a single
        // ready picture. Approximate a successful completion by the next tick.
        if let Some(previous) = self.display.as_mut().unwrap().retry.take() {
            let c = self.display.as_mut().unwrap();
            if c.ready.len() < 2 {
                c.ready.push_front(previous);
            } else {
                self.report_pick(previous, None);
            }
        }
        self.try_pick();
        if self.display.as_ref().unwrap().poll.is_some() {
            self.push(self.now + wait, Ev::PollEnd(j));
        }
    }

    pub(super) fn close_poll(&mut self, j: i64) {
        let c = self.display.as_mut().unwrap();
        if c.poll == Some(j)
            && (c.consumes(j) || !c.unavailable(j))
            && c.model.trial.action != resume::Action::Normal
        {
            c.at_close = true;
            if c.model.selection != selection::Rule::Original {
                c.model.early_at_close =
                    c.at_deadline(j, self.now, &self.shown, &mut self.stats.flow.selection);
            }
            self.try_pick();
        }
        let c = self.display.as_mut().unwrap();
        if c.poll == Some(j) {
            c.poll = None;
            self.stats.client_empty += 1;
            self.stats.empty_times.push(self.now);
            self.shown.push(Shown {
                t: self.p0 + j as f64 * c.period + self.sc.pick_to_display_ms,
                picture: None,
                pose_ticks: None,
            });
            let missed = c.unavailable(j);
            self.complete_tick(j, None, missed);
        }
    }

    fn try_pick(&mut self) {
        let c = self.display.as_mut().unwrap();
        let Some(j) = c.poll else { return };
        let Some(k) = c.pick(self.policy.headset(), j) else {
            return;
        };
        c.poll = None;
        if k > 0 && c.ready[0].command.is_some() {
            self.stats.flow.recovered += 1;
        }
        let at = self.p0 + j as f64 * c.period + self.sc.pick_to_display_ms;
        for _ in 0..k {
            let drop = self.display.as_mut().unwrap().ready.pop_front().unwrap();
            self.report_pick(drop, None);
        }
        let c = self.display.as_mut().unwrap();
        let v = c.ready.pop_front().unwrap();
        if c.consumes(j) && c.unavailable(j) {
            self.stats.flow.after.chosen_lost += 1;
            self.shown.push(Shown {
                t: at,
                picture: None,
                pose_ticks: None,
            });
            if c.model.fifo {
                c.retry = Some(v);
            } else {
                self.report_pick(v, None);
            }
            self.complete_tick(j, None, true);
            return;
        }
        self.shown.push(c.present(v, j, at, &mut self.stats));
        self.report_pick(v, Some(j));
        self.complete_tick(j, Some(v), false);
    }

    fn report_pick(&mut self, v: Video, shown: Option<i64>) {
        let c = self.display.as_ref().unwrap();
        self.stats.flow.audit.outcome(v, shown);
        let report = v.report(shown, self.now, self.p0 + c.model.poll_ms, c.period);
        let local = shown.is_some_and(|j| c.local_receipt(j, v.target));
        self.stats.flow.after.local_picks += u64::from(local);
        if let Some(j) = shown {
            self.stats.flow.after.overdue_ready +=
                u64::from(v.target.is_some_and(|t| t < j) && report.early_ms >= 0.);
            self.stats.waits.push(report.slack_ms);
        } else {
            if v.picture.2 {
                self.stats.flow.after.queued_real_drops += 1;
            } else {
                self.stats.flow.after.queued_synth_drops += 1;
            }
            self.stats.client_dropped += 1;
            self.stats.drop_times.push(self.now);
        }
        let Some(delay) = c.return_delay(self.now) else {
            return;
        };
        self.push(
            self.now + delay,
            Ev::Feedback(Receipt {
                local,
                id: v.output_id,
                report,
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{floor::Floor, governor::Governor, outcomes::measure, scenario};

    pub(super) fn video(n: u64, stamp: i64, kind: Kind) -> Video {
        let frame = |n| Frame {
            n,
            release: n as f64,
            arrival: 2.,
            stamp,
            told: 3.,
            ticket: n,
        };
        Video::from_output(
            OutputId {
                epoch: 1,
                sequence: n,
            },
            Output {
                kind,
                b: frame(n),
                a: Some(frame(n - 1)),
                stamp,
                tick: n,
                target: Some(n as i64),
            },
            5.,
        )
    }

    #[test]
    fn two_outputs_one_pose_get_two_receipts_even_when_reordered() {
        let mut pending = Pending::new(1);
        let mut receipt = |n| {
            let v = video(n, 1, Kind::Real);
            let id = pending.issue(v.tick, v.target, 5.);
            Receipt {
                local: false,
                id,
                report: v.report(Some(n as i64), 20., 0., 10.),
            }
        };
        let first = receipt(1);
        let second = receipt(2);
        assert_ne!(first.id, second.id);
        assert!(pending.accept(second).is_some());
        assert!(pending.accept(second).is_none());
        let mut wrong = first;
        wrong.report.target = Some(99);
        assert!(pending.accept(wrong).is_none());
        assert!(pending.accept(first).is_some());
        assert!(pending.sent.is_empty());
        let mut new_session = Pending::new(2);
        let id = new_session.issue(1, Some(1), 10.);
        assert!(new_session.accept(first).is_none());
        assert!(new_session.accept(Receipt { id, ..first }).is_some());
    }

    #[test]
    fn endpoint_eviction_distinguishes_resends() {
        let trace = Trace::default();
        for (first, one_bit, lost_pos) in [
            (Kind::Real, false, 0.5),
            (Kind::Again, false, 1.0),
            (Kind::Again, true, 0.5),
        ] {
            let model = Model { fifo: true, picture_kind: !one_bit, one_bit, ..Model::default() };
            let mut c = Client::new(model, 1, &trace, 10.);
            c.admit(video(1, 1, first), Headset::Newest);
            c.admit(video(2, 2, Kind::Synth(0.5)), Headset::Newest);
            let lost = c.admit(video(2, 3, Kind::Real), Headset::Newest).unwrap();
            assert_eq!(lost.id.1, lost_pos);
            assert_eq!(c.ready.len(), 2);
        }
    }

    #[test]
    fn content_and_tracking_have_independent_identity() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        let mut stats = Stats::default();
        let mut see = |n, stamp, kind| {
            c.present(video(n, stamp, kind), 10, 50., &mut stats)
                .picture
        };
        // First seen via re-send, same image with a fresh pose, then two images with the same pose.
        assert!(see(1, 2, Kind::Again).unwrap().2);
        assert!(see(1, 3, Kind::Again).is_none());
        assert!(!see(2, 3, Kind::Synth(0.5)).unwrap().2);
        assert!(see(2, 3, Kind::Real).unwrap().2);
        assert!(see(2, 4, Kind::Again).is_none());
        assert_eq!(stats.content_reversals, 0);
    }

    #[test]
    fn admit_at_decode_protects_the_oldest_in_order_target() {
        let trace = Trace::default();
        for mode in [Headset::InOrder, Headset::Newest, Headset::Target] {
            let mut c = Client::new(
                Model {
                    target_slots: 2,
                    ..Default::default()
                },
                1,
                &trace,
                10.,
            );
            assert!(c.admit(video(1, 1, Kind::Real), mode).is_none());
            assert!(c.admit(video(2, 2, Kind::Real), mode).is_none());
            let overflow = c.admit(video(3, 3, Kind::Real), mode).unwrap();
            assert_eq!(c.ready.len(), 2);
            assert_eq!(overflow.tick, if mode == Headset::InOrder { 3 } else { 1 });
            if mode == Headset::InOrder {
                assert_eq!(c.pick(mode, 0), None);
                assert_eq!(c.pick(mode, 2), Some(0));
            }
            if mode == Headset::Target {
                assert_eq!(c.pick(mode, 1), None);
                assert_eq!(c.pick(mode, 3), Some(1));
            }
        }
    }

    #[test]
    fn stamp_filter_is_optional_and_distinct_from_content_accounting() {
        let trace = Trace::default();
        for unique_stamps in [false, true] {
            let mut c = Client::new(
                Model {
                    unique_stamps,
                    ..Model::default()
                },
                1,
                &trace,
                10.,
            );
            assert!(c.admit(video(1, 1, Kind::Real), Headset::InOrder).is_none());
            assert_eq!(
                c.admit(video(2, 1, Kind::Real), Headset::InOrder).is_some(),
                unique_stamps
            );
        }
    }

    #[test]
    fn protect_target_keeps_progress_when_the_host_is_too_early() {
        let trace = Trace::default();
        let model = Model {
            target_slots: 2,
            protect_target: true,
            ..Model::default()
        };
        let mut c = Client::new(model, 1, &trace, 10.);
        for i in 1..=3 {
            c.admit(video(i, i as i64, Kind::Real), Headset::Target);
        }
        assert_eq!(c.pick(Headset::Target, 1), Some(0));
        assert_eq!(c.pick(Headset::Target, 2), Some(1));
        assert_eq!(c.ready.front().unwrap().tick, 1);
    }

    #[test]
    fn equal_exposure_includes_only_complete_presentations() {
        let sc = &scenario::builtin()[0];
        for seed in [1, 8, 16] {
            for poll_ms in [0., 4., 8.] {
                let model = Model {
                    poll_ms,
                    ..Default::default()
                };
                let trace = Trace::default();
                let policies: [Box<dyn Policy>; 2] =
                    [Box::new(Floor::new(2)), Box::new(Governor::new(2))];
                for policy in policies {
                    let r = run(sc, seed, policy, model, &trace);
                    assert_eq!(r.shown.len() as u64, r.stats.head_ticks);
                    assert!(r.shown.last().unwrap().t < sc.seconds() * 1000.);
                    let x = measure(&r.shown, sc.period_ms, 5000.).unwrap();
                    assert_eq!(x.ticks, 5500);
                    assert_eq!(x.ticks, x.real + x.generated + x.repeats);
                    assert_eq!(r.stats.content_reversals, 0);
                    assert_eq!(r.stats.unmatched_reports, 0);
                }
            }
        }
    }

    #[test]
    fn close_uses_only_the_unseen_next_picture_in_order() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        let mut next = video(7, 4, Kind::Real);
        next.command = Some(Directive::Ordered);
        c.ready.push_back(next);
        c.at_close = true;
        assert_eq!(c.pick(Headset::InOrder, 6), None);
        c.model.early_at_close = true;
        c.at_close = false;
        assert_eq!(c.pick(Headset::InOrder, 6), None);
        c.at_close = true;
        assert_eq!(c.pick(Headset::InOrder, 5), None);
        assert_eq!(c.pick(Headset::InOrder, 6), Some(0));
        c.last = Some(next.id);
        assert_eq!(c.pick(Headset::InOrder, 6), None);
    }

    #[test]
    fn never_wait_forever_for_a_bad_target() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        let mut next = video(7, 4, Kind::Real);
        next.command = Some(Directive::Ordered);
        c.ready.push_back(next);
        assert_eq!(c.pick(Headset::InOrder, 1), Some(0));
        assert_eq!(c.pick(Headset::InOrder, 6), None);
        c.empty_run = 2;
        assert_eq!(c.pick(Headset::InOrder, 6), Some(0));
    }

    #[test]
    fn recover_only_drops_a_late_interpolation_for_a_due_real() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        let mut mid = video(2, 1, Kind::Synth(0.5));
        mid.command = Some(Directive::Recover);
        let mut real = video(2, 1, Kind::Real);
        real.target = Some(3);
        c.ready.extend([mid, real]);
        assert_eq!(c.pick(Headset::InOrder, 2), Some(0));
        assert_eq!(c.pick(Headset::InOrder, 3), Some(1));
        c.ready[0].command = Some(Directive::Ordered);
        assert_eq!(c.pick(Headset::InOrder, 3), Some(0));
        c.ready[0] = video(1, 1, Kind::Real);
        c.ready[0].command = Some(Directive::Recover);
        assert_eq!(c.pick(Headset::InOrder, 3), Some(0));
    }

    #[test]
    fn unanswered_outputs_expire_in_send_order() {
        let mut pending = Pending::new(1);
        let old = pending.issue(1, None, 1.);
        let recent = pending.issue(2, Some(3), 999.);
        assert_eq!(pending.expire(1000.), 0);
        assert_eq!(pending.expire(1001.), 1);
        assert!(!pending.sent.contains_key(&old));
        assert!(pending.sent.contains_key(&recent));
    }

    #[test]
    fn fault_injection_preserves_time_and_exercises_recovery() {
        use crate::governor::Strategy;
        for sc in &scenario::builtin()[..3] {
            let model = Model {
                condition: Condition::All,
                target_slots: 2,
                ..Model::default()
            };
            let trace = Trace::default();
            let run_one = || {
                run(
                    sc,
                    17,
                    Box::new(Governor::coordinated(
                        sc.ticks_per_frame,
                        sc.period_ms,
                        Strategy::Elastic,
                    )),
                    model,
                    &trace,
                )
            };
            let r = run_one();
            let again = run_one();
            let f = &r.stats.flow;
            let a = measure(&r.shown, sc.period_ms, 5000.).unwrap();
            assert_eq!(r.shown.len() as u64, f.ticks);
            assert_eq!(a.ticks as u64, f.measured);
            assert!(f.stages.iter().all(|x| x.is_finite() && *x >= 0.));
            assert!((a.age_ms - f.stages.iter().sum::<f64>() / a.ticks as f64).abs() < 1e-8);
            assert_eq!(f.stages, again.stats.flow.stages);
            assert_eq!(r.stats.content_reversals, 0);
            assert!(f.old > 0 && f.lost > 120 && f.expired > 100 && f.max_pending < 150);
            assert!(f.forced > 0 && f.missed > 0);
            assert_eq!(r.stats.decisions[1], 1);
            assert!(a.longest < 10);
        }
    }
}
