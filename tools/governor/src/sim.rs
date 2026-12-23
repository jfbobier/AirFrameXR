//! The pipeline model: every stage a mock that takes a drawn duration, all on one clock (ms), event by event.
//!
//! ```text
//! game: wait -> release (the policy) -> GPU throttle -> CPU time -> submit -> GPU time -> publish
//! host: intake (3 deep) -> tick (the policy picks) -> mailbox (newest wins) -> encoder (the policy plans; one output at a time) -> send
//! link: send -> decoded (network + decoder), in order
//! headset: a pick per display tick (the newest decoded frame whose target tick has come; older ones dropped) -> display
//! back: a tracking sample per headset tick -> the host (the stamp of the frames; the phase lock's reports)
//! ```
//!
//! What it leaves out, on purpose for now: GPU contention between the game and the host (a stage's duration does not depend on the
//! schedule), the two clocks' drift (the headset's period is the host's), pipelined engines (the game waits again when it submits),
//! frames without a projection layer, the idle picture.
use crate::{metrics::Shown, rng::Rng, scenario::Scenario};
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, VecDeque},
};

// An opt-in second client model for paired experiments. The original CLI keeps its event order and draws.
pub mod display;

/// `pipeline.rs` `INTAKE_DEPTH`
pub const INTAKE_DEPTH: usize = 3;

/// A game frame as the host knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub n: u64,
    /// when the game was let go for it: its content time
    pub release: f64,
    /// when it reached the host's intake, GPU-complete
    pub arrival: f64,
    /// the tracking sample it was rendered with (a headset tick index; -1: none yet)
    pub stamp: i64,
    /// the display time the game was told to render it for
    pub told: f64,
    /// the host tick it was released for (its ticket)
    pub ticket: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// a rendered frame
    Real,
    /// a generated picture at this fraction between `a` and `b`
    Synth(f64),
    /// the rendered frame `b` again, turned to a fresh sample: not a new picture
    Again,
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    pub kind: Kind,
    pub b: Frame,
    pub a: Option<Frame>,
    /// the tracking sample it leaves with
    pub stamp: i64,
    /// the host tick it was planned for
    pub tick: u64,
    /// the headset display tick it is meant for (the ticket's end, plan section 2); None: the headset shows the newest it has
    pub target: Option<i64>,
}

/// The headset's pick, a mock of three client designs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Headset {
    /// the newest decoded frame, the older ones dropped (the net effect of the 1.5.1 target pick: no frame stands behind another)
    Newest,
    /// frames carry a target tick: the newest decoded one whose tick has come; an early one waits, a late one is dropped when the
    /// next is there too
    Target,
    /// frames carry a target tick and are shown in order, one per tick, never before their tick: a late one takes the next tick,
    /// and one that finds its tick taken waits for the next (nothing dropped; the host is told and moves its later targets)
    InOrder,
}

/// What the headset says of a frame it decoded: shown or dropped, and how long before its pick it was ready.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    /// the host tick the output was planned for, the headset tick it was meant for
    pub tick: u64,
    pub target: Option<i64>,
    /// the headset tick that showed it; None: dropped for a newer frame
    pub shown_at: Option<i64>,
    /// how long before the pick that showed it the frame was decoded: what it waited at the headset
    pub slack_ms: f64,
    /// the pick of its own target tick minus its decode: negative when it came late for it. A frame that was ready for its tick
    /// and shown later stood behind another one
    pub early_ms: f64,
}

impl Output {
    /// The picture's content time (the display time its frame was told) and input time (its frame's release), interpolated for a
    /// generated one (plan 3.1); none for a frame sent again.
    pub fn picture(&self) -> Option<(f64, f64)> {
        match self.kind {
            Kind::Real => Some((self.b.told, self.b.release)),
            Kind::Synth(t) => self.a.map(|a| (a.told + t * (self.b.told - a.told), a.release + t * (self.b.release - a.release))),
            Kind::Again => None,
        }
    }
}

/// What the clock hands the encoder at a tick.
#[derive(Clone, Copy, Debug)]
pub enum Job {
    App(Frame),
    /// no frame picked: the encoder thread decides what the tick gets
    Hold,
}

pub enum Plan {
    Out(Output),
    /// the encoder thread waits until this time, or until a frame or a tracking sample arrives, and plans again
    Wait(f64),
    Skip,
}

