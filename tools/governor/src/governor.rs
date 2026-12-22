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
            target_fall_ms_s: 0.25,
            slack_frames: 15,
            dead_band_ms: 0.5,
            grace_ms: 15_000.0,
            headset: Headset::InOrder,
            direct: true,
            drop_cost: 3.0,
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
        let Some(err) = self.err() else { return 0.0 };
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

pub struct Governor {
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
    /// target display tick = ticket + this, learnt from the first frame the headset shows
    d: Option<i64>,
    /// paced: how far the grid has been slid earlier in all (the headset lead, up to a constant)
    lead_rel: f64,
    head_last: f64,
    // paced: what the ticks send
    started: bool,
    due: VecDeque<f64>,
    last: Option<Frame>,
    prev: Option<Frame>,
    sample_deadline: Option<f64>,
    no_sample: u64,
    lock: PhaseLock,
}

impl Governor {
    pub fn new(ticks_per_frame: u32) -> Self {
        Self::with(ticks_per_frame, Tuning::default())
    }

    pub fn with(ticks_per_frame: u32, tune: Tuning) -> Self {
        Governor {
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
            lead_rel: 0.0,
            head_last: 0.0,
            started: false,
            due: VecDeque::new(),
            last: None,
            prev: None,
            sample_deadline: None,
            no_sample: 0,
            lock: PhaseLock::new(PHASE_MARGIN_MS),
        }
    }

    /// Without generation, with a headset that takes target ticks: no host queue, one loop end to end.
    fn direct(&self) -> bool {
        self.tune.direct && self.m == 1 && self.tune.headset != Headset::Newest
    }

    /// A late frame counts for the raise unless it is the game's own: a start, or a game that cannot hold the cadence.
    fn counts(&self, now: f64) -> bool {
        self.late_asks < 3 && self.start.map_or(false, |s| now - s >= self.tune.grace_ms)
    }

    fn out(&self, kind: Kind, b: Frame, a: Option<Frame>, stamp: i64, tick: u64) -> Plan {
        let target = if self.tune.headset == Headset::Newest { None } else { self.d.map(|d| tick as i64 + d) };
        Plan::Out(Output { kind, b, a, stamp, tick, target })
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
        if self.m > 1 && pair {
            let mut pattern: VecDeque<f64> = (1..self.m).map(|k| k as f64 / self.m as f64).collect();
            pattern.push_back(1.0);
            let t = pattern.pop_front().unwrap_or(1.0);
            self.due = pattern;
            self.out(Kind::Synth(t), f, self.prev, stamp, tick)
        } else {
            self.due.clear();
            self.out(Kind::Real, f, None, stamp, tick)
        }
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
        } else {
            Release::Now
        }
    }

    fn released(&mut self, _n: u64, h: &Host) -> (f64, u64) {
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
        // the ratchet on the release: more slack = earlier
        let mv = if self.direct() {
            self.head.step(dt, 2.0 * t.dead_band_ms, &t)
        } else {
            let period = self.m as f64 * h.period;
            self.game.retarget(h.now, &t, 1000.0 / period, t.late_start_cost, t.latest_start_ms, slip_cost(h.period, t.rate_ms_s), period, 2.5);
            self.game.step(dt, t.dead_band_ms, &t)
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
            // the frame goes out as it arrived, with its own sample and its ticket
            let Some(f) = h.intake.pop_front() else { return Plan::Skip };
            h.last_sent_stamp = h.last_sent_stamp.max(f.stamp);
            return self.out(Kind::Real, f, None, f.stamp, f.ticket);
        }
        // paced, one order for every tick: what is owed; else the next frame, in order; else wait until the latest start; else the fill
        let fg = self.m > 1;
        if !self.due.is_empty() {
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
            return match self.due.pop_front() {
                Some(t) if t < 1.0 => self.out(Kind::Synth(t), b, self.prev, s, tick),
                _ => self.out(Kind::Real, b, None, s, tick),
            };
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
            h.intake.pop_front();
            return self.take(f, s, tick, tick_time, h);
        }
        if h.now < tick_time + self.tune.latest_start_ms {
            return Plan::Wait(tick_time + self.tune.latest_start_ms);
        }
        // the frame is not there: the fill
        let (counts, t) = (self.counts(h.now), self.tune);
        self.game.late_frame(counts, self.m as f64 * h.period, &t);
        if let (true, Some(b)) = (fg, self.last) {
            return match stamp(&mut self.sample_deadline, h) {
                Ok(s) => {
                    h.last_sent_stamp = s;
                    self.out(Kind::Again, b, None, s, tick)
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
        if r.target.is_none() {
            if let (None, Some(j)) = (self.d, r.shown_at) {
                self.d = Some(j - r.tick as i64); // the tick this frame made is the one the frames after it are meant for
            }
            return 0.0;
        }
        if r.shown_at.is_none() {
            return 0.0;
        }
        let t = self.tune;
        let dt = (h.now - self.head_last).clamp(0.0, 100.0);
        self.head_last = h.now;
        self.head.decay(dt, &t);
        if r.slack_ms < 0.0 {
            let counts = self.counts(h.now);
            self.head.late_frame(counts, 4.0 * h.period, &t);
        }
        let lead = if self.direct() { -self.phase } else { self.lead_rel };
        // the frame's transit against the grid, up to a constant: what the headset's slips added to its slack is taken out
        self.head.observe(h.now, r.slack_ms, lead - r.slack_ms + r.slipped as f64 * h.period, 4 * t.slack_frames, &t);
        let miss_cost = if t.headset == Headset::InOrder { slip_cost(h.period, t.rate_ms_s) } else { 2.0 * J_MS_S + t.drop_cost };
        self.head.retarget(h.now, &t, 1000.0 / h.period, 0.0, 0.0, miss_cost, 4.0 * h.period, PHASE_MARGIN_MS - t.pad_ms);
        if self.direct() {
            return 0.0;
        }
        // more slack: the grid earlier (a negative slide)
        let slide = -self.head.step(dt, 2.0 * t.dead_band_ms, &t);
        self.lead_rel -= slide;
        slide
    }

    fn counters(&self) -> String {
        format!(
            "{}; game: target slack {:.1} ms (raise {:.1}), late {}, raises {}; headset: target slack {:.1} ms (raise {:.1}), late {}, raises {}; phase {:+.1} ms, late asks {}, no sample {}",
            if self.direct() { "direct" } else { "paced" },
            self.game.target_ms, self.game.boost_ms, self.game.late, self.game.raises,
            self.head.target_ms, self.head.boost_ms, self.head.late, self.head.raises,
            self.phase, self.late_asks, self.no_sample
        )
    }
}
