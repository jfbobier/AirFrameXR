//! AirFrameXR logging (design and status: docs/ARCHITECTURE.md, "Logging"). The files are owned by the writer thread of `logsink.rs`;
//! this module is the host's API to it.
//!
//! * `logs/AirFrameXR.log`: one line per fact that matters later (start/stop, headset connect, negotiated stream, game start/end,
//!   warnings and errors), ALVR's own warnings, errors and info lines as `[alvr]`. Small. Verbosity: `log_level` (info by default).
//! * `logs/games/<exe>/<yyyymmdd-hhmmss>.log`: one file per game run, its timeline lines (frame generation perf, memory, and at verbose
//!   the phase lock).
//! * Debug session (debug level only): `logs/debug/<yyyymmdd-hhmmss>/` per host run: `host_events.jsonl`, `alvr.log` (the raw ALVR
//!   stream: events, `[STATS]`, `[CAPS]`), `gpu.csv` (NVML, 1 Hz), the CSVs and one `shim_<exe>_<pid>.log` per game.
//!
//! The host installs the logger behind server_core (ALVR): its client statistics events (`StatisticsSummary` every second,
//! `GraphStatistics` per frame: total / encode / network / decode latency, packets lost, client fps) are captured here and aggregated
//! in client_stats.rs for the status lines and the network benchmark.
use crate::client_stats;
use alvr_common::{log, parking_lot::Mutex};
use alvr_events::EventType;
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

struct State {
    logs_dir: Option<PathBuf>,
    debug_dir: Option<PathBuf>,
    events: Option<fs::File>,
    alvr: Option<fs::File>,
    alvr_default: Option<PathBuf>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State { logs_dir: None, debug_dir: None, events: None, alvr: None, alvr_default: None }))
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    dow: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}
#[cfg(windows)]
extern "system" {
    fn GetLocalTime(t: *mut SystemTime);
}

/// Local time "yyyy-mm-dd hh:mm:ss.mmm" (date = false: "hh:mm:ss.mmm"; compact = true: "yyyymmdd-hhmmss").
pub fn local_time(date: bool, compact: bool) -> String {
    #[cfg(windows)]
    {
        let mut t = SystemTime::default();
        unsafe { GetLocalTime(&mut t) };
        if compact {
            format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
        } else if date {
            format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", t.year, t.month, t.day, t.hour, t.minute, t.second, t.ms)
        } else {
            format!("{:02}:{:02}:{:02}.{:03}", t.hour, t.minute, t.second, t.ms)
        }
    }
    #[cfg(not(windows))]
    {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = (date, compact);
        format!("{s}")
    }
}

fn open_append(path: &Path) -> Option<fs::File> {
    fs::OpenOptions::new().create(true).append(true).open(path).ok()
}

/// `logs_dir`: the install's `logs/` (None in harness runs: no general log). `alvr_default`: where server_core's log goes when
/// debug is off (the harness reads `<config>/session_log.txt`). `level`: the verbosity of `AirFrameXR.log` (debug on = Debug).
pub fn init(logs_dir: Option<&Path>, alvr_default: Option<&Path>, debug: bool, level: Level) {
    BASE_LEVEL.store(level as u8, std::sync::atomic::Ordering::Relaxed);
    {
        let mut s = state().lock();
        if let Some(d) = logs_dir {
            fs::create_dir_all(d).ok();
            s.logs_dir = Some(d.to_path_buf());
            // one writer thread owns AirFrameXR.log and the per-game logs (logsink.rs); callers only queue lines
            logsink::install(logsink::Sink::start(logsink::Config::new(d), if debug { Level::Debug } else { level }));
        }
        s.alvr_default = alvr_default.map(Path::to_path_buf);
        // with an install the raw ALVR stream exists only in the debug session folder; without one (harness runs) it is the session log file
        s.alvr = if logs_dir.is_none() { alvr_default.and_then(|p| fs::File::create(p).ok()) } else { None };
    }
    if debug {
        set_debug(true);
    }
    log::set_boxed_logger(Box::new(AlvrLogger)).ok();
    log::set_max_level(log::LevelFilter::Info);
    alvr_common::set_panic_hook();
    // the panic hook above logs through `log`: wait for the writer before the process dies
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        prev(i);
        flush();
    }));
}

pub use crate::logsink::Level;
use crate::logsink::{self, Dest};

/// The verbosity chosen at start (airframexr.json `log_level`, `--log-level`); debug on raises it to Debug, off returns to this.
static BASE_LEVEL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(Level::Info as u8);