pub enum Release {
    /// Wake on a tracking arrival or this deadline, whichever comes first.
    SampleUntil(f64),
    Now,
    /// ask again at this time
    At(f64),
}

/// What a policy sees of the host and may change.
pub struct Host {
    pub period: f64,
    /// display ticks per game frame: 1 = generation off
    pub ticks_per_frame: u64,
    pub now: f64,
    /// the latest tick's index and time
    pub tick: u64,
    pub tick_time: f64,
    /// arrived frames no tick has taken, oldest first
    pub intake: VecDeque<Frame>,
    /// host -> shim: frames a tick passed over and still holds (ipc `intakeWaiting`)
    pub intake_waiting: u32,
    /// tracking samples that have arrived, oldest first (headset tick indices), and when the newest came
    pub samples: VecDeque<i64>,
    pub sample_at: f64,
    /// the newest stamp sent
    pub last_sent_stamp: i64,
}

impl Host {
    /// The time of tick `k` on the grid as it stands (`driver.cpp` `boundaryTime`).
    pub fn tick_time_of(&self, k: u64) -> f64 {
        self.tick_time + (k as f64 - self.tick as f64) * self.period
    }
    /// A tracking sample newer than the last frame sent: the older of two waiting ones, the newest kept in hand (`pipeline.rs`
    /// `pick_fresh`, at the display cadence).
    pub fn fresh_stamp(&self) -> Option<i64> {
        let n = self.samples.len();
        let first_unused = self.samples.iter().position(|s| *s > self.last_sent_stamp)?;
        Some(if n - first_unused >= 2 { self.samples[n - 2] } else { self.samples[n - 1] })
    }
}

/// A pacing policy: the game's release (the shim's side), what each tick sends (the host's side), the grid's phase (from the headset's
/// reports). The floor and the governor are both one of these.
pub trait Policy {
    fn name(&self) -> &'static str;
    /// The game waits for its next frame: release it now, or ask again at a time.
    fn release(&mut self, h: &Host) -> Release;
    /// The game was let go for frame `n` (after the GPU throttle): the display time it is told to render for, and the host tick it
    /// was released for.
    fn released(&mut self, n: u64, h: &Host) -> (f64, u64);
    /// Frame `f` is GPU-complete and published.
    fn published(&mut self, _f: &Frame, _h: &Host) {}
    /// A frame was queued in the intake: a job for the encoder under an earlier tick (index, time), if the policy wants one.
    fn arrival(&mut self, _h: &mut Host) -> Option<(Job, u64, f64)> {
        None
    }
    /// A tick: what the clock hands the encoder.
    fn tick(&mut self, h: &mut Host) -> Option<Job>;
    /// The encoder thread has nothing to do: a job for it, if the policy has one (tick index, time).
    fn idle(&mut self, _h: &mut Host) -> Option<(Job, u64, f64)> {
        None
    }
    /// How the headset picks what it shows.
    fn headset(&self) -> Headset {
        Headset::Newest
    }
    /// The encoder thread took the job of tick `tick` (at `tick_time`): what it encodes.
    fn plan(&mut self, job: &mut Job, tick: u64, tick_time: f64, h: &mut Host) -> Plan;
    /// The headset's report of one frame: how far to slide the grid (ms, positive = later).
    fn report(&mut self, _r: &Report, _h: &Host) -> f64 {
        0.0
    }
    /// Optional governed client. The directive travels with the video, the pulse returns asynchronously.
    fn sample(&mut self, _h: &Host) {}
    fn encoded(&mut self, _o: &Output, _now: f64, _cost: f64) {}
    fn decision(&self, _o: &Output) -> Option<crate::governor::Decision> { None }
    fn alignment(&self) -> (u64, u64) { (0, 0) }
    fn managed(&self) -> bool { false }
    fn intent(&self, _h: &Host) -> Option<display::Directive> { None }
    fn pulse(&mut self, _p: &display::Pulse, _h: &Host) {}
    fn decisions(&self) -> [u64; 3] { [0; 3] }
    /// A line of the policy's own counters for the report.
    fn counters(&self) -> String {
        String::new()
    }
}

