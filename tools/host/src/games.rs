//! Per-game records: config/games/<exe name without .exe>.json, one file per game (like UEVR's per-exe folders).
//!
//! ```text
//! { "exe": "Game.exe", "name": "<main window title>", "paths": ["C:\\...\\Game.exe"],
//!   "levels": { "<headset>": { "<off|third|half>": <last run at that level> } },   // what the launcher's "Recommended" reads
//!   "sessions": [ <the last SESSIONS_KEPT sessions, newest last> ] }
//! ```
//! The host only records; the launcher proposes (the second half of this file: a run as the main loop follows it, and how it becomes a record).
use crate::{args::Args, events::event, logs, nvh, pipeline::Pipeline, stats, Shared};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, Arc};
use std::time::Instant;

/// Sessions kept in full per game; the per-level `levels` summary (last run at each level) stays whatever the sessions are.
pub const SESSIONS_KEPT: usize = 30;

/// File name stem for an executable: the name without `.exe`, characters Windows forbids in file names replaced.
pub fn stem(exe: &str) -> String {
    let n = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let n = if n.len() > 4 && n[n.len() - 4..].eq_ignore_ascii_case(".exe") { &n[..n.len() - 4] } else { n };
    let s: String = n.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    if s.is_empty() { "unknown".into() } else { s }
}

pub fn dir(config_dir: &Path) -> PathBuf {
    config_dir.join("games")
}

pub fn file(config_dir: &Path, exe: &str) -> PathBuf {
    dir(config_dir).join(format!("{}.json", stem(exe)))
}

