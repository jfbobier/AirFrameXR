//! The live NVENC encoder (the C++ wrapper around the unmodified ALVR encoder, nvenc/hostlib): its configuration from the session and the
//! hardcoded NVIDIA profile, the callbacks it hands its packets and takes its bitrate through, and the rate fill loop.
use crate::{
    annexb::{count_vcl, split_config},
    args::Args,
    events::event,
    fov, logs, nvh, nvidia_profile, session,
    stats::{self, RATE_FILL_CHANGES, RATE_FILL_K_MILLI, RATE_FILL_SETTING_KBPS},
    Shared,
};
use alvr_server_core::ServerCoreContext;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    thread,
    time::{Duration, Instant},
};

/// The encoder's noise test pattern (`--noise`, the network benchmark): block size in pixels and amplitude.
pub(crate) const NOISE_BLOCK: i64 = 16;
pub(crate) const NOISE_AMP: i64 = 48;

/// Pushes the encoder configuration to the NVENC code: the encoder parameters are the hardcoded NVIDIA profile, the stream
/// parameters (refresh rate, eye resolution, foveation) come from the session's `openvr_config` as before.
pub(crate) fn configure_encoder(session_path: &Path, split_mode: i64, qp_map: bool, mask: Option<&fov::EncodeMask>, mask_fill: bool, host_keys: &[(&std::ffi::CStr, i64)]) -> (i32, i32, f64) {
    let s = session::load_or_panic(session_path);
    let c = &s["openvr_config"];
    // the mask's QP (climbing to +51 across the band past the outline) travels in the QP map: with a mask the map is on, its foveal ramp at 0 when the
    // user turned the map off
    let ramp = qp_map || mask.is_none();
    // the ramp's width: the whole frame (no warp: the `qp-map` profile) takes the narrower one, nvidia_profile::QP_MAP_TRANSITION_FULL_FRAME
    let warp = c["enable_foveated_encoding"].as_bool().or_else(|| c["enable_foveated_encoding"].as_i64().map(|n| n != 0)).unwrap_or(true);
    let transition = if warp { nvidia_profile::QP_MAP_TRANSITION } else { nvidia_profile::QP_MAP_TRANSITION_FULL_FRAME };
    unsafe {
        nvh::nvh_set(c"nvenc_split_encode_mode".as_ptr(), split_mode);
        nvh::nvh_set(c"nvenc_qp_map".as_ptr(), (qp_map || mask.is_some()) as i64);
        nvh::nvh_set(c"qp_map_center_delta".as_ptr(), if ramp { nvidia_profile::QP_MAP_CENTER_DELTA * nvidia_profile::qp_map_scale() } else { 0 });
        nvh::nvh_set(c"qp_map_edge_delta".as_ptr(), if ramp { nvidia_profile::QP_MAP_EDGE_DELTA * nvidia_profile::qp_map_scale() } else { 0 });
        nvh::nvh_set_f(c"qp_map_transition".as_ptr(), transition);
        nvh::nvh_set_f(c"mask_band".as_ptr(), nvidia_profile::mask_band());
        nvh::nvh_set(c"mask_fill".as_ptr(), (mask_fill && mask.is_some()) as i64);
        for (eye, pts) in [(0, mask.map(|m| &m.left)), (1, mask.map(|m| &m.right))] {
            let flat: Vec<f32> = pts.map(|p| p.iter().flat_map(|q| [q[0], q[1]]).collect()).unwrap_or_default();
            nvh::nvh_set_mask(eye, if flat.is_empty() { std::ptr::null() } else { flat.as_ptr() }, (flat.len() / 2) as i32);
        }
        for (k, v) in host_keys {
            nvh::nvh_set(k.as_ptr(), *v);
        }
    }
    for (k, n) in nvidia_profile::NVH_KEYS {
        let ck = std::ffi::CString::new(*k).unwrap();
        let n = if *k == "nvenc_quality_preset" { nvidia_profile::nvenc_preset() } else { *n };   // env AIRFRAMEXR_NVENC_PRESET (lab / headset A/B)
        // lab: env AIRFRAMEXR_CODEC=av1 / AIRFRAMEXR_ENC_8BIT=1 (nvidia_profile::codec_av1 / enc_8bit)
        let n = if *k == "codec" && nvidia_profile::codec_av1() { 2 } else if *k == "use_10bit_encoder" && nvidia_profile::enc_8bit() { 0 } else { n };
        unsafe { nvh::nvh_set(ck.as_ptr(), n) };
    }
    unsafe { nvh::nvh_set(c"nvenc_unidirectional_b".as_ptr(), nvidia_profile::nvenc_unidir_b()) };
    let fset = &s["session_settings"]["video"]["foveated_encoding"]["content"];
    for (k, sk) in [
        ("foveation_center_size_x", "center_size_x"), ("foveation_center_size_y", "center_size_y"),
        ("foveation_center_shift_x", "center_shift_x"), ("foveation_center_shift_y", "center_shift_y"),
        ("foveation_edge_ratio_x", "edge_ratio_x"), ("foveation_edge_ratio_y", "edge_ratio_y"),
    ] {
        // ALVR writes zeros to openvr_config when foveation is off (and its FFR code divides by them): then use the geometry from the
        // session's foveation settings (still the user's values; the QP map follows them even without the warp)
        if let Some(v) = fov_geometry(c, fset, k, sk) {
            let ck = std::ffi::CString::new(k).unwrap();
            unsafe { nvh::nvh_set_f(ck.as_ptr(), v) };
        }
    }
    for k in ["refresh_rate", "enable_foveated_encoding", "eye_resolution_width", "eye_resolution_height"] {
        let v = &c[k];
        if let Some(n) = v.as_i64().or_else(|| v.as_bool().map(|b| b as i64)) {
            let ck = std::ffi::CString::new(k).unwrap();
            unsafe { nvh::nvh_set(ck.as_ptr(), n) };
        }
    }
    let w = c["eye_resolution_width"].as_i64().unwrap_or(1920) as i32 * 2;
    let h = c["eye_resolution_height"].as_i64().unwrap_or(1080) as i32;
    (w, h, c["refresh_rate"].as_f64().unwrap_or(90.0))
}

