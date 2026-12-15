//! Staged frame pipeline for shim mode: the compositor and encoder of a VR runtime as separate threads.
//!
//! ```text
//!   shim (in the game) --IPC frame event-->  [intake]   newest-frame mailbox (the slot is marked busy for the shim)
//!   [clock] (the vsync thread, clock.rs)     at each compositor boundary: mailbox -> encoder mailbox (newest wins)
//!   [encoder]                                foveation pass + NVENC on the picked slot (or the green idle frame), then the frame's
//!                                            packets -> ServerCoreContext::send_video_nal (a non-blocking hand-over to ALVR's own
//!                                            queue and video send thread)
//! ```
//!
//! Every boundary has a one-deep buffer and a newest-wins rule, so a slow or irregular stage never moves the clock: the
//! boundary cadence belongs to the clock thread alone, encode time only moves the send time, and the headset repeats its
//! last frame on an empty boundary (what SteamVR's compositor does with a late app frame). The game is paced by the shim's
//! running start (ovrshim/driver.cpp WaitForVsync) against the same boundaries, published to it through the IPC block.
//!
//! There was a sender thread of the host's own behind the encoder, with a queue, from the time it held each frame until a send time
//! (`asap | vsync | phase`). The hold was removed (it measured no gain) and the stage only popped a frame and called `send_video_nal`,
//! which never blocks: one thread, one queue and one wake-up per frame for nothing. The encoder thread sends since the refactor.

use crate::{
    encoder::LiveCtx,
    events::event,
    logs, nvh,
    stats::{push_bounded, SAME_TS_FRAMES, SEND_PHASE_MS},
    timing::{set_thread_priority, Waker},
    Shared,
};
use alvr_common::parking_lot::{Condvar, Mutex};
use alvr_server_core::ServerCoreContext;
use serde_json::json;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

/// Frames the intake holds in order. Depth 3 since 2026-10-13: at 2 the third frame of a GPU-bound game's burst was thrown away (Cyberpunk 1.7-2.0 % of
/// frames, Dead Space 0.7 %); at 3 none is, for +1.5 ms of queue hold in those games. Frame rate before latency. (It was a setting; no other value was
/// ever better, see docs/PERFORMANCE_KNOBS.md, "Removed on purpose".)
const INTAKE_DEPTH: usize = 3;

pub struct Config {
    pub origin: Instant,
    pub period_ns: Arc<AtomicU64>,
    pub daemon: bool,
    pub fps: f64,
    /// keep one row per sent frame for `--frames-csv` (the lab); off, no row is formatted
    pub frame_rows: bool,
    /// the intake gate (`video.intake_gate`, env AIRFRAMEXR_INTAKE_GATE=0; default on): see `Pipeline::intake_gate`
    pub intake_gate: bool,
}

/// The columns of a sent frame's row (host_pipeline.csv, and host_frames.csv in a debug session): the telemetry build's per-frame files.
#[cfg(feature = "telemetry")]
// lab trace (perf-lab-201): the columns after idr say where an output's time went on the encoder thread (see `out_tr`)
const SENT_HEADER: &str = "frame,ts_ns,slot,t_boundary,t_arrival,t_encode_start,encode_ms,t_send,bytes,idr,bidx,kind,t_pos,t_pickup,arrival_wait_ms,ingest_ms,pose_wait_ms,render_ms,transmit_ms";

/// The NVENC encoder and its packet-callback context. Owned by the pipeline, used by the encoder thread (which holds the lock for a whole
/// encode). The main thread takes the lock too: once per statistics window to read the slice counters, to turn frame generation on or off, and
/// to rebuild the encoder for a renegotiated stream (that one only while no game runs).
pub struct Encoder {
    pub handle: *mut std::ffi::c_void,
    pub live: Box<LiveCtx>,
}
unsafe impl Send for Encoder {}

#[derive(Clone, Copy)]
struct Arrived {
    counter: u64,
    slot: u32,
    ts_ns: u64,
    submit_s: f64,
    arrival: Instant,
    /// per-eye orientation the projection layer was rendered with (ipc frameRenderQuat), valid when `has_projection`
    render_q: [f32; 8],
    has_projection: bool,
    /// the display time the app rendered the frame for (shim/host QPC clock, s); 0 = unknown
    display_s: f64,
    /// shim clock when the app was released for this frame (its start): the frame's time for the camera turn when the display time is unknown
    release_s: f64,
}

/// Frame-level CSV mirrors for the harness (AIRFRAMEXR_PIPELINE_CSV = path of the sent-frames file; the fates file sits beside it):
/// The frame ledger (docs/PLAN_VR_GUARD.md 10.1): one counter per station of the frame path that can lose or repeat a picture, cumulative
/// since the host's start. They are atomics the pipeline already keeps: nothing is added per frame. A run's record carries their change over
/// the run (`since`), so the VR guard counts where pictures were lost instead of inferring it: display periods = the ones that got a picture
/// + the ones left empty; late_picks are the periods whose picture arrived just after the boundary and was sent at once (counted with the
/// ones that got a picture, see `late_pick_ms`); superseded and intake_drains are game frames dropped before the pick; encoder_overruns are jobs replaced at the
/// encoder's mailbox while it was still busy (`_frames`: the ones that were a game frame's); fg_* are frame generation's dropped late frames,
/// re-sent frames and boundaries skipped for want of a tracking sample; key_frames the key frames sent on request; video_queue_drops the
/// times ALVR's send queue was full (a stalled link); frames_not_queued the frames ALVR did not queue (its queue full, or dropped while it
/// waits for the key frame after that), not counted as sent.
#[derive(Clone, Copy, Default)]
pub struct Ledger {
    pub filled: u64, pub empty: u64, pub late_picks: u64, pub superseded: u64, pub intake_drains: u64, pub encoder_overruns: u64, pub encoder_overruns_frames: u64,
    pub fg_dropped: u64, pub fg_repeats: u64, pub fg_no_sample: u64, pub key_frames: u64, pub video_queue_drops: u64, pub frames_not_queued: u64,
}

impl Ledger {
    /// The change since `start`, as the run record's `pipeline.ledger`.
    pub fn since(&self, start: &Ledger) -> serde_json::Value {
        let d = |a: u64, b: u64| a.wrapping_sub(b);
        json!({
            "boundaries": d(self.filled, start.filled) + d(self.empty, start.empty), "empty": d(self.empty, start.empty),
            "late_picks": d(self.late_picks, start.late_picks),
            "superseded": d(self.superseded, start.superseded), "intake_drains": d(self.intake_drains, start.intake_drains),
            "encoder_overruns": d(self.encoder_overruns, start.encoder_overruns), "encoder_overruns_frames": d(self.encoder_overruns_frames, start.encoder_overruns_frames),
            "fg_dropped": d(self.fg_dropped, start.fg_dropped), "fg_repeats": d(self.fg_repeats, start.fg_repeats), "fg_no_sample": d(self.fg_no_sample, start.fg_no_sample),
            "key_frames": d(self.key_frames, start.key_frames), "video_queue_drops": d(self.video_queue_drops, start.video_queue_drops),
            "frames_not_queued": d(self.frames_not_queued, start.frames_not_queued),
        })
    }
}

/// `fate` writes one line per event of a frame's life on the host: A arrival (slot, ts), S superseded in the intake, D deferred to the next boundary (no newer sample to stamp with), P picked at a
/// boundary (index), O dropped by the encoder queue; frame generation: I ingested (1 = a pair exists), G synthetic frame sent, R the rendered frame sent
/// (rotated to its stamp sample), Q the rendered frame sent again (a boundary with nothing new); for G/R/Q the counter is the newest rendered frame's.
#[cfg(feature = "telemetry")]
static MIRRORS: std::sync::Mutex<Option<(std::io::BufWriter<std::fs::File>, std::io::BufWriter<std::fs::File>, u32)>> = std::sync::Mutex::new(None);
#[cfg(feature = "telemetry")]
fn mirror_open() -> bool {
    let mut g = match MIRRORS.lock() { Ok(g) => g, Err(_) => return false };
    if g.is_none() {
        let p = match std::env::var("AIRFRAMEXR_PIPELINE_CSV") {
            Ok(p) => p,
            // headset sessions: beside the other debug logs
            Err(_) => match logs::debug_dir() { Some(d) => d.join("host_pipeline.csv").to_string_lossy().into_owned(), None => return false },
        };
        let fates = p.replace(".csv", "_fates.csv");
        let (Ok(a), Ok(b)) = (std::fs::File::create(&p), std::fs::File::create(&fates)) else { return false };
        use std::io::Write;
        let (mut a, mut b) = (std::io::BufWriter::new(a), std::io::BufWriter::new(b));
        let _ = writeln!(a, "{SENT_HEADER}");
        let _ = writeln!(b, "counter,kind,t,a,b");
        *g = Some((a, b, 0));
    }
    true
}
#[cfg(feature = "telemetry")]
fn mirror_sent(row: &str) {
    use std::io::Write;
    if !mirror_open() { return; }
    if let Ok(mut g) = MIRRORS.lock() { if let Some((a, _, n)) = g.as_mut() { let _ = writeln!(a, "{row}"); *n += 1; if *n % 90 == 0 { let _ = a.flush(); } } }
}
#[cfg(not(feature = "telemetry"))]
#[inline(always)]
fn fate(_counter: u64, _kind: &str, _t: Instant, _a: u64, _b: u64) {}
#[cfg(feature = "telemetry")]
fn fate(counter: u64, kind: &str, t: Instant, a: u64, b: u64) {
    use std::io::Write;
    if !mirror_open() { return; }
    if let Ok(mut g) = MIRRORS.lock() { if let Some((_, f, _)) = g.as_mut() { let _ = writeln!(f, "{counter},{kind},{:.6},{a},{b}", logs::qpc_at(t)); } }
}
// Lab trace (perf-lab-201, telemetry build): the encoder thread's waits and calls for the output being made, summed per output and written in
// its sent row: 0 the arrival wait (`fg_wait_arrival`), 1 the ingest (`nvh_fg_ingest`), 2 the pose wait (`fg_pick_sample`). Only the encoder
// thread calls the functions that add to it; it is cleared when the thread takes a job.
#[cfg(feature = "telemetry")]
thread_local! { static OUT_TR: std::cell::Cell<[f64; 3]> = const { std::cell::Cell::new([0.0; 3]) }; }
#[inline(always)]
fn out_tr(_k: usize, _since: Instant) {
    #[cfg(feature = "telemetry")]
    OUT_TR.with(|c| { let mut v = c.get(); v[_k] += _since.elapsed().as_secs_f64() * 1000.0; c.set(v); });
}
/// flushes the mirrors (end of run)
#[cfg(not(feature = "telemetry"))]
pub fn mirror_flush() {}
#[cfg(feature = "telemetry")]
pub fn mirror_flush() {
    use std::io::Write;
    if let Ok(mut g) = MIRRORS.lock() { if let Some((a, b, _)) = g.as_mut() { let _ = a.flush(); let _ = b.flush(); } }
}

