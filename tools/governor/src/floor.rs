//! The floor: today's pacing rules (2.0.7) behind the `Policy` interface, with their constants. Ported by reading
//! `ovrshim/driver.cpp` (`WaitForVsync`, `PublishFrame`), `tools/host/src/pipeline.rs` (`on_boundary`, `intake_loop`, `plan_output`, the
//! `fg_*` functions) and `tools/host/src/phase.rs`.
//!
//! Not ported: the game fps lock (no scenario sets one), the compatibility mode's free waits, frames without a projection layer, the
//! dark-tracking fallback. One difference in order: a generated output asks for its tracking sample before the frame is taken into
//! the generator, where the host takes the frame first; the outputs are the same.
use crate::sim::{Frame, Host, Job, Kind, Output, PhaseLock, Plan, Policy, Release, Report};
use std::collections::VecDeque;

/// `video.running_start_ms`
const RUNNING_START_MS: f64 = 2.0;
/// `m_appTimeS{0.004}`
const ENVELOPE_START_MS: f64 = 4.0;
/// AIRFRAMEXR_GATE_AFTER, AIRFRAMEXR_KEEPUP_BOUNDARIES, AIRFRAMEXR_DRAIN_AFTER, AIRFRAMEXR_DRAIN_EVERY_MS
const GATE_AFTER: u64 = 3;
const KEEPUP_BOUNDARIES: u64 = 30;
const DRAIN_AFTER: u64 = 30;
const DRAIN_EVERY_MS: f64 = 1000.0;
/// AIRFRAMEXR_LATE_PICK_MS, AIRFRAMEXR_FG_ARRIVAL_WAIT_MS, AIRFRAMEXR_FG_SAMPLE_WAIT_MS, AIRFRAMEXR_PHASE_MARGIN_MS
const LATE_PICK_MS: f64 = 3.0;
const FG_ARRIVAL_WAIT_MS: f64 = 4.0;
pub const FG_SAMPLE_WAIT_MS: f64 = 3.0;
pub const PHASE_MARGIN_MS: f64 = 8.0;

/// Candidate changes to today's rules, each one engine change (docs/POLICY_DESIGN.md, "What 2.1.0 changes"). All off: the floor.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fixes {
    /// shim, generation on: the cost envelope starts at one game period instead of 4 ms, so the first frames are not late
    pub warm: bool,
    /// with `warm`: the start is capped so that the release lead (envelope + running start) stays 1 ms inside one game period
    pub warm_capped: bool,
    /// host, generation on: a rendered frame that a boundary passed over (it waited behind an owed output) starts its pattern one
    /// slot late: its first interpolation is left out and the host is back on the shim's phase. At most once per `resync_gap_ms`
    pub host_resync: bool,
    /// shim, generation on: after the host passed over a rendered frame, the next release targets one boundary later (nothing is
    /// left out; one game frame takes a period longer). At most once per `resync_gap_ms`
    pub shim_resync: bool,
    pub resync_gap_ms: f64,
    /// when a resync is due. 0: whenever a boundary passes a rendered frame over. N: when each of the last N rendered frames waited
    /// at least a period less the arrival wait plus `resync_safety_ms` from its arrival to the boundary that took it: the queue
    /// stands for good and, one period earlier, every one of those frames would still have been taken on time
    pub resync_frames: usize,
    pub resync_safety_ms: f64,
    /// host, generation on: the arrival wait (ms) in place of `FG_ARRIVAL_WAIT_MS`
    pub arrival_wait_ms: Option<f64>,
    /// shim, both modes: the cost envelope's decay per frame (ms) in place of 0.1
    pub env_decay_ms: Option<f64>,
    /// shim, both modes: N > 0: the envelope is the `env_quantile` of the last N release -> publish samples (no decay)
    pub env_window: usize,
    pub env_quantile: f64,
    /// host, both modes: the phase lock's decoder queue target (ms) in place of `PHASE_MARGIN_MS`
    pub phase_margin_ms: Option<f64>,
    /// host, generation on: the boundary takes the oldest waiting frame (in order) instead of the newest; none is superseded
    pub in_order: bool,
    /// host, generation on: a rendered frame that waited this many periods from its arrival starts its pattern one slot late (the
    /// faster host's trim, 1.53 there)
    pub trim_periods: Option<f64>,
    /// host, generation on: an owed output without a fresh tracking sample is left out (the pattern keeps its boundaries) instead of
    /// staying owed (the pattern slides one boundary)
    pub no_slide: bool,
    /// shim: the running start's margin (ms) in place of `RUNNING_START_MS` (`video.running_start_ms`)
    pub running_start_ms: Option<f64>,
    /// generation on, OFXR's phase trim (v1353 / v1364): instead of leaving a picture out, the game's release moves later in small
    /// steps while each of the last `bleed_heads` rendered frames reached the host more than this many ms before the boundary that
    /// took it, and earlier again at once when one arrived after its boundary or a boundary had to send the last frame again. Steps
    /// of at most min(2 ms, period / 6); frames released before the last step do not count
    pub bleed_target_ms: Option<f64>,
    /// the window of `bleed_target_ms` (0: 3)
    pub bleed_heads: usize,
    /// the largest step (ms) in place of 2 (still at most period / 6)
    pub bleed_cap_ms: Option<f64>,
    /// the target is the resync's headroom (a period less the arrival wait plus `resync_safety_ms`): the release moves only while the
    /// queue stands, the envelope keeps the lead otherwise
    pub bleed_standing: bool,
    /// generation off: the late pick's window (ms) in place of `LATE_PICK_MS` (AIRFRAMEXR_LATE_PICK_MS)
    pub late_pick_ms: Option<f64>,
    /// host, generation on: a boundary with nothing owed and no new rendered frame sends nothing (the headset repeats its picture) instead
    /// of re-sending the rendered frame with a fresh stamp; decided before the stamp, so no sample is spent or waited for
    /// (tools/host/src/pipeline.rs `fg_plan_hold`, 2026-12-25)
    pub no_resend: bool,
}