/// One foveation geometry value from the session: `openvr_config[k]`, else the session's foveation settings `[sk]` (ALVR writes zeros to openvr_config
/// when foveation is off). Sizes and ratios are positive. The centre SHIFT is signed (negative = towards the left / top; the session compile makes
/// negative shifts from the headset's picture edges) and zero is a real value, so it is taken as it is whenever the geometry is on: a `> 0` filter
/// here once left the host at its 0.4 / 0.1 defaults while the client was sent the real shift (e2e_session_compiled, 2026-11-09).
pub(crate) fn fov_geometry(c: &serde_json::Value, fset: &serde_json::Value, k: &str, sk: &str) -> Option<f64> {
    let shift = k.contains("shift");
    let on = c["foveation_center_size_x"].as_f64().map_or(false, |v| v > 0.0);
    let ok = |v: &f64| v.is_finite() && (shift || *v > 0.0);
    let from_c = if shift && !on { None } else { c[k].as_f64().filter(ok) };
    from_c.or_else(|| fset[sk].as_f64().filter(ok))
}

/// Logs what NVENC was actually configured with (negotiated: preset, rate control, split-frame conditions and engine count,
/// capabilities, QP map) and optionally dumps the QP map. Returns the description for the final report.
pub(crate) fn describe_encoder(origin: Instant, enc: *mut std::ffi::c_void, dump: &Option<PathBuf>) -> serde_json::Value {
    let mut buf = vec![0 as std::ffi::c_char; 8192];
    let n = unsafe { nvh::nvh_describe(enc, buf.as_mut_ptr(), buf.len() as i32) };
    let mut v = json!(null);
    if n > 0 {
        let s = nvh::cstr(&buf);
        v = serde_json::from_str(&s).unwrap_or_else(|e| json!({ "raw": s, "parse_error": e.to_string() }));
    }
    event(origin, "nvenc_config", v.clone());
    let (mut hidden, mut blocks, mut rects) = (0i32, 0i32, 0i32);
    if unsafe { nvh::nvh_mask_stats(&mut hidden, &mut blocks, &mut rects) } == 1 {
        let share = if blocks > 0 { hidden as f64 / blocks as f64 } else { 0.0 };
        let (mut top, mut band) = (hidden, 0.0f64);
        unsafe { nvh::nvh_mask_band_stats(&mut top, &mut band) };
        event(origin, "encode_mask", json!({ "hidden_blocks": hidden, "blocks": blocks, "fill_rects": rects, "hidden_share": share, "band": band, "top_blocks": top }));
        logs::general("INFO", &format!("encode mask: {hidden} of {blocks} blocks of 32 x 32 hidden ({:.1} %), {rects} fill rectangles; the QP climbs to the highest across a band of {:.0} % of the eye past the outline: {top} hidden blocks beyond it at the highest",
            100.0 * share, 100.0 * band));
    }
    if let Some(p) = dump {
        if let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) {
            let ok = unsafe { nvh::nvh_qpmap_dump(c.as_ptr()) };
            event(origin, "qpmap_dump", json!({ "path": p, "written": ok }));
        }
    }
    v
}