/// The sample a frame-generation output is stamped with, from the ring of recent samples (oldest first, timestamps rising) and the last
/// frame sent: None when no sample is newer than `last`; else (the sample, the regime: 1 = the older of the two newest with the newest
/// kept in hand, 0 = the newest; whether the samples come at the display cadence). See `Pipeline::fg_pick_sample_now`.
fn pick_fresh(ring: &VecDeque<(Duration, [f32; 4])>, last: Duration, period: Duration) -> Option<((Duration, [f32; 4]), u8, bool)> {
    let n = ring.len();
    let first_unused = ring.iter().position(|(t, _)| *t > last)?;
    // samples at the display cadence (the two newest at least half a period apart); a faster tracker (Quest, 270 Hz) takes the newest
    let display_cadence = n >= 2 && ring[n - 1].0.saturating_sub(ring[n - 2].0) >= period / 2;
    if n - first_unused >= 2 && display_cadence {
        // a bunch: the older of the two newest is stamped, the newest kept for the next boundary
        Some((ring[n - 2], 1, display_cadence))
    } else {
        Some((ring[n - 1], 0, display_cadence))
    }
}

/// The two timestamp floors `(pose, green)` after a frame stamped `ts` went out. The pose floor is what "a sample newer than the last frame
/// sent" means (`pick_fresh`); a green frame carries no pose, so it moves only the green floor. Until 2.0.1 one floor took both (code review
/// 2026-12-09): a green frame sent after a reconnect and before the first sample is stamped with the host's clock (500 s into a run), and
/// against it a restarted headset's samples (1 s) all read as old: frame generation found no fresh sample until the new clock passed it.
/// Green frames are stamped as before (never behind any frame sent): their floor is the larger of the two.
fn after_send(pose: Duration, green: Duration, ts: Duration, is_green: bool) -> (Duration, Duration) {
    if is_green { (pose, green.max(ts)) } else { (pose.max(ts), green) }
}

enum Job {
    App(Arrived),
    Green,
    /// frame generation: a boundary without a new rendered frame while a rendered frame exists (the host fills it, see `FgState`)
    FgHold,
}

/// The frame-generation rate (docs/FRAME_GENERATION.md): the game runs at a fraction of the display rate, locked to the display cadence
/// (ipc appPeriodMul 3 / 2), and the host fills the boundaries in between with a fixed pattern (t = k/m): x3 and x2. Fixed regimes only since
/// 1.5.0: the 2/3 rate and the uncapped mode (a content clock asking for any t) were removed: RIFE 4.4 misplaces the content for times outside
/// its fixed fractions (docs/NEURAL_RIFE_CUDA.md "Output time"), and a regime that follows the game's jitter amplifies its hitches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FgRate {
    Third,
    Half,
}

impl FgRate {
    pub fn parse(v: &str) -> Option<FgRate> {
        match v.trim().to_ascii_lowercase().as_str() {
            "third" | "1/3" => Some(FgRate::Third),
            "half" | "1/2" => Some(FgRate::Half),
            // removed in 1.5.0: a setting saved by an older version runs at x2
            "two_thirds" | "two-thirds" | "2/3" | "uncapped" => Some(FgRate::Half),
            _ => None,
        }
    }
    pub fn from_index(i: i32) -> FgRate {
        match i { 0 => FgRate::Third, _ => FgRate::Half }
    }
    pub fn index(self) -> i32 {
        match self { FgRate::Third => 0, FgRate::Half => 1 }
    }
    pub fn name(self) -> &'static str {
        match self { FgRate::Third => "third", FgRate::Half => "half" }
    }
    /// the shim's release step in display periods
    pub fn period_mul(self) -> u32 {
        match self { FgRate::Third => 3, FgRate::Half => 2 }
    }
}