/// The phase lock (`tools/host/src/phase.rs`, 1.5.1): the 90th percentile of the headset's waits, without the frames that stood
/// behind another, held at `margin` ms by sliding the grid in steps of at most 2 ms.
pub struct PhaseLock {
    pub margin: f64,
    /// Mirror phase.rs settling on the policy panel. Historical panels keep
    /// their original clock response so earlier comparisons stay reproducible.
    pub settle: bool,
    waits: Vec<f64>,
    ignore: u32,
    last: Option<f64>,
    recent: Vec<f64>,
    pub corrections: u64,
    pub total_ms: f64,
}

impl PhaseLock {
    pub fn new(margin: f64) -> Self {
        PhaseLock { margin, settle: false, waits: vec![], ignore: 12, last: None, recent: vec![], corrections: 0, total_ms: 0.0 }
    }
    pub fn observe(&mut self, wait_ms: f64, now: f64, period: f64) -> f64 {
        if self.settle {
            self.last.get_or_insert(now);
        }
        if self.ignore > 0 {
            self.ignore -= 1;
            return 0.0;
        }
        let last = *self.last.get_or_insert(now);
        self.waits.push(wait_ms);
        if self.waits.len() < 90 || now - last < 1000.0 {
            return 0.0;
        }
        self.waits.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let alone = self.waits.iter().take_while(|w| **w <= period * 1.05).count();
        let p90 = if alone == 0 || alone < self.waits.len() / 3 { None } else { Some(self.waits[(alone * 9 / 10).min(alone - 1)]) };
        self.waits.clear();
        self.last = Some(now);
        if std::env::var("AFX_LOCK").is_ok() {
            eprintln!("{:7.1} s lock: p90 {:?} of {} alone", now / 1000.0, p90.map(|p| (p * 10.0).round() / 10.0), alone);
        }
        let Some(p90) = p90 else { return 0.0 };
        self.recent.push(p90);
        if self.recent.len() > 3 {
            self.recent.remove(0);
        }
        let mut r = self.recent.clone();
        r.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let err = r[r.len() / 2] - self.margin;
        if self.recent.len() >= 2 && err.abs() > 1.2 {
            let step = (0.3 * err).clamp(-2.0, 2.0);
            self.total_ms += step;
            self.corrections += 1;
            if self.settle {
                self.ignore = 12;
                self.recent.clear();
            }
            return step;
        }
        0.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub flow: display::Flow,
    pub decisions: [u64; 3],
    pub alignment: (u64, f64, u64),
    pub overflow: u64,
    pub content_reversals: u64,
    pub duplicate_stamps: u64,
    pub unmatched_reports: u64,
    pub releases: u64,
    pub arrivals: u64,
    /// frames pushed out of a full intake
    pub superseded: u64,
    /// jobs replaced in the encoder's mailbox, and the game frames among them
    pub overruns: u64,
    pub overrun_frames: u64,
    pub real: u64,
    pub synth: u64,
    pub again: u64,
    pub skips: u64,
    /// pictures the headset dropped for a newer one, ticks it had nothing new to show
    pub client_dropped: u64,
    pub client_empty: u64,
    /// per game frame: (time, tick of its first output minus its arrival), ms
    pub slack: Vec<(f64, f64)>,
    /// the grid's slides, summed
    pub slid_ms: f64,
    /// when the headset dropped a picture, when it had nothing to show (ms)
    pub drop_times: Vec<f64>,
    pub empty_times: Vec<f64>,
    /// how long before its pick each shown frame was decoded (ms): the headset's decoder queue
    pub waits: Vec<f64>,
    pub head_ticks: u64,
}

pub struct Run {
    pub shown: Vec<Shown>,
    pub stats: Stats,
    pub counters: String,
}

#[derive(Clone, Copy, Debug)]
enum Ev {
    SampleDeadline(f64),
    Tick,
    GameWait,
    ReleaseCheck,
    Submit(u64),
    Publish(u64),
    HeadTick(i64),
    Decoded,
    PollEnd(i64),
    Feedback(display::Receipt),
    Pulse(display::Pulse),
    RecoverySignal(i64),
    SampleArrive(i64),
    EncDone,
    EncWake(u64),
}

struct Timed {
    t: f64,
    seq: u64,
    ev: Ev,
}
impl PartialEq for Timed {
    fn eq(&self, o: &Self) -> bool {
        self.t == o.t && self.seq == o.seq
    }
}
impl Eq for Timed {}
impl PartialOrd for Timed {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Timed {
    fn cmp(&self, o: &Self) -> Ordering {
        // the heap's top is the earliest event; events at one time go in the order they were scheduled
        o.t.partial_cmp(&self.t).unwrap_or(Ordering::Equal).then(o.seq.cmp(&self.seq))
    }
}

struct Work {
    release: f64,
    gpu: f64,
    stamp: i64,
    told: f64,
    ticket: u64,
}

enum Enc {
    Idle,
    Waiting { job: Job, tick: u64, tick_time: f64, epoch: u64 },
    Busy(Output),
}

struct Sent {
    decoded: f64,
    stamp: i64,
    picture: Option<(f64, f64, bool)>,
    tick: u64,
    target: Option<i64>,
}

pub struct Sim<'a> {
    sc: &'a Scenario,
    rng: Rng,
    display: Option<display::Client<'a>>,
    policy: Box<dyn Policy>,
    host: Host,
    heap: BinaryHeap<Timed>,
    seq: u64,
    now: f64,
    // the game
    work: Vec<Work>,
    gpu_free: f64,
    gpu_queue: u32,
    sample_wait: Option<(f64, f64)>,
    release_blocked: bool,
    // the encoder
    mailbox: Option<(Job, u64, f64)>,
    enc: Enc,
    epoch: u64,
    first_used: u64,
    // the grid
    slide: f64,
    // the headset
    p0: f64,
    queue: VecDeque<Sent>,
    last_decoded: f64,
    last_sample_arrive: f64,
    /// a recorded session is replayed from here (drawn from the seed), by the count of outputs
    replay_at: usize,
    outputs: usize,
    shown: Vec<Shown>,
    stats: Stats,
    /// AFX_DEBUG=<ms>: print every output until that time
    debug: bool,
    debug_until: f64,
}

impl<'a> Sim<'a> {
    pub fn new(sc: &'a Scenario, seed: u64, policy: Box<dyn Policy>) -> Self {
        let host = Host {
            period: sc.period_ms,
            ticks_per_frame: sc.ticks_per_frame as u64,
            now: 0.0,
            tick: 0,
            tick_time: 0.0,
            intake: VecDeque::new(),
            intake_waiting: 0,
            samples: VecDeque::new(),
            sample_at: 0.0,
            last_sent_stamp: -1,
        };
        Sim {
            sc,
            rng: Rng::new(seed),
            display: None,
            policy,
            host,
            heap: BinaryHeap::new(),
            seq: 0,
            now: 0.0,
            work: vec![],
            gpu_free: 0.0,
            gpu_queue: 0,
            sample_wait: None,
            release_blocked: false,
            mailbox: None,
            enc: Enc::Idle,
            epoch: 0,
            first_used: 0,
            slide: 0.0,
            p0: 0.0,
            queue: VecDeque::new(),
            last_decoded: 0.0,
            last_sample_arrive: 0.0,
            replay_at: 0,
            outputs: 0,
            shown: vec![],
            stats: Stats::default(),
            debug: std::env::var("AFX_DEBUG").is_ok(),
            debug_until: std::env::var("AFX_DEBUG").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0),
        }
    }