/// What the encoder's callbacks work on (the `user` pointer of nvh_create): where the packets go and what was counted on the way.
pub(crate) struct LiveCtx {
    ctx: Arc<ServerCoreContext>,
    shared: Arc<Shared>,
    pub(crate) packet_bytes: usize,
    pub(crate) packet_idr: bool,
    pub(crate) packets: usize,
    pub(crate) slices: usize,           // VCL NAL units in the sampled packets (slices per frame > 1 means NVENC split the frame across engines)
    pub(crate) slice_samples: usize,    // packets whose slices were counted (every 8th: it is only a statistic)
    report_in_callback: bool, // false in shim mode: composed/present are reported with real timings before encoding
    pub(crate) cb_ns: u128,     // time spent inside on_packet (server_core hand-off)
    pub(crate) params_ns: u128, // time spent inside on_params
    pub(crate) bitrate_override: u64, // network benchmark: this bitrate instead of server_core's (0 = server_core decides)
    /// the rate fill loop (None = the setting as it is: switched off by env)
    fill: Option<RateFill>,
    base_bps: u64,  // server_core's last bitrate (the user's setting with a constant bitrate)
    base_fps: f32,  // and its frame rate (the per-frame budget is base_bps / base_fps)
    pub(crate) bytes_total: u64,
    bitrate_sent: u64,
    fps: f32,
    /// shim mode: on_packet keeps the encoded frame's packets in `pending` while this is set; the pipeline's encoder thread sends them once
    /// the encode has returned (a failed encode sends nothing)
    pub(crate) hold_now: bool,
    pub(crate) pending: Vec<(Duration, Vec<u8>, bool, Option<Vec<u8>>)>,
}

impl LiveCtx {
    /// A fresh context: `report_in_callback` as the field, `fill` the rate fill loop (if any), `fps` the rate sent with a benchmark's bitrate.
    pub(crate) fn new(ctx: Arc<ServerCoreContext>, shared: Arc<Shared>, report_in_callback: bool, fill: Option<RateFill>, fps: f32) -> Self {
        Self { ctx, shared, packet_bytes: 0, packet_idr: false, packets: 0, slices: 0, slice_samples: 0, report_in_callback, cb_ns: 0, params_ns: 0, bitrate_override: 0, fill, base_bps: 0, base_fps: 0.0, bytes_total: 0, bitrate_sent: 0, fps, hold_now: false, pending: vec![] }
    }
}

