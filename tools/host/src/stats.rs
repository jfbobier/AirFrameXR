//! The host's statistics: the 2-second `encoder_stats` windows, the samples the other threads leave for them, the bounded per-frame histories,
//! and the summaries a run record is made of (the network windows, the frame pipeline's facts).
use crate::{args::Args, client_stats, clock, events::event, fov, logs, nvh, nvidia_profile, pipeline::FgRate, session::StreamCfg};
use alvr_common::parking_lot::Mutex;
use serde_json::json;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// app frames sent with the same client timestamp as the previous frame (the headset treats them as already shown)
pub(crate) static SAME_TS_FRAMES: AtomicU64 = AtomicU64::new(0);
/// send instant relative to the display-clock tick (render + encode time: a frame leaves as soon as it is encoded)
pub(crate) static SEND_PHASE_MS: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());
/// spacing of the headset's tracking packets arriving at the host
pub(crate) static TRACKING_GAP_MS: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());
/// the last statistics window's tracking spacing (p95 ms, max ms, gaps over 15 ms, gaps) for the frame generation perf line
pub(crate) static TRACKING_GAP_LAST: Mutex<(f64, f64, u64, u64)> = Mutex::new((0.0, 0.0, 0, 0));
/// the encoder windows (p50, p95, slices per packet, foveation-pass ms) since the status tick last took them: the run record's pipeline block
pub(crate) static ENC_WINDOWS: std::sync::Mutex<Vec<serde_json::Value>> = std::sync::Mutex::new(Vec::new());
/// the rate fill loop's factor x1000 (0 = off) and the setting it fills (kbps), for encoder_stats and the run log's encoder line
pub(crate) static RATE_FILL_K_MILLI: AtomicU32 = AtomicU32::new(0);
pub(crate) static RATE_FILL_SETTING_KBPS: AtomicU32 = AtomicU32::new(0);
/// the loop's changes since the last encoder_stats window: (unix seconds, k before, k after, fill measured), for the lab's timing of NVENC's response
pub(crate) static RATE_FILL_CHANGES: Mutex<Vec<(f64, f64, f64, f64)>> = Mutex::new(Vec::new());
/// when the run log's encoder line was last written (ms since the host started; one line per 10 s at most)
static ENC_RUN_LINE_MS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn push_bounded(m: &std::sync::Mutex<Vec<f64>>, v: f64) {
    if let Ok(mut g) = m.lock() {
        if g.len() < 8192 {
            g.push(v);
        }
    }
}

/// Sorts samples ascending (they are never NaN).
pub(crate) fn sort_f64(v: &mut [f64]) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
}

/// Percentile of SORTED samples, the convention of the statistics windows and the reports: the sample at index floor(n * p); 0 when there is none.
/// (`pct_nearest` is the other convention in use: they give different samples and are kept apart so that no reported number moves.)
pub(crate) fn pct_floor(sorted: &[f64], p: f64) -> f64 {
    sorted.get(((sorted.len() as f64) * p) as usize).copied().unwrap_or(0.0)
}

/// Percentile of SORTED samples, the convention of the run records (games.json, the run's network summary): the sample at index
/// round((n - 1) * q); 0 when there is none.
pub(crate) fn pct_nearest(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() { 0.0 } else { sorted[(((sorted.len() - 1) as f64) * q).round() as usize] }
}

/// p50 / p95 / max / count of a sample set (plus `over_<x>ms` counts), for the stats windows
fn pct_json(v: &mut Vec<f64>, over: &[(&str, f64)]) -> serde_json::Value {
    sort_f64(v);
    let q = |p: f64| pct_floor(&v[..], p);
    let mut e = json!({ "p50": q(0.5), "p95": q(0.95), "max": v.last().copied().unwrap_or(0.0), "n": v.len() });
    for (name, thr) in over {
        e[*name] = json!(v.iter().filter(|x| **x > *thr).count());
    }
    e
}

