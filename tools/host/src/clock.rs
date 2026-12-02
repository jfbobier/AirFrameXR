//! The host's display clock: the grid of ticks the game's releases, the frame pick, the encode and the send all follow. Its period comes
//! from the session (the nominal rate) or from the headset's own timestamps (display_clock.rs), its phase from the phase lock (phase.rs).
use crate::{events::event, nvh, phase, pipeline::Pipeline, stats::bound_history, timing};
use alvr_server_core::ServerCoreContext;
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

/// display-clock ticks so far (the stats windows and the final report read it)
pub(crate) static VSYNC_TICKS: AtomicU64 = AtomicU64::new(0);
/// the vsync thread runs its own grid at the client's detected display period instead of ALVR's nominal one
pub(crate) static FOLLOW_RATE: AtomicBool = AtomicBool::new(false);
/// the session's display period (ns): set at start and when the headset negotiates another stream, read by the tracking thread (it held a
/// copy from its start until 1.5.1, so after a Vision Pro's 90 -> 100 Hz renegotiation it judged 100 Hz off nominal and followed it)
pub(crate) static NOMINAL_PERIOD_NS: AtomicU64 = AtomicU64::new(10_000_000);

/// The display clock's thread: its own, so a long encode can never delay a vsync tick (the OpenXR app waits on it). Ticks follow ALVR's pacing
/// grid (`duration_until_next_vsync`), or the host's own grid at `period_ns` when the phase lock is on or the headset's rate is followed; the
/// interval to the next tick is published so the shim can predict display times, and every tick is a compositor boundary for the pipeline.
/// Runs until `stop`; returns the tick intervals (ms) for the final report.
pub(crate) fn spawn(origin: Instant, ctx: Arc<ServerCoreContext>, ipc_addr: usize, period_ns: Arc<AtomicU64>, stop: Arc<AtomicBool>, daemon: bool,
                    clock_pipeline: Option<Arc<Pipeline>>) -> thread::JoinHandle<Vec<f64>> {
    thread::spawn(move || {
        timing::set_thread_priority(2); // THREAD_PRIORITY_HIGHEST
        let ipc = ipc_addr as *mut std::ffi::c_void;
        let mut intervals: Vec<f64> = vec![];
        let mut last: Option<Instant> = None;
        let mut next = Instant::now();
        let mut grid: Option<Instant> = None;
        while !stop.load(Ordering::Relaxed) {
            // high-resolution timer to just before the tick, spin the rest (timing.rs)
            timing::sleep_until_or(next, &stop);
            let now = Instant::now();
            let nominal = Duration::from_nanos(period_ns.load(Ordering::Relaxed));
            // ALVR measures "until the next grid point" from its own, slightly later, Instant::now(); waking at now + interval
            // therefore lands a few microseconds BEFORE the grid point, and ALVR then answers "a few microseconds". Clamping
            // that to 0.5 ms produced a second tick 0.5 ms later on ~15-20% of ticks (~107 Hz instead of 90: apps ran at
            // 97-111 fps in the first headset test). A remainder under half a period means "this grid point": aim at the next.
            phase::set_period_ns(nominal.as_nanos() as u64);
            let mut interval = if FOLLOW_RATE.load(Ordering::Relaxed) || phase::enabled() {
                // the client's display period (detected from its tracking timestamps): a free-running grid at that period
                let mut g = grid.map(|g| g + nominal).unwrap_or(now + nominal);
                let adj = phase::take_adjust_ns(); // the phase lock slides the grid (phase.rs)
                if adj >= 0 {
                    g += Duration::from_nanos(adj as u64);
                } else {
                    g = g.checked_sub(Duration::from_nanos((-adj) as u64)).unwrap_or(g);
                }
                if g < now + nominal / 2 {
                    g = now + nominal; // fell behind (a stall): restart the grid
                }
                grid = Some(g);
                g.saturating_duration_since(now)
            } else {
                grid = None;
                ctx.duration_until_next_vsync().unwrap_or(nominal)
            };
            if interval < nominal / 2 {
                interval += nominal;
            }
            unsafe { nvh::nvh_ipc_vsync(ipc, interval.as_secs_f64()) };
            let tick_idx = VSYNC_TICKS.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(p) = &clock_pipeline {
                // compositor boundary: the newest complete app frame goes to the encoder (pipeline.rs)
                p.on_boundary(tick_idx, now);
            }
            if let Some(l) = last {
                let ms = now.duration_since(l).as_secs_f64() * 1000.0;
                if ms > 1.8 * nominal.as_secs_f64() * 1000.0 {
                    event(origin, "vsync_late", json!({ "interval_ms": ms, "nominal_ms": nominal.as_secs_f64() * 1000.0 }));
                }
                intervals.push(ms);
                if daemon {
                    bound_history(&mut intervals);
                }
            }
            last = Some(now);
            next = now + interval;
        }
        intervals
    })
}