impl Fixes {
    /// What 2.1.0 ships (tools/host/src/pipeline.rs `FG_ARRIVAL_WAIT_SHARE`, `fg_resync_due`, `fg_in_order`, `FG_TRIM_MARGIN`;
    /// ovrshim/driver.cpp warm start): the warm start, the arrival wait at 60 % of the period, the host resync after 180 standing frames
    /// with 1 ms of headroom, the oldest waiting frame first and a pair shortened when its frame waited the multiplier less 0.1 periods
    /// (the default of AIRFRAMEXR_FG_TRIM_MARGIN)
    pub fn v2_1_0(period_ms: f64, ticks_per_frame: u32) -> Self {
        Fixes {
            warm: true,
            host_resync: true,
            resync_frames: 180,
            resync_safety_ms: 1.0,
            arrival_wait_ms: Some(0.6 * period_ms),
            in_order: true,
            trim_periods: Some(ticks_per_frame as f64 - 0.1),
            ..Default::default()
        }
    }
    /// What 2.1.1 ships: 2.1.0, and no re-send on a boundary the game was late for (`no_resend`, 2026-12-25)
    pub fn v2_1_1(period_ms: f64, ticks_per_frame: u32) -> Self {
        Fixes { no_resend: true, ..Self::v2_1_0(period_ms, ticks_per_frame) }
    }
}

/// One wait of the game in progress (`WaitForVsync`'s loop).
struct Waiting {
    target: u64,
    gated: bool,
    /// the gate holds the game until the host's tick after this one has passed, at most until the deadline
    hold: Option<(u64, f64)>,
}