pub fn load(config_dir: &Path, exe: &str) -> Value {
    std::fs::read_to_string(file(config_dir, exe)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(|v| v.is_object())
        .unwrap_or_else(|| json!({ "exe": exe, "name": "", "paths": [], "levels": {}, "sessions": [] }))
}

fn save(config_dir: &Path, exe: &str, g: &Value) {
    if let Ok(t) = serde_json::to_string_pretty(g) {
        let _ = std::fs::create_dir_all(dir(config_dir));
        let _ = alvr_common::write_atomic(&file(config_dir, exe), t.as_bytes());
    }
}

/// Window title and full path of a running game (None until its window exists), refreshed by the caller until found.
pub struct Meta {
    pub title: String,
    pub path: String,
}

/// Records one run: the per-level summary (`level_rec`, what Recommended reads) and a session entry (`session`, level_rec's fields plus
/// network and GPU facts), trimming the sessions to SESSIONS_KEPT.
pub fn record(config_dir: &Path, exe: &str, headset: &str, level: &str, level_rec: Value, session: Value, meta: Option<&Meta>) -> u64 {
    let mut g = load(config_dir, exe);
    g["exe"] = json!(exe);
    if let Some(m) = meta {
        if !m.title.is_empty() { g["name"] = json!(m.title); }
        if !m.path.is_empty() {
            let mut paths: Vec<Value> = g["paths"].as_array().cloned().unwrap_or_default();
            if !paths.iter().any(|p| p.as_str().map(|s| s.eq_ignore_ascii_case(&m.path)).unwrap_or(false)) { paths.push(json!(m.path)); }
            g["paths"] = json!(paths);
        }
    }
    let runs = g["levels"][headset][level]["runs"].as_u64().unwrap_or(0) + 1;
    let mut rec = level_rec;
    rec["runs"] = json!(runs);
    g["levels"][headset][level] = rec;
    let mut sessions: Vec<Value> = g["sessions"].as_array().cloned().unwrap_or_default();
    sessions.push(session);
    if sessions.len() > SESSIONS_KEPT {
        let cut = sessions.len() - SESSIONS_KEPT;
        sessions.drain(..cut);
    }
    g["sessions"] = json!(sessions);
    save(config_dir, exe, &g);
    runs
}

/// Title and path of the process `exe` (file name, case-insensitive), if it is running and has a visible top-level window.
#[cfg(windows)]
pub fn find_meta(exe: &str) -> Option<Meta> {
    use std::ffi::c_void;
    #[repr(C)]
    struct ProcessEntry { size: u32, usage: u32, pid: u32, heap: usize, module: u32, threads: u32, parent: u32, pri: i32, flags: u32, exe: [u16; 260] }
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(h: *mut c_void, e: *mut ProcessEntry) -> i32;
        fn Process32NextW(h: *mut c_void, e: *mut ProcessEntry) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(h: *mut c_void, flags: u32, buf: *mut u16, len: *mut u32) -> i32;
        fn EnumWindows(cb: extern "system" fn(*mut c_void, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(h: *mut c_void, pid: *mut u32) -> u32;
        fn IsWindowVisible(h: *mut c_void) -> i32;
        fn GetWindow(h: *mut c_void, cmd: u32) -> *mut c_void;
        fn GetWindowTextW(h: *mut c_void, buf: *mut u16, max: i32) -> i32;
    }
    let want = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_lowercase();
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0);
        if snap.is_null() || snap as isize == -1 { return None; }
        let mut e: ProcessEntry = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcessEntry>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = String::from_utf16_lossy(&e.exe[..e.exe.iter().position(|&c| c == 0).unwrap_or(260)]).to_lowercase();
            if n == want { pids.push(e.pid); }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    if pids.is_empty() { return None; }
    struct Ctx { pids: Vec<u32>, title: String }
    extern "system" fn each(h: *mut c_void, lparam: isize) -> i32 {
        unsafe {
            let ctx = &mut *(lparam as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            if ctx.pids.contains(&pid) && IsWindowVisible(h) != 0 && GetWindow(h, 4).is_null() {   // 4 = GW_OWNER: top-level, not an owned dialog
                let mut b = [0u16; 256];
                let n = GetWindowTextW(h, b.as_mut_ptr(), 256);
                if n > 0 && ctx.title.is_empty() { ctx.title = String::from_utf16_lossy(&b[..n as usize]); return 0; }
            }
        }
        1
    }
    let mut ctx = Ctx { pids: pids.clone(), title: String::new() };
    unsafe { EnumWindows(each, &mut ctx as *mut Ctx as isize) };
    let mut path = String::new();
    unsafe {
        let h = OpenProcess(0x1000, 0, pids[0]);   // PROCESS_QUERY_LIMITED_INFORMATION
        if !h.is_null() {
            let mut b = [0u16; 1024];
            let mut len = 1024u32;
            if QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut len) != 0 { path = String::from_utf16_lossy(&b[..len as usize]); }
            CloseHandle(h);
        }
    }
    if ctx.title.is_empty() && path.is_empty() { return None; }
    Some(Meta { title: ctx.title, path })
}

#[cfg(not(windows))]
pub fn find_meta(_exe: &str) -> Option<Meta> {
    None
}

// ---- a run as the main loop follows it --------------------------------------------------------------------------------------

/// What a run collects besides the display periods: the headset's 10-second client windows (network, latency), packets lost, and the game's
/// window title and path (found once its window exists).
#[derive(Default)]
pub(crate) struct RunStats {
    pub(crate) net: Vec<serde_json::Value>,
    /// the encoder's 2-second windows during the run (ENC_WINDOWS: encode p50 / p95, slices per packet, foveation-pass ms)
    pub(crate) enc: Vec<serde_json::Value>,
    pub(crate) lost: u64,
    pub(crate) meta: Option<Meta>,
}

impl RunStats {
    pub(crate) fn restart(&mut self) {
        self.net.clear();
        self.enc.clear();
        self.lost = 0;
    }
    /// Rates: mean over the windows. Latencies: median and 95th percentile of the windows' medians (a window with no sane sample gives none);
    /// `latency_outliers` / `latency_samples` count the client samples dropped as garbage and all of them (the streamer shows n/a above 10 %).
    pub(crate) fn net_summary(&self) -> serde_json::Value {
        stats::net_summary_of(&self.net, self.lost)
    }
}

/// VR guard (shim VrGuardCheck, ipc shim.vrGuard): settings outside AirFrameXR that break VR, found once in the game's process. Named for the
/// game_ended event (the streamer shows them, red, after the game) and logged.
fn vr_guard_findings(ipc: *mut std::ffi::c_void, exe: &str) -> Vec<&'static str> {
    let bits = unsafe { nvh::nvh_ipc_vr_guard(ipc) };
    // bit 0: NVIDIA Smooth Motion in the game's process; bit 1: the repeat pattern (each picture submitted more than once) seen while the
    // compatibility mode was off (the VR guard's category 9)
    let found: Vec<&'static str> = [(1u32, "smooth_motion"), (2, "repeat_pattern")].iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect();
    if !found.is_empty() {
        logs::general("WARN", &format!("VR guard: {exe} had {}", found.join(", ")));
    }
    found
}