fn base_level() -> Level {
    match BASE_LEVEL.load(std::sync::atomic::Ordering::Relaxed) {
        0 => Level::Error,
        1 => Level::Warn,
        2 => Level::Info,
        3 => Level::Verbose,
        _ => Level::Debug,
    }
}

/// Sets the verbosity of `AirFrameXR.log` live (stdin `log_level <error|warn|info|verbose|debug>`).
pub fn set_level(l: Level) {
    BASE_LEVEL.store(l as u8, std::sync::atomic::Ordering::Relaxed);
    if let Some(s) = logsink::global() {
        s.set_level(if debug_dir().is_some() { Level::Debug } else { l });
    }
}

pub fn level() -> Level {
    logsink::global().map(|s| s.level()).unwrap_or(Level::Info)
}

/// Waits until the queued lines are on disk (exit, panic).
pub fn flush() {
    if let Some(s) = logsink::global() {
        s.flush();
    }
}

/// A line of `component` in `AirFrameXR.log`.
pub fn log_line(level: Level, component: &'static str, msg: String) {
    if let Some(s) = logsink::global() {
        s.log(level, component, msg, Dest::Main);
    }
}

/// A line in the main log and, while a game runs, in its run log too.
pub fn log_line_both(level: Level, component: &'static str, msg: String) {
    if let Some(s) = logsink::global() {
        s.log(level, component, msg, Dest::Both);
    }
}

/// One line in the general log, from the host: "time LEVEL [host] message". `level` is "INFO", "WARN", "ERROR" or "DEBUG" (shown in debug mode only).
pub fn general(level: &str, msg: &str) {
    let l = match level {
        "ERROR" => Level::Error,
        "WARN" => Level::Warn,
        "DEBUG" => Level::Debug,
        _ => Level::Info,
    };
    log_line(l, "host", msg.to_string());
}

/// A line the shim logged inside a game (read from its ring buffer by main.rs): kept with the time the shim stamped it.
pub fn shim_line(level: u32, comp: &str, stamp: &str, text: &str) {
    if let Some(s) = logsink::global() {
        let l = match level {
            0 => Level::Error,
            1 => Level::Warn,
            2 => Level::Info,
            3 => Level::Verbose,
            _ => Level::Debug,
        };
        let at = logsink::Stamp::parse(stamp).unwrap_or_else(logsink::Stamp::now);
        s.log_at(at, l, comp.to_string(), text, Dest::Both);
    }
}

/// A timeline line of the running game (frame generation perf, memory, GPU): in the game's log only, nothing when no game runs.
/// `level` Verbose for the detail that is only wanted when looking for something (phase lock, tracking samples).
pub fn run_line(level: Level, component: &'static str, msg: String) {
    if let Some(s) = logsink::global() {
        s.log(level, component, msg, Dest::RunOnly);
    }
}

/// The run log of the last game that started, relative to the logs folder (`games/<exe>/<yyyymmdd-hhmmss>.log`): what a run record (games.json) points at.
static LAST_RUN_LOG: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn last_run_log() -> Option<String> {
    LAST_RUN_LOG.lock().ok().and_then(|g| g.clone())
}

pub fn forget_run_log() {
    if let Ok(mut g) = LAST_RUN_LOG.lock() {
        *g = None;
    }
}

/// A game started: its detail lines go to `logs/games/<exe>/<time>.log`. Returns that file.
pub fn game_start(exe: &str) -> Option<PathBuf> {
    let p = logsink::global()?.game_start(exe);
    if let (Some(dir), Some(file)) = (p.parent().and_then(|d| d.file_name()), p.file_name()) {
        if let Ok(mut g) = LAST_RUN_LOG.lock() {
            *g = Some(format!("games/{}/{}", dir.to_string_lossy(), file.to_string_lossy()));
        }
    }
    Some(p)
}

pub fn game_end(summary: &str) {
    if let Some(s) = logsink::global() {
        s.game_end(summary);
    }
}

/// Turns the debug session on (creates `logs/debug/<time>/` the first time) or off. Returns the session folder when on.
pub fn set_debug(on: bool) -> Option<PathBuf> {
    if let Some(g) = logsink::global() {
        g.set_level(if on { Level::Debug } else { base_level() });
    }
    let mut s = state().lock();
    if !on {
        s.events = None;
        s.alvr = if s.logs_dir.is_none() { s.alvr_default.as_ref().and_then(|p| open_append(p)) } else { None };
        return None;
    }
    if s.debug_dir.is_none() {
        let base = s.logs_dir.clone().or_else(|| s.alvr_default.as_ref().and_then(|p| p.parent().map(|d| d.join("logs"))))?;
        let dir = base.join("debug").join(local_time(true, true));
        fs::create_dir_all(&dir).ok()?;
        s.debug_dir = Some(dir);
    }
    let dir = s.debug_dir.clone()?;
    s.events = open_append(&dir.join("host_events.jsonl"));
    s.alvr = open_append(&dir.join("alvr.log"));
    Some(dir)
}

