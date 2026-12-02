//! The network benchmark (`--benchmark-network <Mbps,...>`): the encoder's noise frames streamed to the headset at each bitrate step, judged
//! from ALVR's own client statistics; the result is the highest step the link held.
use crate::{client_stats, encoder::LiveCtx, events::event, logs, Shared};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Where the benchmark is: the step running, its settle and measure times, the counters at the start of the measure, the steps done.
pub(crate) struct BenchState {
    i: usize,
    start: Instant,
    measuring: bool,
    mstart: Instant,
    bytes0: u64,
    lost0: usize,
    frames0: usize,
    results: Vec<serde_json::Value>,
}

/// Highest bitrate step that held the frame rate without packet loss and without the network latency climbing (the link is
/// saturating), minus 10% headroom.
fn bench_recommendation(results: &[serde_json::Value], fps: f64) -> serde_json::Value {
    let f = |r: &serde_json::Value, k: &str| r[k].as_f64().unwrap_or(f64::NAN);
    let min_net = results.iter().map(|r| f(r, "network_ms")).filter(|x| x.is_finite()).fold(f64::MAX, f64::min);
    let mut best: Option<f64> = None;
    let judged: Vec<serde_json::Value> = results.iter().map(|r| {
        let (t, a) = (f(r, "target_mbps"), f(r, "actual_mbps"));
        let mut why = vec![];
        if !(f(r, "client_fps") >= 0.95 * fps) { why.push("headset fps dropped"); }
        if !(f(r, "packets_lost_per_s") <= 1.0) { why.push("packet loss"); }
        if !(f(r, "network_ms") <= min_net + 4.0) { why.push("network latency rising"); }
        if !(a >= 0.8 * t) { why.push("encoder could not reach the bitrate"); }
        if why.is_empty() && best.map_or(true, |b| t > b) {
            best = Some(t);
        }
        json!({ "target_mbps": t, "ok": why.is_empty(), "why": why })
    }).collect();
    json!({
        "steps": judged,
        "best_ok_mbps": best,
        "recommended_mbps": best.map(|b| (b * 0.9 / 10.0).round() * 10.0),
        "note": if best.is_none() { "no step passed: check the Wi-Fi link (5/6 GHz, close to the router) and try lower bitrates" } else { "" },
    })
}

/// One pass of the main loop while the benchmark runs (the headset is connected): starts the first step, measures, judges each step as it ends
/// and moves to the next. True when the benchmark is over (the result is out).
pub(crate) fn step(bench: &mut Option<BenchState>, steps: &[u32], l: &mut LiveCtx, shared: &Shared, origin: Instant, fps: f64, step_s: f64) -> bool {
    // Network benchmark: random frames (nothing for the encoder to reuse, so each frame costs the full bitrate) at each
    // bitrate step; 2 s to settle, then `bench_step_s` measured with ALVR's own client statistics.
    let now = Instant::now();
    let b = bench.get_or_insert_with(|| {
        l.bitrate_override = steps[0] as u64 * 1_000_000;
        event(origin, "bench_step_start", json!({ "step": 0, "target_mbps": steps[0] }));
        BenchState { i: 0, start: now, measuring: false, mstart: now, bytes0: 0, lost0: 0, frames0: 0, results: vec![] }
    });
    if !b.measuring && now.duration_since(b.start) >= Duration::from_secs(2) {
        client_stats::bench_window_start();
        b.measuring = true;
        b.mstart = now;
        b.bytes0 = shared.bytes_sent.load(Ordering::Relaxed);
        b.lost0 = client_stats::packets_lost_total();
        b.frames0 = shared.frames_sent.load(Ordering::Relaxed);
    }
    if b.measuring && now.duration_since(b.mstart).as_secs_f64() >= step_s {
        let secs = now.duration_since(b.mstart).as_secs_f64();
        let c = client_stats::bench_window_take().unwrap_or(json!({}));
        let r = json!({
            "target_mbps": steps[b.i],
            "actual_mbps": (shared.bytes_sent.load(Ordering::Relaxed) - b.bytes0) as f64 * 8.0 / secs / 1e6,
            "sent_fps": (shared.frames_sent.load(Ordering::Relaxed) - b.frames0) as f64 / secs,
            "packets_lost_per_s": (client_stats::packets_lost_total().saturating_sub(b.lost0)) as f64 / secs,
            "client_fps": c["client_fps"], "total_latency_ms": c["total_latency_ms"], "encode_ms": c["encode_ms"],
            "network_ms": c["network_ms"], "decode_ms": c["decode_ms"], "decoder_queue_ms": c["decoder_queue_ms"],
        });
        b.results.push(r.clone());
        // each step's verdict as it ends (the same rules as the result), and the ramp stops at the first step that fails: no higher bitrate can change the
        // answer (the highest clean step), and pushing on froze a Quest's picture (field, 2026-11-27: its decoder was rebuilt twice at 400 / 500 Mbps)
        let judged = bench_recommendation(&b.results, fps);
        let last = judged["steps"].as_array().and_then(|v| v.last()).cloned().unwrap_or(json!({}));
        let mut r = r;
        r["ok"] = last["ok"].clone();
        r["why"] = last["why"].clone();
        event(origin, "bench_step", r.clone());
        let failed = last["ok"] == json!(false);
        b.i += 1;
        if b.i < steps.len() && !failed {
            l.bitrate_override = steps[b.i] as u64 * 1_000_000;
            b.start = now;
            b.measuring = false;
            event(origin, "bench_step_start", json!({ "step": b.i, "target_mbps": steps[b.i] }));
        } else {
            let mut res = judged;
            if failed && b.i < steps.len() {
                res["stopped_at_mbps"] = json!(steps[b.i - 1]);   // the steps above it were not run
            }
            logs::general("INFO", &format!("network benchmark: {}", res));
            event(origin, "bench_result", res);
            return true;
        }
    }
    false
}
