//! Frame generation as the host steers it (docs/FRAME_GENERATION.md): the generator is created on the encoder and dropped from it (the frames
//! themselves are planned in pipeline.rs and drawn in nvenc/hostlib/framegen.cpp), the shim paces the game for the rate in force, and every
//! choice is logged.
use crate::{
    args::Args,
    events::event,
    logs, nvh,
    pipeline::{FgRate, Pipeline},
    stats::TRACKING_GAP_LAST,
};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// The shim's pacing for the frame-generation rate in force: (release step in display periods, minimum release spacing in us; 0 = none).
/// Generation off: every boundary. x3 / x2: every 3rd / 2nd boundary. The user's game fps lock (`frame_gen_cap_fps`) applies in every mode.
pub(crate) fn fg_pacing(args: &Args, fg_active: bool) -> (u32, u32) {
    let lock = fps_lock_us(args);
    if !fg_active {
        return (1, lock);
    }
    (args.fg_rate.unwrap_or(FgRate::Half).period_mul(), lock)
}

/// The user's game fps lock as a minimum release spacing in us (0 = none).
fn fps_lock_us(args: &Args) -> u32 {
    match args.fg_cap_fps { Some(f) if f > 0.0 => (1_000_000.0 / f).round() as u32, _ => 0 }
}

/// Applies `fg_pacing` to the shim (ipc appPeriodMul and appMinPeriodUs).
pub(crate) fn apply_fg_pacing(ipc: *mut std::ffi::c_void, args: &Args, fg_active: bool) {
    let (mul, cap) = fg_pacing(args, fg_active);
    unsafe {
        nvh::nvh_ipc_set_app_period_mul(ipc, mul);
        nvh::nvh_ipc_set_app_min_period(ipc, cap);
    }
}

/// The neural network's input scale and where it came from (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8): the lab's env AIRFRAMEXR_FG_NEURAL_SCALE (it wins in
/// framegen.cpp), the launcher's session compile (`video.frame_gen_neural_scale`), or the generator's own 0.5. For the logs; the generator clamps it to 0.1..1.
fn neural_scale_source(args: &Args) -> (f64, &'static str) {
    if let Some(v) = std::env::var("AIRFRAMEXR_FG_NEURAL_SCALE").ok().and_then(|v| v.trim().parse::<f64>().ok()) {
        return (v, "AIRFRAMEXR_FG_NEURAL_SCALE");
    }
    match args.fg_neural_scale {
        Some(s) => (s, "computed by the launcher"),
        None => (0.5, "the default"),
    }
}

/// Every frame-generation choice, logged whenever one changes (the night's tests are read back from these lines).
pub(crate) fn log_fg_config(origin: Instant, args: &Args, fg_active: bool, why: &str) {
    let rate = args.fg_rate.unwrap_or(FgRate::Half).name();
    let cap = args.fg_cap_fps.unwrap_or(0.0);
    // the synthesis, and for neural the network scale decided for this session (logged even when generation starts off, so a log always tells it)
    let (scale, from) = neural_scale_source(args);
    let synth = if args.fg_synth == 4 { format!(", synthesis neural, network scale {scale:.3} ({from})") } else { ", synthesis edge".to_string() };
    logs::general("INFO", &format!("frame generation config ({why}): generation {}, rate {rate}, game fps lock {}{synth}",
        if fg_active { "ON" } else { "off" }, if cap > 0.0 { format!("{cap:.0}") } else { "none".into() }));
    event(origin, "frame_gen_config", json!({ "why": why, "on": fg_active, "rate": rate,
        "cap_fps": cap, "synthesis": args.fg_synth, "neural_scale": scale, "neural_scale_from": from }));
}

