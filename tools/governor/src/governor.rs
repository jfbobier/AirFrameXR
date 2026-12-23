//! The governor (docs/PLAN_2_1_FRAME_GOVERNOR.md, section 4).
//!
//! Every frame has a ticket: the host tick it is released for, and from there the headset tick it is meant to be shown at. The
//! governor keeps the frames a measured slack ahead of the ticks that use them, and nothing else.
//!
//! **A slack loop** (`Loop`) is the one mechanism. It measures, for every frame, how long before its deadline the frame was ready
//! (the slack, negative when late), and the spread of the durations that slack has to cover. Its target is the margin that minimises
//! `margin + what a late frame costs x frames per second x share of frames later than it`, over two windows (2 s and 20 s, the larger
//! wins), the share at most 1.5 %. The target rises at once and falls slowly. A lowering that was followed by a late frame raises it
//! by a millisecond, and the raise decays. What is steered moves at most 1 % of real time, either way.
//!
//! **Without generation** (direct): the host has no queue and no tick of its own to wait for. A frame is encoded when it arrives; the
//! headset shows the frames in order, never before their tick. One loop, end to end: the game's release against the headset's tick.
//! One margin covers the game, the encoder and the link together.
//!
//! **With generation** (paced): every output needs a fresh tracking sample at its own tick, so the host sends one output per tick.
//! Two loops: the game's release against the host tick that takes its frame, and the host's grid against the headset's tick.
//!
//! **Admission**: a game that asks for its release after its time, three frames in a row, cannot hold the cadence: it is released at
//! once and the loops leave the release alone.
use crate::{
    floor::{stamp, PHASE_MARGIN_MS},
    metrics::J_MS_S,
    sim::{Frame, Headset, Host, Job, Kind, Output, PhaseLock, Plan, Policy, Release, Report},
};
use std::collections::VecDeque;
mod budget;
mod predict;
use predict::Predict;
pub use predict::{Decision, Method};
use budget::Budget;
pub use budget::Strategy;

/// The knobs of the design: what the minilab varies to find the best governor.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// every move of what a loop steers, ms per second (10 = the game's content runs 1 % fast or slow meanwhile)
    pub rate_ms_s: f64,
    /// the share of late frames a margin may plan for
    pub miss_ceiling: f64,
    /// added to a margin: the wake and the hand-over the samples do not contain
    pub pad_ms: f64,
    /// paced: how long a tick waits for its frame before it sends the fill, and what a frame inside that wait costs (its output
    /// starts late), in ms of age for one second
    pub latest_start_ms: f64,
    pub late_start_cost: f64,
    /// the two windows of a loop's durations
    pub short_ms: f64,
    pub long_ms: f64,
    /// a late frame after a lowering raises the target by this much; the raise decays by a millisecond in `boost_decay_s`
    pub boost_step_ms: f64,
    pub boost_decay_s: f64,
    /// a target rises at once and falls at this rate, ms per second
    pub target_fall_ms_s: f64,
    /// the slack a loop steers on: the median of this many frames, and the error it leaves alone
    pub slack_frames: usize,
    pub dead_band_ms: f64,
    /// a game start's first seconds count neither way
    pub grace_ms: f64,
    /// how the headset picks (`Headset`): `Newest` is today's app and today's phase lock
    pub headset: Headset,
    /// without generation: encode on arrival and steer the release on the headset's slack (needs a headset that takes target ticks)
    pub direct: bool,
    /// `Headset::Target`: what a dropped frame costs beyond its two steps, ms of age for one second
    pub drop_cost: f64,
    /// without generation a frame leaves with the tracking sample it was rendered with: the release stays this far from the instant
    /// the samples arrive, so that the same sample is not taken twice and then one skipped (the pose age flipping by a period)
    pub stamp_guard_ms: f64,
    /// without generation, send every output on the host's tick with a fresh tracking sample, as generation does, and the newest
    /// frame again on a tick without one (plan 5.3, "hold"): the sample's age cannot flip, at the price of the second loop and of
    /// a pass and an encode on every tick. On by default: it is what the minilab found best (plan section 11); on a real headset
    /// it is a hypothesis. Off: `direct`
    pub restamp: bool,
    /// the most slack the headset loop may ask for: how deep the headset's buffer may get on a bad link (40 = four periods at
    /// 100 Hz). The latency a bad link can cost is bounded by it; below what the link needs, late frames come back
    pub headset_cap_ms: f64,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            rate_ms_s: 10.0,
            miss_ceiling: 0.015,
            pad_ms: 0.5,
            latest_start_ms: 3.0,
            late_start_cost: 0.2,
            short_ms: 2_000.0,
            long_ms: 20_000.0,
            boost_step_ms: 1.0,
            boost_decay_s: 30.0,
            target_fall_ms_s: 0.5,
            slack_frames: 15,
            dead_band_ms: 0.5,
            grace_ms: 15_000.0,
            headset: Headset::InOrder,
            direct: true,
            drop_cost: 3.0,
            stamp_guard_ms: 2.0,
            restamp: true,
            headset_cap_ms: 40.0,
        }
    }
}