    fn push(&mut self, t: f64, ev: Ev) {
        self.seq += 1;
        self.heap.push(Timed { t, seq: self.seq, ev });
    }

    pub fn run(mut self) -> Run {
        let t = self.sc.period_ms;
        let end = self.sc.seconds() * 1000.0;
        // the two grids start at an unrelated phase; the game starts once both run
        self.replay_at = (self.rng.unit() * 1e9) as usize;
        let g0 = self.rng.unit() * t;
        self.p0 = self.rng.unit() * t;
        self.push(g0, Ev::Tick);
        self.push(self.p0, Ev::HeadTick(0));
        self.start_trace();
        self.push(100.0, Ev::GameWait);
        while let Some(e) = self.heap.pop() {
            if e.t > end {
                break;
            }
            self.now = e.t;
            self.host.now = e.t;
            match e.ev {
                Ev::Tick => self.on_tick(),
                Ev::GameWait | Ev::ReleaseCheck => self.ask_release(),
                Ev::Submit(n) => self.on_submit(n),
                Ev::Publish(n) => self.on_publish(n),
                Ev::HeadTick(j) if self.display.is_some() => self.open_poll(j),
                Ev::HeadTick(j) => self.on_head_tick(j),
                Ev::Decoded => self.decoded(),
                Ev::PollEnd(j) => self.close_poll(j),
                Ev::Feedback(r) => self.feedback(r),
                Ev::Pulse(p) => self.pulse_arrived(p),
                Ev::RecoverySignal(j) => self.recovery_signal(j),
                Ev::SampleDeadline(at) => {
                    if self.sample_wait.is_some_and(|(_, end)| end == at) {
                        self.stats.alignment.1 += self.now - self.sample_wait.take().unwrap().0;
                        self.try_release();
                    }
                }
                Ev::SampleArrive(j) => {
                    self.host.sample_at = self.now;
                    self.host.samples.push_back(j);
                    while self.host.samples.len() > 8 {
                        self.host.samples.pop_front();
                    }
                    self.policy.sample(&self.host);
                    if let Some((start, _)) = self.sample_wait.take() {
                        self.stats.alignment.1 += self.now - start;
                        self.try_release();
                    }
                    self.replan();
                }
                Ev::EncDone => self.on_enc_done(),
                Ev::EncWake(ep) => {
                    if matches!(self.enc, Enc::Waiting { epoch, .. } if epoch == ep) {
                        self.replan();
                    }
                }
            }
        }
        self.stats.decisions = self.policy.decisions();
        (self.stats.alignment.0, self.stats.alignment.2) = self.policy.alignment();
        Run { shown: self.shown, stats: self.stats, counters: self.policy.counters() }
    }

