//! The host's measurement rows, written by one thread (2.0.4).
//!
//! What goes through here: the debug session's per-frame CSVs (`host_frames.csv`, `head_samples.csv`, `audio_capture.csv`, `sched.csv`),
//! its event stream and side files (`host_events.jsonl`, `gpu.csv`), and the telemetry build's frame traces (`host_pipeline.csv` and its
//! fates). They are high-rate (a thousand rows a second with a game running) and they exist to time the frame path, so the frame path
//! must not pay for them:
//!
//! * A producer formats its row and queues it (`row`): one `try_send`, no lock shared with another producer, no file, no wait, and no
//!   thread to wake (the writer polls). A full queue drops the row and counts it; the writer says so in the general log (a trace with a
//!   gap is said to have one).
//! * One thread owns the files: it takes the queued rows every 20 ms, creates each file at its first row (with its header), buffers, and
//!   flushes five times a second and on `flush`.
//!
//! Until 2.0.4 the producers wrote the rows themselves, under one mutex per group of files: the intake thread formatted a frame's fate
//! while it held the intake queue's lock (the clock thread waits on that lock at every boundary), the encoder thread flushed
//! `host_frames.csv` every 90 rows, and an event was written to `host_events.jsonl` by whichever thread raised it. A disk that stalled
//! for a moment stalled the thread being measured, and the ones waiting for its locks (audit 2026-12-16, R10: "logging changes the
//! schedule being measured"). The human log has had its own writer thread since 1.3.10 (`logsink.rs`); this is the same rule for the
//! rows, on a queue of its own so that a burst of rows cannot push a warning out of the log's queue.
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};

/// rows the queue holds: about fifteen seconds of a running game's rows, far more than a writer that keeps up ever has waiting
const QUEUE: usize = 16384;
/// a host that is killed loses at most this much of a file's end (the log's writer flushes at the same pace)
const FLUSH_EVERY: Duration = Duration::from_millis(200);
/// how often the writer looks at the queue (a row waits this long at most before it is written into its file's buffer)
const POLL: Duration = Duration::from_millis(20);

enum Msg {
    Row { path: Arc<PathBuf>, header: &'static str, row: String },
    Flush(SyncSender<()>),
}

static TX: OnceLock<SyncSender<Msg>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);
/// rows that reached the writer and not their file: the file could not be created, or a write or a flush failed (2.0.5, audit 2026-12-17 L2: a file that
/// could not be created lost its rows with `dropped` at 0 and nothing said)
static LOST: AtomicU64 = AtomicU64::new(0);
/// how long a file that could not be created waits before the writer tries again (its folder may come a moment later)
const REOPEN_AFTER: Duration = Duration::from_secs(1);

fn tx() -> &'static SyncSender<Msg> {
    TX.get_or_init(|| {
        let (tx, rx) = sync_channel::<Msg>(QUEUE);
        std::thread::Builder::new().name("trace-writer".into()).spawn(move || writer(rx)).ok();
        tx
    })
}