/// n / p50 / p95 / p99 / max (ms) of a list of intervals, plus how many exceed 1.5x the nominal period.
pub(crate) fn interval_stats(v: &[f64], period_ms: f64) -> serde_json::Value {
    let mut s = v.to_vec();
    sort_f64(&mut s);
    let q = |p: f64| pct_floor(&s, p);
    json!({
        "n": s.len(), "min": s.first().copied().unwrap_or(0.0), "p01": q(0.01), "p50": q(0.5), "p95": q(0.95), "p99": q(0.99),
        "under_0p5_period": s.iter().filter(|x| **x < 0.5 * period_ms).count(),
        "max": s.last().copied().unwrap_or(0.0), "over_1p5_period": s.iter().filter(|x| **x > 1.5 * period_ms).count(),
    })
}

/// Per-frame histories in --daemon mode: past this many entries the oldest half is dropped. Returns how many were dropped.
const HISTORY_CAP: usize = 1 << 18;
pub(crate) fn bound_history<T>(v: &mut Vec<T>) -> usize {
    if v.len() > HISTORY_CAP {
        let n = v.len() / 2;
        v.drain(..n);
        n
    } else {
        0
    }
}

/// One `encoder_stats` event per window: encode time, frame count, bitrate, slices per frame (>1 = split-frame encode in effect).
pub(crate) struct StatsWindow {
    start: Instant,
    pub(crate) first_idx: usize,
    bytes0: u64,
    samples0: usize,
    slices0: usize,
    matched0: u32,
    fallback0: u32,
    ticks0: u64,
    /// the game's GPU time (VDXR's, through the shim: IPC 42) at the window's start: running sum (ms) and count
    gpu0: (f64, u64),
}

impl StatsWindow {
    pub(crate) fn new() -> Self {
        Self { start: Instant::now(), first_idx: 0, bytes0: 0, samples0: 0, slices0: 0, matched0: 0, fallback0: 0, ticks0: 0, gpu0: (0.0, 0) }
    }
    /// a 2 s window has passed: `tick` will report (callers check it before building what tick needs)
    pub(crate) fn due(&self) -> bool {
        self.start.elapsed() >= Duration::from_secs(2)
    }