    // ---- the game ----

    fn ask_release(&mut self) {
        match self.policy.release(&self.host) {
            Release::SampleUntil(t) if t > self.now => {
                assert!(self.sample_wait.replace((self.now, t)).is_none());
                self.push(t, Ev::SampleDeadline(t));
            }
            Release::At(t) if t > self.now + 1e-9 => self.push(t, Ev::ReleaseCheck),
            _ => self.try_release(),
        }
    }

    /// The GPU throttle (`driver.cpp`): the game starts a frame only when at most one of its frames is still completing on the GPU.
    fn try_release(&mut self) {
        if self.gpu_queue > 1 {
            self.release_blocked = true;
        } else {
            self.do_release();
        }
    }

    fn do_release(&mut self) {
        let n = self.work.len() as u64 + 1;
        let ph = *self.sc.phase_at(self.now);
        let game = self.display.as_mut().map_or(&mut self.rng, |c| &mut c.game);
        let mut cpu = ph.cpu.draw(game);
        let mut gpu = ph.gpu.draw(game);
        if game.chance(ph.spike_p) {
            gpu += ph.spike_ms;
        }
        if let Some(c) = &self.display {
            if let Some(cost) = c.work(n) {
                (cpu, gpu) = cost;
            }
        }
        let stamp = self.host.samples.back().copied().unwrap_or(-1);
        let (told, ticket) = self.policy.released(n, &self.host);
        self.work.push(Work { release: self.now, gpu, stamp, told, ticket });
        self.stats.releases += 1;
        self.push(self.now + cpu, Ev::Submit(n));
    }

    fn on_submit(&mut self, n: u64) {
        let start = self.now.max(self.gpu_free);
        self.gpu_free = start + self.work[n as usize - 1].gpu;
        self.gpu_queue += 1;
        self.push(self.gpu_free, Ev::Publish(n));
        let gap = self.display.as_ref().map_or(0.0, |c| c.model.post_submit_ms);
        self.push(self.now + gap, Ev::GameWait);
    }

    fn on_publish(&mut self, n: u64) {
        self.gpu_queue -= 1;
        let w = &self.work[n as usize - 1];
        let f = Frame { n, release: w.release, arrival: self.now, stamp: w.stamp, told: w.told, ticket: w.ticket };
        self.policy.published(&f, &self.host);
        self.host.intake.push_back(f);
        while self.host.intake.len() > INTAKE_DEPTH {
            self.host.intake.pop_front();
            self.stats.superseded += 1;
        }
        self.stats.arrivals += 1;
        if let Some((job, tick, time)) = self.policy.arrival(&mut self.host) {
            self.hand_over(job, tick, time);
        }
        self.replan();
        if self.release_blocked && self.gpu_queue <= 1 {
            self.release_blocked = false;
            self.do_release();
        }
    }

    // ---- the host ----