pub fn debug_dir() -> Option<PathBuf> {
    let s = state().lock();
    s.events.as_ref().and(s.debug_dir.clone())
}

/// The shim's clock (QPC seconds, what the shim and VDXR log) for host-side timestamps: set once from main with a paired
/// (Instant, qpc) reading, then derived from Instant.
static CLOCK: std::sync::OnceLock<(std::time::Instant, f64)> = std::sync::OnceLock::new();
pub fn set_clock(instant: std::time::Instant, qpc_s: f64) {
    let _ = CLOCK.set((instant, qpc_s));
}
pub fn qpc_now() -> f64 {
    match CLOCK.get() {
        Some((i, q)) => q + i.elapsed().as_secs_f64(),
        None => 0.0,
    }
}
#[cfg_attr(not(feature = "telemetry"), allow(dead_code))]   // the telemetry build's per-frame rows and the sim rig
pub fn qpc_at(instant: std::time::Instant) -> f64 {
    match CLOCK.get() {
        Some((i, q)) => q + instant.saturating_duration_since(*i).as_secs_f64() - i.saturating_duration_since(instant).as_secs_f64(),
        None => 0.0,
    }
}

/// Whether `csv` writes anything (a debug session is open): per-frame callers check it before formatting a row.
pub fn csv_on() -> bool {
    debug_dir().is_some()
}

/// Per-frame CSV files in the debug session folder (debug mode only): `name` is created on first use with `header`.
static CSVS: std::sync::Mutex<Vec<(String, std::io::BufWriter<fs::File>, u32)>> = std::sync::Mutex::new(Vec::new());
pub fn csv(name: &str, header: &str, row: &str) {
    use std::io::Write;
    let Some(dir) = debug_dir() else { return };
    let Ok(mut files) = CSVS.lock() else { return };
    if !files.iter().any(|(n, _, _)| n == name) {
        let Ok(f) = fs::File::create(dir.join(name)) else { return };
        let mut w = std::io::BufWriter::new(f);
        let _ = writeln!(w, "{header}");
        files.push((name.to_string(), w, 0));
    }
    if let Some((_, w, rows)) = files.iter_mut().find(|(n, _, _)| n == name) {
        let _ = writeln!(w, "{row}");
        *rows += 1;
        if *rows % 90 == 0 || name == "sched.csv" {
            let _ = w.flush(); // a crash loses at most a second
        }
    }
}

/// A host event (already a JSON line) into the debug session's `host_events.jsonl`.
pub fn event_line(line: &str) {
    let mut s = state().lock();
    if let Some(f) = s.events.as_mut() {
        writeln!(f, "{line}").ok();
    }
}

/// A line in the debug session folder's file `name` (e.g. gpu.csv), if debug is on.
pub fn debug_file_line(name: &str, line: &str) {
    let dir = debug_dir();
    if let Some(d) = dir {
        if let Some(mut f) = open_append(&d.join(name)) {
            writeln!(f, "{line}").ok();
        }
    }
}

// ---- server_core's logger ---------------------------------------------------------------------------------------------------

struct AlvrLogger;