pub(crate) extern "C" fn on_packet(user: *mut std::ffi::c_void, data: *const u8, len: i32, ts_ns: u64, is_idr: i32) {
    let t0 = Instant::now();
    let live = unsafe { &mut *(user as *mut LiveCtx) };
    let buf = unsafe { std::slice::from_raw_parts(data, len as usize) };
    let ts = Duration::from_nanos(ts_ns);
    // lab (AV1): no config split; the decoder config is EMPTY (ALVR's contract for AV1: the key frame carries the sequence header), set with
    // every key frame (the same bytes each time, so a headset never rebuilds its decoder for it)
    let (config, frame) = if nvidia_profile::codec_av1() { (if is_idr != 0 { Some(&buf[..0]) } else { None }, buf) } else { split_config(buf) };
    if live.hold_now {
        live.pending.push((ts, frame.to_vec(), is_idr != 0, config.map(|c| c.to_vec())));   // the pipeline's encoder thread sends and counts it
    } else {
        if let Some(c) = config {
            live.ctx.set_video_config_nals(c.to_vec(), nvidia_profile::codec_type());
            live.shared.config_sent.fetch_add(1, Ordering::Relaxed);
        }
        live.ctx.send_video_nal(ts, frame.to_vec(), is_idr != 0);
    }
    if live.report_in_callback {
        live.ctx.report_composed(ts, Duration::from_millis(1));
        live.ctx.report_present(ts, Duration::from_millis(1));
    }
    if live.packets % 8 == 0 {
        live.slices += count_vcl(buf);
        live.slice_samples += 1;
    }
    live.packet_bytes += frame.len();
    if let Some(f) = live.fill.as_mut() {
        f.frame(buf.len(), is_idr != 0);
    }
    live.bytes_total += buf.len() as u64;
    live.packet_idr |= is_idr != 0;
    live.packets += 1;
    live.cb_ns += t0.elapsed().as_nanos();
}

pub(crate) extern "C" fn on_params(user: *mut std::ffi::c_void, bitrate: *mut u64, fps: *mut f32) -> i32 {
    let t0 = Instant::now();
    let live = unsafe { &mut *(user as *mut LiveCtx) };
    if live.bitrate_override != 0 {
        if live.bitrate_override == live.bitrate_sent {
            return 0;
        }
        live.bitrate_sent = live.bitrate_override;
        unsafe {
            *bitrate = live.bitrate_override;
            *fps = live.fps;
        }
        return 1;
    }
    let r = live.ctx.get_dynamic_encoder_params();
    let mut changed = false;
    if let Some(p) = r {
        if live.fill.is_some() && live.base_bps != p.bitrate_bps as u64 {
            logs::general("INFO", &format!("rate fill on: NVENC's target follows the bits produced, x1.00 to x{:.2} of the {:.0} Mbps setting, once a second (AIRFRAMEXR_RATE_FILL=1 turns it off)",
                live.fill.as_ref().map_or(1.0, |f| f.max), p.bitrate_bps as f64 / 1e6));
        }
        live.base_bps = p.bitrate_bps as u64;
        live.base_fps = p.framerate;
        changed = true;
    }
    let k = match live.fill.as_mut() {
        Some(f) if live.base_bps > 0 => {
            if f.update(live.base_bps, live.base_fps, Instant::now()) {
                changed = true;
            }
            RATE_FILL_K_MILLI.store((f.k * 1000.0).round() as u32, Ordering::Relaxed);
            RATE_FILL_SETTING_KBPS.store((live.base_bps / 1000) as u32, Ordering::Relaxed);
            f.k
        }
        _ => 1.0,
    };
    live.params_ns += t0.elapsed().as_nanos();
    if !changed {
        return 0;
    }
    unsafe {
        *bitrate = (live.base_bps as f64 * k) as u64;
        *fps = live.base_fps;
    }
    1
}

/// The rate fill loop (owner 2026-11-21, "the encoder fills the setting"; nvidia_profile::RATE_FILL). NVENC's low-latency CBR with ALVR's VBV of 1.1
/// frames produces less than its target on most game content (medians 0.76-0.78 at 275 Mbps / 100 Hz in three games) and about all of it on harder
/// content (the bench scene: 0.96-1.00): once a second the average non-IDR frame of the window is compared with the setting's per-frame budget and
/// NVENC's target factor k moves halfway (in log) towards setting / produced, within [1, max], until produced is within 2 % of the setting. NVENC is
/// reconfigured without an IDR.
pub(crate) struct RateFill {
    pub(crate) max: f64,
    pub(crate) k: f64,
    bits: u64,
    frames: u32,     // non-IDR frames of the window (their bits are measured)
    all_frames: u32, // every frame of the window (its frame rate)
    since: Option<Instant>,
}