/// Generation on or off on the running stream (the launcher's tick): the generator is created or dropped on the running encoder (under
/// the encoder lock, so never while a frame is being encoded) and the shim's pacing follows at the next boundary.
pub(crate) fn set_frame_gen_live(origin: Instant, p: &Pipeline, args: &Args, want: bool, fg_active: &mut bool, ipc: *mut std::ffi::c_void, why: &str) {
    if want == *fg_active {
        return;
    }
    if !want {
        p.set_frame_gen(false);   // the encoder thread plans plain frames from here on
    }
    let g = p.enc.lock();
    if want {
        *fg_active = enable_frame_gen(origin, g.handle, args);
    } else {
        let mut err = [0 as std::ffi::c_char; 256];
        unsafe { nvh::nvh_fg_enable(g.handle, 0, args.fg_synth, args.fg_neural_scale.unwrap_or(0.0), err.as_mut_ptr(), 256) };
        *fg_active = false;
        logs::general("INFO", &format!("frame generation OFF ({why}): full-rate pacing"));
        event(origin, "frame_gen", json!({ "requested": false, "on": false, "why": why }));
    }
    drop(g);
    p.set_frame_gen(*fg_active);
    apply_fg_pacing(ipc, args, *fg_active);
    log_fg_config(origin, args, *fg_active, why);
}

/// Creates the generator on the encoder (after nvh_create, the stream's frame size being known): true when it runs; false (logged) when the
/// GPU or driver has no optical-flow engine, in which case the stream runs as without the feature.
pub(crate) fn enable_frame_gen(origin: Instant, handle: *mut std::ffi::c_void, args: &Args) -> bool {
    let mut err = [0 as std::ffi::c_char; 256];
    let ok = unsafe { nvh::nvh_fg_enable(handle, 1, args.fg_synth, args.fg_neural_scale.unwrap_or(0.0), err.as_mut_ptr(), 256) } != 0;
    let mut buf = [0 as std::ffi::c_char; 4096];
    unsafe { nvh::nvh_fg_stats(handle, buf.as_mut_ptr(), 4096) };
    let stats = nvh::cstr(&buf);
    if ok {
        let sv = serde_json::from_str::<serde_json::Value>(&stats).ok();
        // the network's size and where its scale came from (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8): the launcher's compile, the lab's env, or the generator's 0.5
        let net = sv.as_ref().filter(|v| v["neural"]["on"].as_i64() == Some(1)).map(|v| {
            let (scale, from) = neural_scale_source(args);
            format!(", network {}x{} per eye (scale {scale:.3}, {from})", v["neural"]["size"][0], v["neural"]["size"][1])
        }).unwrap_or_default();
        logs::general("INFO", &format!("frame generation ON: rate {}, synthesis {}{net}; {}", args.fg_rate.unwrap_or(FgRate::Half).name(),
            match args.fg_synth { 4 => "neural", _ => "edge" },
            sv.as_ref().and_then(|v| v["info"].as_str()).unwrap_or_default()));
        // the neural fields (synthesis "neural", the default): running, or the reason they are not (the edge synthesis then draws every output);
        // debug mode only
        if let Some(v) = &sv {
            match (v["neural"]["on"].as_i64(), v["neural"]["info"].as_str()) {
                (Some(1), info) => logs::general("DEBUG", &format!("frame generation neural fields {}x{} per eye: {}", v["neural"]["size"][0], v["neural"]["size"][1], info.unwrap_or_default())),
                (_, Some(why)) if !why.is_empty() => logs::general("DEBUG", &format!("frame generation neural fields off: {why}")),
                _ => {}
            }
        }
    } else {
        let msg = nvh::cstr(&err);
        logs::general("WARN", &format!("frame generation requested but unavailable, streaming without it: {msg}"));
    }
    event(origin, "frame_gen", json!({ "requested": true, "on": ok, "rate": args.fg_rate.unwrap_or(FgRate::Half).name(),
        "error": if ok { None } else { Some(nvh::cstr(&err)) },
        "gen": serde_json::from_str::<serde_json::Value>(&stats).unwrap_or(serde_json::Value::Null) }));
    ok
}

/// The bottleneck log of frame generation, every 10 s with the status tick while it runs: the game's own pace (shim envelope, late releases), the
/// generator's GPU times, the GPU's utilisation and clocks (NVML), and the tracking samples the outputs were stamped with. Holds the counters as
/// they were at the last line.
#[derive(Default)]
pub(crate) struct PerfLog {
    /// shim release counters at the last fg_perf line
    rel: u64,
    late: u64,
    /// pipeline counters at the last fg_perf line: synths, reals, no_sample, sample_waits, sample_wait_us, in_hand, stale_stamps, regime_switches
    fg: [u64; 8],
}