/// The margin of one window of durations: the price of plan 4.1, with its ceiling. A duration later than the margin costs
/// `late_cost`; one later than the margin and `wait_ms` is a miss and costs `miss_cost`. None with too few samples.
fn window_margin(d: &mut [f64], frames_per_s: f64, late_cost: f64, wait_ms: f64, miss_cost: f64, ceiling: f64) -> Option<f64> {
    let n = d.len();
    if n < 8 {
        return None;
    }
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = d[n / 2];
    let mut best: Option<(f64, f64)> = None;
    let mut j = 0;
    for (i, l) in d.iter().enumerate() {
        while j < n && d[j] <= l + wait_ms {
            j += 1;
        }
        let (late, missed) = ((n - 1 - i) as f64 / n as f64, (n - j) as f64 / n as f64);
        if missed > ceiling {
            continue;
        }
        let cost = l + frames_per_s * (late_cost * late + miss_cost * missed);
        if best.map_or(true, |(c, _)| cost < c) {
            best = Some((cost, *l));
        }
    }
    best.map(|(_, l)| l - med)
}

/// What a late frame costs when the frames behind it wait a period more until that has bled away: its step, and a display period of
/// age for as long as the bleed takes (a triangle: one period high, period / rate long). In ms of age for one second.
fn slip_cost(display_period: f64, rate_ms_s: f64) -> f64 {
    J_MS_S + display_period * display_period / (2.0 * rate_ms_s)
}

/// One slack loop (see the module's text).
struct Loop {
    slacks: VecDeque<f64>,
    /// (time, the duration the slack covers, up to a constant)
    durations: VecDeque<(f64, f64)>,
    target_ms: f64,
    target_at: f64,
    /// the raise after a lowering that was followed by a late frame
    boost_ms: f64,
    /// how far the loop moved toward less slack lately (decays over 10 s)
    lowered_ms: f64,
    late: u64,
    raises: u64,
}

impl Loop {
    fn new() -> Self {
        Loop { slacks: VecDeque::new(), durations: VecDeque::new(), target_ms: 0.0, target_at: f64::NEG_INFINITY, boost_ms: 0.0, lowered_ms: 0.0, late: 0, raises: 0 }
    }

    fn observe(&mut self, now: f64, slack: f64, duration: f64, keep: usize, t: &Tuning) {
        self.slacks.push_back(slack);
        while self.slacks.len() > keep {
            self.slacks.pop_front();
        }
        self.durations.push_back((now, duration));
        while self.durations.front().map_or(false, |c| c.0 < now - t.long_ms) {
            self.durations.pop_front();
        }
    }

    fn decay(&mut self, dt_ms: f64, t: &Tuning) {
        self.boost_ms = (self.boost_ms - dt_ms / 1000.0 / t.boost_decay_s).max(0.0);
        self.lowered_ms -= self.lowered_ms * (dt_ms / 10_000.0).min(1.0);
    }