/// What the host records per game (config/games.json, keyed by the executable's file name, then the headset's name, then the generation level:
/// the rate name or "off"): the last run at that level, for the launcher's "Recommended" tick. The host records and decides nothing; the
/// launcher reads the file and proposes. A run shorter than 20 s is not recorded. The headset's repeated-period share is given as the median
/// 10-second window of the run (what the game is like most of the time) and its 90th percentile (its heavy parts): the proposal is made on the
/// typical window, hiccups being a fact of life in VR (user, 2026-10-17).
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_run(args: &Args, origin: Instant, exe: &str, headset: &str, hz: f64, level: &str, secs: f64, rendered_fps: f64, streamed_fps: f64, windows: &[(f64, f64, f64)], skipped: f64, run: &RunStats, gpu: &serde_json::Value, pipeline: serde_json::Value, recorded: bool) {
    let pct = |v: &mut Vec<f64>, q: f64| -> f64 {
        stats::sort_f64(v);
        stats::pct_nearest(v, q)
    };
    let mut c: Vec<f64> = windows.iter().map(|w| w.0).collect();
    let mut h: Vec<f64> = windows.iter().map(|w| w.1).collect();
    let mut f: Vec<f64> = windows.iter().map(|w| w.2).collect();
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // rendered_fps_low: the slowest tenth of the run's 10-second windows (its heavy parts), next to the run's average
    let mut rec = json!({ "seconds": secs, "display_hz": hz, "rendered_fps": rendered_fps, "rendered_fps_low": if f.is_empty() { rendered_fps } else { pct(&mut f, 0.1) }, "streamed_fps": streamed_fps,
        "headset_repeated_typ": pct(&mut c, 0.5), "headset_repeated_p90": pct(&mut c, 0.9), "host_repeats_typ": pct(&mut h, 0.5),
        "skipped": skipped, "windows": windows.len(), "updated": unix });
    let session = {
        let mut ses = rec.clone();
        ses["start"] = json!(unix.saturating_sub(secs as u64));
        ses["headset"] = json!(headset);
        ses["level"] = json!(level);
        ses["net"] = run.net_summary();
        ses["gpu"] = json!({ "name": gpu["name"], "driver": gpu["driver"] });
        if let Some(l) = logs::last_run_log() { ses["log"] = json!(l); }   // the run's own log, relative to the logs folder (1.3.10)
        ses["pipeline"] = pipeline.clone();   // the frame pipeline strip of the Game statistics app (docs/FOV_PIPELINE_OPTIM.md S8)
        ses
    };
    // a run too short to keep still reports its numbers (the streamer's tiles show the last session), flagged recorded:false; the file is not touched
    if recorded {
        let runs = record(args.config_dir.as_path(), exe, headset, level, rec.clone(), session, run.meta.as_ref());
        logs::general("INFO", &format!("game run recorded: {exe} on {headset} at {level}, {secs:.0} s, {rendered_fps:.1} fps rendered (slowest tenth {:.1}), {streamed_fps:.1} streamed, headset repeated {:.1} % typical / {:.1} % worst (run {runs})",
            rec["rendered_fps_low"].as_f64().unwrap_or(0.0), rec["headset_repeated_typ"].as_f64().unwrap_or(0.0) * 100.0, rec["headset_repeated_p90"].as_f64().unwrap_or(0.0) * 100.0));
    }
    rec["recorded"] = json!(recorded);
    rec["pipeline"] = pipeline;
    rec["net"] = run.net_summary();
    rec["exe"] = json!(exe);
    rec["headset"] = json!(headset);
    rec["level"] = json!(level);
    event(origin, "game_run", rec);
}

/// A game as the main loop follows it from its start to its end: the counters at its start.
pub(crate) struct GameRun {
    pub(crate) exe: String,
    pub(crate) start: Instant,
    pub(crate) frames0: usize,
    pub(crate) submitted0: u32,
    /// frame generation counters at the start: boundaries skipped for want of a tracking sample, outputs (synthetic + rendered)
    pub(crate) skips0: u64,
    pub(crate) outputs0: u64,
    /// the same baselines for the run record (games.json), restarted when the level changes during the run: a record belongs to one level
    pub(crate) seg_start: Instant,
    pub(crate) seg_frames0: usize,
    pub(crate) seg_submitted0: u32,
    pub(crate) seg_skips0: u64,
    pub(crate) seg_outputs0: u64,
    /// the frame ledger at the segment's start: the run record carries its change (docs/PLAN_VR_GUARD.md 10.1)
    pub(crate) seg_ledger0: crate::pipeline::Ledger,
}

