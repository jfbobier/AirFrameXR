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
//! The host installs the logger behind server_core (ALVR) for its text lines, and a hook for its typed records (`alvr_record`): the
//! client statistics events (`StatisticsSummary` every 500 ms, `GraphStatistics` per frame: total / encode / network / decode latency,
//! packets lost, client fps) are aggregated in client_stats.rs for the status lines and the network benchmark, the headset's raw
//! per-frame report feeds the phase lock. None of that depends on the log level.
use crate::client_stats;
use alvr_common::{log, parking_lot::Mutex};
use alvr_events::{EventType, Record};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};

struct State {
    logs_dir: Option<PathBuf>,
    debug_dir: Option<PathBuf>,
    alvr: Option<fs::File>,
    alvr_default: Option<PathBuf>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State { logs_dir: None, debug_dir: None, alvr: None, alvr_default: None }))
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
    alvr_events::set_record_hook(alvr_record);   // the core's typed records (statistics, capabilities): not through the log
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

/// Waits until the queued lines are on disk (exit, panic), and the queued rows of the debug session's files with them (`trace.rs`; at exit
/// `process::exit` runs no destructor, and until 2.0.1 the CSVs' last rows were lost: logging review, 2026-12-10).
pub fn flush() {
    if let Some(s) = logsink::global() {
        s.flush();
    }
    crate::trace::flush();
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
    if !on {
        *SESSION_DIR.write().unwrap_or_else(|e| e.into_inner()) = None;   // first: no producer queues a row after this
        crate::trace::flush();                                             // (before the state lock: the writer logs through it)
    }
    let mut s = state().lock();
    if !on {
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
    s.alvr = open_append(&dir.join("alvr.log"));
    *SESSION_DIR.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(dir.clone()));
    Some(dir)
}

/// The debug session's folder while the session is on. Its own lock, read at every row of every per-frame file: never held across a
/// write (until 2.0.4 the question took the logging state's lock, which the event file was written under).
static SESSION_DIR: RwLock<Option<Arc<PathBuf>>> = RwLock::new(None);
fn session_dir() -> Option<Arc<PathBuf>> {
    SESSION_DIR.read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn debug_dir() -> Option<PathBuf> {
    session_dir().map(|d| (*d).clone())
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

/// This host run's id: a random 64-bit number as 16 hex digits, made once. It is in the first events (`host_start`, `listening`) and in
/// every `clock` line, so the logs, the event stream and the CSVs of one run can be told from another's and joined.
pub fn run_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        // std's hash maps are keyed with random numbers from the system: one of them, mixed with the time and the process id
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u32(std::process::id());
        format!("{:016x}", h.finish())
    })
}

/// The local clock's offset from UTC in minutes, from a local wall-clock reading and the UTC time (unix seconds) of the same moment
/// (rounded to a quarter of an hour: the two readings are a few microseconds apart).
fn utc_offset_minutes(local: &logsink::Stamp, unix_s: f64) -> i32 {
    // days from 1970-01-01 to the local date (Hinnant's days_from_civil)
    let (y, m, d) = (local.y as i64 - if local.mo <= 2 { 1 } else { 0 }, local.mo as i64, local.d as i64);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    let local_s = days * 86400 + local.h as i64 * 3600 + local.mi as i64 * 60 + local.s as i64;
    (((local_s as f64 + local.ms as f64 / 1000.0 - unix_s) / 900.0).round() * 15.0) as i32
}

/// "+01:00" / "-05:30"
fn offset_text(minutes: i32) -> String {
    format!("{}{:02}:{:02}", if minutes < 0 { '-' } else { '+' }, minutes.abs() / 60, minutes.abs() % 60)
}