    /// The target, four times a second: the larger margin of the two windows, the pad, the raise; up at once, down slowly.
    #[allow(clippy::too_many_arguments)]
    fn retarget(&mut self, now: f64, t: &Tuning, fps: f64, late_cost: f64, wait_ms: f64, miss_cost: f64, max_ms: f64, default_ms: f64) {
        if now - self.target_at < 250.0 {
            return;
        }
        let mut long: Vec<f64> = self.durations.iter().map(|c| c.1).collect();
        let mut short: Vec<f64> = self.durations.iter().filter(|c| c.0 >= now - t.short_ms).map(|c| c.1).collect();
        let m = match (
            window_margin(&mut short, fps, late_cost, wait_ms, miss_cost, t.miss_ceiling),
            window_margin(&mut long, fps, late_cost, wait_ms, miss_cost, t.miss_ceiling),
        ) {
            (Some(a), Some(b)) => a.max(b),
            (a, b) => a.or(b).unwrap_or(default_ms),
        };
        let fall = t.target_fall_ms_s * (now - self.target_at).min(1000.0) / 1000.0;
        self.target_ms = (m + t.pad_ms + self.boost_ms).clamp(1.0, max_ms).max(self.target_ms - fall);
        self.target_at = now;
    }

    /// Target minus the median slack: positive, more slack is needed. None before three frames.
    fn err(&self) -> Option<f64> {
        if self.slacks.len() < 3 {
            return None;
        }
        let mut s: Vec<f64> = self.slacks.iter().copied().collect();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        Some(self.target_ms - s[s.len() / 2])
    }

    /// How far to move for an error, in ms toward more slack (negative: toward less): the dead band, the rate.
    fn step(&mut self, dt_ms: f64, band: f64, t: &Tuning) -> f64 {
        self.step_with(dt_ms, band, 0.0, t)
    }

    /// The same, with `extra` ms of slack asked for beyond the target.
    fn step_with(&mut self, dt_ms: f64, band: f64, extra: f64, t: &Tuning) -> f64 {
        let Some(err) = self.err().map(|e| e + extra) else { return 0.0 };
        let max_move = t.rate_ms_s * dt_ms / 1000.0;
        if err > band {
            err.min(max_move)
        } else if err < -band {
            let mv = (-err).min(max_move);
            self.lowered_ms += mv;
            -mv
        } else {
            0.0
        }
    }

    /// A frame missed its deadline. `counts`: it is not the game's own (a start, a game that cannot hold the cadence).
    fn late_frame(&mut self, counts: bool, max_ms: f64, t: &Tuning) {
        self.late += 1;
        if counts && self.lowered_ms > 0.5 {
            self.boost_ms = (self.boost_ms + t.boost_step_ms).min(max_ms);
            self.raises += 1;
            self.lowered_ms = 0.0;
        }
    }
}

/// Alternative recovery actions for the CPU lab. The production proposal uses Keep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recovery {
    #[default]
    Keep,
    ShedOldRender,
    SkipFirstSynth,
    TrimLatePair,
}

pub struct Governor {
    current_mapping_only: bool,
    predict: Option<Predict>,
    budget: Option<Budget>,
    recovery: Recovery,
    recover_until: u64,
    shortened: u64,
    tune: Tuning,
    m: u64,
    // the release
    k_next: Option<u64>,
    phase: f64,
    last_release: f64,
    start: Option<f64>,
    /// a wait of the game is in progress (`release` is asked again when its time comes)
    asking: bool,
    /// consecutive waits the game began after their planned release: it cannot hold the cadence
    late_asks: u32,
    /// paced: the game's frames against the host ticks that take them
    game: Loop,
    /// the frames against the headset ticks they are meant for
    head: Loop,
    /// target display tick = ticket + this, learnt from the first frame the headset shows; moved later when the headset reports
    /// that frames stand behind one another (the ticks of the outputs sent before `d_since` are not counted again)
    d: Option<i64>,
    d_since: u64,
    last_tick_out: u64,
    /// paced: how far the grid has been slid earlier in all (the headset lead, up to a constant)
    lead_rel: f64,
    /// per output sent, (its tick, its lead to its target up to a constant): what its reported margin is measured against
    emits: VecDeque<(u64, f64)>,
    head_last: f64,
    // paced: what the ticks send. The outputs of a frame belong to the ticks from `pattern_at` on, `pattern_len` of them; a tick
    // the encoder missed is not made up for
    started: bool,
    pattern_at: u64,
    pattern_len: u64,
    last: Option<Frame>,
    prev: Option<Frame>,
    sample_deadline: Option<f64>,
    no_sample: u64,
    /// without generation: where the release falls in the period after a tracking sample's arrival (the last releases), and the
    /// slack added to keep it clear of that instant
    sample_phase: VecDeque<f64>,
    stamp_bias: f64,
    /// direct: frames dropped before the encoder because it was behind
    shed: u64,
    lock: PhaseLock,
}