impl RateFill {
    pub(crate) fn new(max: f64) -> Self {
        Self { max: max.max(1.0), k: 1.0, bits: 0, frames: 0, all_frames: 0, since: None }
    }
    /// One encoded frame (bytes as sent). IDR frames are left out: they are the rate control's exception, not its average.
    pub(crate) fn frame(&mut self, bytes: usize, idr: bool) {
        self.all_frames += 1;
        if !idr {
            self.bits += bytes as u64 * 8;
            self.frames += 1;
        }
    }
    /// Once a second (at least 30 frames): true when k changed enough to reconfigure NVENC.
    pub(crate) fn update(&mut self, base_bps: u64, fps: f32, now: Instant) -> bool {
        let since = *self.since.get_or_insert(now);
        let secs = now.duration_since(since).as_secs_f64();
        if secs < 1.0 || self.frames < 30 || base_bps == 0 || !(fps > 0.0) {
            return false;
        }
        // the per-frame budget at the nominal rate, or at the stream's own rate when it runs faster (the Vision Pro's 90 -> 100 Hz request: ALVR's
        // nominal 90, frames at 100; lab 2026-11-21: sized at /90 the loop overshot 250 Mbps by 10 %). A slower stream (a game without generation)
        // keeps the per-frame budget: its frames are not pushed to make up the missing ones.
        let budget = base_bps as f64 / (fps as f64).max(self.all_frames as f64 / secs);
        let fill = (self.bits as f64 / self.frames as f64 / budget).max(0.25);   // produced / setting
        self.bits = 0;
        self.frames = 0;
        self.all_frames = 0;
        self.since = Some(now);
        if (fill - 1.0).abs() < 0.02 {
            return false;   // within 2 % of the setting
        }
        // up, halfway (in log) towards the setting: easy content is filled over a few seconds. Down, the whole way at once: content that got
        // harder while k was high must not run above the setting for longer than this one window (owner 2026-12-04: stay close to the setting)
        let k = (self.k * if fill > 1.0 { 1.0 / fill } else { fill.powf(-0.5) }).clamp(1.0, self.max);
        if (k - self.k).abs() < 1e-4 {
            return false;   // held at 1 or at the cap
        }
        {
            let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
            let mut g = RATE_FILL_CHANGES.lock();
            if g.len() < 256 { g.push((unix, self.k, k, fill)); }
        }
        self.k = k;
        true
    }
}

/// The rate fill loop for the session's bitrate (always a constant one: nvidia_profile::apply_to_session): on when nvidia_profile::rate_fill()
/// is above 1.
pub(crate) fn session_rate_fill() -> Option<RateFill> {
    let max = nvidia_profile::rate_fill();
    (max > 1.0).then(|| RateFill::new(max))
}