/// The frame ledger now (all zero without a pipeline).
pub(crate) fn ledger_now(p: &Option<Arc<Pipeline>>) -> crate::pipeline::Ledger {
    p.as_ref().map(|p| p.ledger()).unwrap_or_default()
}

/// The run record's pipeline facts with the ledger's change since `start` under `ledger`.
pub(crate) fn with_ledger(mut facts: serde_json::Value, p: &Option<Arc<Pipeline>>, start: &crate::pipeline::Ledger) -> serde_json::Value {
    if let (Some(p), true) = (p, facts.is_object()) {
        facts["ledger"] = p.ledger().since(start);
    }
    facts
}

/// (boundaries skipped for want of a tracking sample, outputs) so far, for the game summaries
pub(crate) fn fg_counts(p: &Option<Arc<Pipeline>>) -> (u64, u64) {
    p.as_ref().map(|p| (p.fg_no_sample.load(Ordering::Relaxed), p.fg_synths.load(Ordering::Relaxed) + p.fg_reals.load(Ordering::Relaxed))).unwrap_or((0, 0))
}

/// (the host's repeats, outputs) so far: the run record's host repeat share
pub(crate) fn fg_repeats(pipeline: &Option<Arc<Pipeline>>) -> (u64, u64) {
    pipeline.as_ref().map(|p| (p.fg_repeats.load(Ordering::Relaxed), p.fg_synths.load(Ordering::Relaxed) + p.fg_reals.load(Ordering::Relaxed))).unwrap_or((0, 0))
}

/// The share of the game's boundaries that were skipped for want of a tracking sample, as the end of its summary line (empty without generation).
fn skipped_text(g: &GameRun, p: &Option<Arc<Pipeline>>) -> String {
    let (s, o) = fg_counts(p);
    let (s, o) = (s.wrapping_sub(g.skips0), o.wrapping_sub(g.outputs0));
    if s + o > 0 { format!(", {s} boundaries skipped for want of a tracking sample ({:.1} %)", 100.0 * s as f64 / (s + o) as f64) } else { String::new() }
}

/// Frames the game submitted so far (the shim's count; 0 without a shim).
pub(crate) fn shim_submitted(ipc: *mut std::ffi::c_void) -> u32 {
    let (mut m, mut a, mut b) = (0u32, 0u32, 0u32);
    if !ipc.is_null() {
        unsafe { nvh::nvh_ipc_shim_stats(ipc, &mut m, &mut a, &mut b) };
    }
    a.wrapping_add(b)
}

/// The game's run is over: it exited, a game took the headset from the desktop mirror, or (`host_stopping`) the host stops while it still runs
/// (AirFrameXR.exe closed mid-game). Its summary goes to the general log and closes its run log; the `game_ended` event carries the VR guard's findings.
pub(crate) fn log_ended(origin: Instant, g: &GameRun, shared: &Shared, pipeline: &Option<Arc<Pipeline>>, ipc: *mut std::ffi::c_void, host_stopping: bool) {
    let secs = g.start.elapsed().as_secs_f64();
    let frames = shared.frames_sent.load(Ordering::Relaxed) - g.frames0;
    let submitted = shim_submitted(ipc).wrapping_sub(g.submitted0);
    let ended = format!(
        "game ended: {} after {}m{:02}s, {} frames rendered ({:.1} fps), {} streamed ({:.1} fps){}{}",
        g.exe, secs as u64 / 60, secs as u64 % 60, submitted, submitted as f64 / secs.max(1e-3), frames, frames as f64 / secs.max(1e-3), skipped_text(g, pipeline),
        if host_stopping { " (streamer stopping)" } else { "" });
    logs::general("INFO", &ended);
    // the order the two call sites had before they shared this function: the run log is closed before the VR guard looks when the game ends,
    // after its event when the host stops (so only then does the guard's warning reach the run log too)
    if !host_stopping {
        logs::game_end(&ended);
    }
    let vr_guard = vr_guard_findings(ipc, &g.exe);
    event(origin, "game_ended", if host_stopping {
        json!({ "exe": g.exe, "seconds": secs, "frames_rendered": submitted, "frames_streamed": frames, "host_stopping": true, "vr_guard": vr_guard })
    } else {
        json!({ "exe": g.exe, "seconds": secs, "frames_rendered": submitted, "frames_streamed": frames, "vr_guard": vr_guard })
    });
    if host_stopping {
        logs::game_end(&ended);
    }
}