pub struct Floor {
    m: u64,
    fg: bool,
    // the shim
    est: f64,
    last_target: u64,
    cur: Option<Waiting>,
    gate_quiet_until: u64,
    gate_holds: u64,
    gate_suppressed: u64,
    // the host's clock
    last_empty_idx: u64,
    standing: u64,
    drain_last: Option<f64>,
    last_empty_boundary: Option<(u64, f64)>,
    late_picks: u64,
    drains: u64,
    superseded: u64,
    // the generator's schedule (`FgState`)
    have_frame: bool,
    real_due: bool,
    due: VecDeque<f64>,
    last: Option<Frame>,
    prev: Option<Frame>,
    sample_deadline: Option<f64>,
    fg_queued: u64,
    fg_reals: u64,
    fg_dropped: u64,
    fg_no_sample: u64,
    lock: PhaseLock,
    // the candidate changes and their state
    fixes: Fixes,
    warmed: bool,
    /// the ticket of the rendered frame the last owed boundary passed over
    passed_over: Option<u64>,
    /// shim resync: a request from the host, and the first target the shift covers (frames released before it are still behind)
    resync_request: bool,
    resync_from: u64,
    last_resync: Option<f64>,
    resyncs: u64,
    /// pairs shortened by the trim (the host's `frame_gen.trims`; resyncs are the host's `frame_gen.resyncs`)
    trims: u64,
    /// the rendered frame being planned and its time since arrival when planning began, before the tracking sample wait: the host
    /// measures it there (`fg_plan_app`) and waits for the sample after the trim decision (`fg_pick_sample`)
    planning: Option<(u64, f64)>,
    /// the last rendered frames' waits from arrival to the boundary that took them (`Fixes::resync_frames`)
    waits: VecDeque<f64>,
    /// the last release -> publish samples (`Fixes::env_window`)
    costs: VecDeque<f64>,
    /// `Fixes::bleed_target_ms`: how much later than today's rule the game is released (ms), when it last moved, the slack of the
    /// rendered frames released since, and the steps taken each way
    bleed_offset: f64,
    bleed_last_step: f64,
    bleed_slack: VecDeque<f64>,
    bleed_later: u64,
    bleed_earlier: u64,
}

impl Floor {
    pub fn with_fixes(ticks_per_frame: u32, fixes: Fixes) -> Self {
        let mut policy = Self::with_phase_settling(ticks_per_frame);
        policy.fixes = fixes;
        if let Some(margin) = fixes.phase_margin_ms {
            policy.lock.margin = margin;
        }
        policy
    }

    fn arrival_wait(&self) -> f64 {
        self.fixes.arrival_wait_ms.unwrap_or(FG_ARRIVAL_WAIT_MS)
    }

    fn bleed_cap(&self, h: &Host) -> f64 {
        self.fixes.bleed_cap_ms.unwrap_or(2.0).min(h.period / 6.0)
    }

    /// `Fixes::bleed_target_ms`: one rendered frame's slack from its arrival to the boundary that took it (negative: after it).
    fn bleed_observe(&mut self, f: &Frame, slack: f64, h: &Host) {
        let Some(mut target) = self.fixes.bleed_target_ms else { return };
        if self.fixes.bleed_standing {
            target = h.period - self.arrival_wait() + self.fixes.resync_safety_ms;
        }
        if f.release <= self.bleed_last_step {
            return; // released before the last step: it does not show the step yet
        }
        let cap = self.bleed_cap(h);
        if slack < 0.0 && self.bleed_offset > 0.0 {
            // late: back at once
            self.bleed_offset -= cap.min(target - slack).min(self.bleed_offset);
            self.bleed_step(h, false);
            return;
        }
        let heads = if self.fixes.bleed_heads == 0 { 3 } else { self.fixes.bleed_heads };
        if self.bleed_slack.len() == heads {
            self.bleed_slack.pop_front();
        }
        self.bleed_slack.push_back(slack);
        if self.bleed_slack.len() == heads {
            let least = self.bleed_slack.iter().copied().fold(f64::INFINITY, f64::min);
            if least > target {
                self.bleed_offset = (self.bleed_offset + cap.min(least - target)).min(self.m as f64 * h.period);
                self.bleed_step(h, true);
            }
        }
    }

    /// `Fixes::bleed_target_ms`: a boundary sent the last frame again for want of a new one.
    fn bleed_starved(&mut self, h: &Host) {
        if self.fixes.bleed_target_ms.is_some() && self.bleed_offset > 0.0 {
            self.bleed_offset -= self.bleed_cap(h).min(self.bleed_offset);
            self.bleed_step(h, false);
        }
    }

    fn bleed_step(&mut self, h: &Host, later: bool) {
        self.bleed_last_step = h.now;
        self.bleed_slack.clear();
        if later {
            self.bleed_later += 1;
        } else {
            self.bleed_earlier += 1;
        }
    }

    fn resync_allowed(&self, now: f64) -> bool {
        self.last_resync.map_or(true, |t| now - t >= self.fixes.resync_gap_ms)
    }