/// The clocks of one moment, for putting the logs (local time), the events (`t_ms` from the host's start, `unix_s`) and the CSVs (QPC
/// seconds, the shim's and VDXR's clock) on one timeline: a line in the general log (and the running game's log) and a `clock` event,
/// at the start (in shim mode right after `set_clock`) and at every game start. `why`: "start" | "game_started".
pub fn clock_line(origin: std::time::Instant, why: &str) {
    let local = logsink::Stamp::now();
    let unix_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let (qpc_s, offset) = (unsafe { crate::nvh::nvh_qpc_seconds() }, utc_offset_minutes(&local, unix_s));
    log_line_both(Level::Info, "host", format!("clock: local {} {}, unix {unix_s:.3} s, qpc {qpc_s:.6} s, run {}", local.full(), offset_text(offset), run_id()));
    crate::events::event(origin, "clock", serde_json::json!({ "why": why, "local": local.full(), "utc_offset_min": offset, "unix_s": unix_s, "qpc_s": qpc_s,
        "run_id": run_id() }));
}

/// Whether `csv` writes anything (a debug session is open): per-frame callers check it before formatting a row.
#[cfg(feature = "telemetry")]
pub fn csv_on() -> bool {
    session_dir().is_some()
}

/// Per-frame CSV files in the debug session folder (debug mode only): `name` is created at its first row with `header`. The row is queued
/// for the trace writer (`trace.rs`): the caller, a thread of the frame path, writes nothing and waits for nothing.
#[cfg(feature = "telemetry")]
pub fn csv(name: &str, header: &'static str, row: &str) {
    if let Some(dir) = session_dir() {
        crate::trace::row(Arc::new(dir.join(name)), header, row.to_string());
    }
}

/// A host event (already a JSON line) into the debug session's `host_events.jsonl` (queued for the trace writer: the thread that raises
/// an event does not write it).
pub fn event_line(line: &str) {
    if let Some(dir) = session_dir() {
        crate::trace::row(Arc::new(dir.join("host_events.jsonl")), "", line.to_string());
    }
}