    fn on_tick(&mut self) {
        self.host.tick += 1;
        self.host.tick_time = self.now;
        if let Some(job) = self.policy.tick(&mut self.host) {
            let (k, t) = (self.host.tick, self.now);
            self.hand_over(job, k, t);
        }
        // the phase lock slides the grid (`clock.rs`)
        let t = self.sc.period_ms;
        let step = (t + self.slide).max(t / 2.0);
        self.stats.slid_ms += self.slide;
        self.slide = 0.0;
        self.push(self.now + step, Ev::Tick);
    }

    /// The encoder's mailbox, newest wins (`pipeline.rs` `hand_over`).
    fn hand_over(&mut self, job: Job, tick: u64, time: f64) {
        if let Some((old, _, _)) = self.mailbox.replace((job, tick, time)) {
            self.stats.overruns += 1;
            if matches!(old, Job::App(_)) {
                self.stats.overrun_frames += 1;
            }
        }
        if matches!(self.enc, Enc::Idle) {
            self.start_enc();
        }
    }

    fn start_enc(&mut self) {
        loop {
            let next = match self.mailbox.take() {
                Some(j) => Some(j),
                None => self.policy.idle(&mut self.host),
            };
            let Some((job, tick, time)) = next else { return };
            if self.try_plan(job, tick, time) {
                return;
            }
        }
    }

    /// True when the encoder thread is now busy or waiting.
    fn try_plan(&mut self, mut job: Job, tick: u64, tick_time: f64) -> bool {
        match self.policy.plan(&mut job, tick, tick_time, &mut self.host) {
            Plan::Out(o) => {
                if self.now >= 5000. {
                    self.stats.flow.timing.output(self.now);
                }
                match o.kind {
                    Kind::Real => self.stats.real += 1,
                    Kind::Synth(_) => self.stats.synth += 1,
                    Kind::Again => self.stats.again += 1,
                }
                if o.kind != Kind::Again && o.b.n > self.first_used {
                    self.first_used = o.b.n;
                    self.stats.slack.push((self.now, tick_time - o.b.arrival));
                }
                if self.debug && self.now < self.debug_until {
                    eprintln!("{:9.2} out tick {:9.2} {:?} frame {} release {:9.2} arrival {:9.2} stamp {}", self.now, tick_time, o.kind, o.b.n, o.b.release, o.b.arrival, o.stamp);
                }
                let d = if matches!(o.kind, Kind::Synth(_)) { self.sc.enc_synth } else { self.sc.enc_real };
                self.outputs += 1;
                let dur = match (&mut self.display, &self.sc.replay) {
                    (Some(c), Some(r)) if c.model.profile_encode => r.encode[c.index(self.outputs, r.encode.len())].max(0.3),
                    (Some(c), _) => c.service(o.kind).unwrap_or_else(|| {
                        if c.model.source_keyed { d.draw(&mut c.encoder_for(&o)) } else { d.draw(&mut c.encoder) }
                    }),
                    (None, Some(r)) => r.encode[(self.replay_at + self.outputs) % r.encode.len()].max(0.3),
                    (None, None) => d.draw(&mut self.rng),
                };
                if let Some(c) = &mut self.display { c.encoder_start = self.now; }
                self.enc = Enc::Busy(o);
                self.push(self.now + dur, Ev::EncDone);
                true
            }
            Plan::Wait(until) => {
                self.epoch += 1;
                self.enc = Enc::Waiting { job, tick, tick_time, epoch: self.epoch };
                self.push(until.max(self.now + 1e-6), Ev::EncWake(self.epoch));
                true
            }
            Plan::Skip => {
                self.stats.skips += 1;
                self.enc = Enc::Idle;
                false
            }
        }
    }

    /// A frame or a sample arrived, or the wait's time came: the waiting encoder thread plans again.
    fn replan(&mut self) {
        if let Enc::Waiting { job, tick, tick_time, .. } = self.enc {
            self.enc = Enc::Idle;
            if !self.try_plan(job, tick, tick_time) {
                self.start_enc();
            }
        }
    }

