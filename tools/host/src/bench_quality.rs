//! Benchmark phase 2 (docs/BENCHMARK_DESIGN.md): the local quality sweep, no headset needed (`--benchmark-quality`).
//! Each configuration (resolution, foveation, NVENC preset, spatial AQ, split encode) renders the benchmark scene through ALVR's
//! foveation pass and NVENC (nvenc/hostlib/bench.cpp) and gets: encode time, produced bitrate, slices per frame, and the quality the
//! headset would show (foveation-weighted PSNR in display space against a reference render). The search is pruned:
//!   a. preset curve P1..P5 at the current settings;
//!   b. resolution {0.8, 1.0, 1.2} x foveation {off, mild, strong} with the two best presets;
//!   c. at the three leaders: spatial AQ toggled, split encode forced.
//! Lab plan `nvenc` (perf-lab-201, 2026-12-13; docs/PERFORMANCE_FINDINGS.md lab plan step 5): a. then, at today's stream, the encoder options
//! one at a time (tuning, multi-pass, AQ mode, reference frames, weighted prediction) and the slower search traded for a faster preset
//! (P1 / P2 with two passes), to compare at equal encode time. `--bq-dump <dir>` writes each configuration's first frames as an HEVC file;
//! with `--bq-ref-frames N` one extra run first writes the encoder's input of the same frames (dump\reference.raw + .json), the reference of the
//! offline metrics (harness/nvenc_sweep.py). `--bq-motion look|turn|pan|walk` moves the camera on top of the scripted head (bench.cpp).
//! Configurations whose encode p95 exceeds 85% of the frame time are not real time (kept in the results, never proposed).
//! The proposals use the latency known here (encode); phase 3 adds network + decode per frame size.
use crate::{args::Args, encoder, events::event, fov, nvidia_profile, session, vision::Install};
use crate::nvh::{cstr, nvh_bench_close, nvh_bench_gpu, nvh_bench_open, nvh_bench_preview, nvh_bench_run, nvh_bench_set_dump, nvh_bench_set_ref_dump, nvh_gpu_sample, nvh_keepalive_start, nvh_keepalive_stop};
use serde_json::{json, Value};
use std::ffi::{c_char, CString};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Config {
    pub eye_w: i32,
    pub eye_h: i32,
    pub ref_w: i32,
    pub ref_h: i32,
    pub disp_w: i32,
    pub disp_h: i32,
    pub foveated: i32,
    pub fov_cs: [f32; 2],
    pub fov_sh: [f32; 2],
    pub fov_er: [f32; 2],
    pub preset: i32,
    pub aq: i32,
    pub split: i32,
    pub qp_map: i32,
    pub bitrate_mbps: f32,
    pub fps: f32,
    pub warmup: i32,
    pub frames: i32,
    pub metric_every: i32,
    pub metric_stride: i32,
    pub measure_quality: i32,
    pub t0: f64,
    pub fov: [f32; 8],
    pub ipd: f32,
    // lab (nvh.h): the encoder options of the `nvenc` plan, today's values otherwise
    pub tuning: i32,
    pub multipass: i32,
    pub max_ref_frames: i32,
    pub weighted_pred: i32,
    pub dump_frames: i32,
    pub motion: i32,
    pub ref_frames: i32,
    pub aq_strength: i32,
    pub unidir_b: i32,
    pub codec: i32,
    // lab (AV1 QP map calibration, 2026-12-14). The fields of Config and Result are nvh.h's, in its order (ffi_layout_tests)
    pub qp_center: i32,
    pub qp_edge: i32,
    pub qp_trans: f32,   // <= 0: the session's constants
}

#[repr(C)]
pub struct Result {
    pub enc_w: i32,
    pub enc_h: i32,
    pub recon: i32,
    pub recon_format: [c_char; 16],
    pub luma601: i32,
    pub y_gain: f32,
    pub y_offset: f32,
    pub encode_avg_ms: f64,
    pub encode_p50_ms: f64,
    pub encode_p95_ms: f64,
    pub encode_max_ms: f64,
    pub produced_mbps: f64,
    pub slices_per_frame: f64,
    pub metric_frames: i32,
    pub fw_psnr: f64,
    pub center_psnr: f64,
    pub periphery_psnr: f64,
    pub codec_psnr: f64,
    pub nvenc_engines: i32,
    pub note: [c_char; 256],
    pub error: [c_char; 256],
}

/// NVML samples (5 Hz) while the sweep runs: encode times are only comparable at the same clocks (a laptop GPU moves its video
/// clock with temperature and power limits; an idle-ish GPU drops its P-state).
struct ClockLog {
    rows: std::sync::Arc<std::sync::Mutex<Vec<(f64, Vec<String>)>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    t0: Instant,
}

