//! The C++ side as the host calls it (nvenc/hostlib: NVENC through the unmodified ALVR encoder, the shim's IPC block, frame generation, the
//! benchmark scene): one set of declarations for every module, and the helper that reads the text those functions write into a buffer.
use std::ffi::{c_char, c_void, CStr};
pub type PacketCb = extern "C" fn(user: *mut c_void, data: *const u8, len: i32, ts_ns: u64, is_idr: i32);
pub type ParamsCb = extern "C" fn(user: *mut c_void, bitrate_bps: *mut u64, framerate: *mut f32) -> i32;
extern "C" {
    pub fn nvh_set(key: *const c_char, value: i64) -> i32;
    pub fn nvh_create(w: i32, h: i32, noise: i32, p: PacketCb, q: ParamsCb, user: *mut c_void, err: *mut c_char, errlen: i32) -> *mut c_void;
    pub fn nvh_encode(h: *mut c_void, idx: u32, ts_ns: u64, force_idr: i32, err: *mut c_char, errlen: i32) -> f64;
    pub fn nvh_destroy(h: *mut c_void);
    pub fn nvh_codec_supported(codec: i32) -> i32;   // 1 HEVC, 2 AV1: 1 encodes it, 0 does not, -1 unknown (a throwaway NVENC session, no encoder built)
    pub fn nvh_keepalive(h: *mut c_void, on: i32, duty_pct: i32) -> i32;
    pub fn nvh_set_f(key: *const c_char, value: f64) -> i32;
    pub fn nvh_encoded_size(w: *mut i32, h: *mut i32);
    pub fn nvh_encoder_engines(h: *mut c_void) -> i32;
    pub fn nvh_describe(h: *mut c_void, buf: *mut std::ffi::c_char, len: i32) -> i32;
    pub fn nvh_qpmap_dump(path: *const std::ffi::c_char) -> i32;
    pub fn nvh_set_mask(eye: i32, uv: *const f32, n: i32) -> i32;
    pub fn nvh_mask_stats(hidden: *mut i32, blocks: *mut i32, rects: *mut i32) -> i32;
    pub fn nvh_mask_band_stats(top: *mut i32, band: *mut f64) -> i32;
    pub fn nvh_ipc_last_compose_ms(ipc: *mut c_void) -> f32;
    pub fn nvh_last_ffr_gpu_ms(h: *mut c_void) -> f32;
    #[cfg(feature = "telemetry")]
    pub fn nvh_last_split_ms(h: *mut c_void, which: i32) -> f32;
    pub fn nvh_ipc_open() -> *mut c_void;
    pub fn nvh_ipc_begin_host(ipc: *mut c_void);
    pub fn nvh_ipc_slots() -> i32;
    pub fn nvh_ipc_config(ipc: *mut c_void, nvh: *mut c_void, rate_hz: f64, eye_w: i32, eye_h: i32, fov8: *const f32, off6: *const f32, bits: i32, encoding_gamma: f32, fov_scale4: *const f32, render_quality: f32);
    pub fn nvh_ipc_shim_recommended(ipc: *mut c_void, w: *mut i32, h: *mut i32);
    pub fn nvh_ipc_set_connected(ipc: *mut c_void, connected: i32);
    pub fn nvh_ipc_publish_head(ipc: *mut c_void, ts: u64, q: *const f32, p: *const f32, lv: *const f32, av: *const f32);
    pub fn nvh_ipc_publish_hand(ipc: *mut c_void, side: i32, valid: i32, q: *const f32, p: *const f32, lv: *const f32, av: *const f32);
    pub fn nvh_ipc_vsync(ipc: *mut c_void, interval_s: f64);
    pub fn nvh_ipc_publish_input(ipc: *mut c_void, side: i32, clicks: u32, touches: u32, trigger: f32, squeeze: f32, sx: f32, sy: f32);
    pub fn nvh_ipc_poll_haptic(ipc: *mut c_void, side: i32, seq: *mut u32, freq: *mut f32, amp: *mut f32);
    pub fn nvh_ipc_take_frame(ipc: *mut c_void, timeout_ms: i32, counter: *mut u64, slot: *mut u32, ts: *mut u64, submit_time_s: *mut f64, render_q8: *mut f32, has_projection: *mut i32, display_s: *mut f64, release_s: *mut f64) -> i32;
    pub fn nvh_fg_enable(nvh: *mut c_void, on: i32, synth: i32, neural_scale: f64, err: *mut c_char, errlen: i32) -> i32;
    pub fn nvh_fg_ingest(nvh: *mut c_void, ipc: *mut c_void, slot: u32, q_render8: *const f32, frame_s: f64, err: *mut c_char, errlen: i32) -> i32;
    pub fn nvh_gpu_marker(nvh: *mut c_void) -> i32;
    pub fn nvh_gpu_marker_reached(nvh: *mut c_void, marker: i32, flush: i32) -> i32;
    pub fn nvh_fg_reset(nvh: *mut c_void);
    pub fn nvh_fg_encode(nvh: *mut c_void, ipc: *mut c_void, mode: i32, t: f64, q_out4: *const f32, frame_no: u32, ts_ns: u64, force_idr: i32, err: *mut c_char, errlen: i32) -> f64;
    pub fn nvh_fg_stats(nvh: *mut c_void, buf: *mut c_char, len: i32) -> i32;
    pub fn nvh_ipc_set_app_period_mul(ipc: *mut c_void, mul: u32);
    pub fn nvh_ipc_set_app_min_period(ipc: *mut c_void, min_period_us: u32);
    pub fn nvh_ipc_set_drop_duplicates(ipc: *mut c_void, on: u32);
    pub fn nvh_ipc_set_lab_identity(ipc: *mut c_void, arm: u32);
    pub fn nvh_qpc_seconds() -> f64;
    pub fn nvh_encode_green(nvh: *mut c_void, frame_no: u32, ts_ns: u64, force_idr: i32, err: *mut c_char, errlen: i32) -> f64;
    pub fn nvh_ipc_shim_alive(ipc: *mut c_void) -> i32;
    pub fn nvh_ipc_vr_guard(ipc: *mut c_void) -> u32;
    pub fn nvh_encode_shared(nvh: *mut c_void, ipc: *mut c_void, slot: u32, frame_no: u32, ts_ns: u64, force_idr: i32, err: *mut c_char, errlen: i32) -> f64;
    pub fn nvh_ipc_close(ipc: *mut c_void);
    pub fn nvh_release_shared(nvh: *mut c_void);
    pub fn nvh_ipc_set_user(ipc: *mut c_void, user_gamma: f32, debug_on: i32, debug_dir: *const u16);
    pub fn nvh_ipc_app_exe(ipc: *mut c_void, buf: *mut c_char, len: i32) -> i32;
    pub fn nvh_ipc_set_color(ipc: *mut c_void, brightness: f32, contrast: f32, saturation: f32, sharpening: f32);
    pub fn nvh_ipc_set_log_level(ipc: *mut c_void, level: u32);
    pub fn nvh_ipc_log_pop(ipc: *mut c_void, level: *mut u32, pid: *mut u32, stamp: *mut c_char, comp: *mut c_char, text: *mut c_char) -> i32;
    pub fn nvh_ipc_log_dropped(ipc: *mut c_void) -> u32;
    pub fn nvh_gpu_info(buf: *mut c_char, len: i32) -> i32;
    pub fn nvh_gpu_sample(buf: *mut c_char, len: i32) -> i32;
    pub fn nvh_mem_sample(buf: *mut c_char, len: i32) -> i32;
    pub fn nvh_ipc_shim_stats(ipc: *mut c_void, submit_mode: *mut u32, ts_matched: *mut u32, ts_fallback: *mut u32);
    pub fn nvh_ipc_set_controller_model(ipc: *mut c_void, model: u32);   // 2.0.3: VDXR's HmdModel for the games (controllers.rs), 0 = Touch
    pub fn nvh_ipc_game_gpu(ipc: *mut c_void, ms_sum: *mut f64, frames: *mut u64);   // 2.0.3: the game's GPU time (VDXR), running sum and count
    pub fn nvh_ipc_slot_busy(ipc: *mut c_void, slot: u32, busy: i32);
    pub fn nvh_ipc_set_running_start(ipc: *mut c_void, running_start_ms: f32);
    pub fn nvh_ipc_set_eye_height(ipc: *mut c_void, eye_height_m: f32);
    pub fn nvh_ipc_set_hand_offset(ipc: *mut c_void, side: i32, quat_xyzw: *const f32, pos: *const f32);
    pub fn nvh_ipc_shim_pacing(ipc: *mut c_void, slot_busy_waits: *mut u32, app_frame_ms: *mut f32, releases: *mut u64, releases_late: *mut u64,
                               gate_holds: *mut u64, gate_suppressed: *mut u64);
    pub fn nvh_ipc_set_intake(ipc: *mut c_void, waiting: u32);
    pub fn nvh_ipc_set_intake_gate(ipc: *mut c_void, on: u32);
    pub fn nvh_set_gpu_scheduling(cls: i32) -> i32;
    // the benchmark scene (nvenc/hostlib/bench.cpp): bench_quality.rs and fg_judge.rs
    pub fn nvh_bench_open(scene: *const c_char, err: *mut c_char, errlen: i32) -> *mut c_void;
    pub fn nvh_bench_gpu(b: *mut c_void, buf: *mut c_char, len: i32) -> i32;
    pub fn nvh_bench_preview(b: *mut c_void, eye_w: i32, eye_h: i32, t: f64, fov8: *const f32, ipd: f32, rgba: *mut u8, len: i32) -> i32;
    pub fn nvh_bench_config_size() -> usize;   // lab: sizeof(NvhBenchConfig), checked against Rust's Config at the bench's start
    pub fn nvh_bench_result_size() -> usize;   // lab: sizeof(NvhBenchResult), the same for Result
    pub fn nvh_bench_run(b: *mut c_void, cfg: *const crate::bench_quality::Config, result: *mut crate::bench_quality::Result) -> i32;
    pub fn nvh_bench_close(b: *mut c_void);
    pub fn nvh_bench_set_dump(path: *const c_char);
    pub fn nvh_bench_set_ref_dump(path: *const c_char);
    pub fn nvh_keepalive_start(duty_pct: i32) -> *mut c_void;
    pub fn nvh_keepalive_stop(k: *mut c_void);
    pub fn nvh_bench_fgj_frame(b: *mut c_void, eye_w: i32, eye_h: i32, times3: *const f64, fov8: *const f32, ipd: f32, rgba: *mut u8, q4: *mut f32) -> i32;
    pub fn nvh_bench_fgj_open(b: *mut c_void, eye_w: i32, eye_h: i32, synth: i32, err: *mut c_char, errlen: i32) -> *mut c_void;
    pub fn nvh_bench_fgj_gen(b: *mut c_void, j: *mut c_void, eye_w: i32, eye_h: i32, times9: *const f64, fov8: *const f32, ipd: f32, rgba: *mut u8, info2: *mut f32, err: *mut c_char, errlen: i32) -> i32;
    pub fn nvh_bench_fgj_close(j: *mut c_void);
    pub fn nvh_bench_fgj_hud_rects(eye_w: i32, eye_h: i32, out: *mut i32, max_rects: i32) -> i32;
    pub fn nvh_bench_fgj_pan_seq(deg_per_s: f64, t_ref: f64, warm_deg_per_s: f64, warm_frames: i32, gap_s: f64);
    pub fn nvh_bench_fgj_turn(j: *mut c_void, out8: *mut f32) -> i32;
    pub fn nvh_bench_fgj_caps(j: *mut c_void, out: *mut c_char, outlen: i32) -> i32;
    pub fn nvh_bench_fgj_walk(m_per_s: f64, t_ref: f64);
    pub fn nvh_bench_fgj_set_t(t: f64);
    pub fn nvh_bench_fgj_neural(j: *mut c_void, out6: *mut f64, info: *mut c_char, infolen: i32) -> i32;
}

/// The text a C function wrote into `b` (NUL-terminated), as a String (invalid UTF-8 replaced).
pub fn cstr(b: &[c_char]) -> String {
    unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().to_string()
}