/// One row for `path` (created at its first row, with `header` as its first line unless that is empty). Never waits. The path is
/// shared (`Arc`) so that a producer that writes the same file at every frame keeps one and clones a pointer.
pub fn row(path: Arc<PathBuf>, header: &'static str, row: String) {
    if tx().try_send(Msg::Row { path, header, row }).is_err() {   // full, or no writer thread (it could not start): counted either way
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Rows dropped because the queue was full (the writer could not keep up with the disk) or there was no writer.
pub fn dropped() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

/// Rows the writer took and could not put in their file (`LOST`); a failed flush counts one (at least one row is in it).
pub fn lost() -> u64 {
    LOST.load(Ordering::Relaxed)
}

/// Waits until every row queued so far is in its file and the files are flushed: the end of a run, the debug session switched off, an
/// exit (`process::exit` runs no destructor). Two seconds at most, like the log's flush: an exit is not held by a dead disk. True when the writer got
/// there in time (false: it did not, or it is gone; nothing queued: true).
pub fn flush() -> bool {
    let Some(tx) = TX.get() else { return true };
    let (ack, done) = sync_channel(1);
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut msg = Msg::Flush(ack);
    loop {
        match tx.try_send(msg) {
            Ok(()) => break,
            Err(TrySendError::Full(m)) if Instant::now() < deadline => {
                msg = m;
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return false,
        }
    }
    done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_ok()
}

/// A file of the writer: open, or not created (and when to try again).
enum Sink {
    Open(BufWriter<File>),
    Failed(Instant),
}

fn writer(rx: Receiver<Msg>) {
    // a file that could not be created is tried again after REOPEN_AFTER (not at every row); its rows meanwhile are lost and counted (LOST), and the
    // general log says so once per file
    let mut files: HashMap<Arc<PathBuf>, Sink> = HashMap::new();
    let mut warned: std::collections::HashSet<Arc<PathBuf>> = std::collections::HashSet::new();
    let mut last_flush = Instant::now();
    let (mut reported, mut reported_lost) = (0u64, 0u64);
    fn warn_once(warned: &mut std::collections::HashSet<Arc<PathBuf>>, path: &Arc<PathBuf>, what: String) {
        if warned.insert(path.clone()) {
            crate::logs::general("WARN", &format!("trace: {what}: its rows are lost (counted) until it works"));
        }
    }
    fn flush_all(files: &mut HashMap<Arc<PathBuf>, Sink>, warned: &mut std::collections::HashSet<Arc<PathBuf>>) {
        for (p, s) in files.iter_mut() {
            if let Sink::Open(w) = s {
                if let Err(e) = w.flush() {
                    LOST.fetch_add(1, Ordering::Relaxed);
                    warn_once(warned, p, format!("cannot write {}: {e}", p.display()));
                }
            }
        }
    }
    // The writer looks at the queue every POLL and takes what is there; it never sleeps IN the queue. A receiver blocked in the queue is
    // woken by the sender of every row (a system call on the frame path's threads, a thousand times a second); with nobody waiting, a
    // producer's `try_send` is a few atomic operations.
    loop {
        loop {
            match rx.try_recv() {
                Ok(Msg::Row { path, header, row }) => {
                    let retry = match files.get(&path) {
                        None => true,
                        Some(Sink::Failed(at)) => Instant::now() >= *at,
                        Some(Sink::Open(_)) => false,
                    };
                    if retry {
                        let opened = File::create(path.as_path()).and_then(|f| {
                            let mut w = BufWriter::new(f);
                            if !header.is_empty() {
                                writeln!(w, "{header}")?;
                            }
                            Ok(w)
                        });
                        match opened {
                            Ok(w) => {
                                files.insert(path.clone(), Sink::Open(w));
                            }
                            Err(e) => {
                                warn_once(&mut warned, &path, format!("cannot create {}: {e}", path.display()));
                                files.insert(path.clone(), Sink::Failed(Instant::now() + REOPEN_AFTER));
                            }
                        }
                    }
                    match files.get_mut(&path) {
                        Some(Sink::Open(w)) => {
                            if let Err(e) = writeln!(w, "{row}") {
                                LOST.fetch_add(1, Ordering::Relaxed);
                                warn_once(&mut warned, &path, format!("cannot write {}: {e}", path.display()));
                            }
                        }
                        _ => {
                            LOST.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                Ok(Msg::Flush(ack)) => {
                    flush_all(&mut files, &mut warned);
                    last_flush = Instant::now();
                    let _ = ack.send(());
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    flush_all(&mut files, &mut warned);
                    return;
                }
            }
        }
        if last_flush.elapsed() >= FLUSH_EVERY {
            flush_all(&mut files, &mut warned);
            last_flush = Instant::now();
            let d = dropped();
            if d != reported {
                crate::logs::general("WARN", &format!("trace: {} rows were dropped (the trace writer's queue was full: the disk did not keep up); the debug session's files have gaps", d - reported));
                reported = d;
            }
            let l = lost();
            if l != reported_lost {
                crate::logs::general("WARN", &format!("trace: {} rows did not reach their file (it could not be created or written); the debug session's files have gaps", l - reported_lost));
                reported_lost = l;
            }
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_reach_their_files_in_order_with_one_header() {
        let dir = std::env::temp_dir().join(format!("airframexr_trace_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (Arc::new(dir.join("a.csv")), Arc::new(dir.join("b.jsonl")));
        for i in 0..1000 {
            row(a.clone(), "n,square", format!("{i},{}", i * i));
            if i % 100 == 0 {
                row(b.clone(), "", format!("{{\"n\":{i}}}"));
            }
        }
        flush();
        let text = std::fs::read_to_string(a.as_path()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1001);
        assert_eq!(lines[0], "n,square");
        assert!(lines[1..].iter().enumerate().all(|(i, l)| *l == format!("{i},{}", i * i)));
        let text = std::fs::read_to_string(b.as_path()).unwrap();
        assert_eq!(text.lines().count(), 10);   // no header line for an empty header
        assert_eq!(text.lines().next(), Some("{\"n\":0}"));
        // a second flush with nothing queued returns, and rows after a flush still arrive
        flush();
        row(a.clone(), "n,square", "last".into());
        flush();
        assert_eq!(std::fs::read_to_string(a.as_path()).unwrap().lines().last(), Some("last"));
        assert_eq!(dropped(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_cannot_be_created_is_counted_and_tried_again() {
        // audit 2026-12-17 L2: the folder comes after the first row; the row before it is counted lost, the file is created once the folder exists
        let dir = std::env::temp_dir().join(format!("airframexr_trace_lost_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Arc::new(dir.join("late.csv"));
        let before = lost();
        row(p.clone(), "h", "first".into());
        assert!(flush());
        assert!(lost() > before, "the row with no folder is counted");
        std::fs::create_dir_all(&dir).unwrap();
        std::thread::sleep(REOPEN_AFTER + Duration::from_millis(50));
        row(p.clone(), "h", "second".into());
        assert!(flush());
        assert_eq!(std::fs::read_to_string(p.as_path()).unwrap().lines().collect::<Vec<_>>(), vec!["h", "second"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