impl ClockLog {
    fn start() -> Self {
        let rows = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let t0 = Instant::now();
        let (r, st) = (rows.clone(), stop.clone());
        std::thread::spawn(move || {
            while !st.load(std::sync::atomic::Ordering::SeqCst) {
                let mut b = [0 as c_char; 256];
                if unsafe { nvh_gpu_sample(b.as_mut_ptr(), 256) } > 0 {
                    let f: Vec<String> = cstr(&b).split(',').map(str::to_string).collect();
                    r.lock().unwrap().push((t0.elapsed().as_secs_f64(), f));
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        Self { rows, stop, t0 }
    }
    /// median graphics / video clock, P-states, max temperature and power between two times (s since start)
    fn window(&self, a: f64, b: f64) -> Value {
        let rows = self.rows.lock().unwrap();
        let w: Vec<&Vec<String>> = rows.iter().filter(|(t, _)| *t >= a && *t <= b).map(|(_, f)| f).collect();
        if w.is_empty() {
            return Value::Null;
        }
        let med = |i: usize| {
            let mut v: Vec<f64> = w.iter().filter_map(|f| f.get(i)?.parse().ok()).collect();
            crate::stats::sort_f64(&mut v);
            crate::stats::pct_floor(&v, 0.5)
        };
        let max = |i: usize| w.iter().filter_map(|f| f.get(i)?.parse::<f64>().ok()).fold(0.0, f64::max);
        let mut ps: Vec<String> = w.iter().filter_map(|f| f.get(9).cloned()).collect();
        ps.dedup();
        json!({ "graphics_mhz": med(4), "video_mhz": med(6), "encoder_pct": med(2), "power_w": max(7), "temp_c": max(8), "pstates": ps, "samples": w.len() })
    }
    fn now(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }
}

impl Drop for ClockLog {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// What the sweep starts from: the session's stream (or the headset's last views) and the link budget.
pub struct Base {
    pub eye_w: i32,
    pub eye_h: i32,
    pub fps: f64,
    pub foveated: bool,
    /// center size x/y, center shift x/y, edge ratio x/y
    pub geom: [f32; 6],
    pub preset: i32,
    pub aq: i32,
    pub split: i32,
    /// NVENC tuning (2 low latency), multi-pass (0 off), reference frames (-1 the preset's), weighted prediction (0 off): today's profile
    pub tuning: i32,
    pub multipass: i32,
    pub max_ref: i32,
    pub wp: i32,
    pub qp_map: bool,
    pub bitrate_mbps: f64,
    pub fov: [f32; 8],
    pub ipd: f32,
    pub engines: i32,
}

pub struct Options {
    pub warmup: i32,
    pub frames: i32,
    pub metric_every: i32,
    pub metric_stride: i32,
    pub out: Option<std::path::PathBuf>,
    pub preview: Option<std::path::PathBuf>,
    /// "full" (a+b+c) or "quick" (current settings + presets only); lab plans "qpcal", "ramp" (the warp's QP ramp), "av1", "nvenc"
    pub plan: String,
    /// reference render = display grid x this (1: what the game renders at the headset's size, so the score is what streaming
    /// loses; 2: a 2x supersampled render, an absolute reference that also scores the game's own anti-aliasing)
    pub ref_scale: i32,
    /// GPU keep-alive duty (%, 0 = off): a lightly loaded GPU drops to P2/P3 and NVENC slows down ~1.5x, as without a game
    pub keepalive: i32,
    /// lab: each configuration's bitstream (frames 0 .. warmup + dump_frames - 1) into this folder
    pub dump: Option<std::path::PathBuf>,
    pub dump_frames: i32,
    /// the camera on top of the scripted head (0 look, 1 turn, 2 pan, 3 walk) and the encoder-input frames dumped once (0 = none)
    pub motion: i32,
    pub ref_frames: i32,
}

#[derive(Clone, Copy, PartialEq)]
struct Knobs {
    scale: f32,
    fov_level: u8, // 0 off, 1 mild, 2 strong (or the session's geometry when it is on)
    preset: i32,
    aq: i32,
    split: i32,
    tuning: i32,
    multipass: i32,
    max_ref: i32,
    wp: i32,
    aq_strength: i32,
    unidir_b: i32,
    codec: i32,
    qp: i32,      // lab (qpcal): -1 the plan's rule (foveated HEVC only), 0 off, 1 on
    qpc: i32,     // the map's centre / edge delta and transition for this arm; qpt <= 0: the session's
    qpe: i32,
    qpt: f32,
    mbps: f32,    // > 0: this arm's bitrate (else the session's)
}

/// Foveation levels: off, mild (edge ratio 2.5 / 3), strong (the session's geometry if it has one, else ALVR's 4 / 5). The center
/// region and shift stay the session's.
fn fov_geom(base: &Base, level: u8) -> (bool, [f32; 6]) {
    let g = base.geom;
    let (cs, sh) = ([g[0], g[1]], [g[2], g[3]]);
    match level {
        0 => (false, g),
        1 => (true, [cs[0], cs[1], sh[0], sh[1], 2.5, 3.0]),
        _ => (true, if base.foveated { g } else { [cs[0], cs[1], sh[0], sh[1], 4.0, 5.0] }),
    }
}

/// the benchmark camera's name (Options::motion, bench.cpp RenderBenchFrame)
fn motion_name(m: i32) -> &'static str {
    ["look", "turn", "pan", "walk"].get(m as usize).copied().unwrap_or("?")
}

fn round32(v: f32) -> i32 {
    ((v / 32.0).round() as i32).max(1) * 32
}

fn label(k: &Knobs) -> String {
    let mut l = format!(
        "{}% {} P{} AQ {} split {}",
        (k.scale * 100.0).round(),
        ["no foveation", "mild foveation", "strong foveation"][k.fov_level as usize],
        k.preset,
        match k.aq { 1 => "on", 2 => "temporal", 3 => "spatial+temporal", _ => "off" },
        match k.split { 15 => "off".to_string(), 0 => "auto".to_string(), 1 => "forced".to_string(), n => format!("{n}") }
    );
    // the lab options only when they differ from the profile's (the labels of the other plans stay as they were)
    if k.unidir_b > 0 {
        l += &format!(" uniB{}", k.unidir_b);
    }
    if k.codec == 2 {
        l += " AV1";
    }
    if k.tuning != 2 {
        l += match k.tuning { 1 => " tuning HQ", 3 => " tuning ULL", _ => " tuning ?" };
    }
    if k.multipass != 0 {
        l += if k.multipass == 1 { " 2-pass quarter" } else { " 2-pass full" };
    }
    if k.max_ref != -1 {
        l += &format!(" refs {}", k.max_ref);
    }
    if k.wp != 0 {
        l += " WP";
    }
    if k.aq_strength != 0 {
        l += &format!(" AQ strength {}", k.aq_strength);
    }
    if k.qp == 0 {
        l += " map off";
    } else if k.qp == 1 {
        l += &if k.qpt > 0.0 { format!(" map {}/{} T{}", k.qpc, k.qpe, k.qpt) } else { " map".to_string() };
    }
    if k.mbps > 0.0 {
        l += &format!(" @{}", k.mbps);
    }
    l
}

pub fn run(origin: Instant, scene: &Path, base: &Base, opt: &Options, event: &dyn Fn(Instant, &str, Value)) -> i32 {
    let t_start = Instant::now();
    let mut err = [0 as c_char; 256];
    let cpath = CString::new(scene.to_string_lossy().as_bytes()).unwrap();
    let b = unsafe { nvh_bench_open(cpath.as_ptr(), err.as_mut_ptr(), 256) };
    if b.is_null() {
        let e = cstr(&err);
        event(origin, "bq_error", json!({ "message": format!("benchmark scene: {e}"), "scene": scene }));
        crate::logs::general("ERROR", &format!("quality benchmark: cannot load the scene {}: {e}", scene.display()));
        return 5;
    }
    let mut gpu = [0 as c_char; 128];
    unsafe { nvh_bench_gpu(b, gpu.as_mut_ptr(), 128) };
    let budget_ms = 1000.0 / base.fps;
    // quality is measured on the display grid (the session's eye size, what the client resamples to)
    let (disp_w, disp_h) = (base.eye_w, base.eye_h);
    let rs = opt.ref_scale.clamp(1, 2);
    let (ref_w, ref_h) = (disp_w * rs, disp_h * rs);
    event(origin, "bq_start", json!({
        "gpu": cstr(&gpu), "scene": scene, "eye": [base.eye_w, base.eye_h], "display_eye": [disp_w, disp_h], "reference_eye": [ref_w, ref_h], "fps": base.fps,
        "bitrate_mbps": base.bitrate_mbps, "fov_tan": base.fov, "ipd": base.ipd, "nvenc_engines": base.engines, "plan": opt.plan,
        "motion": motion_name(opt.motion),
        "frames": opt.frames, "warmup": opt.warmup, "metric_every": opt.metric_every, "keepalive_pct": opt.keepalive,
    }));
    if let Some(p) = &opt.preview {
        // a quarter-size frame of what is encoded (check the render)
        let (w, h) = (round32(base.eye_w as f32 / 4.0), round32(base.eye_h as f32 / 4.0));
        let mut px = vec![0u8; (w * 2 * h * 4) as usize];
        let n = unsafe { nvh_bench_preview(b, w, h, 2.0, base.fov.as_ptr(), base.ipd, px.as_mut_ptr(), px.len() as i32) };
        if n > 0 {
            let ok = write_png(p, (w * 2) as u32, h as u32, &px).is_ok();
            event(origin, "bq_preview", json!({ "path": p, "size": [w * 2, h], "written": ok }));
        }
    }

    let clocks = ClockLog::start();
    let keep = if opt.keepalive > 0 { unsafe { nvh_keepalive_start(opt.keepalive) } } else { std::ptr::null_mut() };
    if !keep.is_null() {
        std::thread::sleep(std::time::Duration::from_millis(2500)); // the driver raises the clocks over ~1-2 s of load
    }
    // the C and Rust bench structs must be the same (2026-12-14: a field added in two places ran "AV1" as HEVC unidirectional B). The field
    // order is checked by the unit test ffi_layout_tests; this catches a C++ library built from other sources
    let (c_cfg, c_res) = unsafe { (crate::nvh::nvh_bench_config_size(), crate::nvh::nvh_bench_result_size()) };
    if c_cfg != std::mem::size_of::<Config>() || c_res != std::mem::size_of::<Result>() {
        event(origin, "bq_error", json!({ "message": format!("bench struct layout differs (nvh.h against bench_quality.rs): Config C {c_cfg} / Rust {} bytes, Result C {c_res} / Rust {} bytes",
            std::mem::size_of::<Config>(), std::mem::size_of::<Result>()) }));
        unsafe { nvh_bench_close(b) };
        return 1;
    }
    let mut results: Vec<(Knobs, Value)> = vec![];
    if let Some(d) = &opt.dump {
        std::fs::create_dir_all(d).ok();
    }
    let measure = |k: Knobs, results: &mut Vec<(Knobs, Value)>| -> Option<Value> {
        if let Some((_, v)) = results.iter().find(|(x, _)| *x == k) {
            return Some(v.clone());
        }
        // lab: this configuration's bitstream file (set before each run: the C side forgets it after one)
        let dump = opt.dump.as_ref().filter(|_| opt.dump_frames > 0).map(|d| {
            let name: String = label(&k).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
            d.join(format!("{:02}_{name}.hevc", results.len()))
        });
        let cdump = dump.as_ref().map(|p| CString::new(p.to_string_lossy().as_bytes()).unwrap());
        unsafe { nvh_bench_set_dump(cdump.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())) };
        let (foveated, g) = fov_geom(base, k.fov_level);
        let cfg = Config {
            eye_w: round32(base.eye_w as f32 * k.scale),
            eye_h: round32(base.eye_h as f32 * k.scale),
            ref_w,
            ref_h,
            disp_w,
            disp_h,
            foveated: foveated as i32,
            fov_cs: [g[0], g[1]],
            fov_sh: [g[2], g[3]],
            fov_er: [g[4], g[5]],
            preset: k.preset,
            aq: k.aq,
            split: k.split,
            qp_map: if k.qp >= 0 { k.qp } else { (base.qp_map && foveated && k.codec != 2) as i32 },   // lab: the av1 plan's AV1 arms without the map
            bitrate_mbps: if k.mbps > 0.0 { k.mbps } else { base.bitrate_mbps as f32 },
            fps: base.fps as f32,
            warmup: opt.warmup,
            frames: opt.frames,
            metric_every: opt.metric_every,
            metric_stride: opt.metric_stride,
            measure_quality: 1,   // lab: AV1 too (its arms stalled until 2026-12-14 night because of a struct order bug, not the recon output)
            t0: 2.0,
            fov: base.fov,
            ipd: base.ipd,
            tuning: k.tuning,
            multipass: k.multipass,
            max_ref_frames: k.max_ref,
            weighted_pred: k.wp,
            unidir_b: k.unidir_b,
            codec: k.codec,
            dump_frames: if dump.is_some() { opt.dump_frames } else { 0 },
            motion: opt.motion,
            ref_frames: 0,
            aq_strength: k.aq_strength,
            qp_center: k.qpc,
            qp_edge: k.qpe,
            qp_trans: k.qpt,
        };
        let mut r: Result = unsafe { std::mem::zeroed() };
        let t = Instant::now();
        let c0 = clocks.now();
        let ok = unsafe { nvh_bench_run(b, &cfg, &mut r) } != 0;
        let gpu_clocks = clocks.window(c0, clocks.now());
        let v = json!({
            "label": label(&k), "scale": k.scale, "eye": [cfg.eye_w, cfg.eye_h], "foveation": k.fov_level, "foveated": foveated,
            "geometry": g, "preset": k.preset, "aq": k.aq, "split": k.split, "qp_map": cfg.qp_map,
            "tuning": k.tuning, "multipass": k.multipass, "max_ref_frames": k.max_ref, "weighted_pred": k.wp, "unidir_b": k.unidir_b, "codec": k.codec, "aq_strength": k.aq_strength, "motion": opt.motion,
            "qp_center": k.qpc, "qp_edge": k.qpe, "qp_trans": k.qpt, "bitrate_target": cfg.bitrate_mbps,
            "dump": dump.as_ref().map(|p| p.to_string_lossy().to_string()), "dump_frames": cfg.dump_frames,
            "ok": ok, "error": cstr(&r.error), "note": cstr(&r.note),
            "encoded": [r.enc_w, r.enc_h], "encoded_mpix": r.enc_w as f64 * r.enc_h as f64 / 1e6,
            "encode_ms": { "avg": r.encode_avg_ms, "p50": r.encode_p50_ms, "p95": r.encode_p95_ms, "max": r.encode_max_ms },
            // no measured frame, no verdict (2.0.5, audit 2026-12-17 H2: --bq-frames 0 read realtime with a p95 of 0)
            "realtime": ok && cfg.frames > 0 && r.encode_p95_ms > 0.0 && r.encode_p95_ms <= budget_ms * 0.85, "measured_frames": cfg.frames,
            "produced_mbps": r.produced_mbps, "slices_per_frame": r.slices_per_frame,
            "recon": r.recon, "recon_format": cstr(&r.recon_format), "luma": if r.luma601 != 0 { "bt601" } else { "bt709" },
            "y_fit": [r.y_gain, r.y_offset], "metric_frames": r.metric_frames, "nvenc_engines": r.nvenc_engines,
            "psnr": { "weighted": r.fw_psnr, "center": r.center_psnr, "periphery": r.periphery_psnr, "codec": r.codec_psnr },
            "seconds": t.elapsed().as_secs_f64(), "gpu": gpu_clocks,
        });
        event(origin, "bq_result", v.clone());
        results.push((k, v.clone()));
        Some(v)
    };
    let q = |v: &Value| v["psnr"]["weighted"].as_f64().unwrap_or(0.0);
    let p95 = |v: &Value| v["encode_ms"]["p95"].as_f64().unwrap_or(f64::MAX);
    let valid = |v: &Value| v["realtime"] == true && v["recon"] == 1 && v["metric_frames"].as_i64().unwrap_or(0) > 0;

    let cur_level = if base.foveated { 2 } else { 0 };
    let today = Knobs {
        scale: 1.0, fov_level: cur_level, preset: base.preset, aq: base.aq, split: base.split,
        tuning: base.tuning, multipass: base.multipass, max_ref: base.max_ref, wp: base.wp, aq_strength: 0, unidir_b: 0, codec: 1,
        qp: -1, qpc: 0, qpe: 0, qpt: 0.0, mbps: 0.0,
    };
    // lab: the encoder's input of the dumped frames, once (identical for every configuration of the sweep: same stream size, foveation and
    // camera), as the reference of the offline metrics. Its own run: the read-back stalls the GPU, so its timings are not used.
    if let (Some(dir), true) = (&opt.dump, opt.ref_frames > 0) {
        let (foveated, g) = fov_geom(base, today.fov_level);
        let cfg = Config {
            eye_w: base.eye_w, eye_h: base.eye_h, ref_w, ref_h, disp_w, disp_h, foveated: foveated as i32,
            fov_cs: [g[0], g[1]], fov_sh: [g[2], g[3]], fov_er: [g[4], g[5]],
            preset: today.preset, aq: today.aq, split: today.split, qp_map: (base.qp_map && foveated) as i32,
            bitrate_mbps: base.bitrate_mbps as f32, fps: base.fps as f32, warmup: opt.warmup, frames: opt.ref_frames.max(1),
            metric_every: opt.metric_every, metric_stride: opt.metric_stride, measure_quality: 0, t0: 2.0, fov: base.fov, ipd: base.ipd,
            tuning: today.tuning, multipass: today.multipass, max_ref_frames: today.max_ref, weighted_pred: today.wp, dump_frames: 0,
            motion: opt.motion, ref_frames: opt.ref_frames, aq_strength: 0, unidir_b: 0, codec: 1, qp_center: 0, qp_edge: 0, qp_trans: 0.0,
        };
        let path = dir.join("reference.raw");
        let cpath = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let mut r: Result = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            nvh_bench_set_ref_dump(cpath.as_ptr());
            nvh_bench_run(b, &cfg, &mut r)
        } != 0;
        event(origin, "bq_reference", json!({ "path": path, "ok": ok, "error": cstr(&r.error), "note": cstr(&r.note), "encoded": [r.enc_w, r.enc_h],
            "first_frame": opt.warmup, "frames": opt.ref_frames }));
    }
    // a. preset curve
    // lab (TEMPORARY, AV1 stall, 2026-12-14): AIRFRAMEXR_BQ_SKIP_HEVC skips the HEVC preset curve (the av1 plan's AV1 arms run first)
    if std::env::var_os("AIRFRAMEXR_BQ_SKIP_HEVC").is_none() {
        for p in 1..=5 {
            measure(Knobs { preset: p, ..today }, &mut results);
        }
    }
    if opt.plan == "qpcal" {
        // lab (2026-12-14): the AV1 QP map's deltas against HEVC's, at P4 split 3 (the arms of docs/QP_MAP_TUNING.md: each map arm at two
        // targets, read at the bits of the codec's map-off arm). Each layout at its production ramp (nvidia_profile.rs).
        let base_mbps = base.bitrate_mbps as f32;
        let hi = (base.bitrate_mbps * 1.3).round() as f32;
        for (fov_level, t) in [(0u8, nvidia_profile::QP_MAP_TRANSITION_FULL_FRAME as f32), (2u8, nvidia_profile::QP_MAP_TRANSITION as f32)] {
            let w = Knobs { fov_level, preset: 4, split: 3, ..today };
            measure(Knobs { codec: 1, qp: 0, mbps: base_mbps, ..w }, &mut results);
            for m in [base_mbps, hi] {
                measure(Knobs { codec: 1, qp: 1, qpc: -3, qpe: 6, qpt: t, mbps: m, ..w }, &mut results);
            }
            measure(Knobs { codec: 2, qp: 0, mbps: base_mbps, ..w }, &mut results);
            let scales: &[i32] = if fov_level == 0 { &[1, 2, 3, 4] } else { &[2, 4] };
            for &sc in scales {
                for m in [base_mbps, hi] {
                    measure(Knobs { codec: 2, qp: 1, qpc: -3 * sc, qpe: 6 * sc, qpt: t, mbps: m, ..w }, &mut results);
                }
            }
        }
    }
    if opt.plan == "ramp" {
        // the warp's ramp (2026-12-25, docs/QP_MAP_TUNING.md): the warped frame (the session's geometry when it is foveated) at the production
        // ramp and at the whole frame's, HEVC -3 / +6, at the base bitrate and at 60 % of it; each map arm at two targets, read at the bits of the
        // map-off arm, as in qpcal
        for m0 in [base.bitrate_mbps as f32, (base.bitrate_mbps * 0.6).round() as f32] {
            let w = Knobs { fov_level: 2, preset: 4, split: 3, codec: 1, ..today };
            measure(Knobs { qp: 0, mbps: m0, ..w }, &mut results);
            for t in [nvidia_profile::QP_MAP_TRANSITION as f32, nvidia_profile::QP_MAP_TRANSITION_FULL_FRAME as f32] {
                for m in [m0, (m0 * 1.3).round()] {
                    measure(Knobs { qp: 1, qpc: -3, qpe: 6, qpt: t, mbps: m, ..w }, &mut results);
                }
            }
        }
    }
    if opt.plan == "av1" {
        // lab (2026-12-14): AV1 against HEVC at the presets in use, timing and the benchmark's own numbers (the AV1 bitstream is not decoded offline here)
        for preset in [3, 4, 5] {
            measure(Knobs { preset, codec: 2, ..today }, &mut results);
        }
        for split in [15, 0, 2] {   // off, auto, two bands: is it the split that stalls AV1?
            measure(Knobs { preset: 4, codec: 2, split, ..today }, &mut results);
        }
    }
    if opt.plan == "nvenc" {
        // d. (lab) one option at a time at today's stream and preset, then the slower search traded for a faster preset: the pairs to read
        // at equal encode time (P1 / P2 with two passes against P3 / P4 with one, the preset curve above)
        for tuning in [1, 3] {
            measure(Knobs { tuning, ..today }, &mut results);
        }
        for multipass in [1, 2] {
            measure(Knobs { multipass, ..today }, &mut results);
        }
        for aq in [0, 1, 2, 3] {
            measure(Knobs { aq, ..today }, &mut results);
        }
        for aq_strength in [3, 8, 15] {   // spatial AQ's strength (today: the driver's choice)
            measure(Knobs { aq: 1, aq_strength, ..today }, &mut results);
        }
        for max_ref in [1, 4] {
            measure(Knobs { max_ref, ..today }, &mut results);
        }
        measure(Knobs { wp: if today.wp == 0 { 1 } else { 0 }, ..today }, &mut results);
        for preset in [1, 2] {
            for multipass in [1, 2] {
                measure(Knobs { preset, multipass, ..today }, &mut results);
            }
        }
        // e. (lab, the 2026-12-14 report) P4 with the quarter-resolution pass, and the split modes at P3 and P4 (off, auto, forced, two, three bands: a
        // GPU with fewer engines reports the ones it cannot run as size-limited)
        measure(Knobs { preset: 4, multipass: 1, ..today }, &mut results);
        // unidirectional B-frames at P3 and P4: frameIntervalP 1 (every frame B, nothing held back) and 2 (NVENC holds one frame: the wrapper's
        // NEED_MORE_INPUT path, the 2026-12-14 stall)
        for preset in [3, 4] {
            for unidir_b in [1, 2] {
                measure(Knobs { preset, unidir_b, ..today }, &mut results);
            }
        }
        for preset in [3, 4] {
            for split in [15, 0, 1, 2, 3] {
                measure(Knobs { preset, split, ..today }, &mut results);
            }
        }
    } else if opt.plan != "quick" && opt.plan != "av1" && opt.plan != "qpcal" && opt.plan != "ramp" {
        // the two best presets: the best quality that is real time, and the fastest within 0.3 dB of it
        let curve: Vec<(i32, Value)> = results.iter().map(|(k, v)| (k.preset, v.clone())).collect();
        let rt: Vec<&(i32, Value)> = curve.iter().filter(|(_, v)| valid(v)).collect();
        let mut presets: Vec<i32> = vec![];
        if let Some(best) = rt.iter().max_by(|a, b| q(&a.1).partial_cmp(&q(&b.1)).unwrap()) {
            presets.push(best.0);
            if let Some(fast) = rt.iter().filter(|(_, v)| q(v) >= q(&best.1) - 0.3).min_by(|a, b| p95(&a.1).partial_cmp(&p95(&b.1)).unwrap()) {
                if fast.0 != best.0 {
                    presets.push(fast.0);
                }
            }
        }
        if presets.len() < 2 {
            for p in [base.preset, 1, 3] {
                if !presets.contains(&p) && presets.len() < 2 {
                    presets.push(p);
                }
            }
        }
        // b. resolution x foveation
        for &p in &presets {
            for scale in [0.8f32, 1.0, 1.2] {
                for level in [0u8, 1, 2] {
                    measure(Knobs { scale, fov_level: level, preset: p, ..today }, &mut results);
                }
            }
        }
        // c. AQ and split at the three leaders
        let mut leaders: Vec<(Knobs, Value)> = results.iter().filter(|(_, v)| valid(v)).cloned().collect();
        leaders.sort_by(|a, b| q(&b.1).partial_cmp(&q(&a.1)).unwrap());
        leaders.truncate(3);
        let engines = results.iter().filter_map(|(_, v)| v["nvenc_engines"].as_i64()).max().unwrap_or(base.engines as i64);
        let forced_split = match engines { n if n >= 3 => 3, 2 => 2, _ => 1 };
        for (k, _) in leaders {
            measure(Knobs { aq: if k.aq == 1 { 0 } else { 1 }, ..k }, &mut results);
            for split in [15, forced_split] {
                if split != k.split {
                    measure(Knobs { split, ..k }, &mut results);
                }
            }
        }
    }
    unsafe { nvh_bench_close(b) };
    if !keep.is_null() {
        unsafe { nvh_keepalive_stop(keep) };
    }

    let all: Vec<Value> = results.iter().map(|(_, v)| v.clone()).collect();
    let today_v = results.iter().find(|(k, _)| *k == today).map(|(_, v)| v.clone());
    let props = proposals(&all, today_v.as_ref(), budget_ms);
    let engines = all.iter().filter_map(|v| v["nvenc_engines"].as_i64()).max().unwrap_or(base.engines as i64) as i32;
    let split_check = split_check(&all, engines);
    // clock stability: the video (NVENC) clock across configurations
    let vclk: Vec<f64> = all.iter().filter_map(|v| v["gpu"]["video_mhz"].as_f64()).filter(|c| *c > 0.0).collect();
    let (vmin, vmax) = (vclk.iter().cloned().fold(f64::MAX, f64::min), vclk.iter().cloned().fold(0.0, f64::max));
    let clock_stable = vclk.is_empty() || vmin >= vmax * 0.9;
    let clock_check = json!({ "video_mhz_min": if vclk.is_empty() { Value::Null } else { json!(vmin) }, "video_mhz_max": vmax, "stable": clock_stable,
        "note": if clock_stable { "NVENC clock steady: encode times are comparable" } else { "NVENC clock varied by more than 10% during the benchmark (temperature / power limit): encode times are not comparable; plug in a laptop, close GPU-heavy apps and run it again" } });
    if !clock_stable {
        crate::logs::general("WARN", &format!("quality benchmark: NVENC clock varied {vmin:.0}-{vmax:.0} MHz; encode times are not comparable"));
    }
    let summary = json!({
        "gpu_clocks": clock_check,
        "version": 1, "seconds": t_start.elapsed().as_secs_f64(), "gpu": cstr(&gpu), "fps": base.fps, "bitrate_mbps": base.bitrate_mbps,
        "budget_ms": budget_ms, "realtime_limit_ms": budget_ms * 0.85, "reference_eye": [ref_w, ref_h], "today": today_v,
        "split_encode": split_check, "proposals": props, "latency_basis": "encode p95 only (network + decode come from the headset phase)",
        "results": all,
    });
    event(origin, "bq_summary", summary.clone());
    if let Some(p) = &opt.out {
        std::fs::write(p, serde_json::to_string_pretty(&summary).unwrap()).ok();
    }
    let line = |name: &str| -> String {
        props[name].as_object().map(|o| format!("{name}: {} ({:.1} dB, encode p95 {:.1} ms)", o["label"].as_str().unwrap_or("?"),
            o["psnr"]["weighted"].as_f64().unwrap_or(0.0), o["encode_ms"]["p95"].as_f64().unwrap_or(0.0))).unwrap_or_else(|| format!("{name}: none"))
    };
    crate::logs::general("INFO", &format!(
        "quality benchmark: {} configurations in {:.0} s at {:.0} Mbps | {} | {} | {}",
        all.len(), t_start.elapsed().as_secs_f64(), base.bitrate_mbps, line("lowest_latency"), line("recommended"), line("best_quality")
    ));
    0
}

/// Pareto front of (latency, quality) among the real-time configurations, and the three proposals:
/// lowest latency within 2 dB of the best quality; the knee of the front; the best quality within +8 ms of the fastest.
pub fn proposals(all: &[Value], today: Option<&Value>, _budget_ms: f64) -> Value {
    // quality compared at 0.1 dB: smaller differences are noise, the faster configuration wins them
    let q = |v: &Value| (v["psnr"]["weighted"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0;
    let lat = |v: &Value| v["latency_ms"].as_f64().unwrap_or_else(|| v["encode_ms"]["p95"].as_f64().unwrap_or(f64::MAX));
    let valid: Vec<&Value> = all.iter().filter(|v| v["realtime"] == true && v["recon"] == 1 && v["metric_frames"].as_i64().unwrap_or(0) > 0).collect();
    if valid.is_empty() {
        return json!({ "lowest_latency": null, "recommended": null, "best_quality": null, "front": [],
            "reason": "no configuration encodes in real time with a usable reconstruction" });
    }
    let mut front: Vec<&Value> = valid.iter().copied().filter(|v| !valid.iter().any(|o| (lat(o) <= lat(v) && q(o) > q(v)) || (lat(o) < lat(v) && q(o) >= q(v)))).collect();
    front.sort_by(|a, b| lat(a).partial_cmp(&lat(b)).unwrap());
    let best_q = valid.iter().map(|v| q(v)).fold(f64::MIN, f64::max);
    let min_lat = valid.iter().map(|v| lat(v)).fold(f64::MAX, f64::min);
    let lowest = valid.iter().filter(|v| q(v) >= best_q - 2.0).min_by(|a, b| lat(a).partial_cmp(&lat(b)).unwrap()).copied();
    // (equal quality: the faster one)
    let best = valid.iter().filter(|v| lat(v) <= min_lat + 8.0)
        .max_by(|a, b| q(a).partial_cmp(&q(b)).unwrap().then(lat(b).partial_cmp(&lat(a)).unwrap())).copied();
    // knee: the front point farthest from the chord between its ends (latency and quality normalized to the front's ranges)
    let knee = if front.len() >= 3 {
        let (l0, l1) = (lat(front[0]), lat(front[front.len() - 1]));
        let (q0, q1) = (q(front[0]), q(front[front.len() - 1]));
        let (dl, dq) = ((l1 - l0).max(1e-6), (q1 - q0).max(1e-6));
        front.iter().copied().max_by(|a, b| {
            let d = |v: &Value| ((q(v) - q0) / dq) - ((lat(v) - l0) / dl);
            d(a).partial_cmp(&d(b)).unwrap()
        })
    } else {
        front.last().copied()
    };
    let with_delta = |v: Option<&Value>| -> Value {
        match v {
            None => Value::Null,
            Some(v) => {
                let mut o = v.clone();
                if let Some(t) = today {
                    o["vs_today"] = json!({ "psnr_db": q(v) - q(t), "latency_ms": lat(v) - lat(t) });
                }
                o
            }
        }
    };
    json!({
        "lowest_latency": with_delta(lowest), "recommended": with_delta(knee), "best_quality": with_delta(best),
        "front": front.iter().map(|v| json!({ "label": v["label"], "latency_ms": lat(v), "psnr": q(v) })).collect::<Vec<_>>(),
    })
}

/// Whether split encode actually split the frame (slices per frame > 1 with split forced).
fn split_check(all: &[Value], engines: i32) -> Value {
    let forced: Vec<&Value> = all.iter().filter(|v| matches!(v["split"].as_i64(), Some(1..=3))).collect();
    let slices = forced.iter().filter_map(|v| v["slices_per_frame"].as_f64()).fold(0.0f64, f64::max);
    json!({
        "nvenc_engines": engines, "tested": !forced.is_empty(), "max_slices_per_frame": slices,
        "working": !forced.is_empty() && slices > 1.5,
        "note": if engines < 2 { "this GPU has one NVENC engine: split encode cannot split" } else if forced.is_empty() { "not tested" } else if slices > 1.5 { "NVENC split the frame" } else { "requested but NVENC encoded one slice" },
    })
}

/// Minimal PNG (RGB, stored deflate blocks): a preview for checks, no image crate needed.
fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> std::io::Result<()> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    let mut raw = Vec::with_capacity(((w * 3 + 1) * h) as usize);
    for y in 0..h as usize {
        raw.push(0u8);
        for x in 0..w as usize {
            let p = &rgba[(y * w as usize + x) * 4..][..3];
            raw.extend_from_slice(p);
        }
    }
    let mut z = vec![0x78u8, 0x01];
    for (i, chunk) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        let n = chunk.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    let (mut a, mut bb) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        bb = (bb + a) % 65521;
    }
    z.extend_from_slice(&((bb << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |ty: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = ty.to_vec();
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = vec![];
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, out)
}

/// The benchmark scene: `--bench-scene`, else `bench\littlest_tokyo.vab` in the install folder, else in the package the host runs from.
pub(crate) fn scene_path(args: &Args, install: Option<&Install>) -> PathBuf {
    // the package root: the host sits in <root>\bin\
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .map(|d| if d.file_name().map(|n| n.eq_ignore_ascii_case("bin")).unwrap_or(false) { d.parent().map(|p| p.to_path_buf()).unwrap_or(d) } else { d });
    args.bench_scene.clone().unwrap_or_else(|| install.map(|i| i.dir.clone()).or(exe_dir).unwrap_or_default().join("bench").join("littlest_tokyo.vab"))
}

/// `--benchmark-quality` from the command line: the sweep from the session's stream settings, the headset's last views and the
/// bitrate (`--bench-mbps`, else the session's constant bitrate). Results: `bq_*` events, `--bq-out` JSON, a general log line.
pub(crate) fn run_from_args(origin: Instant, args: &Args, layout: &alvr_filesystem::Layout, install: Option<&Install>) -> i32 {
    let session = layout.session();
    let host_keys = [(c"idle_rgb", 0x00FF00i64), (c"gpu_thread_priority", 0)];
    let qp_on = args.qp_map.unwrap_or(nvidia_profile::QP_MAP_ENABLED);
    // the stream as the streamer would build it (the session's settings, docs/PLAN_CODEC_GENERIC_ENCODER.md 4.2); --width / --height / --fps override
    let cfg = match session::stream_from_settings(&session) {
        Ok(c) => c,
        Err(m) => {
            event(origin, "bq_error", json!({ "message": m }));
            return 2;
        }
    };
    encoder::configure_encoder(&cfg, args.split_encode, qp_on, args.encode_mask.as_ref(), args.mask_fill.unwrap_or(false), &host_keys);
    let s = session::load(&session).unwrap_or(json!({}));
    // a size or ratio of 0 is not set (ALVR's defaults then); a shift of 0 is a real value
    let g = |i: usize, d: f64| { let v = cfg.geom[i]; (if v.is_finite() && (i == 2 || i == 3 || v > 0.0) { v } else { d }) as f32 };
    let (fov, ipd) = fov::views_or_default(&args.config_dir);
    let base = Base {
        eye_w: args.width.map(|w| w / 2).filter(|v| *v > 0).unwrap_or(cfg.eye_w as i32),
        eye_h: args.height.filter(|v| *v > 0).unwrap_or(cfg.eye_h as i32),
        fps: if args.fps_explicit { args.fps } else { cfg.fps },
        // an encode profile given to the benchmark decides the warp as it does for the streamer (2.0.5, audit 2026-12-17 H2: without --live the
        // profile only changed the session in the live branch, and the sweep measured the session's warped frame under a full-frame label)
        foveated: match args.encode_profile {
            nvidia_profile::EncodeProfile::Session => cfg.foveated,
            nvidia_profile::EncodeProfile::Foveated => true,
            nvidia_profile::EncodeProfile::QpMap | nvidia_profile::EncodeProfile::FullFrame => false,
        },
        geom: [g(0, 0.45), g(1, 0.4), g(2, 0.4), g(3, 0.1), g(4, 4.0), g(5, 5.0)],
        preset: nvidia_profile::NVH_KEYS.iter().find(|(k, _)| *k == "nvenc_quality_preset").map(|(_, v)| *v as i32).unwrap_or(3),
        aq: nvidia_profile::NVH_KEYS.iter().find(|(k, _)| *k == "nvenc_adaptive_quantization_mode").map(|(_, v)| *v as i32).unwrap_or(1),
        split: args.split_encode as i32,
        tuning: nvidia_profile::NVH_KEYS.iter().find(|(k, _)| *k == "nvenc_tuning_preset").map(|(_, v)| *v as i32).unwrap_or(2),
        multipass: nvidia_profile::NVH_KEYS.iter().find(|(k, _)| *k == "nvenc_multi_pass").map(|(_, v)| *v as i32).unwrap_or(0),
        max_ref: nvidia_profile::NVH_KEYS.iter().find(|(k, _)| *k == "max_num_ref_frames").map(|(_, v)| *v as i32).unwrap_or(-1),
        wp: nvidia_profile::NVH_KEYS.iter().find(|(k, _)| *k == "nvenc_enable_weighted_prediction").map(|(_, v)| *v as i32).unwrap_or(0),
        qp_map: qp_on,
        bitrate_mbps: args.bench_mbps.map(|m| m as f64).or(s["session_settings"]["video"]["bitrate"]["mode"]["ConstantMbps"].as_f64()).unwrap_or(250.0),
        fov,
        ipd,
        engines: 0,
    };
    let scene = scene_path(args, install);
    let opt = Options {
        warmup: args.bq_warmup,
        frames: args.bq_frames,
        metric_every: args.bq_metric_every,
        metric_stride: args.bq_stride,
        out: args.bq_out.clone().or_else(|| install.map(|i| i.config.join("benchmark_quality.json"))),
        preview: args.bq_preview.clone(),
        plan: args.bq_plan.clone(),
        ref_scale: args.bq_ref_scale,
        keepalive: args.gpu_keepalive.unwrap_or(60),
        dump: args.bq_dump.clone(),
        // the streams must cover the reference's frames
        dump_frames: if args.bq_ref_frames > 0 { args.bq_dump_frames.max(args.bq_ref_frames) } else { args.bq_dump_frames },
        motion: args.bq_motion,
        ref_frames: args.bq_ref_frames,
    };
    run(origin, &scene, &base, &opt, &|o, n, d| event(o, n, d))
}

/// The bench's two structs cross the Rust / C++ boundary as they are: the same fields, in the same order, of the same types on both sides
/// (nvh.h NvhBenchConfig / NvhBenchResult against Config / Result here). 2026-12-14: one field added in a different place on each side ran
/// every "AV1" arm as HEVC unidirectional B, with no error; a size check cannot see two swapped fields of one type.
#[cfg(test)]
mod ffi_layout_tests {
    /// (name, element type, array length) of each field of `typedef struct <name> { ... } <name>;` in C
    fn c_fields(src: &str, name: &str) -> Vec<(String, String, usize)> {
        let start = src.find(&format!("typedef struct {name} {{")).expect("C struct") + name.len() + 17;
        let end = start + src[start..].find(&format!("}} {name};")).expect("C struct end");
        let body: String = src[start..end].lines().map(|l| l.split("//").next().unwrap()).collect::<Vec<_>>().join(" ");
        let mut out = vec![];
        for stmt in body.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let (ty, decls) = stmt.split_once(char::is_whitespace).expect("type and names");
            let ty = match ty { "int" => "i32", "float" => "f32", "double" => "f64", "char" => "c_char", t => panic!("C type {t} has no mapping here") };
            for d in decls.split(',').map(str::trim) {
                match d.split_once('[') {
                    Some((n, len)) => out.push((n.trim().to_string(), ty.to_string(), len.trim_end_matches(']').trim().parse().unwrap())),
                    None => out.push((d.to_string(), ty.to_string(), 1)),
                }
            }
        }
        out
    }

    /// the same for `pub struct <name> { pub field: type, ... }` in Rust
    fn rust_fields(src: &str, name: &str) -> Vec<(String, String, usize)> {
        let start = src.find(&format!("pub struct {name} {{")).expect("Rust struct") + name.len() + 13;
        let end = start + src[start..].find("\n}").expect("Rust struct end");
        let mut out = vec![];
        for l in src[start..end].lines().map(|l| l.split("//").next().unwrap().trim()).filter(|l| !l.is_empty()) {
            let (n, ty) = l.trim_start_matches("pub ").trim_end_matches(',').split_once(':').expect("name: type");
            let ty = ty.trim();
            match ty.strip_prefix('[').and_then(|t| t.strip_suffix(']')).and_then(|t| t.split_once(';')) {
                Some((t, len)) => out.push((n.to_string(), t.trim().to_string(), len.trim().parse().unwrap())),
                None => out.push((n.to_string(), ty.to_string(), 1)),
            }
        }
        out
    }

    #[test]
    fn the_bench_structs_match_nvh_h() {
        let c = include_str!("../../../nvenc/hostlib/nvh.h");
        let rust = include_str!("bench_quality.rs");
        for (cn, rn) in [("NvhBenchConfig", "Config"), ("NvhBenchResult", "Result")] {
            let (cf, rf) = (c_fields(c, cn), rust_fields(rust, rn));
            assert!(cf.len() > 10, "{cn}: parsed {} fields", cf.len());
            assert_eq!(cf, rf, "nvh.h {cn} and bench_quality.rs {rn} differ (same fields, same order, same types)");
        }
    }

    #[test]
    fn the_cpp_library_was_built_with_the_same_structs() {
        let (cfg, res) = unsafe { (crate::nvh::nvh_bench_config_size(), crate::nvh::nvh_bench_result_size()) };
        assert_eq!((cfg, res), (std::mem::size_of::<super::Config>(), std::mem::size_of::<super::Result>()));
    }
}