    pub(crate) fn tick(&mut self, origin: Instant, encode_ms: &[f64], bytes: u64, slices: Option<(usize, usize)>, shim: Option<(u32, u32, u32)>, game_gpu: Option<(f64, u64)>, intake_ms: &[f64], ffr_ms: &[f64], extra: Option<serde_json::Value>) {
        if !self.due() {
            return;
        }
        let secs = self.start.elapsed().as_secs_f64();
        let mut w = encode_ms[self.first_idx.min(encode_ms.len())..].to_vec();
        sort_f64(&mut w);
        let q = |p: f64| pct_floor(&w, p);
        let (samples, slices) = slices.unwrap_or((0, 0));
        let (submit_mode, matched, fallback) = shim.unwrap_or((0, 0, 0));
        let slices_per_packet = (slices - self.slices0) as f64 / (samples - self.samples0).max(1) as f64;
        // the game's GPU time over this window (2.0.3): the mean of the frames VDXR timed in it; None without the fork's kind 10 (stock VDXR, a libOVR game)
        let game_gpu_ms = game_gpu.and_then(|(sum, n)| {
            let (sum0, n0) = self.gpu0;
            (n > n0 && sum >= sum0).then(|| (sum - sum0) / (n - n0) as f64)
        });
        let mut e = json!({
            "frames": w.len(), "fps": w.len() as f64 / secs, "encode_ms_avg": w.iter().sum::<f64>() / w.len().max(1) as f64,
            "encode_ms_p50": q(0.5), "encode_ms_p95": q(0.95), "encode_ms_max": w.last().copied().unwrap_or(0.0),
            "mbps": (bytes - self.bytes0) as f64 * 8.0 / secs / 1e6,
            "slices_per_packet": slices_per_packet,
        });
        let mut ffr_avg: Option<f64> = None;
        if ffr_ms.len() >= w.len() && !w.is_empty() {
            // encode time split: the foveation pass's GPU time vs. the rest (queueing + copy + NVENC)
            let n = w.len();
            let mut fw = ffr_ms[ffr_ms.len() - n..].to_vec();
            let rest: Vec<f64> = encode_ms[encode_ms.len() - n..].iter().zip(&fw).map(|(e, f)| (e - f).max(0.0)).collect();
            let mut rs = rest.clone();
            sort_f64(&mut fw);
            sort_f64(&mut rs);
            // GPU time of ALVR's foveation pass (timestamp queries); the rest of the encode time is queueing + copy + NVENC
            ffr_avg = Some(fw.iter().sum::<f64>() / n as f64);
            e["ffr_gpu_ms"] = json!({ "avg": ffr_avg, "p95": pct_floor(&fw, 0.95) });
            e["encode_minus_ffr_ms"] = json!({ "avg": rs.iter().sum::<f64>() / n as f64, "p95": pct_floor(&rs, 0.95) });
        }
        if !intake_ms.is_empty() {
            // spacing of the app's frames arriving at the host in this window: the app's real frame rate
            let mut v = intake_ms[intake_ms.len().saturating_sub(w.len())..].to_vec();
            sort_f64(&mut v);
            let p = |q: f64| pct_floor(&v, q);
            e["app_frame_interval_ms"] = json!({ "p50": p(0.5), "p95": p(0.95), "p99": p(0.99), "max": v.last().copied().unwrap_or(0.0),
                "over_16_7ms": v.iter().filter(|x| **x > 16.7).count() }); // > 1.5 periods at 90 Hz: a missed frame
        }
        if shim.is_some() {
            // how the shim chose frame timestamps in this window (pose match vs. last pose read), and its submit mode
            e["vsync_ticks"] = json!(clock::VSYNC_TICKS.load(Ordering::Relaxed).wrapping_sub(self.ticks0));
            e["shim"] = json!({ "submit_mode": if submit_mode == 1 { "async" } else { "sync" },
                "ts_matched": matched.wrapping_sub(self.matched0), "ts_fallback": fallback.wrapping_sub(self.fallback0) });
        }
        if let Some(c) = client_stats::take(0) {
            e["client"] = c; // ALVR's client statistics over the window: total / encode / network / decode latency, client fps
        }
        // pacing diagnostics (moving-head judder investigation): duplicate timestamps, tracking spacing, send phase
        e["same_ts_frames"] = json!(SAME_TS_FRAMES.swap(0, Ordering::Relaxed));
        if let Ok(mut g) = TRACKING_GAP_MS.lock() {
            if !g.is_empty() {
                let mut v = std::mem::take(&mut *g);
                let j = pct_json(&mut v, &[("over_12ms", 12.0), ("over_15ms", 15.0)]);
                *TRACKING_GAP_LAST.lock() = (j["p95"].as_f64().unwrap_or(0.0), j["max"].as_f64().unwrap_or(0.0), j["over_15ms"].as_u64().unwrap_or(0), j["n"].as_u64().unwrap_or(0));
                e["tracking_gap_ms"] = j;
            }
        }
        if let Ok(mut g) = SEND_PHASE_MS.lock() {
            if !g.is_empty() {
                let mut v = std::mem::take(&mut *g);
                e["send_after_tick_ms"] = pct_json(&mut v, &[("over_11ms", 11.0)]);
            }
        }
        if let Some(x) = extra {
            e["pipeline"] = x;
        }
        let fill_k = RATE_FILL_K_MILLI.load(Ordering::Relaxed);
        let setting_mbps = RATE_FILL_SETTING_KBPS.load(Ordering::Relaxed) as f64 / 1000.0;
        if fill_k > 0 {
            e["rate_fill"] = json!({ "k": fill_k as f64 / 1000.0, "setting_mbps": setting_mbps });
            let mut g = RATE_FILL_CHANGES.lock();
            if !g.is_empty() {
                e["rate_fill"]["changes"] = json!(g.drain(..).map(|(t, a, b, f)| json!([t, a, b, f])).collect::<Vec<_>>());
            }
        }
        let now_ms = origin.elapsed().as_millis() as u64;
        if !w.is_empty() && now_ms >= ENC_RUN_LINE_MS.load(Ordering::Relaxed) + 10_000 {
            // the run log (release sessions too): what the encoder produced against the setting, so a field log shows the fill
            ENC_RUN_LINE_MS.store(now_ms, Ordering::Relaxed);
            let mbps = e["mbps"].as_f64().unwrap_or(0.0);
            let fill = if fill_k > 0 { format!(" for the {setting_mbps:.0} Mbps setting (rate fill x{:.2})", fill_k as f64 / 1000.0) } else { String::new() };
            logs::run_line(logs::Level::Info, "perf", format!("encoder: {mbps:.0} Mbps over {secs:.1} s{fill}, {:.1} fps, encode p50 {:.2} ms p95 {:.2} ms, {slices_per_packet:.1} slices per frame",
                w.len() as f64 / secs, q(0.5), q(0.95)));
        }
        if !w.is_empty() {
            if let Ok(mut g) = ENC_WINDOWS.lock() {
                if g.len() < 4096 { g.push(json!({ "p50": q(0.5), "p95": q(0.95), "slices": slices_per_packet, "ffr": ffr_avg, "game_gpu": game_gpu_ms })); }
            }
        }
        if let Some(g) = game_gpu_ms {
            e["game_gpu_ms"] = json!(g);
        }
        // 2.0.5 (audit 2026-12-17 L2): measurement rows that did not reach their files since the start (queue full or no writer; not created or not
        // written), only when there are some: a lab run can tell a complete trace from one with gaps
        let (td, tl) = (crate::trace::dropped(), crate::trace::lost());
        if td + tl > 0 {
            e["trace_gaps"] = json!({ "dropped": td, "lost": tl });
        }
        event(origin, "encoder_stats", e);
        *self = Self { start: Instant::now(), first_idx: encode_ms.len(), bytes0: bytes, samples0: samples, slices0: slices, matched0: matched, fallback0: fallback, ticks0: clock::VSYNC_TICKS.load(Ordering::Relaxed), gpu0: game_gpu.unwrap_or(self.gpu0) };
    }
}