    /// `Fixes::resync_frames` > 0: the queue has stood for the whole window, with the headroom to take every frame a period sooner.
    fn standing_with_headroom(&self, h: &Host) -> bool {
        let n = self.fixes.resync_frames;
        n > 0
            && self.waits.len() == n
            && self.waits.iter().all(|w| *w >= h.period - self.arrival_wait() + self.fixes.resync_safety_ms)
            && self.resync_allowed(h.now)
    }

    pub fn with_phase_settling(ticks_per_frame: u32) -> Self {
        let mut policy = Self::new(ticks_per_frame);
        policy.lock.settle = true;
        policy
    }

    pub fn new(ticks_per_frame: u32) -> Self {
        Floor {
            m: ticks_per_frame.max(1) as u64,
            fg: ticks_per_frame > 1,
            est: ENVELOPE_START_MS,
            last_target: 0,
            cur: None,
            gate_quiet_until: 0,
            gate_holds: 0,
            gate_suppressed: 0,
            last_empty_idx: 0,
            standing: 0,
            drain_last: None,
            last_empty_boundary: None,
            late_picks: 0,
            drains: 0,
            superseded: 0,
            have_frame: false,
            real_due: false,
            due: VecDeque::new(),
            last: None,
            prev: None,
            sample_deadline: None,
            fg_queued: 0,
            fg_reals: 0,
            fg_dropped: 0,
            fg_no_sample: 0,
            lock: PhaseLock::new(PHASE_MARGIN_MS),
            fixes: Fixes::default(),
            warmed: false,
            passed_over: None,
            resync_request: false,
            resync_from: 0,
            last_resync: None,
            resyncs: 0,
            trims: 0,
            planning: None,
            waits: VecDeque::new(),
            costs: VecDeque::new(),
            bleed_offset: 0.0,
            bleed_last_step: f64::NEG_INFINITY,
            bleed_slack: VecDeque::new(),
            bleed_later: 0,
            bleed_earlier: 0,
        }
    }

    /// A fresh tracking sample for an output: now, or after a wait of at most 3 ms (`fg_pick_sample`). Err(Some(t)): wait until t;
    /// Err(None): the wait is over and none came.
    fn stamp(&mut self, h: &Host) -> Result<i64, Option<f64>> {
        stamp(&mut self.sample_deadline, h)
    }

    /// A rendered frame for the generator (`fg_plan_app`, `fg_plan_ingested`).
    fn plan_app(&mut self, f: Frame, job: &mut Job, tick: u64, tick_time: f64, h: &mut Host) -> Plan {
        if self.planning.map_or(true, |(ticket, _)| ticket != f.ticket) {
            self.planning = Some((f.ticket, h.now - f.arrival));
        }
        let stamp = match self.stamp(h) {
            Ok(s) => Some(s),
            Err(Some(until)) => {
                *job = Job::App(f);
                return Plan::Wait(until);
            }
            Err(None) => None,
        };
        let since_arrival = self.planning.take().map_or(h.now - f.arrival, |(_, since)| since);
        if !self.due.is_empty() && self.have_frame {
            // the encoder fell a boundary behind: the frame still due is dropped and this pair's pattern starts at once
            self.fg_dropped += 1;
            self.due.clear();
        }
        let pair = self.have_frame;
        self.prev = self.last;
        self.last = Some(f);
        self.have_frame = true;
        self.fg_reals += 1;
        let mut pattern: VecDeque<f64> = (1..self.m).map(|k| k as f64 / self.m as f64).collect();
        pattern.push_back(1.0);
        if self.fixes.resync_frames > 0 {
            if self.waits.len() == self.fixes.resync_frames {
                self.waits.pop_front();
            }
            self.waits.push_back(tick_time - f.arrival);
        }
        self.bleed_observe(&f, tick_time - f.arrival, h);
        let trim = pair && self.fixes.trim_periods.is_some_and(|k| since_arrival >= k * h.period);
        let due = if self.fixes.resync_frames > 0 {
            self.standing_with_headroom(h)
        } else {
            self.passed_over == Some(f.ticket) && self.resync_allowed(h.now)
        };
        if trim {
            pattern.pop_front();
            self.trims += 1;
            self.waits.clear();
        } else if pair && self.fixes.host_resync && due {
            // a boundary passed this frame over: start its pattern one slot late, back on the shim's phase
            pattern.pop_front();
            self.last_resync = Some(h.now);
            self.resyncs += 1;
            self.waits.clear();
        } else if self.fixes.shim_resync && self.fixes.resync_frames > 0 && due && !self.resync_request {
            // ask the shim for a release one boundary later (`release`)
            self.resync_request = true;
            self.waits.clear();
        }
        match stamp {
            Some(s) => {
                h.last_sent_stamp = s;
                if pair {
                    let t = pattern.pop_front().unwrap_or(1.0);
                    self.due = pattern;
                    if t >= 1.0 {
                        // a shortened pair at x2: the rendered frame itself (the host sends it as the real frame)
                        Plan::Out(Output { kind: Kind::Real, b: f, a: None, stamp: s, tick, target: None })
                    } else {
                        Plan::Out(Output { kind: Kind::Synth(t), b: f, a: self.prev, stamp: s, tick, target: None })
                    }
                } else {
                    self.due.clear();
                    Plan::Out(Output { kind: Kind::Real, b: f, a: None, stamp: s, tick, target: None })
                }
            }
            None => {
                // no fresh sample: the whole pattern stays owed and starts at the next boundary
                self.due = if pair { pattern } else { VecDeque::from(vec![1.0]) };
                if self.fixes.no_slide && self.due.len() > 1 {
                    self.due.pop_front(); // this boundary's output is lost, the rest keep their boundaries
                }
                self.fg_no_sample += 1;
                Plan::Skip
            }
        }
    }