impl Governor {
    /// Offline challenger only. Leave the client on its native FIFO.
    pub fn local_host(period: f64) -> Self {
        let method = Method::Constant { game: true, head: true, trim: true };
        let mut g = Self::predictive(2, period, method);
        g.tune.headset = Headset::Newest;
        g.lock.settle = true;
        g
    }

    /// Reject phase corrections for an earlier target mapping in the CPU lab.
    pub fn with_current_mapping(mut self) -> Self {
        assert_eq!(self.m, 2);
        self.current_mapping_only = true;
        self
    }

    pub fn with_recovery(mut self, recovery: Recovery) -> Self {
        self.recovery = recovery;
        self
    }

    pub fn new(ticks_per_frame: u32) -> Self {
        Self::with(ticks_per_frame, Tuning::default())
    }

    pub fn with(ticks_per_frame: u32, tune: Tuning) -> Self {
        Governor {
            current_mapping_only: false,
            predict: None,
            budget: None,
            recovery: Recovery::Keep,
            recover_until: 0,
            shortened: 0,
            tune,
            m: ticks_per_frame.max(1) as u64,
            k_next: None,
            phase: 0.0,
            last_release: 0.0,
            start: None,
            asking: false,
            late_asks: 0,
            game: Loop::new(),
            head: Loop::new(),
            d: None,
            d_since: 0,
            last_tick_out: 0,
            lead_rel: 0.0,
            emits: VecDeque::new(),
            head_last: 0.0,
            started: false,
            pattern_at: 0,
            pattern_len: 0,
            last: None,
            prev: None,
            sample_deadline: None,
            no_sample: 0,
            sample_phase: VecDeque::new(),
            stamp_bias: 0.0,
            shed: 0,
            lock: PhaseLock::new(PHASE_MARGIN_MS),
        }
    }

    /// Without generation, with a headset that takes target ticks: no host queue, one loop end to end.
    fn direct(&self) -> bool {
        self.tune.direct && !self.tune.restamp && self.m == 1 && self.tune.headset != Headset::Newest
    }

    /// A late frame counts for the raise unless it is the game's own: a start, or a game that cannot hold the cadence.
    fn counts(&self, now: f64) -> bool {
        self.late_asks < 3 && self.start.map_or(false, |s| now - s >= self.tune.grace_ms)
    }

    fn out(&mut self, kind: Kind, b: Frame, a: Option<Frame>, stamp: i64, tick: u64, period: f64) -> Plan {
        let target = if self.tune.headset == Headset::Newest { None } else { self.d.map(|d| tick as i64 + d) };
        if let Some(d) = self.d {
            // its lead to its target, up to a constant: the target's offset, and what the loop has steered so far
            let steered = if self.direct() { -self.phase } else { self.lead_rel };
            self.emits.push_back((tick, d as f64 * period + steered));
            while self.emits.len() > 512 {
                self.emits.pop_front();
            }
        }
        if self.last_tick_out > 0 && tick > self.last_tick_out + 1 {
            self.recover_until = tick + 2 * self.m;
        }
        self.last_tick_out = self.last_tick_out.max(tick);
        Plan::Out(Output { kind, b, a, stamp, tick, target })
    }

    /// Paced: the output of tick `tick` in the pattern of the newest frame, if the pattern reaches that far.
    fn owed(&self, tick: u64) -> Option<Kind> {
        let i = tick.checked_sub(self.pattern_at)?;
        if self.last.is_none() || i >= self.pattern_len {
            return None;
        }
        Some(if i + 1 < self.pattern_len { Kind::Synth((i + 1) as f64 / self.m as f64) } else { Kind::Real })
    }

    fn recovering(&self, tick: u64) -> bool {
        tick <= self.recover_until || (self.last_tick_out > 0 && tick > self.last_tick_out + 1)
    }