impl PerfLog {
    /// `rendered` / `streamed`: the game's and the stream's frames over the last `secs` seconds (the status tick's window).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn log(&mut self, origin: Instant, p: &Pipeline, ipc: *mut std::ffi::c_void, args: &Args, rendered: usize, streamed: usize, secs: f64) {
        let (mut waits, mut app_ms, mut rel, mut late, mut gh, mut gs) = (0u32, 0f32, 0u64, 0u64, 0u64, 0u64);
        unsafe { nvh::nvh_ipc_shim_pacing(ipc, &mut waits, &mut app_ms, &mut rel, &mut late, &mut gh, &mut gs) };
        let mut gb = [0 as std::ffi::c_char; 512];
        let gpu = if unsafe { nvh::nvh_gpu_sample(gb.as_mut_ptr(), gb.len() as i32) } > 0 {
            nvh::cstr(&gb)
        } else { String::new() };
        let gen = p.fg_stats_json();
        // the camera turn (lab switch AIRFRAMEXR_FG_CAM_TURN): what the generator measured, so a field log shows whether it engaged
        if let Ok(g) = serde_json::from_str::<serde_json::Value>(&gen) {
            let ct = &g["cam_turn"];
            if ct["on"].as_i64() == Some(1) {
                logs::run_line(logs::Level::Info, "perf", format!("frame generation camera turn: last pair {:.2} deg (prediction {:.2}), {:.0} % of {} blocks agreed, {:.2} ms CPU; totals: {} measured, {} doubtful, {} not ready, {} late for the first output, {} corrected, {} waited (mean {:.2} ms, max {:.2})",
                    ct["last_deg"].as_f64().unwrap_or(0.0), ct["pred_deg"].as_f64().unwrap_or(0.0), 100.0 * ct["agree"].as_f64().unwrap_or(0.0), ct["blocks"].as_i64().unwrap_or(0),
                    ct["cpu_ms"].as_f64().unwrap_or(0.0), ct["measured"].as_u64().unwrap_or(0), ct["doubtful"].as_u64().unwrap_or(0), ct["not_ready"].as_u64().unwrap_or(0),
                    ct["late"].as_u64().unwrap_or(0), ct["corrections"].as_u64().unwrap_or(0), ct["waits"].as_u64().unwrap_or(0),
                    ct["wait_ms_avg"].as_f64().unwrap_or(0.0), ct["wait_ms_max"].as_f64().unwrap_or(0.0)));
            }
            // which of the generator's paths ran (the switches AIRFRAMEXR_FG_TURN_SOURCE, _FG_NEURAL_PREP_CACHE, _FG_DIRECT), so that a field log
            // of the stock build shows whether each one engaged; totals since the generator started, the times are means in GPU ms
            if g["on"].as_i64() == Some(1) {
                logs::run_line(logs::Level::Info, "perf", format!("frame generation paths: camera turn from the {} ({} pairs from the fields, {} from the flow), optical flow runs {}, \
                    network runs {} (prep reused {}, failures {}), outputs drawn straight into the encoder's input {} (direct pass {}); flow+prep {:.2} ms, network {:.2} ms, output {:.2} ms",
                    ct["source"].as_str().unwrap_or("?"), ct["from_fields"].as_u64().unwrap_or(0), ct["from_flow"].as_u64().unwrap_or(0), g["flow_runs"].as_u64().unwrap_or(0),
                    g["neural"]["runs"].as_u64().unwrap_or(0), g["neural"]["prep_reused"].as_u64().unwrap_or(0), g["neural"]["failures"].as_u64().unwrap_or(0),
                    g["direct"]["outputs"].as_u64().unwrap_or(0), if g["direct"]["ready"].as_i64() == Some(1) { "ready" } else { "not in use" },
                    g["flow_ms_avg"].as_f64().unwrap_or(0.0), g["neural"]["ms_avg"].as_f64().unwrap_or(0.0), g["synth_ms_avg"].as_f64().unwrap_or(0.0)));
            }
            // the neural fields: whether they run, how often, at what cost, or why not (debug mode only)
            let nr = &g["neural"];
            if nr["on"].as_i64() == Some(1) {
                logs::run_line(logs::Level::Debug, "perf", format!("frame generation neural: RIFE 4.4 fields {}x{} per eye, {} runs, {} outputs composed, {} failures, GPU {:.2} ms (mean {:.2}), CPU {:.2} ms per run{}",
                    nr["size"][0].as_i64().unwrap_or(0), nr["size"][1].as_i64().unwrap_or(0), nr["runs"].as_u64().unwrap_or(0),
                    nr["outputs"].as_u64().unwrap_or(0), nr["failures"].as_u64().unwrap_or(0), nr["ms"].as_f64().unwrap_or(0.0), nr["ms_avg"].as_f64().unwrap_or(0.0), nr["cpu_ms"].as_f64().unwrap_or(0.0),
                    nr["info"].as_str().filter(|i| *i != "on" && !i.is_empty()).map(|i| format!("; last: {i}")).unwrap_or_default()));
            }
        }
        // the shim's counters restart with every game: a smaller value is a new game's own count, not a negative delta (gears 2026-10-20: 1.8e19 "releases late")
        let (d_rel, d_late) = if rel < self.rel || late < self.late { (rel, late) } else { (rel - self.rel, late - self.late) };
        (self.rel, self.late) = (rel, late);
        logs::run_line(logs::Level::Info, "perf", format!("frame generation perf: app {:.1} fps (envelope {app_ms:.1} ms, {d_late}/{d_rel} releases late), stream {:.1} fps, gpu [{gpu}]",
            rendered as f64 / secs, streamed as f64 / secs));
        // the tracking samples the outputs are stamped with: skipped boundaries (none newer than the last sent frame), waits for one,
        // stamps that left one in hand, and the spacing of the headset's samples at the host (the cause of the misses, 2026-10-16)
        let now_fg = [p.fg_synths.load(Ordering::Relaxed), p.fg_reals.load(Ordering::Relaxed), p.fg_no_sample.load(Ordering::Relaxed),
            p.fg_sample_waits.load(Ordering::Relaxed), p.fg_sample_wait_us.load(Ordering::Relaxed), p.fg_in_hand.load(Ordering::Relaxed),
            p.fg_stale_stamps.load(Ordering::Relaxed), p.fg_regime_switches.load(Ordering::Relaxed)];
        let d: Vec<u64> = now_fg.iter().zip(self.fg.iter()).map(|(a, b)| a.wrapping_sub(*b)).collect();
        self.fg = now_fg;
        let outputs = d[0] + d[1];
        let (gap_p95, gap_max, gap_over15, gap_n) = *TRACKING_GAP_LAST.lock();
        if outputs + d[2] > 0 {
            logs::run_line(logs::Level::Verbose, "perf", format!("frame generation samples: {} outputs, {} boundaries skipped for want of a tracking sample ({:.1} %), {} waited for one (mean {:.1} ms), {} stamped with one in hand, {} with a stale one (tracking dark), {} stamp regime switches; tracking spacing p95 {gap_p95:.1} ms max {gap_max:.1} ({gap_over15}/{gap_n} gaps over 15 ms)",
                outputs, d[2], 100.0 * d[2] as f64 / (outputs + d[2]) as f64, d[3], if d[3] > 0 { d[4] as f64 / 1000.0 / d[3] as f64 } else { 0.0 }, d[5], d[6], d[7]));
        }
        event(origin, "fg_perf", json!({ "app_fps": rendered as f64 / secs, "stream_fps": streamed as f64 / secs, "app_envelope_ms": app_ms,
            "outputs": outputs, "no_sample": d[2], "sample_waits": d[3], "sample_wait_ms_sum": d[4] as f64 / 1000.0, "in_hand": d[5], "stale_stamps": d[6],
            "tracking_gap_p95_ms": gap_p95, "tracking_gap_max_ms": gap_max, "tracking_gaps_over_15ms": gap_over15, "tracking_gaps": gap_n,
            "releases": d_rel, "releases_late": d_late, "slot_waits": waits, "gpu_csv": gpu,
            "rate": args.fg_rate.unwrap_or(FgRate::Half).name(),
            "gen": serde_json::from_str::<serde_json::Value>(&gen).unwrap_or(serde_json::Value::Null) }));
    }
}