/// `--bench <frames>`: the encoder-only benchmark: back-to-back frames of the test pattern, nothing connected, at the session's bitrate (or
/// `--bench-mbps`). Prints the `bench` event; returns the host's exit code.
pub(crate) fn run_bench(args: &Args, n: usize, l: &mut LiveCtx, enc_handle: *mut std::ffi::c_void, enc_size: (i32, i32), session_path: &Path) -> i32 {
    let mbps = args.bench_mbps.unwrap_or_else(|| {
        session::load(session_path).ok().and_then(|s| s["session_settings"]["video"]["bitrate"]["mode"]["ConstantMbps"].as_u64()).unwrap_or(250)
    });
    l.bitrate_override = mbps * 1_000_000;
    let mut v = vec![];
    for i in 0..n {
        let mut err = [0 as std::ffi::c_char; 256];
        let ms = unsafe { nvh::nvh_encode(enc_handle, i as u32, i as u64 * 11_000_000, (i == 0) as i32, err.as_mut_ptr(), 256) };
        if ms < 0.0 {
            println!("{}", json!({ "event": "bench_error", "frame": i, "message": nvh::cstr(&err) }));
            return 5;
        }
        v.push(ms);
        if args.bench_sleep_ms > 0 {
            thread::sleep(Duration::from_millis(args.bench_sleep_ms));
        }
    }
    let avg = v.iter().sum::<f64>() / v.len() as f64;
    let mut sorted = v[v.len().min(10)..].to_vec(); // the first frames include the encoder's warm-up
    stats::sort_f64(&mut sorted);
    let q = |p: f64| stats::pct_floor(&sorted, p);
    let (p50, p95) = (q(0.5), q(0.95));
    let budget = 1000.0 / args.fps;
    let data = json!({ "frames": n, "avg_ms": avg, "p50_ms": p50, "p95_ms": p95, "min_ms": v.iter().cloned().fold(f64::MAX, f64::min),
        "max_ms": v.iter().cloned().fold(0.0, f64::max), "width": enc_size.0, "height": enc_size.1, "profile": format!("{:?}", args.encode_profile),
        "split_encode_mode": args.split_encode, "nvenc_engines": unsafe { nvh::nvh_encoder_engines(enc_handle) },
        "slices_per_frame": l.slices as f64 / l.slice_samples.max(1) as f64,
        "fps": args.fps, "budget_ms": budget, "fits": p95 < budget * 0.9, "noise": args.noise, "noise_block": NOISE_BLOCK, "noise_amp": NOISE_AMP,
        "target_mbps": mbps, "produced_mbps_at_fps": l.bytes_total as f64 * 8.0 / n.max(1) as f64 * args.fps / 1e6 });
    println!("{}", json!({ "event": "bench", "data": data }));
    logs::general("INFO", &format!("encoder benchmark {:?} {}x{}: p50 {p50:.1} ms, p95 {p95:.1} ms ({} at {} Hz)", args.encode_profile, enc_size.0, enc_size.1,
        if p95 < budget * 0.9 { "fits" } else { "does NOT fit" }, args.fps));
    0
}

#[cfg(test)]
mod rate_fill_tests {
    use super::*;

    /// NVENC as a fixed fill: produced bits per frame = fill x k x (target / NVENC's nominal rate); returns k after `secs` windows of `per_s` frames
    fn run_at(fill: f64, max: f64, secs: u32, nominal: f32, per_s: u32) -> (f64, u32) {
        let base = 275_000_000u64;
        let mut f = RateFill::new(max);
        let t0 = Instant::now();
        let mut sends = 0;
        f.update(base, nominal, t0);
        for s in 1..=secs {
            for _ in 0..per_s {
                f.frame((fill * f.k * base as f64 / nominal as f64 / 8.0) as usize, false);
            }
            if f.update(base, nominal, t0 + Duration::from_secs(s as u64)) {
                sends += 1;
            }
        }
        (f.k, sends)
    }

    fn run(fill: f64, max: f64, secs: u32) -> (f64, u32) {
        run_at(fill, max, secs, 100.0, 100)
    }

    #[test]
    fn easy_content_is_filled_under_the_cap_of_two_and_harder_content_comes_down_in_one_window() {
        // content that fills 0.6 of its target (the whole frame with the QP map on SWGR, 2026-12-03): k settles near 1 / 0.6, under the cap of 2
        let (k, _) = run(0.6, 2.0, 20);
        assert!((k * 0.6 - 1.0).abs() < 0.03, "k {k}");
        // the content gets harder while k is high (it now fills 0.95 of its target): one window above the setting, the next at it
        let base = 275_000_000u64;
        let mut f = RateFill::new(2.0);
        f.k = 1.67;
        let t0 = Instant::now();
        f.update(base, 100.0, t0);
        for _ in 0..100 { f.frame((0.95 * f.k * base as f64 / 100.0 / 8.0) as usize, false); }
        assert!(f.update(base, 100.0, t0 + Duration::from_secs(1)));
        assert!((f.k * 0.95 - 1.0).abs() < 0.01, "k {}", f.k);
    }

