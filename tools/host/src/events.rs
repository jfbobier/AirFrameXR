//! The host's events: one JSON line per event on stdout (the streamer window and the lab read them) and in the debug session's
//! `host_events.jsonl`, stamped from the host's start; and the ways the host exits once the queued events are out.
use crate::logs;
use serde_json::json;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

pub(crate) fn set_origin(o: Instant) {
    let _ = ORIGIN.set(o);
}

/// the host's start time (the origin of every event's t_ms)
pub(crate) fn origin() -> Option<Instant> {
    ORIGIN.get().copied()
}

pub(crate) fn event(origin: Instant, name: &str, extra: serde_json::Value) {
    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let line = json!({ "t_ms": origin.elapsed().as_secs_f64() * 1000.0, "unix_s": wall, "event": name, "data": extra }).to_string();
    send_event_line(line.clone());
    logs::event_line(&line);
}

// ---- stdout events never block the host ------------------------------------------------------------------------------------
// The streamer window reads the host's stdout through a pipe. A println! into a full pipe blocks the calling thread until the reader drains it, and a reader that
// stops (a modal dialog, a busy UI thread) froze the whole host for as long: lab 2026-10-22 (harness/stability gui_pipe_stall_30s), a 30 s reader stall stopped the
// stream for 27 s, the main loop, the watchdog and the pipeline all waiting on stdout. Events now go through a bounded queue to one writer thread, which alone waits
// for the reader; past `EVENT_QUEUE` queued lines an event is dropped (counted, logged when the reader is back) rather than the host blocked.
const EVENT_QUEUE: usize = 4096;
static EVENT_TX: std::sync::OnceLock<std::sync::mpsc::SyncSender<String>> = std::sync::OnceLock::new();
static EVENTS_DROPPED: AtomicU64 = AtomicU64::new(0);
static EVENTS_QUEUED: AtomicUsize = AtomicUsize::new(0);

fn send_event_line(line: String) {
    let tx = EVENT_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<String>(EVENT_QUEUE);
        std::thread::Builder::new().name("stdout-events".into()).spawn(move || {
            use std::io::Write;
            for line in rx {
                {
                    let out = std::io::stdout();
                    let mut out = out.lock();
                    let _ = writeln!(out, "{line}"); // blocks here, and only here, while the reader is stalled
                    let _ = out.flush();
                }
                EVENTS_QUEUED.fetch_sub(1, Ordering::Relaxed);
                let dropped = EVENTS_DROPPED.swap(0, Ordering::Relaxed);
                if dropped > 0 {
                    logs::general("WARN", &format!("the host's stdout reader stalled: {dropped} events were dropped"));
                }
            }
        }).ok();
        tx
    });
    EVENTS_QUEUED.fetch_add(1, Ordering::Relaxed);
    if tx.try_send(line).is_err() {
        EVENTS_QUEUED.fetch_sub(1, Ordering::Relaxed);
        EVENTS_DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Waits (at most 2 s) until the writer thread has written everything queued: before the host exits and before lines printed directly.
pub(crate) fn flush_events() {
    let t0 = Instant::now();
    while EVENTS_QUEUED.load(Ordering::Relaxed) > 0 && t0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `std::process::exit` after the queued events are out and the queued log lines are on disk.
pub(crate) fn exit_now(code: i32) -> ! {
    flush_events();
    logs::flush();
    std::process::exit(code)
}

/// An error the host cannot go on from: stderr (the lab reads it), an ERROR line in the general log, then exit with `code`.
pub(crate) fn fatal(code: i32, message: &str) -> ! {
    eprintln!("{message}");
    logs::general("ERROR", message);
    exit_now(code)
}

/// Exit code for a setup problem the user has to fix (missing or broken config); restarting the streamer cannot help.
const EXIT_SETUP: i32 = 7;

/// Reports a setup problem in plain words (stderr, the general log, a `setup_error` event the GUIs show) and exits.
pub(crate) fn setup_fail(origin: Instant, message: &str) -> ! {
    eprintln!("{message}");
    logs::general("ERROR", message);
    event(origin, "setup_error", json!({ "message": message }));
    exit_now(EXIT_SETUP);
}