/// The run record's `pipeline` block (docs/FOV_PIPELINE_OPTIM.md S8): what each stage of the frame path did in this run, for the Game statistics app's strip.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pipeline_facts(views: Option<&([f32; 8], [f32; 6])>, args: &Args, ipc: *mut std::ffi::c_void, eye: (i32, i32), enc: (i32, i32), cfg: &StreamCfg, fg_active: bool,
                  fg_stats: Option<String>, nvenc_cfg: &serde_json::Value, enc_windows: &[serde_json::Value], compose_ms: &[f64]) -> serde_json::Value {
    let fov8 = views.map(|v| v.0).unwrap_or([0.0; 8]);
    let scale = views.map(|v| fov::effective_fov_scale(args, &v.0)).unwrap_or([1.0; 4]);
    let (mut rw, mut rh) = (0i32, 0i32);
    if !ipc.is_null() {
        unsafe { nvh::nvh_ipc_shim_recommended(ipc, &mut rw, &mut rh) };
    }
    let med = |k: &str| -> f64 {
        let mut v: Vec<f64> = enc_windows.iter().filter_map(|w| w[k].as_f64()).filter(|x| *x > 0.0).collect();
        sort_f64(&mut v);
        pct_floor(&v, 0.5)
    };
    let mean = |k: &str| -> f64 {
        let v: Vec<f64> = enc_windows.iter().filter_map(|w| w[k].as_f64()).collect();
        if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 }
    };
    let gen: serde_json::Value = fg_stats.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let split = &nvenc_cfg["nvenc"]["split"];
    let game_gpu_ms = match med("game_gpu") { v if v > 0.0 => json!((v * 100.0).round() / 100.0), _ => json!(null) };
    let preset = nvidia_profile::nvenc_preset();
    let round2 = |x: f64| (x * 100.0).round() / 100.0;
    json!({
        "declared_fov": fov8, "fov_scale": scale, "render_quality": args.fov_quality,
        "game_render": [rw, rh], "stream_eye": [eye.0, eye.1], "encoded": [enc.0, enc.1], "foveated": cfg.foveated,
        "foveation": { "center_size": [cfg.geom[0], cfg.geom[1]], "center_shift": [cfg.geom[2], cfg.geom[3]], "edge_ratio": [cfg.geom[4], cfg.geom[5]] },
        "frame_gen": { "on": fg_active, "rate": args.fg_rate.unwrap_or(FgRate::Half).name(), "flow_size": gen["flow_size"], "flow_ms": gen["flow_ms_avg"], "synth_ms": gen["synth_ms_avg"] },
        // the game's GPU time per frame (VDXR's timer queries, xrBeginFrame to xrEndFrame on its queue; IPC 42): the median of the run's windows, null
        // without the measure (stock VDXR, a libOVR game). For the VR guard's GPU-bound selector (docs/PLAN_VR_GUARD.md 10.3); partial for engines that
        // render outside that span or on several queues
        "game_gpu_ms": game_gpu_ms,
        "nvenc": { "codec": cfg.codec.key(), "preset": preset, "split_mode": args.split_encode, "engines": split["engines"], "expected_strips": split["expected_strips"], "conditions_met": split["conditions_met"],
                   "slices_seen": round2(mean("slices")), "encode_p50_ms": round2(med("p50")), "encode_p95_ms": round2(med("p95")), "ffr_ms": round2(mean("ffr")), "windows": enc_windows.len() },
        "compose_ms": round2(if compose_ms.is_empty() { 0.0 } else { compose_ms.iter().sum::<f64>() / compose_ms.len() as f64 }),
    })
}