    /// A boundary without a new rendered frame (`fg_plan_hold`): what is still due, else the rendered frame again.
    fn plan_hold(&mut self, tick: u64, h: &mut Host) -> Plan {
        if !self.have_frame {
            return Plan::Skip;
        }
        if self.fixes.no_resend && self.due.is_empty() {
            self.bleed_starved(h);
            return Plan::Skip;
        }
        let s = match self.stamp(h) {
            Ok(s) => s,
            Err(Some(until)) => return Plan::Wait(until),
            Err(None) => {
                self.fg_no_sample += 1;
                if self.fixes.no_slide && self.due.len() > 1 {
                    self.due.pop_front(); // this boundary's output is lost, the rest keep their boundaries
                }
                return Plan::Skip;
            }
        };
        h.last_sent_stamp = s;
        let b = self.last.expect("a frame is in the history");
        match self.due.pop_front() {
            Some(t) if t < 1.0 => Plan::Out(Output { kind: Kind::Synth(t), b, a: self.prev, stamp: s, tick, target: None }),
            Some(_) => Plan::Out(Output { kind: Kind::Real, b, a: None, stamp: s, tick, target: None }),
            None => {
                self.bleed_starved(h);
                Plan::Out(Output { kind: Kind::Again, b, a: None, stamp: s, tick, target: None })
            }
        }
    }
}

/// See `Floor::stamp`; shared with the governor (the stamp rule stays as built, plan 3.4).
pub fn stamp(deadline: &mut Option<f64>, h: &Host) -> Result<i64, Option<f64>> {
    if let Some(s) = h.fresh_stamp() {
        *deadline = None;
        return Ok(s);
    }
    match *deadline {
        None => {
            let d = h.now + FG_SAMPLE_WAIT_MS;
            *deadline = Some(d);
            Err(Some(d))
        }
        Some(d) if h.now < d => Err(Some(d)),
        Some(_) => {
            *deadline = None;
            Err(None)
        }
    }
}