/// Frame generation (docs/FRAME_GENERATION.md): what the encoder thread owes the stream. Fixed-pattern rates: the game is paced at 1/m of
/// the display rate (ipc appPeriodMul m). Rendered frame B arrives: if a previous frame A exists, the boundary gets the interpolated frame
/// S(A, B) at t = 1/m and the rest of the pattern is `due`: the further fractions (2/m, ...) then B itself (t = 1). C arriving while
/// anything is due waits in the intake (`on_boundary` does not pick it): B goes out, then S(B, C, 1/m)..., then C, so the schedule never
/// shifts. A boundary with nothing due first waits briefly for the expected rendered frame (`fg_wait_arrival`) and otherwise re-sends B
/// rotated to the new head sample (the headset would repeat it anyway; the rotation keeps head turns smooth). Every output is stamped with
/// a tracking sample newer than the last sent frame (`fg_pick_sample_now`: one kept in hand) and rotated to it; with no such sample the
/// boundary is skipped and what it owed stays owed (`fg_no_sample`).
struct FgState {
    on: bool,
    rate: FgRate,
    /// fixed-pattern rates: the outputs still owed for the current game period, as fractions between the two newest rendered frames
    /// (1.0 = the newest rendered frame itself)
    due: VecDeque<f64>,
    /// the newest rendered frame's identity for the statistics rows
    last_counter: u64,
    last_submit_s: f64,
    last_arrival: Option<Instant>,
    /// the shim slot of the newest rendered frame could not be used (no projection layer): the slot went out as is
    passthrough: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FgKind {
    Synth,
    Real,
    Repeat,
}

/// what one boundary encodes
enum Plan {
    Skip,
    Green,
    Slot(Arrived),
    Fg { mode: i32, t: f64, q: [f32; 4], ts: Duration, counter: u64, submit_s: f64,
         /// when the rendered frame behind this output arrived (the telemetry build's per-frame rows)
         #[cfg_attr(not(feature = "telemetry"), allow(dead_code))]
         arrival: Option<Instant>, kind: FgKind },
}

struct Picked {
    job: Job,
    boundary: Instant,
    boundary_idx: u64,
}

/// Per-frame histories the main thread drains into its own vectors (statistics windows, end-of-run report).
#[derive(Default)]
pub struct Drained {
    pub encode_ms: Vec<f64>,
    pub compose_ms: Vec<f64>,
    pub ffr_ms: Vec<f64>,
    pub intake_ms: Vec<f64>,
    pub frame_rows: Vec<String>,
    pub sent_ts: Vec<u64>,
}

pub struct Pipeline {
    cfg: Config,
    ipc: usize,
    ctx: Arc<ServerCoreContext>,
    shared: Arc<Shared>,
    pub enc: Mutex<Encoder>,
    /// frames the app finished and no boundary has taken yet, oldest first (at most INTAKE_DEPTH)
    intake: Mutex<VecDeque<Arrived>>,
    /// wakes the encoder thread's wait for the expected rendered frame (`fg_wait_arrival`) when the intake thread queues one
    arrival_wake: Waker,
    pub queue_picks: AtomicU64,
    /// the shim holds the game's next release while a frame a boundary passed over still waits here (ipc intakeWaiting, written at every
    /// boundary): the queue drains at the next boundary without dropping a rendered frame. `video.intake_gate` false / AIRFRAMEXR_INTAKE_GATE=0 disables it.
    intake_gate: bool,
    /// consecutive boundaries with a frame left behind before the gate acts (AIRFRAMEXR_GATE_AFTER, default 3)
    gate_after: u64,
    /// boundaries that left a frame behind (since start): how long queues stood, whatever drained them
    pub standing_total: AtomicU64,
    /// the last boundary that found no frame (the app is not keeping up): the gate and the drain stay out for AIRFRAMEXR_KEEPUP_BOUNDARIES (30)
    /// boundaries after it. A GPU-bound game delivers in bunches (two frames at half the boundaries, none at a tenth: Cyberpunk at 88 fps on a 100 Hz
    /// display, 2026-10-13 evening); that is not a standing queue, and skipping its releases only lowered its frame rate (258 skips in 82 s, hold unchanged).
    last_empty_idx: AtomicU64,
    keepup_boundaries: u64,
    /// `drain` pick policy: consecutive boundaries that left a frame behind in the intake (a standing queue: the app delivers exactly as fast as the
    /// display consumes, so every frame waits a period more than it needs to), and when it last dropped one
    standing: AtomicU64,
    drain_last: Mutex<Option<Instant>>,
    /// the drain's lab knobs, read once: boundaries a queue must stand before a frame is dropped (AIRFRAMEXR_DRAIN_AFTER, 30), and the
    /// minimum time between two drops in seconds (AIRFRAMEXR_DRAIN_EVERY_MS, 1000)
    drain_after: u64,
    drain_every_s: f64,
    pub intake_drains: AtomicU64,
    /// late pick (AIRFRAMEXR_LATE_PICK_MS, default 3; 0 = off; docs/FOLLOW_THE_FRAME_LAB.md, experiment 6): a frame that arrives within this many ms after a
    /// boundary that found the intake empty is handed to the encoder at once, under that boundary's index, instead of waiting a whole period for the next
    /// boundary, where it would meet the next on-time frame and start a standing queue. Not with frame generation. On by default since 2026-12-04 as a
    /// candidate (lab: one scenario; the headset decides, docs/progress.md).
    late_pick_ms: f64,
    /// the last boundary that found the intake empty with the app alive, until the next boundary: what a late pick may fill
    last_empty_boundary: Mutex<Option<(u64, Instant)>>,
    pub late_picks: AtomicU64,
    last_arrival: Mutex<Option<Instant>>,
    picked: Mutex<Option<Picked>>,
    picked_cv: Condvar,
    threads: Mutex<Vec<thread::JoinHandle<()>>>,
    /// an OVR session exists and its heartbeat advances (updated by the clock thread)
    pub app_alive: AtomicBool,
    /// connected and the encoder matches the negotiated stream: boundaries pick frames
    pub active: AtomicBool,
    stop: AtomicBool,
    pub failed: Mutex<Option<String>>,
    // counters (since start)
    pub arrived: AtomicU64,
    pub superseded: AtomicU64,
    pub slots_filled: AtomicU64,
    pub slots_empty: AtomicU64,
    pub encoder_overruns: AtomicU64,
    /// of those, the ones that replaced a game frame's job (not the idle picture's): a picture the encoder never got (the frame ledger)
    pub encoder_overruns_frames: AtomicU64,
    pub green_frames: AtomicU64,
    pub encode_errors: AtomicU64,
    pub idr_restarts: AtomicU64,
    pub frames_before_first_tracking: AtomicU64,
    drained: Mutex<Drained>,
    /// the newest timestamp sent with a pose (a game frame or a generated one): "newer than the last frame sent" (`pick_fresh`)
    last_sent_ts: Mutex<Duration>,
    /// the newest timestamp a green frame was sent with: with `last_sent_ts`, the floor of the next green frame's (see `after_send`)
    last_green_ts: Mutex<Duration>,
    frame_idx: AtomicU64,
    last_idr_restart: Mutex<Instant>,
    green_active: AtomicBool,
    last_green_boundary: AtomicU64,
    gpu_sched: Mutex<Option<(i32, i64)>>,
    // frame generation (see `FgState`)
    fg: Mutex<FgState>,
    /// mirror of `FgState::on` for the clock thread (which must never wait on the encoder thread's mutex)
    fg_on: AtomicBool,
    /// a rendered frame is in the generator's history (set by the encoder thread, read by the clock thread)
    fg_have_frame: AtomicBool,
    pub fg_synths: AtomicU64,
    pub fg_reals: AtomicU64,
    pub fg_repeats: AtomicU64,
    pub fg_holds: AtomicU64,
    /// boundaries skipped because no tracking sample newer than the last sent frame had arrived
    pub fg_no_sample: AtomicU64,
    /// stamps that took the older of two waiting samples and left the newest in hand for the next boundary (see `fg_pick_sample_now`)
    pub fg_in_hand: AtomicU64,
    /// regime switches: the number of unused samples left behind the stamped one changed (1 = one in hand, 0 = the newest was stamped)
    pub fg_regime_switches: AtomicU64,
    fg_prev_regime: Mutex<Option<u8>>,
    /// rendered frames never shown: still due when the next one was encoded (an encoder overrun; `on_boundary` otherwise keeps the arrival
    /// waiting): the boundary gets the synthetic frame between the two newest instead, so the motion never stalls
    pub fg_dropped: AtomicU64,
    /// mirror of `!FgState::due.is_empty()` for the clock thread: while an output is due, a new arrival waits in the intake (see `on_boundary`)
    fg_real_due: AtomicBool,
    /// boundaries at which an arrived frame was left waiting because the previous rendered frame was still due
    pub fg_queued: AtomicU64,
    /// how long a boundary with nothing due waits for the expected rendered frame (AIRFRAMEXR_FG_ARRIVAL_WAIT_MS, default 4)
    fg_arrival_wait: Duration,
    pub fg_arrival_waits: AtomicU64,
    pub fg_arrival_hits: AtomicU64,
    pub fg_arrival_wait_us: AtomicU64,
    /// LAB early hand-over (branch perf-lab-201, port of perf-early-handover of 2026-11-25; AIRFRAMEXR_FG_EARLY_INGEST=1, off by default): a
    /// rendered frame already waiting in the intake when the encoder thread has sent the last output of the current pair is handed to the
    /// generator at once (history copy, flow, and at x2 the network's run at 1/2) instead of at its boundary, so the pair's first output no longer
    /// carries that GPU work behind its boundary (the trace of 2026-12-11: the 1/2 output is the late one, its time in the encode).
    fg_early: AtomicBool,
    /// the frame prepared early, the generator's answer (1 = a pair exists) and the generator epoch it was prepared under, until its boundary
    /// plans its outputs; a frame prepared before the generator was switched, reset or rebuilt (the epoch moved) is forgotten
    fg_pre: Mutex<Option<(Arrived, i32, u64)>>,
    fg_epoch: AtomicU64,
    pub fg_early_ingests: AtomicU64,
    pub fg_errors: AtomicU64,
    /// nvh_fg_stats JSON, refreshed by the encoder thread (the statistics window must not lock the encoder)
    fg_stats: Mutex<String>,
    /// how long a boundary may wait for a tracking sample newer than the last sent frame (see `fg_pick_sample`)
    fg_sample_wait: Duration,
    pub fg_sample_waits: AtomicU64,
    pub fg_sample_wait_us: AtomicU64,
    /// when a boundary last found a tracking sample newer than the last sent frame, and how long without one counts as the tracking being dark
    /// (AIRFRAMEXR_FG_DARK_MS, default 100, 0 = never): from then on boundaries send their frames stamped with the last known sample
    /// instead of nothing (`fg_stale_sample`)
    fg_last_fresh: Mutex<Instant>,
    fg_dark_after: Duration,
    fg_dark: AtomicBool,
    pub fg_stale_stamps: AtomicU64,
}

impl Pipeline {
    pub fn new(cfg: Config, ipc: usize, ctx: Arc<ServerCoreContext>, shared: Arc<Shared>, enc: Encoder) -> Arc<Self> {
        Arc::new(Self {
            ipc,
            ctx,
            shared,
            enc: Mutex::new(enc),
            intake: Mutex::new(VecDeque::new()),
            arrival_wake: Waker::default(),
            queue_picks: AtomicU64::new(0),
            intake_gate: cfg.intake_gate,
            gate_after: std::env::var("AIRFRAMEXR_GATE_AFTER").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(3).max(1),
            last_empty_idx: AtomicU64::new(0),
            keepup_boundaries: std::env::var("AIRFRAMEXR_KEEPUP_BOUNDARIES").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(30),
            standing_total: AtomicU64::new(0),
            standing: AtomicU64::new(0),
            drain_last: Mutex::new(None),
            drain_after: std::env::var("AIRFRAMEXR_DRAIN_AFTER").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(30).max(1),
            drain_every_s: std::env::var("AIRFRAMEXR_DRAIN_EVERY_MS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1000.0).max(0.0) / 1000.0,
            intake_drains: AtomicU64::new(0),
            late_pick_ms: std::env::var("AIRFRAMEXR_LATE_PICK_MS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(3.0).clamp(0.0, 5.0),
            last_empty_boundary: Mutex::new(None),
            late_picks: AtomicU64::new(0),
            last_arrival: Mutex::new(None),
            picked: Mutex::new(None),
            picked_cv: Condvar::new(),
            threads: Mutex::new(vec![]),
            app_alive: AtomicBool::new(false),
            active: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            failed: Mutex::new(None),
            arrived: AtomicU64::new(0),
            superseded: AtomicU64::new(0),
            slots_filled: AtomicU64::new(0),
            slots_empty: AtomicU64::new(0),
            encoder_overruns: AtomicU64::new(0),
            encoder_overruns_frames: AtomicU64::new(0),
            green_frames: AtomicU64::new(0),
            encode_errors: AtomicU64::new(0),
            idr_restarts: AtomicU64::new(0),
            frames_before_first_tracking: AtomicU64::new(0),
            drained: Mutex::new(Drained::default()),
            last_sent_ts: Mutex::new(Duration::ZERO),
            last_green_ts: Mutex::new(Duration::ZERO),
            frame_idx: AtomicU64::new(0),
            last_idr_restart: Mutex::new(Instant::now() - Duration::from_secs(1)),
            green_active: AtomicBool::new(false),
            last_green_boundary: AtomicU64::new(0),
            gpu_sched: Mutex::new(None),
            fg: Mutex::new(FgState { on: false, rate: FgRate::Half, due: VecDeque::new(), last_counter: 0, last_submit_s: 0.0, last_arrival: None, passthrough: 0 }),
            fg_on: AtomicBool::new(false),
            fg_have_frame: AtomicBool::new(false),
            fg_synths: AtomicU64::new(0),
            fg_reals: AtomicU64::new(0),
            fg_repeats: AtomicU64::new(0),
            fg_holds: AtomicU64::new(0),
            fg_no_sample: AtomicU64::new(0),
            fg_in_hand: AtomicU64::new(0),
            fg_regime_switches: AtomicU64::new(0),
            fg_prev_regime: Mutex::new(None),
            fg_dropped: AtomicU64::new(0),
            fg_real_due: AtomicBool::new(false),
            fg_queued: AtomicU64::new(0),
            fg_arrival_wait: Duration::from_secs_f64(
                std::env::var("AIRFRAMEXR_FG_ARRIVAL_WAIT_MS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(4.0).clamp(0.0, 10.0) / 1000.0),
            fg_arrival_waits: AtomicU64::new(0),
            fg_arrival_hits: AtomicU64::new(0),
            fg_arrival_wait_us: AtomicU64::new(0),
            fg_early: AtomicBool::new(std::env::var("AIRFRAMEXR_FG_EARLY_INGEST").map(|v| v == "1").unwrap_or(false)),
            fg_pre: Mutex::new(None),
            fg_epoch: AtomicU64::new(0),
            fg_early_ingests: AtomicU64::new(0),
            fg_errors: AtomicU64::new(0),
            fg_stats: Mutex::new(String::from("{\"on\":0}")),
            fg_sample_wait: Duration::from_secs_f64(
                std::env::var("AIRFRAMEXR_FG_SAMPLE_WAIT_MS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(3.0).clamp(0.0, 20.0) / 1000.0),
            fg_sample_waits: AtomicU64::new(0),
            fg_sample_wait_us: AtomicU64::new(0),
            fg_last_fresh: Mutex::new(Instant::now()),
            fg_dark_after: Duration::from_secs_f64(std::env::var("AIRFRAMEXR_FG_DARK_MS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(100.0).clamp(0.0, 60_000.0) / 1000.0),
            fg_dark: AtomicBool::new(false),
            fg_stale_stamps: AtomicU64::new(0),
            cfg,
        })
    }

    /// A headset connected: its timestamps are a new clock (a headset that restarted counts from zero again), so "newer than the last
    /// frame sent" starts over. Without this the last connection's highest timestamp stood for the whole host run and every sample of the
    /// new connection read as old: frame generation found no fresh sample until the new clock passed the old one.
    pub fn on_connect(&self) {
        *self.last_sent_ts.lock() = Duration::ZERO;
        *self.last_green_ts.lock() = Duration::ZERO;
    }

    /// Frame generation on/off (before `start`, or whenever the encoder is rebuilt).
    pub fn set_frame_gen(&self, on: bool) {
        self.fg_real_due.store(false, Ordering::Relaxed);
        let mut st = self.fg.lock();
        st.on = on;
        self.fg_on.store(on, Ordering::Relaxed);
        st.due.clear();
        self.fg_forget_prepared();
        if !on {
            self.fg_have_frame.store(false, Ordering::Relaxed);
        }
    }

    /// Frame generation rate (`FgRate`: the fixed pattern of x3 or x2).
    pub fn set_frame_gen_rate(&self, rate: FgRate) {
        let mut st = self.fg.lock();
        st.rate = rate;
        st.due.clear();
        self.fg_real_due.store(false, Ordering::Relaxed);
    }

    pub fn fg_stats_json(&self) -> String {
        self.fg_stats.lock().clone()
    }

    /// The tracking sample an output is stamped with (and rotated to): a sample newer than the last sent frame, and when two or more are
    /// waiting, the older of the two newest, so that one stays in hand for the next boundary. The Vision Pro sends one sample per display
    /// period and Wi-Fi delivers them bunched (a quarter of the gaps over 15 ms, no game running, 2026-10-16): a boundary that takes the
    /// newest sample the moment it lands leaves nothing for the next boundary, which then waits for a sample that is late by more than the
    /// wait on 7-14 % of the boundaries (the skipped boundaries of that night, each a frozen frame on the headset). One sample in hand
    /// tolerates a full period of lateness and stamps every output with a sample of the same age (an age that alternates is what the
    /// headset shows as tremble). A tracker faster than the display (Quest, 270 Hz) has several unused samples per boundary spaced well
    /// under a period: there the newest is used, as before. `fg_in_hand` counts the stamps that left a sample behind.
    fn fg_pick_sample_now(&self) -> Option<(Duration, [f32; 4])> {
        let r = self.fg_pick_fresh();
        if r.is_some() {
            *self.fg_last_fresh.lock() = Instant::now();
            if self.fg_dark.swap(false, Ordering::Relaxed) {
                logs::general("INFO", "tracking is back: frame generation stamps with fresh samples again");
            }
        }
        r
    }

    fn fg_pick_fresh(&self) -> Option<(Duration, [f32; 4])> {
        let last = *self.last_sent_ts.lock();
        let period = self.period();
        let (pick, regime, display_cadence) = pick_fresh(&self.shared.recent_samples.lock(), last, period)?;
        if regime == 1 {
            self.fg_in_hand.fetch_add(1, Ordering::Relaxed);
        }
        if display_cadence {
            let mut prev = self.fg_prev_regime.lock();
            if prev.map_or(false, |p| p != regime) {
                self.fg_regime_switches.fetch_add(1, Ordering::Relaxed);
            }
            *prev = Some(regime);
        }
        Some(pick)
    }

    /// Like `fg_pick_sample_now`, waiting up to AIRFRAMEXR_FG_SAMPLE_WAIT_MS (3) for one to arrive: with one sample in hand the wait is
    /// rare (a sample later than a whole period); a boundary that finds none sends nothing (a repeat on the headset). The wait sleeps until
    /// the tracking thread stores a sample (`Shared::sample_wake`, tracking.rs `push_recent_sample`) or the bound; until the refactor it
    /// spun in 250 us slices for the whole wait, on the encoder thread, with the encoder's lock held.
    fn fg_pick_sample(&self) -> Option<(Duration, [f32; 4])> {
        if let Some(s) = self.fg_pick_sample_now() {
            return Some(s);
        }
        let wait = self.fg_sample_wait;
        if wait <= Duration::ZERO {
            return None;
        }
        let t0 = Instant::now();
        self.fg_sample_waits.fetch_add(1, Ordering::Relaxed);
        let s = self.shared.sample_wake.wait_until(t0 + wait, || self.fg_pick_sample_now());
        self.fg_sample_wait_us.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
        out_tr(2, t0);
        s.or_else(|| self.fg_stale_sample())
    }

    /// No fresh tracking sample after the wait. A late sample (Wi-Fi bunching, one boundary in a hundred) sends nothing: the pattern slides one boundary.
    /// But when none has come for `fg_dark_after` the uplink is dark (the headset is reconnecting, the host froze, a Wi-Fi outage) and waiting longer
    /// deadlocks the stream: the visionOS client sends tracking only while frames reach it (gears 2026-10-20, a 30 s freeze became minutes without a
    /// picture, cured by generation off; lab: harness/stability tracking_blackout_frame). Then the boundary sends its frame stamped with the newest
    /// sample known, like the generation-off path (the shim reuses the last sample): the timestamp is a real one, repeated, never invented.
    fn fg_stale_sample(&self) -> Option<(Duration, [f32; 4])> {
        if self.fg_dark_after.is_zero() || self.fg_last_fresh.lock().elapsed() < self.fg_dark_after {
            return None;
        }
        let newest = self.shared.recent_samples.lock().back().copied(); // (one lock at a time: the tracking thread takes them in its own order)
        let s = newest.unwrap_or_else(|| {
            let ts = self.shared.latest_sample_ts.lock().unwrap_or_default().max(*self.last_sent_ts.lock());
            (ts, [0.0, 0.0, 0.0, 1.0])
        });
        self.fg_stale_stamps.fetch_add(1, Ordering::Relaxed);
        if !self.fg_dark.swap(true, Ordering::Relaxed) {
            logs::general("WARN", &format!("tracking dark for {:.0} ms: frame generation sends frames stamped with the last sample until it returns", self.fg_last_fresh.lock().elapsed().as_secs_f64() * 1000.0));
        }
        Some(s)
    }

    /// A rendered frame arrived (frame generation on): what this boundary encodes. Releases the slot.
    fn fg_plan_app(&self, handle: *mut std::ffi::c_void, ipc: *mut std::ffi::c_void, a: Arrived) -> Plan {
        if !a.has_projection {
            // no projection layer (a loading screen, or a menu made of quads: Zelda BotW's BetterVR inventory and scope): the slot goes out as
            // is, nothing to interpolate, and the held world frame is dropped: a boundary without a new arrival would otherwise re-send it
            // between the quad frames (menu / world / menu on the headset, 2026-10-16); the next projection frame starts the history again
            let mut st = self.fg.lock();
            st.passthrough += 1;
            st.due.clear();
            self.fg_have_frame.store(false, Ordering::Relaxed);
            self.fg_real_due.store(false, Ordering::Relaxed);
            unsafe { nvh::nvh_fg_reset(handle) };   // the generator's pair history too: no interpolation across the menu
            self.fg_forget_prepared();
            return Plan::Slot(a);
        }
        let mut st = self.fg.lock();
        if !st.due.is_empty() && self.fg_have_frame.load(Ordering::Relaxed) {
            // The previous rendered frame B is still due and the new frame C is here. `on_boundary` leaves C waiting while B is due, so this
            // is the encoder-overrun fallback (a boundary was replaced before it was encoded): B is dropped and this boundary gets S(B, C),
            // C next, which keeps the motion continuous (0.5 -> 1.5 -> 2) where sending B and then C twice froze a tick and jumped.
            self.fg_dropped.fetch_add(1, Ordering::Relaxed);
            st.due.clear();
        }
        let r = self.fg_ingest(handle, ipc, &a);
        self.fg_plan_ingested(&mut st, a, r)
    }

    /// Hands a rendered frame to the generator (history copy; the pair's flow and, at x2, the network's early run) and frees its slot for the
    /// shim. Returns the generator's answer: 1 = a pair exists, 0 = the first frame, < 0 = failed (logged).
    fn fg_ingest(&self, handle: *mut std::ffi::c_void, ipc: *mut std::ffi::c_void, a: &Arrived) -> i32 {
        let mut err = [0 as std::ffi::c_char; 256];
        // the frame's content time for the generator's camera turn: the display time it was rendered for, else its release
        let frame_s = if a.display_s > 0.0 { a.display_s } else { a.release_s };
        let t_ingest = Instant::now();
        let r = unsafe { nvh::nvh_fg_ingest(handle, ipc, a.slot, a.render_q.as_ptr(), frame_s, err.as_mut_ptr(), 256) };
        out_tr(1, t_ingest);
        unsafe { nvh::nvh_ipc_slot_busy(ipc, a.slot, 0) };
        fate(a.counter, "I", Instant::now(), r as u64, 0);
        if r < 0 {
            let n = self.fg_errors.fetch_add(1, Ordering::Relaxed) + 1;
            let msg = nvh::cstr(&err);
            if n <= 3 || n % 300 == 0 {
                logs::general("WARN", &format!("frame generation: ingest failed ({n}): {msg}"));
                event(self.cfg.origin, "frame_gen_error", json!({ "stage": "ingest", "message": msg, "n": n }));
            }
        }
        r
    }

    /// The outputs of a frame the generator has taken (`fg_ingest` answered `r`): this boundary's output, the rest of the pattern owed.
    fn fg_plan_ingested(&self, st: &mut FgState, a: Arrived, r: i32) -> Plan {
        if r < 0 {
            return Plan::Skip;
        }
        self.fg_have_frame.store(true, Ordering::Relaxed);
        st.last_counter = a.counter;
        st.last_submit_s = a.submit_s;
        st.last_arrival = Some(a.arrival);
        // the fixed pattern of one game period: m - 1 synthetic frames at k/m between the two newest rendered frames, then the newest itself
        let m = st.rate.period_mul().max(2) as usize;
        let mut pattern: VecDeque<f64> = (1..m).map(|k| k as f64 / m as f64).collect();
        pattern.push_back(1.0);
        match self.fg_pick_sample() {
            Some((sts, q)) => {
                if r == 1 {
                    let t = pattern.pop_front().unwrap_or(1.0);
                    st.due = pattern;
                    Plan::Fg { mode: 1, t, q, ts: sts, counter: a.counter, submit_s: a.submit_s, arrival: Some(a.arrival), kind: FgKind::Synth }
                } else {
                    st.due.clear();
                    Plan::Fg { mode: 0, t: 0.0, q, ts: sts, counter: a.counter, submit_s: a.submit_s, arrival: Some(a.arrival), kind: FgKind::Real }
                }
            }
            None => {
                // no fresh tracking sample: nothing can be stamped, the whole pattern stays owed and starts at the next boundary (the
                // headset repeats once). It was dropped instead on 2026-10-16 (lab, 1/3) and every miss on the headset became a frozen
                // frame followed by a double step; the headset's good night (2026-10-15/16) ran this rule.
                st.due = if r == 1 { pattern } else { VecDeque::from(vec![1.0]) };
                self.fg_no_sample.fetch_add(1, Ordering::Relaxed);
                Plan::Skip
            }
        }
    }

    /// LAB early hand-over (`fg_early`): called by the encoder thread once an output's packets are queued. When nothing of the current pair is owed
    /// any more, no boundary is waiting for the encoder, and a projection frame is already in the intake, the generator takes it now; its
    /// boundary then only plans the outputs (`fg_pre`). The newest waiting frame wins, as at a boundary.
    fn fg_early_ingest(&self, ipc: *mut std::ffi::c_void) {
        if !self.fg_early.load(Ordering::Relaxed) || !self.fg_on.load(Ordering::Relaxed) || !self.fg_have_frame.load(Ordering::Relaxed) {
            return;
        }
        // one lock at a time (`set_frame_gen` takes the state lock, then `fg_pre`)
        let prepared = self.fg_pre.lock().is_some();
        let owed = !self.fg.lock().due.is_empty();
        let boundary_waiting = self.picked.lock().is_some();
        if prepared || owed || boundary_waiting {
            return;
        }
        let a = {
            let mut q = self.intake.lock();
            match q.back() {
                Some(a) if a.has_projection => {}
                _ => return,
            }
            let a = q.pop_back().unwrap();
            for old in q.drain(..) {
                fate(old.counter, "S", Instant::now(), 2, 0);
                unsafe { nvh::nvh_ipc_slot_busy(ipc, old.slot, 0) };
                self.superseded.fetch_add(1, Ordering::Relaxed);
            }
            a
        };
        let enc = self.enc.lock();
        if enc.handle.is_null() {
            unsafe { nvh::nvh_ipc_slot_busy(ipc, a.slot, 0) };
            return;
        }
        // the epoch is read under the encoder lock: a switch of the generator (main thread, same lock around the generator's own call) either
        // came before this ingest, or moves the epoch after it and this frame is forgotten
        let epoch = self.fg_epoch.load(Ordering::Relaxed);
        let r = self.fg_ingest(enc.handle, ipc, &a);
        *self.fg_pre.lock() = Some((a, r, epoch));
        drop(enc);
        self.fg_early_ingests.fetch_add(1, Ordering::Relaxed);
    }

    /// The frame prepared early, if the generator is still the one that took it.
    fn fg_pre_take(&self) -> Option<(Arrived, i32)> {
        let epoch = self.fg_epoch.load(Ordering::Relaxed);
        match self.fg_pre.lock().take() {
            Some((a, r, e)) if e == epoch => Some((a, r)),
            _ => None,
        }
    }

    /// The generator was switched, reset or rebuilt: a frame prepared for it no longer belongs to its history.
    fn fg_forget_prepared(&self) {
        self.fg_epoch.fetch_add(1, Ordering::Relaxed);
        *self.fg_pre.lock() = None;
    }

    /// A boundary with nothing due (frame generation on; the next output would repeat the rendered frame): the next rendered frame is expected
    /// about now (the app publishes every other period and, released at a boundary, lands near one), so wait for it until
    /// AIRFRAMEXR_FG_ARRIVAL_WAIT_MS (4) past the boundary and take it as this boundary's arrival. Without the wait the schedule flipped
    /// between "arrived just before" and "just after" the boundary: a frame dropped, then one repeated, 6 % of the boundaries in the rig's
    /// ideal-timing case (2026-10-14).
    fn fg_wait_arrival(&self, boundary: Instant) -> Option<Arrived> {
        {
            let st = self.fg.lock();
            if !st.due.is_empty() {
                return None;
            }
        }
        let deadline = boundary + self.fg_arrival_wait;
        let t0 = Instant::now();
        // already here, or the wait is over: no wait is counted
        if let Some(a) = self.intake.lock().pop_front() {
            return Some(a);
        }
        if t0 >= deadline {
            return None;
        }
        // sleeps until the intake thread queues a frame (`arrival_wake`) or the bound; until the refactor it polled every 200 us
        self.fg_arrival_waits.fetch_add(1, Ordering::Relaxed);
        let a = self.arrival_wake.wait_until(deadline, || self.intake.lock().pop_front());
        if a.is_some() {
            self.fg_arrival_hits.fetch_add(1, Ordering::Relaxed);
        }
        self.fg_arrival_wait_us.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
        out_tr(0, t0);
        a
    }

    /// A boundary without a new rendered frame (frame generation on): the synthetic or the rendered frame still due, else the rendered frame again.
    fn fg_plan_hold(&self) -> Plan {
        if !self.fg_have_frame.load(Ordering::Relaxed) {
            return Plan::Skip;
        }
        let mut st = self.fg.lock();
        let Some((sts, q)) = self.fg_pick_sample() else {
            // no fresh sample: the output stays owed (the pattern slides one boundary; with one sample in hand this is rare)
            self.fg_no_sample.fetch_add(1, Ordering::Relaxed);
            return Plan::Skip;
        };
        let (counter, submit_s, arrival) = (st.last_counter, st.last_submit_s, st.last_arrival);
        match st.due.pop_front() {
            Some(t) if t < 1.0 => Plan::Fg { mode: 1, t, q, ts: sts, counter, submit_s, arrival, kind: FgKind::Synth },
            Some(_) => Plan::Fg { mode: 0, t: 0.0, q, ts: sts, counter, submit_s, arrival, kind: FgKind::Real },
            None => Plan::Fg { mode: 0, t: 0.0, q, ts: sts, counter, submit_s, arrival, kind: FgKind::Repeat },
        }
    }

    fn ipc(&self) -> *mut std::ffi::c_void {
        self.ipc as *mut std::ffi::c_void
    }

    pub fn period(&self) -> Duration {
        Duration::from_nanos(self.cfg.period_ns.load(Ordering::Relaxed).max(1_000_000))
    }

    /// Asks the driver for a GPU scheduling class for this process (5 = realtime, what SteamVR's compositor gets, so the
    /// encoder's copy and foveation pass never queue behind the game's GPU work), falling back class by class to 2.
    pub fn set_gpu_scheduling(&self, class: i32) {
        if class <= 0 {
            return;
        }
        let mut c = class.min(5);
        while c >= 2 {
            let st = unsafe { nvh::nvh_set_gpu_scheduling(c) } as i64;
            if st == 0 {
                *self.gpu_sched.lock() = Some((c, 0));
                event(self.cfg.origin, "gpu_scheduling", json!({ "requested": class, "class": c, "status": 0 }));
                return;
            }
            *self.gpu_sched.lock() = Some((c, st));
            c -= 1;
        }
        let st = self.gpu_sched.lock().map(|(_, s)| s).unwrap_or(0);
        event(self.cfg.origin, "gpu_scheduling", json!({ "requested": class, "class": null, "status": st,
            "hint": "the realtime class needs an elevated host (SeIncreaseBasePriorityPrivilege)" }));
        logs::general("WARN", &format!("GPU scheduling class {class} refused (status 0x{st:x}): run the host elevated for the realtime class"));
    }

    pub fn start(self: &Arc<Self>) {
        let mut threads = self.threads.lock();
        let p = Arc::clone(self);
        threads.push(thread::Builder::new().name("intake".into()).spawn(move || p.intake_loop()).expect("intake thread"));
        let p = Arc::clone(self);
        threads.push(thread::Builder::new().name("encoder".into()).spawn(move || p.encoder_loop()).expect("encoder thread"));
    }

    pub fn stop(&self) {
        {
            // under the mailbox lock: the encoder tests the flag and goes to sleep under it, so the wake cannot fall between its test and its
            // wait. Set without the lock (until 2.0.1) the wake could be lost, the encoder slept for good and this join hung the host's exit: the
            // window killed it after 6 s, before ALVR un-muted the speakers and saved the session (threading review, 2026-12-10)
            let _mailbox = self.picked.lock();
            self.stop.store(true, Ordering::SeqCst);
        }
        self.picked_cv.notify_all();
        let threads: Vec<_> = self.threads.lock().drain(..).collect();
        for t in threads {
            t.join().ok();
        }
        mirror_flush();
    }

    // ---- intake: IPC frame event -> newest-frame mailbox --------------------------------------------------------------

    fn intake_loop(&self) {
        set_thread_priority(2); // THREAD_PRIORITY_HIGHEST: arrival times are measurements
        let ipc = self.ipc();
        while !self.stop.load(Ordering::Relaxed) {
            let (mut counter, mut slot, mut cts, mut submit_s) = (0u64, 0u32, 0u64, 0f64);
            let (mut render_q, mut has_proj) = ([0f32; 8], 0i32);
            let (mut display_s, mut release_s) = (0f64, 0f64);
            if unsafe { nvh::nvh_ipc_wait_frame(ipc, 2, &mut counter, &mut slot, &mut cts, &mut submit_s, render_q.as_mut_ptr(), &mut has_proj, &mut display_s, &mut release_s) } == 0 {
                continue;
            }
            let now = Instant::now();
            // hold the slot for the shim until the encoder has read it (or a newer frame supersedes it)
            unsafe { nvh::nvh_ipc_slot_busy(ipc, slot, 1) };
            #[cfg(feature = "simrig")]
            if crate::simrig::active() {
                crate::simrig::on_arrival(ipc, slot, counter as u32);
            }
            let a = Arrived { counter, slot, ts_ns: cts, submit_s, arrival: now, render_q, has_projection: has_proj != 0, display_s, release_s };
            {
                let mut q = self.intake.lock();
                fate(counter, "A", now, slot as u64, cts);
                q.push_back(a);
                while q.len() > INTAKE_DEPTH {
                    if let Some(old) = q.pop_front() {
                        fate(old.counter, "S", now, 0, 0);
                        if old.slot != slot {
                            unsafe { nvh::nvh_ipc_slot_busy(ipc, old.slot, 0) };
                        }
                        self.superseded.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            self.arrival_wake.notify();   // the encoder thread may be waiting for this frame (`fg_wait_arrival`)
            self.arrived.fetch_add(1, Ordering::Relaxed);
            if self.late_pick_ms > 0.0 && !self.fg_on.load(Ordering::Relaxed) {
                // late pick: the boundary just before this frame found nothing, and the frame is only a few ms late: send it now, as that boundary's frame
                let mut lb = self.last_empty_boundary.lock();
                if let Some((bidx, binst)) = *lb {
                    if now.saturating_duration_since(binst).as_secs_f64() * 1000.0 <= self.late_pick_ms {
                        let mut q = self.intake.lock();
                        if q.len() == 1 {   // still alone: no boundary has taken it meanwhile
                            let a = q.pop_back().unwrap();
                            drop(q);
                            *lb = None;
                            drop(lb);
                            fate(a.counter, "P", binst, bidx, 2);
                            self.slots_empty.fetch_sub(1, Ordering::Relaxed);   // the boundary counted itself empty: it is filled after all
                            self.slots_filled.fetch_add(1, Ordering::Relaxed);
                            self.standing.store(0, Ordering::Relaxed);
                            self.late_picks.fetch_add(1, Ordering::Relaxed);
                            self.hand_over(Job::App(a), binst, bidx);
                        }
                    }
                }
            }
            let mut last = self.last_arrival.lock();
            if let Some(l) = *last {
                let mut d = self.drained.lock();
                if d.intake_ms.len() < 1 << 16 {
                    d.intake_ms.push(now.duration_since(l).as_secs_f64() * 1000.0);
                }
            }
            *last = Some(now);
        }
    }

    // ---- clock: one call per compositor boundary (the vsync thread) ---------------------------------------------------

    /// Called by the clock thread at boundary `idx` (time `boundary`): the newest complete app frame goes to the encoder; with
    /// no app, the green idle frame at ~30 fps; an app that produced nothing since the previous boundary leaves it empty (the
    /// headset re-presents its last frame).
    pub fn on_boundary(&self, idx: u64, boundary: Instant) {
        let ipc = self.ipc();
        let alive = unsafe { nvh::nvh_ipc_shim_alive(ipc) } != 0;
        self.app_alive.store(alive, Ordering::Relaxed);
        if self.late_pick_ms > 0.0 {
            *self.last_empty_boundary.lock() = None;   // a late pick only fills the boundary just before it
        }
        if !self.active.load(Ordering::Relaxed) {
            if self.intake_gate {
                unsafe { nvh::nvh_ipc_set_intake(ipc, 0) }; // nothing is picked while inactive: never hold the app for it
            }
            return;
        }
        // the app keeps up when no boundary has been empty lately (see `last_empty_idx`): only then is a queue a standing queue
        let keeps_up = idx.wrapping_sub(self.last_empty_idx.load(Ordering::Relaxed)) > self.keepup_boundaries;
        // frame generation: while a rendered frame is still due, a frame that has already arrived waits one boundary (the stream shows
        // B, S(B, C), C in order rather than dropping or doubling one; see `FgState`)
        let fg_queue = self.fg_on.load(Ordering::Relaxed) && self.fg_have_frame.load(Ordering::Relaxed) && self.fg_real_due.load(Ordering::Relaxed)
            && !self.intake.lock().is_empty();
        let newest = if fg_queue {
            self.fg_queued.fetch_add(1, Ordering::Relaxed);
            None
        } else {
            let mut q = self.intake.lock();
            // two waiting: send the older now and the newer at the next boundary (the stream runs one period late until an empty
            // boundary drains the queue; a third frame arriving first drops the oldest, see intake_loop)
            // frame generation: the shim's half-rate pacing runs open loop (the intake gate does not apply) and the generator consumes exactly one
            // frame per two boundaries, so a queue that once formed never drains by itself: the newest frame wins, the older ones are superseded
            // (2026-10-14: the in-order pick kept 2-3 frames standing, 40 ms of latency; the synthetic frame then spans two app frames once)
            // frames go in order, plus one dropped frame to resynchronise a queue that has stood AIRFRAMEXR_DRAIN_AFTER boundaries (the only pick policy
            // left: `oldest` left a standing queue a period late, `newest` lost 15-30 % of the frames of heavy games; the intake gate normally drains the
            // queue first, this fires only when it could not: a shim without the gate, or the app ignoring its release)
            let take_older = !self.fg_on.load(Ordering::Relaxed) && q.len() >= 2
                && {
                // 30 boundaries (0.3 s): the gate normally clears a standing queue within a few boundaries; the drain is the last resort and must
                // not fire on the arrival jitter the duplicate-timestamp re-stamp adds (77 frames dropped in 206 s of End of Abyss at 8)
                let (after, every) = (self.drain_after, self.drain_every_s);
                let mut last = self.drain_last.lock();
                let due = keeps_up && self.standing.load(Ordering::Relaxed) >= after
                    && last.map(|t| boundary.saturating_duration_since(t).as_secs_f64() >= every).unwrap_or(true);
                if due {
                    *last = Some(boundary);
                    self.intake_drains.fetch_add(1, Ordering::Relaxed);
                }
                !due
                };
            let a = if take_older { q.pop_front() } else { q.pop_back() };
            if take_older {
                self.queue_picks.fetch_add(1, Ordering::Relaxed);
            } else {
                for old in q.drain(..) {
                    fate(old.counter, "S", boundary, 1, 0);
                    unsafe { nvh::nvh_ipc_slot_busy(ipc, old.slot, 0) };
                    self.superseded.fetch_add(1, Ordering::Relaxed);
                }
            }
            let standing = if q.is_empty() {
                self.standing.store(0, Ordering::Relaxed);
                0
            } else {
                self.standing_total.fetch_add(1, Ordering::Relaxed);
                self.standing.fetch_add(1, Ordering::Relaxed) + 1
            };
            if self.intake_gate {
                // A frame left behind at ONE boundary is usually a late frame paired with an on-time one (arrival jitter: the lab's "steady"
                // probe showed depth 2 at every third boundary and never twice in a row); in order, both are shown and nothing is lost. A queue
                // that stands AIRFRAMEXR_GATE_AFTER (3) boundaries in a row is the app running a frame ahead of the stream (Cyberpunk: 95 % of
                // boundaries): only then does the shim skip one release (see `intake_gate`). Gating on a single boundary skipped 16 % of releases.
                let waiting = if keeps_up && standing >= self.gate_after { q.len() as u32 } else { 0 };
                unsafe { nvh::nvh_ipc_set_intake(ipc, waiting) };
            }
            a
        };
        let job = match newest {
            Some(a) => {
                fate(a.counter, "P", boundary, idx, 0);
                self.slots_filled.fetch_add(1, Ordering::Relaxed);
                Job::App(a)
            }
            None if alive => {
                self.last_empty_idx.store(idx, Ordering::Relaxed);
                if self.fg_have_frame.load(Ordering::Relaxed) && self.fg_on.load(Ordering::Relaxed) {
                    // frame generation: the host fills this boundary from the rendered frames it holds (by design every other boundary)
                    self.fg_holds.fetch_add(1, Ordering::Relaxed);
                    Job::FgHold
                } else {
                    self.slots_empty.fetch_add(1, Ordering::Relaxed);
                    if self.late_pick_ms > 0.0 {
                        *self.last_empty_boundary.lock() = Some((idx, boundary));
                    }
                    return;
                }
            }
            None => {
                let every = (self.cfg.fps / 30.0).round().max(1.0) as u64;
                if idx.wrapping_sub(self.last_green_boundary.load(Ordering::Relaxed)) < every {
                    return;
                }
                self.last_green_boundary.store(idx, Ordering::Relaxed);
                Job::Green
            }
        };
        self.hand_over(job, boundary, idx);
    }

    /// Gives the encoder what boundary `idx` (time `boundary`) picked; a job it had not started yet is replaced (newest wins).
    fn hand_over(&self, job: Job, boundary: Instant, idx: u64) {
        let ipc = self.ipc();
        let mut picked = self.picked.lock();
        if let Some(old) = picked.replace(Picked { job, boundary, boundary_idx: idx }) {
            // the encoder is still busy with the previous boundary's frame and had this one waiting: newest wins
            if let Job::App(a) = old.job {
                fate(a.counter, "O", boundary, 0, 0);
                unsafe { nvh::nvh_ipc_slot_busy(ipc, a.slot, 0) };
                self.encoder_overruns_frames.fetch_add(1, Ordering::Relaxed);
            }
            self.encoder_overruns.fetch_add(1, Ordering::Relaxed);
        }
        drop(picked);
        self.picked_cv.notify_one();
    }

    // ---- encoder ------------------------------------------------------------------------------------------------------

    fn encoder_loop(&self) {
        set_thread_priority(2);
        let ipc = self.ipc();
        let origin = self.cfg.origin;
        let mut consecutive_errors = 0usize;
        let mut fg_encodes = 0u64;
        loop {
            let p = {
                let mut g = self.picked.lock();
                while g.is_none() && !self.stop.load(Ordering::Relaxed) {
                    self.picked_cv.wait(&mut g);
                }
                if self.stop.load(Ordering::Relaxed) {
                    return;
                }
                g.take().unwrap()
            };
            #[cfg(feature = "telemetry")]
            let t_pickup = Instant::now();
            #[cfg(feature = "telemetry")]
            OUT_TR.with(|c| c.set([0.0; 3]));
            let mut enc = self.enc.lock();
            if enc.handle.is_null() {
                if let Job::App(a) = &p.job {
                    unsafe { nvh::nvh_ipc_slot_busy(ipc, a.slot, 0) };
                }
                continue;
            }
            let handle = enc.handle;
            // ---- what this boundary encodes: the picked slot, the green idle frame, or (frame generation) a generated picture
            let fg_on = self.fg_on.load(Ordering::Relaxed);
            let plan = match (&p.job, fg_on) {
                (Job::Green, _) => Plan::Green,
                (Job::App(a), false) => Plan::Slot(*a),
                (Job::App(a), true) => match self.fg_pre_take() {
                    // lab early hand-over: a frame was prepared before this boundary and another arrived since: the prepared one's outputs come
                    // first, the newer frame goes back to the intake and waits its turn like any frame arriving while outputs are owed
                    Some((pa, pr)) => {
                        self.intake.lock().push_front(*a);
                        let mut st = self.fg.lock();
                        self.fg_plan_ingested(&mut st, pa, pr)
                    }
                    None => self.fg_plan_app(handle, ipc, *a),
                },
                (Job::FgHold, true) => match self.fg_pre_take() {
                    // lab early hand-over: the frame this boundary would have taken from the intake is already in the generator
                    Some((pa, pr)) => {
                        fate(pa.counter, "P", p.boundary, p.boundary_idx, 2);
                        self.slots_filled.fetch_add(1, Ordering::Relaxed);
                        let mut st = self.fg.lock();
                        self.fg_plan_ingested(&mut st, pa, pr)
                    }
                    None => match self.fg_wait_arrival(p.boundary) {
                        Some(a) => {
                            fate(a.counter, "P", p.boundary, p.boundary_idx, 1);
                            self.slots_filled.fetch_add(1, Ordering::Relaxed);
                            self.fg_plan_app(handle, ipc, a)
                        }
                        None => self.fg_plan_hold(),
                    },
                },
                (Job::FgHold, false) => Plan::Skip,
            };
            if fg_on {
                self.fg_real_due.store(!self.fg.lock().due.is_empty(), Ordering::Relaxed);
            }
            if matches!(plan, Plan::Skip) {
                continue;
            }
            // timestamp: the pose the app rendered with (client tracking timestamp); generated frames carry the sample they were rotated
            // to; green frames carry no pose and are stamped clearly in the past, never behind the last frame sent
            let (ts, slot, counter, submit_s) = match &plan {
                Plan::Slot(a) => {
                    let ts = if a.ts_ns != 0 {
                        Duration::from_nanos(a.ts_ns)
                    } else {
                        self.frames_before_first_tracking.fetch_add(1, Ordering::Relaxed);
                        self.shared.latest_sample_ts.lock().unwrap_or_default()
                    };
                    (ts, Some(a.slot), a.counter, a.submit_s)
                }
                Plan::Fg { ts, counter, submit_s, .. } => (*ts, None, *counter, *submit_s),
                Plan::Green | Plan::Skip => {
                    let floor = (*self.last_sent_ts.lock()).max(*self.last_green_ts.lock());   // never behind any frame sent, green or not
                    let ts = self.shared.latest_sample_ts.lock().map(|t| t.saturating_sub(Duration::from_millis(50)))
                        .unwrap_or_else(|| origin.elapsed()).max(floor);
                    (ts, None, 0, 0.0)
                }
            };
            let is_green = matches!(plan, Plan::Green);
            {
                let mut last_idr = self.last_idr_restart.lock();
                if self.shared.restart_from_idr.load(Ordering::SeqCst) && last_idr.elapsed() >= Duration::from_millis(100) {
                    self.shared.restart_from_idr.store(false, Ordering::SeqCst);
                    *last_idr = Instant::now();
                    self.idr_restarts.fetch_add(1, Ordering::Relaxed);
                    self.frame_idx.store(0, Ordering::Relaxed);
                }
            }
            let force_idr = self.frame_idx.fetch_add(1, Ordering::Relaxed) == 0;
            {
                let mut last = self.last_sent_ts.lock();
                if !is_green && ts != Duration::ZERO && ts == *last {
                    SAME_TS_FRAMES.fetch_add(1, Ordering::Relaxed);
                }
                let mut green = self.last_green_ts.lock();
                (*last, *green) = after_send(*last, *green, ts, is_green);
            }
            let l = &mut *enc.live;
            l.packet_bytes = 0;
            l.packet_idr = false;
            l.pending.clear();
            l.hold_now = true; // the frame's packets are kept until the encode has returned, then sent below
            if is_green {
                self.ctx.report_present(ts, Duration::ZERO);
                self.ctx.report_composed(ts, Duration::ZERO);
                if !self.green_active.swap(true, Ordering::Relaxed) {
                    unsafe { nvh::nvh_release_shared(handle) }; // the app's ring is gone: free its VRAM (and the generator's frame history)
                    self.fg_forget_prepared();
                    self.fg_have_frame.store(false, Ordering::Relaxed);
                    self.fg.lock().due.clear();
                    self.fg_real_due.store(false, Ordering::Relaxed);
                }
            } else {
                // real timings for ALVR's statistics: the app presented at submit_s, the shim finished composing then. In generation mode every
                // output (the real frame, the synthetic one, a repeat) is presented at its own boundary: the real frame's submit time would be
                // reported twice (the synthetic output carries it too), ALVR's present interval would read zero and its server fps, bitrate
                // and latency figures run off to 1e6 / 1e9 (Lies of P 2026-10-19: "latency 4958802102 ms" in the game record).
                let since_submit = if matches!(plan, Plan::Fg { .. }) { Duration::ZERO }
                    else { Duration::from_secs_f64((unsafe { nvh::nvh_qpc_seconds() } - submit_s).max(0.0)) };
                self.ctx.report_present(ts, since_submit);
                self.ctx.report_composed(ts, since_submit);
                self.green_active.store(false, Ordering::Relaxed);
            }
            let t0 = Instant::now();
            let mut err = [0 as std::ffi::c_char; 256];
            let ms = match &plan {
                #[cfg(feature = "simrig")]
                Plan::Slot(a) if crate::simrig::active() => crate::simrig::encode(handle, ipc, a.slot, counter as u32, ts.as_nanos() as u64, force_idr, err.as_mut_ptr(), 256),
                Plan::Slot(a) => unsafe {
                    nvh::nvh_encode_shared(handle, ipc, a.slot, counter as u32, ts.as_nanos() as u64, force_idr as i32, err.as_mut_ptr(), 256)
                },
                #[cfg(feature = "simrig")]
                Plan::Fg { mode, t, q, .. } if crate::simrig::active() => crate::simrig::encode_fg(handle, ipc, *mode, *t, q, counter as u32, ts.as_nanos() as u64, force_idr, err.as_mut_ptr(), 256),
                Plan::Fg { mode, t, q, .. } => unsafe {
                    nvh::nvh_fg_encode(handle, ipc, *mode, *t, q.as_ptr(), counter as u32, ts.as_nanos() as u64, force_idr as i32, err.as_mut_ptr(), 256)
                },
                Plan::Green | Plan::Skip => unsafe { nvh::nvh_encode_green(handle, 0, ts.as_nanos() as u64, force_idr as i32, err.as_mut_ptr(), 256) },
            };
            if let Some(s) = slot {
                // the foveation pass consumed the slot (Transmit returns after the packet is out): the shim may reuse it
                unsafe { nvh::nvh_ipc_slot_busy(ipc, s, 0) };
            }
            if ms < 0.0 {
                l.pending.clear();
                let msg = nvh::cstr(&err);
                let total = self.encode_errors.fetch_add(1, Ordering::Relaxed) + 1;
                consecutive_errors += 1;
                event(origin, "encode_error", json!({ "message": msg, "consecutive": consecutive_errors, "total": total, "generated": matches!(plan, Plan::Fg { .. }) }));
                if consecutive_errors == 1 || consecutive_errors >= 30 {
                    logs::general("ERROR", &format!("encode failed ({consecutive_errors} in a row): {msg}"));
                }
                if !self.cfg.daemon || consecutive_errors >= 30 {
                    *self.failed.lock() = Some(msg);
                    return;
                }
                unsafe { nvh::nvh_release_shared(handle) };
                self.fg_forget_prepared();
                self.fg_have_frame.store(false, Ordering::Relaxed);
                self.shared.restart_from_idr.store(true, Ordering::SeqCst);
                continue;
            }
            consecutive_errors = 0;
            if let Plan::Fg { kind, mode, .. } = &plan {
                match kind {
                    FgKind::Synth => self.fg_synths.fetch_add(1, Ordering::Relaxed),
                    FgKind::Real => self.fg_reals.fetch_add(1, Ordering::Relaxed),
                    FgKind::Repeat => self.fg_repeats.fetch_add(1, Ordering::Relaxed),
                };
                fate(counter, match kind { FgKind::Synth => "G", FgKind::Real => "R", FgKind::Repeat => "Q" }, t0, *mode as u64, ts.as_nanos() as u64);
                fg_encodes += 1;
                if fg_encodes % 10 == 1 {
                    let mut buf = [0 as std::ffi::c_char; 4096];
                    unsafe { nvh::nvh_fg_stats(handle, buf.as_mut_ptr(), 4096) };
                    *self.fg_stats.lock() = nvh::cstr(&buf);
                }
            }
            // An encoded frame leaves the host as soon as it is encoded (the vsync / phase send pacings were measured to gain nothing).
            // CSV identity (the telemetry build's per-frame files): the slot (app frames), -1 (green), -2 (synthetic), -3 (a rendered frame re-stamped by the generator)
            #[cfg(feature = "telemetry")]
            let row = {
                let (arrival_s, slot_s) = match &plan {
                    Plan::Slot(a) => (logs::qpc_at(a.arrival), a.slot as i64),
                    Plan::Fg { arrival, kind, .. } => (arrival.map(logs::qpc_at).unwrap_or(0.0), if *kind == FgKind::Synth { -2 } else { -3 }),
                    Plan::Green | Plan::Skip => (0.0, -1),
                };
                format!("{},{},{},{:.6},{:.6},{:.6},{:.3}", if is_green { -1 } else { counter as i64 }, ts.as_nanos(), slot_s,
                    logs::qpc_at(p.boundary), arrival_s, logs::qpc_at(t0), ms)
            };
            // lab trace (perf-lab-201): the output's kind (A a game frame without generation, G generated, R the rendered frame, Q re-sent, N green),
            // its position in the pair, when the thread took the job, and the waits and calls of `out_tr` plus the generator's render and the transmit
            #[cfg(feature = "telemetry")]
            let tail = {
                let (kind, t_pos) = match &plan {
                    Plan::Slot(_) => ("A", 1.0),
                    Plan::Fg { kind: FgKind::Synth, t, .. } => ("G", *t),
                    Plan::Fg { kind: FgKind::Real, .. } => ("R", 1.0),
                    Plan::Fg { kind: FgKind::Repeat, .. } => ("Q", 1.0),
                    Plan::Green | Plan::Skip => ("N", 0.0),
                };
                let w = OUT_TR.with(|c| c.get());
                // a green frame is encoded without the foveation pass: no transmit time of its own (the library keeps the last frame's)
                let (render_ms, transmit_ms) = (if matches!(plan, Plan::Fg { .. }) { (unsafe { nvh::nvh_last_split_ms(handle, 0) }) as f64 } else { 0.0 },
                    if matches!(plan, Plan::Fg { .. } | Plan::Slot(_)) { (unsafe { nvh::nvh_last_split_ms(handle, 1) }) as f64 } else { 0.0 });
                format!("{},{kind},{t_pos:.4},{:.6},{:.3},{:.3},{:.3},{render_ms:.3},{transmit_ms:.3}", p.boundary_idx, logs::qpc_at(t_pickup), w[0], w[1], w[2])
            };
            let bytes = l.packet_bytes;
            #[allow(unused_mut)]
            let mut pending: Vec<_> = l.pending.drain(..).collect();
            let codec = l.codec;
            #[cfg(feature = "simrig")]
            let sim_ring = if crate::simrig::active() && !is_green {
                if pending.is_empty() {
                    pending.push((ts, vec![0u8], force_idr, None)); // the simulated encode produces no bitstream: a token for the send below
                }
                crate::simrig::last_ring()
            } else {
                -1
            };
            let ffr_gpu_ms = unsafe { nvh::nvh_last_ffr_gpu_ms(handle) } as f64;
            drop(enc);   // the encoder is free (the main thread takes its lock): the send below needs none of it
            {
                let mut d = self.drained.lock();
                if d.encode_ms.len() < 1 << 16 {
                    d.encode_ms.push(ms);
                    d.compose_ms.push(unsafe { nvh::nvh_ipc_last_compose_ms(ipc) } as f64);
                    d.ffr_ms.push(ffr_gpu_ms);
                    if self.cfg.frame_rows {
                        d.frame_rows.push(format!("{},{},{},{},{ms:.2}", if is_green { -1 } else { counter as i64 }, ts.as_nanos(), bytes, 0));
                    }
                    d.sent_ts.push(ts.as_nanos() as u64);
                }
            }
            if is_green {
                self.green_frames.fetch_add(1, Ordering::Relaxed);
            }
            // ---- send: the frame's packets to ALVR, in order (the configuration NALs before the frame that needs them). `send_video_nal`
            // does not block: it is a try_send into ALVR's queue for its video send thread (a full queue drops the frame and asks for an IDR).
            // A frame counts as sent (frames_sent, bytes_sent, its row) only when ALVR queued all its packets; the others are frames_not_queued
            // (until 2.0.1 every frame handed over counted as sent, and its time was taken before the hand-over)
            let n = pending.len();
            let mut queued = true;
            for (k, (pts, frame, is_idr, config)) in pending.into_iter().enumerate() {
                let last = k + 1 == n;   // the last packet of the frame: the frame is counted, timed and logged once, with it
                if let Some(c) = config {
                    self.ctx.set_video_config_nals(c, codec.alvr());
                    self.shared.config_sent.fetch_add(1, Ordering::Relaxed);
                }
                #[cfg(feature = "simrig")]
                if crate::simrig::active() {
                    if last {
                        crate::simrig::delivered(sim_ring, pts.as_nanos() as u64);
                    }
                } else {
                    queued &= self.ctx.send_video_nal(pts, frame, is_idr);
                }
                #[cfg(not(feature = "simrig"))]
                {
                    queued &= self.ctx.send_video_nal(pts, frame, is_idr);
                }
                let now = Instant::now();
                if last && !queued {
                    self.shared.frames_not_queued.fetch_add(1, Ordering::Relaxed);
                }
                if last && queued {
                    self.shared.bytes_sent.fetch_add(bytes as u64, Ordering::Relaxed);
                    self.shared.frames_sent.fetch_add(1, Ordering::Relaxed);
                    push_bounded(&SEND_PHASE_MS, now.saturating_duration_since(p.boundary).as_secs_f64() * 1000.0);
                    #[cfg(feature = "telemetry")]
                    {
                        let row = format!("{row},{:.6},{bytes},{},{tail}", logs::qpc_at(now), is_idr as u8);
                        mirror_sent(&row);
                        logs::csv("host_frames.csv", SENT_HEADER, &row);
                    }
                }
            }
            // lab early hand-over: with this output sent and nothing of the pair owed, a waiting rendered frame goes to the generator now
            self.fg_early_ingest(ipc);
        }
    }

    // ---- statistics ---------------------------------------------------------------------------------------------------

    pub fn drain(&self) -> Drained {
        std::mem::take(&mut *self.drained.lock())
    }

    /// The frame ledger now (see `Ledger`).
    pub fn ledger(&self) -> Ledger {
        let c = |a: &AtomicU64| a.load(Ordering::Relaxed);
        Ledger {
            filled: c(&self.slots_filled), empty: c(&self.slots_empty), late_picks: c(&self.late_picks), superseded: c(&self.superseded), intake_drains: c(&self.intake_drains),
            encoder_overruns: c(&self.encoder_overruns), encoder_overruns_frames: c(&self.encoder_overruns_frames), fg_dropped: c(&self.fg_dropped),
            fg_repeats: c(&self.fg_repeats), fg_no_sample: c(&self.fg_no_sample), key_frames: c(&self.idr_restarts),
            video_queue_drops: self.shared.video_queue_drops.load(Ordering::Relaxed) as u64,
            frames_not_queued: self.shared.frames_not_queued.load(Ordering::Relaxed) as u64,
        }
    }

    /// Counters for the 2 s statistics windows (deltas are taken by the caller) and the end-of-run report.
    pub fn stats_json(&self) -> serde_json::Value {
        let (mut waits, mut app_ms, mut releases, mut late, mut gate_holds, mut gate_suppressed) = (0u32, 0f32, 0u64, 0u64, 0u64, 0u64);
        unsafe { nvh::nvh_ipc_shim_pacing(self.ipc(), &mut waits, &mut app_ms, &mut releases, &mut late, &mut gate_holds, &mut gate_suppressed) };
        json!({
            "arrived": self.arrived.load(Ordering::Relaxed),
            "superseded": self.superseded.load(Ordering::Relaxed),
            "queue_picks": self.queue_picks.load(Ordering::Relaxed),
            "intake_drains": self.intake_drains.load(Ordering::Relaxed),
            "standing_total": self.standing_total.load(Ordering::Relaxed),
            "intake_gate": self.intake_gate,
            "gate_after": self.gate_after,
            "keepup_boundaries": self.keepup_boundaries,
            "late_pick_ms": self.late_pick_ms,
            "late_picks": self.late_picks.load(Ordering::Relaxed),
            "intake_depth": INTAKE_DEPTH,
            "slots_filled": self.slots_filled.load(Ordering::Relaxed),
            "slots_empty": self.slots_empty.load(Ordering::Relaxed),
            "encoder_overruns": self.encoder_overruns.load(Ordering::Relaxed),
            "green_frames": self.green_frames.load(Ordering::Relaxed),
            "encode_errors": self.encode_errors.load(Ordering::Relaxed),
            "idr_restarts": self.idr_restarts.load(Ordering::Relaxed),
            "gpu_scheduling": self.gpu_sched.lock().map(|(c, st)| json!({ "class": c, "status": st })),
            "frame_gen": {
                "on": self.fg_on.load(Ordering::Relaxed), "synths": self.fg_synths.load(Ordering::Relaxed), "reals": self.fg_reals.load(Ordering::Relaxed),
                "repeats": self.fg_repeats.load(Ordering::Relaxed), "holds": self.fg_holds.load(Ordering::Relaxed), "no_sample": self.fg_no_sample.load(Ordering::Relaxed), "in_hand": self.fg_in_hand.load(Ordering::Relaxed),
                "dropped": self.fg_dropped.load(Ordering::Relaxed), "errors": self.fg_errors.load(Ordering::Relaxed),
                "passthrough": self.fg.try_lock().map(|s| s.passthrough).unwrap_or(0),
                "sample_waits": self.fg_sample_waits.load(Ordering::Relaxed), "sample_wait_ms_sum": self.fg_sample_wait_us.load(Ordering::Relaxed) as f64 / 1000.0,
                "sample_wait_ms": self.fg_sample_wait.as_secs_f64() * 1000.0,
                "regime_switches": self.fg_regime_switches.load(Ordering::Relaxed),
                "queued": self.fg_queued.load(Ordering::Relaxed), "early_ingests": self.fg_early_ingests.load(Ordering::Relaxed), "early_on": self.fg_early.load(Ordering::Relaxed), "arrival_waits": self.fg_arrival_waits.load(Ordering::Relaxed),
                "arrival_hits": self.fg_arrival_hits.load(Ordering::Relaxed), "arrival_wait_ms_sum": self.fg_arrival_wait_us.load(Ordering::Relaxed) as f64 / 1000.0,
                "arrival_wait_ms": self.fg_arrival_wait.as_secs_f64() * 1000.0,
                "gen": serde_json::from_str::<serde_json::Value>(&self.fg_stats.lock()).unwrap_or(serde_json::Value::Null),
            },
            "shim": { "slot_busy_waits": waits, "app_frame_ms": app_ms, "releases": releases, "releases_late": late, "gate_holds": gate_holds, "gate_suppressed": gate_suppressed },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    fn ms(v: u64) -> Duration { Duration::from_millis(v) }
    fn ring(ts_ms: &[u64]) -> VecDeque<(Duration, [f32; 4])> { ts_ms.iter().map(|t| (ms(*t), Q)).collect() }

    #[test]
    fn the_stamp_is_a_sample_newer_than_the_last_frame_sent() {
        let p = ms(10);
        // one unused sample: it is stamped; none newer than the last frame: nothing to stamp with
        assert_eq!(pick_fresh(&ring(&[100, 110, 120]), ms(110), p).map(|(s, r, _)| (s.0, r)), Some((ms(120), 0)));
        assert!(pick_fresh(&ring(&[100, 110, 120]), ms(120), p).is_none());
        assert!(pick_fresh(&ring(&[]), Duration::ZERO, p).is_none());
        // a bunch at the display cadence: the older of the two newest, the newest stays in hand
        assert_eq!(pick_fresh(&ring(&[100, 110, 120]), ms(100), p).map(|(s, r, c)| (s.0, r, c)), Some((ms(110), 1, true)));
        // a tracker faster than the display (samples 3.7 ms apart): the newest
        assert_eq!(pick_fresh(&ring(&[100, 104, 108]), ms(100), p).map(|(s, r, c)| (s.0, r, c)), Some((ms(108), 0, false)));
    }

    #[test]
    fn a_headset_whose_clock_restarted_is_stamped_again_once_the_last_frame_is_forgotten() {
        // the first connection ended at 500 s; the headset restarted and its samples count from zero again (the ring was cleared by
        // tracking.rs `push_recent_sample`): against the old last-sent timestamp every new sample is "old" ...
        let (p, new_ring) = (ms(10), ring(&[1000, 1010, 1020]));
        assert!(pick_fresh(&new_ring, Duration::from_secs(500), p).is_none());
        // ... which is what `Pipeline::on_connect` resets
        assert_eq!(pick_fresh(&new_ring, Duration::ZERO, p).map(|(s, _, _)| s.0), Some(ms(1010)));
    }

    #[test]
    fn a_green_frame_before_the_first_sample_leaves_the_new_connection_s_samples_fresh() {
        // after the reset (`on_connect`: both floors zero) a green frame goes out before the first sample, stamped with the host's clock (500 s)
        let s500 = Duration::from_secs(500);
        let (pose, green) = after_send(Duration::ZERO, Duration::ZERO, s500, true);
        assert_eq!((pose, green), (Duration::ZERO, s500));
        // the restarted headset's samples (1 s) are still newer than the last frame sent with a pose
        let (p, new_ring) = (ms(10), ring(&[1000, 1010, 1020]));
        assert_eq!(pick_fresh(&new_ring, pose, p).map(|(s, _, _)| s.0), Some(ms(1010)));
        // a frame stamped with one moves the pose floor only; the next green frame's floor is still the newest timestamp sent
        let (pose, green) = after_send(pose, green, ms(1010), false);
        assert_eq!((pose, green), (ms(1010), s500));
        assert_eq!(pose.max(green), s500);
        // with one floor for both (until 2.0.1) the same green frame hid every new sample
        assert!(pick_fresh(&new_ring, s500, p).is_none());
    }
}