pub(crate) fn net_summary_of(net: &[serde_json::Value], lost: u64) -> serde_json::Value {
    let mean = |k: &str| -> f64 {
        let v: Vec<f64> = net.iter().filter_map(|w| w[k].as_f64()).collect();
        if v.is_empty() { 0.0 } else { (v.iter().sum::<f64>() / v.len() as f64 * 100.0).round() / 100.0 }
    };
    let sorted = |k: &str| -> Vec<f64> {
        let mut v: Vec<f64> = net.iter().filter_map(|w| w[k].as_f64()).collect();
        sort_f64(&mut v);
        v
    };
    let (tot, enc, netw, dec) = (sorted("total_latency_ms"), sorted("encode_ms"), sorted("network_ms"), sorted("decode_ms"));
    let outliers: u64 = net.iter().filter_map(|w| w["latency_outliers"].as_u64()).sum();
    let samples: u64 = net.iter().filter_map(|w| w["samples"].as_u64()).sum();
    json!({ "windows": net.len(), "bitrate_mbps": pct_nearest(&sorted("bitrate_mbps"), 0.5), "throughput_mbps": pct_nearest(&sorted("throughput_mbps"), 0.5), "displayed_fps": mean("displayed_fps"),   // medians of the windows: one absurd window (Dead Space showed 6801 Mbps) must not move the run
        "latency_ms": pct_nearest(&tot, 0.5), "latency_p95_ms": pct_nearest(&tot, 0.95), "encode_ms": pct_nearest(&enc, 0.5), "network_ms": pct_nearest(&netw, 0.5), "decode_ms": pct_nearest(&dec, 0.5),
        "latency_outliers": outliers, "latency_samples": samples, "packets_lost": lost })
}

#[cfg(test)]
mod net_summary_tests {
    use super::*;

    fn win(total: f64, outliers: u64) -> serde_json::Value {
        json!({ "samples": 900, "latency_outliers": outliers, "total_latency_ms": total, "encode_ms": 6.0, "network_ms": 9.0, "decode_ms": 14.0, "displayed_fps": 90.0, "bitrate_mbps": 120.0, "throughput_mbps": 118.0 })
    }

    #[test]
    fn the_run_reports_medians_of_the_windows() {
        let net = vec![win(50.0, 0), win(52.0, 0), win(900.0, 3), win(51.0, 0), win(53.0, 0)];
        let s = net_summary_of(&net, 7);
        assert_eq!(s["latency_ms"].as_f64().unwrap(), 52.0);
        assert_eq!(s["latency_outliers"], 3);
        assert_eq!(s["latency_samples"], 4500);
        assert_eq!(s["packets_lost"], 7);
        let mut bad = net.clone();
        bad[2]["bitrate_mbps"] = json!(6_800_000.0);
        bad[2]["throughput_mbps"] = json!(6_800_000.0);
        let s2 = net_summary_of(&bad, 0);
        assert!(s2["bitrate_mbps"].as_f64().unwrap() < 400.0 && s2["throughput_mbps"].as_f64().unwrap() < 400.0, "{s2}");
        assert!(s["latency_p95_ms"].as_f64().unwrap() >= 53.0);
    }

    #[test]
    fn windows_without_latency_are_skipped() {
        let mut w = win(0.0, 900);
        w["total_latency_ms"] = serde_json::Value::Null;
        let s = net_summary_of(&[w, win(50.0, 0)], 0);
        assert_eq!(s["latency_ms"].as_f64().unwrap(), 50.0);
    }
}