    /// Paced: a frame's first output, the rest of its pattern owed.
    fn take(&mut self, f: Frame, stamp: i64, tick: u64, tick_time: f64, h: &mut Host) -> Plan {
        let cost = f.arrival - f.release;
        if cost < 3.0 * self.m as f64 * h.period {
            // (a stall counts neither way)
            self.game.observe(h.now, tick_time - f.arrival, cost, self.tune.slack_frames, &self.tune);
        }
        let pair = self.last.is_some();
        self.prev = self.last;
        self.last = Some(f);
        h.last_sent_stamp = h.last_sent_stamp.max(stamp);
        self.pattern_at = tick;
        self.pattern_len = if self.m > 1 && pair { self.m } else { 1 };
        // Omit the first interpolation slot of this pair, preserving the real endpoint
        // and the original fraction of each remaining slot.
        let shorten = match self.recovery {
            Recovery::SkipFirstSynth => !h.intake.is_empty() && self.recovering(tick),
            // Try to pay back a display period even when only one render is ready.
            Recovery::TrimLatePair => match &self.budget {
                _ if self.fixed_pacing(h) => h.now - f.arrival >= self.fixed_limits().2 * h.period,
                Some(b) if b.active(h.now) => b.shorten(h.now - f.arrival, h.period, !h.intake.is_empty()),
                _ => tick_time - f.arrival >= 1.5 * h.period,
            },
            _ => false,
        };
        let shorten = match &mut self.predict {
            Some(p) if self.pattern_len == 2 => p.choose(h, tick, self.d, f, shorten),
            _ => shorten,
        };
        if self.pattern_len > 1 && tick > 0 && shorten {
            self.pattern_at = tick.saturating_sub(1);
            self.shortened += 1;
        }
        let kind = self.owed(tick).unwrap_or(Kind::Real);
        let a = if kind == Kind::Real { None } else { self.prev };
        self.out(kind, f, a, stamp, tick, h.period)
    }

    /// Direct: the encoder's next job, if a frame waits.
    fn next_direct(&self, h: &Host) -> Option<(Job, u64, f64)> {
        if !self.direct() {
            return None;
        }
        h.intake.front().map(|f| (Job::Hold, f.ticket, h.now))
    }
}