    fn on_enc_done(&mut self) {
        let Enc::Busy(o) = std::mem::replace(&mut self.enc, Enc::Idle) else { return };
        if self.display.is_some() {
            self.send_to_display(o);
            self.start_enc();
            return;
        }
        let transit = match &self.sc.replay {
            Some(r) => r.transit[(self.replay_at + self.outputs) % r.transit.len()].max(0.5),
            None => {
                let mut t = self.sc.transit.draw(&mut self.rng);
                if self.rng.chance(self.sc.transit_burst_p) {
                    t += self.sc.transit_burst_ms;
                }
                t
            }
        };
        // frames are decoded in the order they were sent
        let decoded = (self.now + transit).max(self.last_decoded + 0.05);
        self.last_decoded = decoded;
        self.queue.push_back(Sent { decoded, stamp: o.stamp, picture: o.picture().map(|(c, i)| (c, i, o.kind == Kind::Real)), tick: o.tick, target: o.target });
        self.start_enc();
    }

    // ---- the headset ----

    /// The headset's pick at display tick `j` (`Headset`). Nothing to show: the last frame stays (reprojected by the headset).
    /// A mock, not the app's code.
    fn on_head_tick(&mut self, j: i64) {
        self.stats.head_ticks += 1;
        let t = self.now + self.sc.pick_to_display_ms;
        let (p0, period) = (self.p0, self.sc.period_ms);
        let mut reports = vec![];
        let mut showed = false;
        if self.policy.headset() == Headset::InOrder {
            // the oldest decoded frame, if its tick has come
            let due = |q: &Sent| q.decoded <= self.now && q.target.map_or(true, |t| t <= j);
            if self.queue.front().map_or(false, due) {
                let q = self.queue.pop_front().expect("the picked frame");
                let early_ms = p0 + q.target.unwrap_or(j) as f64 * period - q.decoded;
                reports.push(Report { tick: q.tick, target: q.target, shown_at: Some(j), slack_ms: self.now - q.decoded, early_ms });
                self.shown.push(Shown { t, picture: q.picture, pose_ticks: Some(j - q.stamp) });
                showed = true;
                // more than three frames whose tick has come still wait behind it: the oldest go (a bound: the headset is three
                // ticks behind). A frame that is early for its tick is not counted: it is the margin
                while self.queue.iter().take_while(|q| due(q)).count() > 3 {
                    let q = self.queue.pop_front().expect("a waiting frame");
                    reports.push(Report { tick: q.tick, target: q.target, shown_at: None, slack_ms: 0.0, early_ms: 0.0 });
                    if q.picture.is_some() {
                        self.stats.client_dropped += 1;
                        self.stats.drop_times.push(self.now);
                    }
                }
            }
        } else {
            let mut ready = 0;
            for q in self.queue.iter() {
                if q.decoded > self.now || q.target.map_or(false, |t| t > j) {
                    break;
                }
                ready += 1;
            }
            for (i, q) in self.queue.drain(..ready).enumerate() {
                let shown = i + 1 == ready;
                let slack_ms = p0 + q.target.unwrap_or(j) as f64 * period - q.decoded;
                reports.push(Report { tick: q.tick, target: q.target, shown_at: shown.then_some(j), slack_ms: self.now - q.decoded, early_ms: slack_ms });
                if shown {
                    self.shown.push(Shown { t, picture: q.picture, pose_ticks: Some(j - q.stamp) });
                    showed = true;
                } else if q.picture.is_some() {
                    self.stats.client_dropped += 1;
                    self.stats.drop_times.push(self.now);
                }
            }
        }
        if !showed {
            self.stats.client_empty += 1;
            self.stats.empty_times.push(self.now);
            self.shown.push(Shown { t, picture: None, pose_ticks: None });
        }
        for r in &reports {
            if r.shown_at.is_some() {
                self.stats.waits.push(r.slack_ms);
            }
            self.slide += self.policy.report(r, &self.host);
        }
        // this tick's tracking sample, on its way to the host
        let mut up = self.sc.uplink.draw(&mut self.rng);
        if self.rng.chance(self.sc.uplink_burst_p) {
            up += self.sc.uplink_burst_ms;
        }
        let arrive = (self.now + up).max(self.last_sample_arrive + 0.05);
        self.last_sample_arrive = arrive;
        self.push(arrive, Ev::SampleArrive(j));
        self.push(self.p0 + (j + 1) as f64 * self.sc.period_ms, Ev::HeadTick(j + 1));
    }
}

/// One run of a scenario under a policy.
pub fn run(sc: &Scenario, seed: u64, policy: Box<dyn Policy>) -> Run {
    Sim::new(sc, seed, policy).run()
}