impl log::Log for AlvrLogger {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        meta.level() <= log::Level::Info && !meta.target().starts_with("mdns_sd")
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let msg = format!("{}", record.args());
        // The headset's raw per-frame report (patched into server_core's report_statistics: tools/patches/client-stats-log.patch):
        // one CSV row per frame the headset displayed, keyed by the frame's timestamp so it joins with host_frames.csv.
        // What the headset advertised at the handshake (tools/patches/client-caps-log.patch): the configure wizard's `client_capabilities` event.
        if let Some(inner) = msg.strip_prefix("{\"va_client_caps\":").and_then(|s| s.strip_suffix('}')) {
            if let (Ok(v), Some(o)) = (serde_json::from_str::<Value>(inner), crate::events::origin()) {
                write_alvr("CAPS", inner);
                log_line(Level::Verbose, "alvr", format!("client capabilities {inner}"));
                *CLIENT_REFRESH_RATES.lock().unwrap() = v["supported_refresh_rates"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
                let rates = CLIENT_REFRESH_RATES.lock().unwrap().iter().map(|r| format!("{r:.0}")).collect::<Vec<_>>().join(" / ");
                general("INFO", &format!("headset refresh rates: {}", if rates.is_empty() { "none declared".to_string() } else { rates + " Hz" }));
                crate::events::event(o, "client_capabilities", v);
            }
            return;
        }
        if let Some(inner) = msg.strip_prefix("{\"va_client_stats\":").and_then(|s| s.strip_suffix('}')) {
            if let Ok(v) = serde_json::from_str::<Value>(inner) {
                let ms = |k: &str| v[k].as_f64().unwrap_or(0.0) / 1000.0;
                crate::phase::observe(ms("decoder_queue_us"));   // the phase lock's only input: how long the decoded frame waited for the headset's render tick
                if csv_on() {
                    csv("client_frames.csv",
                        "t_recv,ts_ns,frame_interval_ms,decode_ms,decoder_queue_ms,client_comp_ms,vsync_queue_ms,total_ms",
                        &format!("{:.6},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3}", qpc_now(), v["ts"].as_u64().unwrap_or(0), ms("frame_interval_us"),
                            ms("decode_us"), ms("decoder_queue_us"), ms("rendering_us"), ms("vsync_queue_us"), ms("total_us")));
                }
            }
            return;
        }
        if let Some(t) = client_stats::parse_ticks(&msg) {
            client_stats::ticks(&t);   // the headset's own display-tick counts (not an error: the client sends it at error level so it is forwarded)
            return;
        }
        if msg.starts_with('{') && msg.ends_with('}') {
            match serde_json::from_str::<EventType>(&msg) {
                Ok(EventType::GraphStatistics(g)) => {
                    client_stats::graph(&g); // per frame: aggregated for the windows
                    // and one CSV row per frame the headset reported (debug mode): the client side of the timeline
                    if csv_on() {
                        csv("client_graph.csv",
                            "t_recv,total_ms,game_ms,server_comp_ms,encode_ms,network_ms,decode_ms,decoder_queue_ms,client_comp_ms,vsync_queue_ms,client_fps,server_fps,bitrate_mbps",
                            &format!("{:.6},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.3},{:.1},{:.1},{:.1}", qpc_now(),
                                g.total_pipeline_latency_s * 1000.0, g.game_time_s * 1000.0, g.server_compositor_s * 1000.0, g.encoder_s * 1000.0,
                                g.network_s * 1000.0, g.decoder_s * 1000.0, g.decoder_queue_s * 1000.0, g.client_compositor_s * 1000.0,
                                g.vsync_queue_s as f64 * 1000.0, g.client_fps, g.server_fps, g.bitrate_bps / 1e6));
                    }
                    return;
                }
                Ok(EventType::StatisticsSummary(sum)) => {
                    client_stats::summary(&sum);
                    write_alvr("STATS", &serde_json::to_string(&sum).unwrap_or_default());
                    return;
                }
                Ok(EventType::Tracking(_)) | Ok(EventType::Buttons(_)) => return, // only when ALVR's raw-event logging is on: too much
                Ok(e) => {
                    write_alvr("EVENT", &serde_json::to_string(&e).unwrap_or_default());
                    return;
                }
                Err(_) => {}
            }
        }
        // server_core logs this for every input sample of a button it has no mapping for (~400 lines/s from the AVP client):
        // keep the first line per button name
        if let Some(name) = msg.strip_prefix("Received button not mapped: ") {
            static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
            let mut seen = SEEN.lock();
            if seen.iter().any(|n| n == name) {
                return;
            }
            seen.push(name.to_string());
        }
        // server_core's own text lines: the unified log (the raw stream stays in the debug folder's alvr.log)
        let (level, lvl) = match record.level() {
            log::Level::Error => ("ERROR", Level::Error),
            log::Level::Warn => ("WARN", Level::Warn),
            log::Level::Info => ("INFO", Level::Info),
            _ => ("DEBUG", Level::Debug),
        };
        write_alvr(level, &msg);
        log_line(lvl, "alvr", msg);
    }

    fn flush(&self) {}
}

fn write_alvr(kind: &str, msg: &str) {
    let mut s = state().lock();
    if let Some(f) = s.alvr.as_mut() {
        writeln!(f, "{} [{kind}] {msg}", local_time(false, false)).ok();
    }
}

/// The refresh rates the headset declared at the handshake (ALVR's client capabilities): the display rates it can actually run.
static CLIENT_REFRESH_RATES: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());

/// the headset's declared refresh rates (Hz), empty until the handshake has been seen
pub fn client_refresh_rates() -> Vec<f64> {
    CLIENT_REFRESH_RATES.lock().unwrap().clone()
}