impl Policy for Governor {
    fn name(&self) -> &'static str {
        "governor"
    }

    fn sample(&mut self, h: &Host) { self.got_sample(h); }
    fn encoded(&mut self, o: &Output, now: f64, cost: f64) { self.got_encoded(o, now, cost); }
    fn decision(&self, o: &Output) -> Option<Decision> { self.estimate(o) }
    fn alignment(&self) -> (u64, u64) { self.phase_stats() }

    fn managed(&self) -> bool { self.budget.is_some() && self.tune.headset != Headset::Newest }

    fn intent(&self, h: &Host) -> Option<crate::sim::display::Directive> {
        if self.tune.headset == Headset::Newest { None } else { self.command(h) }
    }

    fn pulse(&mut self, p: &crate::sim::display::Pulse, h: &Host) {
        if self.predict.as_ref().is_some_and(|x| x.ignore_pulse(p, h)) {
            return;
        }
        self.client_feedback(p, h);
        self.got_pulse(p);
    }

    fn decisions(&self) -> [u64; 3] { self.decision_counts() }

    fn headset(&self) -> Headset {
        self.tune.headset
    }

    fn release(&mut self, h: &Host) -> Release {
        if h.tick == 0 {
            return Release::At(h.now + h.period);
        }
        let first_ask = !self.asking;
        self.asking = true;
        let Some(k) = self.k_next.as_mut() else { return Release::Now };
        let period = self.m as f64 * h.period;
        // far behind (a stall, a game slower than its cadence): the cadence goes on from here
        while h.tick_time_of(*k) + self.phase < h.now - period {
            *k += self.m;
        }
        let planned = h.tick_time_of(*k) + self.phase;
        if first_ask {
            self.late_asks = if h.now - planned > 0.5 { self.late_asks + 1 } else { 0 };
        }
        if planned > h.now + 1e-9 {
            Release::At(planned)
        } else if let Some(end) = self.predict.as_mut().and_then(|p| p.wait(h, planned, self.late_asks)) {
            Release::SampleUntil(end)
        } else {
            Release::Now
        }
    }

    fn released(&mut self, _n: u64, h: &Host) -> (f64, u64) {
        if let Some(p) = &mut self.predict { p.render(h); }
        let game_limit = self.update_budget(h);
        self.asking = false;
        self.start.get_or_insert(h.now);
        // the ticket: the host tick the frame is released for; the display time the game is told is that tick's, with the same
        // convention as today's (a constant apart)
        let ticket = match self.k_next.as_mut() {
            None => {
                let k = h.tick + self.m;
                self.k_next = Some(k + self.m);
                self.last_release = h.now;
                return (h.tick_time_of(k) + h.period * self.m as f64, k);
            }
            Some(k) => {
                let ticket = *k;
                *k += self.m;
                ticket
            }
        };
        let told = h.tick_time_of(ticket) + h.period * self.m as f64;
        let dt = (h.now - self.last_release).clamp(0.0, 100.0);
        self.last_release = h.now;
        let t = self.tune;
        self.game.decay(dt, &t);
        if self.late_asks >= 3 {
            return (told, ticket); // the game sets its own pace
        }
        // without generation the frame's sample is the one it was rendered with: keep the release clear of the samples' arrival
        if self.m == 1 && !t.restamp && t.stamp_guard_ms > 0.0 && h.sample_at > 0.0 {
            let period = h.period;
            self.sample_phase.push_back((h.now - h.sample_at).rem_euclid(period));
            while self.sample_phase.len() > t.slack_frames {
                self.sample_phase.pop_front();
            }
            // the mean place on the circle of one period
            let (sin, cos) = self.sample_phase.iter().fold((0.0, 0.0), |(s, c), p| {
                let a = p / period * std::f64::consts::TAU;
                (s + a.sin(), c + a.cos())
            });
            let phase = (sin.atan2(cos) / std::f64::consts::TAU * period).rem_euclid(period);
            // where it would fall without the slack added, and the least added slack that puts it in the clear
            let free = (phase + self.stamp_bias).rem_euclid(period);
            let g = t.stamp_guard_ms.min(period / 4.0);
            let want = if free < g { free + g } else if free > period - g { free - (period - g) } else { 0.0 };
            // at the loop's rate. (Applied at once, to cross the zone in one frame, it jumped back and forth on the noise of the
            // measured place and the sample flipped six times as often: minilab, 2026-12-22)
            let step = t.rate_ms_s * dt / 1000.0;
            self.stamp_bias += (want - self.stamp_bias).clamp(-step, step);
        }
        // the ratchet on the release: more slack = earlier
        let mv = if self.direct() {
            let normal = self.head.step_with(dt, 2.0 * t.dead_band_ms, self.stamp_bias, &t);
            match &mut self.predict {
                Some(p) => p.adjust(h, self.head.err(), normal, dt),
                None => normal,
            }
        } else {
            let period = self.m as f64 * h.period;
            self.game.retarget(h.now, &t, 1000.0 / period, t.late_start_cost, t.latest_start_ms, slip_cost(h.period, t.rate_ms_s), game_limit, 2.5);
            self.game.step_with(dt, t.dead_band_ms, self.stamp_bias, &t)
        };
        self.phase -= mv;
        if std::env::var("AFX_GOV").is_ok() && (h.now / 1000.0) as u64 != ((h.now - dt) / 1000.0) as u64 {
            eprintln!(
                "{:7.1} s  phase {:+7.2}  game: target {:5.2} (raise {:.2}) late {}  headset: target {:5.2} (raise {:.2}) late {}  intake {}  late asks {}",
                h.now / 1000.0, self.phase, self.game.target_ms, self.game.boost_ms, self.game.late, self.head.target_ms, self.head.boost_ms, self.head.late, h.intake.len(), self.late_asks
            );
        }
        (told, ticket)
    }

    fn arrival(&mut self, h: &mut Host) -> Option<(Job, u64, f64)> {
        self.next_direct(h)
    }

    fn idle(&mut self, h: &mut Host) -> Option<(Job, u64, f64)> {
        self.next_direct(h)
    }

    fn tick(&mut self, h: &mut Host) -> Option<Job> {
        if self.direct() {
            return None;
        }
        if !self.started {
            if h.intake.is_empty() {
                return None;
            }
            self.started = true;
        }
        Some(Job::Hold)
    }

    fn plan(&mut self, _job: &mut Job, tick: u64, tick_time: f64, h: &mut Host) -> Plan {
        if self.direct() {
            // the frame goes out as it arrived, with its own sample and its ticket. More than one waiting: the encoder is behind, and
            // the older ones could only be shown late: the newest goes out (the bound on the host; today's mailbox does the same)
            while h.intake.len() > 1 {
                h.intake.pop_front();
                self.shed += 1;
            }
            let Some(f) = h.intake.pop_front() else { return Plan::Skip };
            h.last_sent_stamp = h.last_sent_stamp.max(f.stamp);
            return self.out(Kind::Real, f, None, f.stamp, f.ticket, h.period);
        }
        // paced, one order for every tick: what is owed; else the next frame, in order; else wait until the latest start; else the fill
        let fg = self.m > 1 || self.tune.restamp;
        if let Some(kind) = self.owed(tick) {
            let s = match stamp(&mut self.sample_deadline, h) {
                Ok(s) => s,
                Err(Some(until)) => return Plan::Wait(until),
                Err(None) => {
                    self.no_sample += 1;
                    return Plan::Skip;
                }
            };
            h.last_sent_stamp = s;
            let b = self.last.expect("an owed output has its frame");
            let a = if kind == Kind::Real { None } else { self.prev };
            return self.out(kind, b, a, s, tick, h.period);
        }
        if let Some(f) = h.intake.front().copied() {
            let s = if fg {
                match stamp(&mut self.sample_deadline, h) {
                    Ok(s) => s,
                    Err(Some(until)) => return Plan::Wait(until),
                    Err(None) => {
                        self.no_sample += 1;
                        return Plan::Skip; // the frame stays in the intake for the next tick
                    }
                }
            } else {
                f.stamp
            };
            let mut f = f;
            if self.recovery == Recovery::ShedOldRender && self.recovering(tick) {
                while h.intake.len() > 1 && h.now - f.arrival >= self.m.max(2) as f64 * h.period {
                    h.intake.pop_front();
                    self.shed += 1;
                    f = h.intake[0];
                }
            }
            h.intake.pop_front();
            return self.take(f, s, tick, tick_time, h);
        }
        let until = self.time_for_pair(h, tick, tick_time);
        if h.now < until {
            return Plan::Wait(until);
        }
        // the frame is not there: the fill
        let (counts, t) = (self.counts(h.now), self.tune);
        self.game.late_frame(counts, self.m as f64 * h.period, &t);
        if let (true, Some(b)) = (fg, self.last) {
            return match stamp(&mut self.sample_deadline, h) {
                Ok(s) => {
                    h.last_sent_stamp = s;
                    self.out(Kind::Again, b, None, s, tick, h.period)
                }
                Err(Some(until)) => Plan::Wait(until),
                Err(None) => Plan::Skip,
            };
        }
        Plan::Skip
    }

    /// The headset's report of a frame. With target ticks, the headset loop: direct, it steers the release (in `released`); paced, it
    /// slides the host's grid. Its target has no fold: on a link that needs it, it is longer than a period and the headset holds a
    /// frame in hand.
    fn report(&mut self, r: &Report, h: &Host) -> f64 {
        if self.tune.headset == Headset::Newest {
            return if r.shown_at.is_some() { self.lock.observe(r.slack_ms, h.now, h.period) } else { 0.0 };
        }
        // The transport has already acknowledged this output's unique ticket.
        if self.current_mapping_only && r.target.is_some() && r.tick < self.d_since {
            return 0.0;
        }
        if self.corrected(r, h) { return 0.0; }
        if r.target.is_none() {
            if let (None, Some(j)) = (self.d, r.shown_at) {
                self.d = Some(j - r.tick as i64); // the tick this frame made is the one the frames after it are meant for
            }
            return 0.0;
        }
        let (Some(shown_at), Some(target)) = (r.shown_at, r.target) else { return 0.0 };
        let t = self.tune;
        let dt = (h.now - self.head_last).clamp(0.0, 100.0);
        self.head_last = h.now;
        self.head.decay(dt, &t);
        if r.early_ms < 0.0 {
            let counts = self.counts(h.now);
            self.head.late_frame(counts, t.headset_cap_ms, &t);
        } else if shown_at > target && r.tick >= self.d_since {
            // ready for its tick and shown later: it stood behind another frame. The outputs from here on are meant that much later,
            // so the queue at the headset is the margin the loop sees and bleeds, not a standing frame nobody owns
            if let Some(d) = self.d.as_mut() {
                *d += shown_at - target;
            }
            self.d_since = self.last_tick_out + 1;
        }
        // the frame's time from its release (direct) or its tick (paced) to its decode, up to a constant
        let Some(lead) = self.emits.iter().rev().find(|e| e.0 == r.tick).map(|e| e.1) else { return 0.0 };
        self.head.observe(h.now, r.early_ms, lead - r.early_ms, 4 * t.slack_frames, &t);
        let miss_cost = if t.headset == Headset::InOrder { slip_cost(h.period, t.rate_ms_s) } else { 2.0 * J_MS_S + t.drop_cost };
        self.head.retarget(h.now, &t, 1000.0 / h.period, 0.0, 0.0, miss_cost, t.headset_cap_ms, PHASE_MARGIN_MS - t.pad_ms);
        if self.direct() {
            return 0.0;
        }
        // more slack: the grid earlier (a negative slide)
        let slide = -self.head.step(dt, 2.0 * t.dead_band_ms, &t);
        self.lead_rel -= slide;
        slide
    }

    fn counters(&self) -> String {
        let extra = if self.recovery == Recovery::Keep { String::new() } else { format!(", shortened {}", self.shortened) };
        format!(
            "{}; game: target slack {:.1} ms (raise {:.1}), late {}, raises {}; headset: target slack {:.1} ms (raise {:.1}), late {}, raises {}; phase {:+.1} ms, late asks {}, no sample {}, shed {}, sample guard +{:.1} ms{extra}",
            if self.direct() { "direct" } else { "paced" },
            self.game.target_ms, self.game.boost_ms, self.game.late, self.game.raises,
            self.head.target_ms, self.head.boost_ms, self.head.late, self.head.raises,
            self.phase, self.late_asks, self.no_sample, self.shed, self.stamp_bias
        )
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn shortened_pair_retains_the_real_endpoint() {
        for (m, recovery) in [(2, Recovery::SkipFirstSynth), (3, Recovery::SkipFirstSynth),
                              (2, Recovery::TrimLatePair), (3, Recovery::TrimLatePair)] {
            let mut g = Governor::new(m).with_recovery(recovery);
            let frame = |n| Frame { n, release: 0., arrival: 10., stamp: 1, told: 10., ticket: n };
            let mut h = Host {
                period: 10., ticks_per_frame: m as u64, now: 50., tick: 5, tick_time: 50.,
                intake: VecDeque::from([frame(3)]), intake_waiting: 0,
                samples: VecDeque::new(), sample_at: 0., last_sent_stamp: -1,
            };
            g.last = Some(frame(1));
            g.last_tick_out = 3;
            let Plan::Out(o) = g.take(frame(2), 2, 5, 50., &mut h) else { panic!() };
            assert_eq!(o.kind, if m == 2 { Kind::Real } else { Kind::Synth(2. / 3.) });
            assert_eq!(g.owed(5 + m as u64 - 2), Some(Kind::Real));
            assert_eq!(g.owed(5 + m as u64 - 1), None);
            assert_eq!(h.intake[0].n, 3);
            if recovery == Recovery::TrimLatePair {
                h.intake.clear();
                h.now = 90.;
                h.tick_time = 90.;
                h.tick = 9;
                let f = Frame { arrival: 75.01, ..frame(3) };
                let Plan::Out(o) = g.take(f, 3, 9, 90., &mut h) else { panic!() };
                assert_eq!(o.kind, Kind::Synth(1. / m as f64));
                assert_eq!(g.shortened, 1);
            }
        }
    }
}