impl Policy for Floor {
    fn name(&self) -> &'static str {
        "floor"
    }

    /// `WaitForVsync`: the running start, one release per `m` boundaries, the intake gate.
    fn release(&mut self, h: &Host) -> Release {
        let t = h.period;
        let step = self.m;
        if self.fixes.warm && self.fg && !self.warmed {
            self.warmed = true;
            let warm = if self.fixes.warm_capped { t * step as f64 - RUNNING_START_MS - 1.0 } else { t * step as f64 };
            self.est = self.est.max(warm);
        }
        let lead = self.est + self.fixes.running_start_ms.unwrap_or(RUNNING_START_MS) - if self.fg { self.bleed_offset } else { 0.0 };
        if h.tick == 0 {
            return Release::At(h.now + t); // no tick yet
        }
        if self.resync_request {
            // the host passed a frame over: the release in progress (or the next) targets one boundary later
            self.resync_request = false;
            if self.cur.is_none() {
                if self.last_target == 0 {
                    self.last_target = h.tick;
                }
                self.cur = Some(Waiting { target: self.last_target + step + 1, gated: false, hold: None });
            } else if let Some(c) = self.cur.as_mut() {
                c.target += 1;
            }
            self.resync_from = self.cur.as_ref().map_or(0, |c| c.target);
            self.last_resync = Some(h.now);
            self.resyncs += 1;
        }
        if self.cur.is_none() {
            if self.last_target == 0 {
                self.last_target = h.tick;
            }
            let mut target = self.last_target + step;
            while h.tick_time_of(target) - lead < h.now - t * step as f64 {
                target += step; // far behind: skip boundaries more than a period in the past
            }
            self.cur = Some(Waiting { target, gated: false, hold: None });
        }
        let c = self.cur.as_mut().expect("a wait is in progress");
        if let Some((tick_at_hold, deadline)) = c.hold {
            if h.tick <= tick_at_hold && h.now < deadline {
                return Release::At((h.tick_time + t + 0.01).max(h.now + 0.05).min(deadline));
            }
            c.hold = None;
            while h.tick_time_of(c.target) - lead < h.now - 0.5 {
                c.target += step;
            }
            self.gate_quiet_until = c.target + (lead / t).ceil() as u64 + 2;
        }
        let at = h.tick_time_of(c.target) - lead;
        if at > h.now + 1e-9 {
            return Release::At(at);
        }
        if !self.fg && !c.gated && h.intake_waiting > 0 {
            if c.target <= self.gate_quiet_until {
                self.gate_suppressed += 1;
            } else {
                // hold the game until the host's next tick has passed: one real period without a release empties the queue
                self.gate_holds += 1;
                c.gated = true;
                c.hold = Some((h.tick, h.now + 1.5 * t));
                return Release::At((h.tick_time + t + 0.01).max(h.now + 0.05).min(h.now + 1.5 * t));
            }
        }
        self.last_target = c.target;
        self.cur = None;
        Release::Now
    }

    /// The display time the game is told: its boundary, the photons' period, and with generation the periods its generated frames
    /// take first (`m_nextFramePredictedDisplayTime`).
    fn released(&mut self, _n: u64, h: &Host) -> (f64, u64) {
        (h.tick_time_of(self.last_target) + h.period * self.m as f64, self.last_target)
    }

    /// `PublishFrame`: the envelope of release -> GPU-complete, fast attack, 0.1 ms per frame of decay.
    fn published(&mut self, f: &Frame, _h: &Host) {
        let sample = f.arrival - f.release;
        let n = self.fixes.env_window;
        if n > 0 {
            if self.costs.len() == n {
                self.costs.pop_front();
            }
            self.costs.push_back(sample);
            let mut v: Vec<f64> = self.costs.iter().copied().collect();
            v.sort_by(f64::total_cmp);
            let i = ((v.len() - 1) as f64 * self.fixes.env_quantile).round() as usize;
            self.est = v[i].clamp(1.0, 100.0);
            return;
        }
        self.est = sample.max(self.est - self.fixes.env_decay_ms.unwrap_or(0.1)).clamp(1.0, 100.0);
    }

    /// `intake_loop`: the late pick (generation off).
    fn arrival(&mut self, h: &mut Host) -> Option<(Job, u64, f64)> {
        if self.fg {
            return None;
        }
        let (k, t) = self.last_empty_boundary?;
        if h.now - t <= self.fixes.late_pick_ms.unwrap_or(LATE_PICK_MS) && h.intake.len() == 1 {
            let a = h.intake.pop_back()?;
            self.last_empty_boundary = None;
            self.standing = 0;
            self.late_picks += 1;
            return Some((Job::App(a), k, t));
        }
        None
    }

    /// `on_boundary`.
    fn tick(&mut self, h: &mut Host) -> Option<Job> {
        let k = h.tick;
        self.last_empty_boundary = None;
        let keeps_up = k.wrapping_sub(self.last_empty_idx) > KEEPUP_BOUNDARIES;
        let fg_queue = self.fg && self.have_frame && self.real_due && !h.intake.is_empty();
        let newest = if fg_queue {
            self.fg_queued += 1;
            let ticket = h.intake.front().map(|f| f.ticket);
            self.passed_over = ticket;
            if self.fixes.shim_resync
                && self.fixes.resync_frames == 0
                && ticket.is_some_and(|k| k >= self.resync_from)
                && !self.resync_request
                && self.resync_allowed(h.now)
            {
                self.resync_request = true;
            }
            None
        } else {
            let mut take_older = (!self.fg || self.fixes.in_order) && h.intake.len() >= 2;
            if take_older && !self.fg {
                let due = keeps_up && self.standing >= DRAIN_AFTER && self.drain_last.map_or(true, |t| h.now - t >= DRAIN_EVERY_MS);
                if due {
                    self.drain_last = Some(h.now);
                    self.drains += 1;
                }
                take_older = !due;
            }
            let a = if take_older { h.intake.pop_front() } else { h.intake.pop_back() };
            if !take_older {
                self.superseded += h.intake.len() as u64;
                h.intake.clear();
            }
            let standing = if h.intake.is_empty() {
                self.standing = 0;
                0
            } else {
                self.standing += 1;
                self.standing
            };
            h.intake_waiting = if keeps_up && standing >= GATE_AFTER { h.intake.len() as u32 } else { 0 };
            a
        };
        match newest {
            Some(a) => Some(Job::App(a)),
            None => {
                self.last_empty_idx = k;
                if self.have_frame && self.fg {
                    Some(Job::Hold)
                } else {
                    self.last_empty_boundary = Some((k, h.now));
                    None
                }
            }
        }
    }

    /// `plan_output`.
    fn plan(&mut self, job: &mut Job, tick: u64, tick_time: f64, h: &mut Host) -> Plan {
        let plan = match (*job, self.fg) {
            (Job::App(f), false) => {
                h.last_sent_stamp = h.last_sent_stamp.max(f.stamp);
                Plan::Out(Output { kind: Kind::Real, b: f, a: None, stamp: f.stamp, tick, target: None })
            }
            (Job::App(f), true) => self.plan_app(f, job, tick, tick_time, h),
            (Job::Hold, true) => {
                if !self.due.is_empty() {
                    self.plan_hold(tick, h)
                } else if let Some(f) = h.intake.pop_front() {
                    // `fg_wait_arrival`: the expected frame, taken as this boundary's
                    self.plan_app(f, job, tick, tick_time, h)
                } else if h.now < tick_time + self.arrival_wait() {
                    return Plan::Wait(tick_time + self.arrival_wait());
                } else {
                    self.plan_hold(tick, h)
                }
            }
            (Job::Hold, false) => Plan::Skip,
        };
        if self.fg {
            self.real_due = !self.due.is_empty();
        }
        plan
    }

    /// The phase lock reads how long each shown frame waited for its pick.
    fn report(&mut self, r: &Report, h: &Host) -> f64 {
        if r.shown_at.is_none() {
            return 0.0;
        }
        self.lock.observe(r.slack_ms, h.now, h.period)
    }

    fn counters(&self) -> String {
        format!(
            "envelope {:.1} ms, gate holds {} (suppressed {}), late picks {}, drains {}, superseded {}, fg queued/reals {:.2}, fg dropped {}, no sample {}, lock {} corrections ({:+.1} ms), resyncs {}, trims {}, bleed later {} earlier {} offset {:.1} ms",
            self.est,
            self.gate_holds,
            self.gate_suppressed,
            self.late_picks,
            self.drains,
            self.superseded,
            if self.fg_reals > 0 { self.fg_queued as f64 / self.fg_reals as f64 } else { 0.0 },
            self.fg_dropped,
            self.fg_no_sample,
            self.lock.corrections,
            self.lock.total_ms,
            self.resyncs,
            self.trims,
            self.bleed_later,
            self.bleed_earlier,
            self.bleed_offset
        )
    }
}