    #[test]
    fn a_stream_faster_than_nominal_fills_the_setting_per_second() {
        // ALVR's nominal 90, frames at 100 (the Vision Pro request hack), NVENC filling 0.805 of its own per-frame target (the lab's Tokyo run)
        let (k, _) = run_at(0.805, 1.3, 15, 90.0, 100);
        let mbps_share = 0.805 * k * 100.0 / 90.0;   // produced bits per second / setting
        assert!((mbps_share - 1.0).abs() < 0.025, "k {k}, {mbps_share}");
    }

    #[test]
    fn a_slow_stream_keeps_the_per_frame_budget() {
        // a 48 fps game without generation on a 100 Hz stream: k sized per frame (1 / 0.77), not pushed to the cap for the missing frames
        let (k, _) = run_at(0.77, 1.3, 15, 100.0, 48);
        assert!((0.77 * k - 1.0).abs() < 0.025 && k < 1.3, "k {k}");
    }

    #[test]
    fn fills_game_content() {
        let (k, sends) = run(0.77, 1.3, 10);
        assert!((0.77 * k - 1.0).abs() < 0.025 && k <= 1.3, "k {k}");   // the games' median fill: the setting within 2 %, under the cap
        assert!(sends <= 5, "{sends} reconfigures");
    }

    #[test]
    fn harder_content_gets_little() {
        let (k, _) = run(0.96, 1.3, 10);
        assert!((0.96 * k - 1.0).abs() < 0.025 && k < 1.06, "k {k}");
    }

    #[test]
    fn overshooting_content_stays_at_one() {
        let (k, sends) = run(1.24, 1.3, 10);
        assert_eq!(k, 1.0);
        assert_eq!(sends, 0, "no reconfigure while k stays at 1");
    }

    #[test]
    fn easy_content_is_capped_and_settles() {
        let (k, sends) = run(0.3, 1.3, 20);
        assert_eq!(k, 1.3);
        assert!(sends <= 3, "settles at the cap: {sends} reconfigures");
    }

    #[test]
    fn idr_frames_and_short_windows_are_ignored() {
        let mut f = RateFill::new(1.3);
        let t0 = Instant::now();
        f.update(275_000_000, 100.0, t0);
        for _ in 0..100 { f.frame(10_000_000, true); }   // IDR only: nothing counted, the window stays open
        assert!(!f.update(275_000_000, 100.0, t0 + Duration::from_secs(2)));
        assert_eq!(f.k, 1.0);
        for _ in 0..100 { f.frame(1000, false); }
        assert!(f.update(275_000_000, 100.0, t0 + Duration::from_millis(2500)), "a window of 100 tiny frames closes and raises k");
        for _ in 0..100 { f.frame(1000, false); }
        assert!(!f.update(275_000_000, 100.0, t0 + Duration::from_millis(3000)), "under a second since that window");
    }
}

#[cfg(test)]
mod fov_geometry_tests {
    use super::*;

    #[test]
    fn a_negative_foveation_shift_reaches_the_encoder_and_zero_geometry_falls_back() {
        let c = json!({"foveation_center_size_x": 0.538, "foveation_center_shift_x": -0.036, "foveation_center_shift_y": 0.0, "foveation_edge_ratio_x": 2.2});
        let f = json!({"center_shift_x": 0.4, "edge_ratio_x": 4.0});
        assert_eq!(fov_geometry(&c, &f, "foveation_center_shift_x", "center_shift_x"), Some(-0.036));
        assert_eq!(fov_geometry(&c, &f, "foveation_center_shift_y", "center_shift_y"), Some(0.0));
        assert_eq!(fov_geometry(&c, &f, "foveation_edge_ratio_x", "edge_ratio_x"), Some(2.2));
        // foveation off: ALVR writes zeros, the session's own settings (also negative) are used
        let off = json!({"foveation_center_size_x": 0.0, "foveation_center_shift_x": 0.0, "foveation_edge_ratio_x": 0.0});
        let f = json!({"center_shift_x": -0.2, "edge_ratio_x": 3.0});
        assert_eq!(fov_geometry(&off, &f, "foveation_center_shift_x", "center_shift_x"), Some(-0.2));
        assert_eq!(fov_geometry(&off, &f, "foveation_edge_ratio_x", "edge_ratio_x"), Some(3.0));
    }
}