/// A line in the debug session folder's file `name` (e.g. gpu.csv), if debug is on.
pub fn debug_file_line(name: &str, line: &str) {
    if let Some(dir) = session_dir() {
        crate::trace::row(Arc::new(dir.join(name)), "", line.to_string());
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
        // The headset's own display-tick counts arrive as one of its log messages (text on the wire): taken out here.
        if let Some(t) = client_stats::parse_ticks(&msg) {
            client_stats::ticks(&t);   // (not an error: the client sends it at error level so it is forwarded)
            return;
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

/// server_core's typed records (alvr_events::Record), on the core's threads: the headset's capabilities at the handshake, its raw report
/// for every frame it displayed (the phase lock's input, `client_frames.csv`), and ALVR's events (the statistics the windows are made of).
/// Until the refactor these were JSON text in the core's `info!` lines, parsed back by the logger above.
fn alvr_record(record: Record) {
    match record {
        // what the headset advertised at the handshake: the configure wizard's `client_capabilities` event
        Record::ClientCapabilities(caps) => {
            let Ok(inner) = serde_json::to_string(caps) else { return };
            if let (Ok(v), Some(o)) = (serde_json::from_str::<Value>(&inner), crate::events::origin()) {
                write_alvr("CAPS", &inner);
                log_line(Level::Verbose, "alvr", format!("client capabilities {inner}"));
                *CLIENT_REFRESH_RATES.lock().unwrap() = v["supported_refresh_rates"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
                let rates = CLIENT_REFRESH_RATES.lock().unwrap().iter().map(|r| format!("{r:.0}")).collect::<Vec<_>>().join(" / ");
                general("INFO", &format!("headset refresh rates: {}", if rates.is_empty() { "none declared".to_string() } else { rates + " Hz" }));
                crate::events::event(o, "client_capabilities", v);
            }
        }
        // one CSV row per frame the headset displayed, keyed by the frame's timestamp so it joins with host_frames.csv
        Record::ClientFrameStatistics(c) => {
            let ms = |d: std::time::Duration| d.as_micros() as f64 / 1000.0;
            crate::phase::observe(ms(c.video_decoder_queue));   // the phase lock's only input: how long the decoded frame waited for the headset's render tick
            #[cfg(feature = "telemetry")]
            if csv_on() {
                csv("client_frames.csv",
                    "t_recv,ts_ns,frame_interval_ms,decode_ms,decoder_queue_ms,client_comp_ms,vsync_queue_ms,total_ms",
                    &format!("{:.6},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3}", qpc_now(), c.target_timestamp.as_nanos() as u64, ms(c.frame_interval),
                        ms(c.video_decode), ms(c.video_decoder_queue), ms(c.rendering), ms(c.vsync_queue), ms(c.total_pipeline_latency)));
            }
        }
        Record::Event(EventType::GraphStatistics(g)) => {
            client_stats::graph(g); // per frame: aggregated for the windows
            // and one CSV row per frame the headset reported (debug mode): the client side of the timeline
            #[cfg(feature = "telemetry")]
            if csv_on() {
                csv("client_graph.csv",
                    "t_recv,total_ms,game_ms,server_comp_ms,encode_ms,network_ms,decode_ms,decoder_queue_ms,client_comp_ms,vsync_queue_ms,client_fps,server_fps,bitrate_mbps",
                    &format!("{:.6},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.3},{:.1},{:.1},{:.1}", qpc_now(),
                        g.total_pipeline_latency_s * 1000.0, g.game_time_s * 1000.0, g.server_compositor_s * 1000.0, g.encoder_s * 1000.0,
                        g.network_s * 1000.0, g.decoder_s * 1000.0, g.decoder_queue_s * 1000.0, g.client_compositor_s * 1000.0,
                        g.vsync_queue_s as f64 * 1000.0, g.client_fps, g.server_fps, g.bitrate_bps / 1e6));
            }
        }
        Record::Event(EventType::StatisticsSummary(sum)) => {
            client_stats::summary(sum);
            write_alvr("STATS", &serde_json::to_string(sum).unwrap_or_default());
        }
        Record::Event(EventType::Tracking(_)) | Record::Event(EventType::Buttons(_)) => {} // only when ALVR's raw-event logging is on: too much
        Record::Event(e) => write_alvr("EVENT", &serde_json::to_string(e).unwrap_or_default()),
    }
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_utc_offset_comes_from_the_local_and_the_utc_reading() {
        // 2026-12-02 18:25:04 UTC is unix 1796235904
        let at = |h: u8, mi: u8, d: u8| logsink::Stamp { y: 2026, mo: 12, d, h, mi, s: 4, ms: 250 };
        assert_eq!(utc_offset_minutes(&at(18, 25, 2), 1796235904.25), 0);
        assert_eq!(utc_offset_minutes(&at(19, 25, 2), 1796235904.2501), 60);           // Paris in winter, the readings 0.1 ms apart
        assert_eq!(utc_offset_minutes(&at(13, 25, 2), 1796235904.25), -300);           // New York
        assert_eq!(utc_offset_minutes(&at(23, 55, 2), 1796235904.25), 330);            // India
        assert_eq!(utc_offset_minutes(&at(4, 25, 3), 1796235904.25), 600);             // the next day already (Sydney, +10)
        assert_eq!((offset_text(60), offset_text(-300), offset_text(330), offset_text(0)), ("+01:00".into(), "-05:00".into(), "+05:30".into(), "+00:00".into()));
        // a leap day and a year's first day
        assert_eq!(utc_offset_minutes(&logsink::Stamp { y: 2028, mo: 2, d: 29, h: 12, mi: 0, s: 0, ms: 0 }, 1835438400.0), 0);
        assert_eq!(utc_offset_minutes(&logsink::Stamp { y: 2027, mo: 1, d: 1, h: 0, mi: 0, s: 0, ms: 0 }, 1798761600.0), 0);
    }

    #[test]
    fn the_run_id_is_sixteen_hex_digits_and_stays() {
        let id = run_id();
        assert!(id.len() == 16 && id.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
        assert_eq!(id, run_id());
    }
}
