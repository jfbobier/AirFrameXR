// The host's C ABI (alvr_host, Rust): the encoder (the unmodified ALVR VideoEncoderNVENC, the QP map and the mask), the shim's IPC block,
// frame generation, GPU and memory sampling, and the lab's benchmark and judge.
#pragma once
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef void (*nvh_packet_cb)(void* user, const uint8_t* data, int len, uint64_t ts_ns, int is_idr);
// return 1 and fill outputs when the bitrate/framerate changed (ALVR "dynamic encoder params")
typedef int (*nvh_params_cb)(void* user, uint64_t* bitrate_bps, float* framerate);

// Settings use the openvr_config key names of the ALVR session (e.g. "nvenc_quality_preset"). Call before nvh_create.
// Host-only keys: "idle_rgb" (0xRRGGBB, the frame sent while no app runs), "gpu_thread_priority" (-7..7, 0 = default).
int nvh_set(const char* key, int64_t value);
int nvh_set_f(const char* key, double value);   // foveation_center_size_x/y, foveation_center_shift_x/y, foveation_edge_ratio_x/y
// Size of the encoded frame: ALVR's foveated layout (2 * optimized eye width x optimized eye height) when
// enable_foveated_encoding is set, else 2*eye_w x eye_h. Needs eye_resolution_* and the foveation settings set first.
void nvh_encoded_size(int* w, int* h);
// width/height: encoded frame (SBS). noise: 1 = high-entropy scrolling content, 0 = smooth content.
void* nvh_create(int width, int height, int noise, nvh_packet_cb pcb, nvh_params_cb qcb, void* user, char* err, int errlen);
// Renders the test pattern (frame_index stamped as 16 blocks, bit i of the index, in the top-left 2048x128) and
// encodes it. Packets are delivered synchronously through the callback. Returns encode time in ms (<0 on error).
double nvh_encode(void* h, uint32_t frame_index, uint64_t ts_ns, int force_idr, char* err, int errlen);
void nvh_destroy(void* h);
// JSON description of what NVENC was actually configured with + the GPU's capabilities + the split-encode conditions (for logs).
int nvh_describe(void* h, char* buf, int buflen);
// Writes the current QP delta map ({"w","h","cols","rows","foveated","qp_map","mask_hidden","mask_blocks","mask_rects","data":[...]}) to a
// file. Returns 1 if a map exists.
int nvh_qpmap_dump(const char* path);
// The mask (docs/PLAN_1_4_FOUNDATION.md F1): eye 0 = left, 1 = right; `uv` = n (x, y) pairs of a convex polygon in the eye's unfoveated uv
// (x = 0 at the eye's outer edge, 1 at its inner edge; y = 0 at the top); n < 3 clears that eye. Call before nvh_create: the QP map gives
// every 32 x 32 block whose whole footprint lies outside the polygon a QP that climbs from its own ramp value to +51 across the band
// (nvh_set_f "mask_band", a fraction of the eye's source width; 0 = +51 at once) and +51 beyond it, and "mask_fill" (nvh_set, live) clears the
// blocks at +51 to black after the foveation pass. Returns 0 for a bad eye, more than 64 points or a non-finite value.
int nvh_set_mask(int eye, const float* uv, int n);
// After nvh_create: blocks judged hidden, blocks judged (inside an eye with a mask), fill rectangles. Returns 1 when a mask is set.
int nvh_mask_stats(int* hidden, int* blocks, int* rects);
// After nvh_create: the hidden blocks at +51 (beyond the band) and the band in force. Returns 1 when a mask is set.
int nvh_mask_band_stats(int* top, double* band);
// Number of NVENC engines of the GPU (split-frame encoding needs >= 2).
int nvh_encoder_engines(void* h);
// Whether NVENC encodes the codec (1 HEVC, 2 AV1) on the encoder's adapter, before any encoder is built: 1 yes, 0 no, -1 unknown.
int nvh_codec_supported(int codec);
// Starts/stops a background GPU load on a second D3D11 device (about `duty_pct` busy) so the driver keeps the GPU in a
// high performance state, as a real compositor/game would. Without it, a light synthetic load lets the laptop GPU
// fall to P8 (NVENC clock 555 MHz vs 1560 MHz), making encodes ~3x slower. Returns 1 on success.
int nvh_keepalive(void* h, int on, int duty_pct);
// The same load without an encoder (benchmarks): returns a handle for nvh_keepalive_stop.
void* nvh_keepalive_start(int duty_pct);
void nvh_keepalive_stop(void* keepalive);
// ---- OVRShim IPC (see ovrshim/ipc.h) -----------------------------------------------------------------------
void* nvh_ipc_open(void);
// The streamer takes the host's side of the block, once, after nvh_ipc_open and before it publishes or reads: what a previous host left
// behind is put right (an odd headSeq, the slots it held). Not for a program that only looks at the block. 2.0.4.
void nvh_ipc_begin_host(void* ipc);
// The number of slots in the shim's frame ring (ipc.h kSlots).
int nvh_ipc_slots(void);
// Writes the static device description the shim exposes to the OpenXR runtime. fov: per eye {left,right,up,down} tangents.
// encoding_gamma: the negotiated ALVR encoding gamma (openvr_config.encoding_gamma); the shim sends frames as pow(v, 1/gamma).
// fov_scale4: outer, inner, upper, lower (fractions of the headset's tangents the game is told); render_quality: where the game's render size sits between
// the floor and the stream's eye size (ipc.h renderQuality).
void nvh_ipc_config(void* ipc, void* nvh, double rate_hz, int eye_w, int eye_h, const float* fov8, const float* eye_offset6, int bits, float encoding_gamma, const float* fov_scale4, float render_quality);
// The per-eye render size the shim told the app (ipc.h ShimToHost::recommendedW/H; 0 before an app started).
void nvh_ipc_shim_recommended(void* ipc, int* w, int* h);
void nvh_ipc_set_connected(void* ipc, int connected);
void nvh_ipc_publish_head(void* ipc, uint64_t client_ts_ns, const float* quat_xyzw, const float* pos, const float* lin_vel, const float* ang_vel);
void nvh_ipc_publish_hand(void* ipc, int side, int valid, const float* quat_xyzw, const float* pos, const float* lin_vel, const float* ang_vel);
// interval_s: time until the next tick (ALVR's pacing grid); the shim predicts display times with it.
void nvh_ipc_vsync(void* ipc, double interval_s);
// Controller input (Quest/Touch layout, see ovrshim/ipc.h bit definitions).
void nvh_ipc_publish_input(void* ipc, int side, uint32_t clicks, uint32_t touches, float trigger, float squeeze, float stick_x, float stick_y);
// Latest haptic command the app sent for a hand (seq changes on every ovr_SetControllerVibration).
void nvh_ipc_poll_haptic(void* ipc, int side, uint32_t* seq, float* frequency, float* amplitude);
// Waits up to timeout_ms for a frame from the shim and takes it: returns 1 and the newest frame's info, 0 on timeout. render_q8 (8 floats,
// may be null): the per-eye orientation the frame's projection layer was rendered with; has_projection: 0 when the frame has no projection
// layer. "Takes": the frame's slot is claimed for the host in the same step (slotBusyMask, set before the read is validated: 2.0.4; the
// only place a bit is set). The caller owns the slot from then on and gives it back with nvh_ipc_slot_busy(slot, 0) (the Rust host:
// slots.rs, the one owner).
int nvh_ipc_take_frame(void* ipc, int timeout_ms, uint64_t* counter, uint32_t* slot, uint64_t* ts, double* submit, float* render_q8, int* has_projection, double* display_s, double* release_s);
// QPC seconds, the clock the shim stamps frames with.
double nvh_qpc_seconds(void);
// Instrumentation: the shim's compose+GPU-wait time for the last frame, and the GPU time of the last foveation pass (0 if off).
float nvh_ipc_last_compose_ms(void* ipc);
float nvh_last_ffr_gpu_ms(void* nvh);
float nvh_last_split_ms(void* nvh, int which);   // lab trace (perf-lab-201)
// 1 while an OVR session exists AND its heartbeat advanced within the last 500 ms (a crashed app stops beating).
int nvh_ipc_shim_alive(void* ipc);
// VR guard findings of the running game (ipc shim.vrGuard; bit 0: NVIDIA Smooth Motion active).
uint32_t nvh_ipc_vr_guard(void* ipc);
// Encodes a solid pure-green SBS frame (what the headset chroma-keys when no OpenXR app is running).
double nvh_encode_green(void* nvh, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen);
// Encodes the shim's shared SBS slot (same adapter) with the unmodified ALVR encoder. Returns encode ms (<0 on error).
double nvh_encode_shared(void* nvh, void* ipc, uint32_t slot, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen);
// Drops the opened shim slots (and their foveation passes): an app that exited leaves ~4 full frames of VRAM otherwise.
void nvh_release_shared(void* nvh);
// ---- Frame generation (nvenc/hostlib/framegen.cpp, docs/FRAME_GENERATION.md) -------------------------------------------------
// Creates the optical-flow session for the stream's composed frame (2 x eye width by eye height). synth: NVH_FG_SYNTH_NEURAL (RIFE 4.4's fields, composed
// in the edge synthesis's output pass) or NVH_FG_SYNTH_EDGE. Returns 1, or 0 with the reason in err (no optical-flow engine on this GPU/driver: the
// feature must stay off). on = 0 releases everything.
#define NVH_FG_SYNTH_EDGE 1
#define NVH_FG_SYNTH_NEURAL 4   // (2 and 3 were the syntheses removed in 1.5.0; the numbers are kept: harness and judge files name them)
int nvh_fg_enable(void* nvh, int on, int synth, double neural_scale, char* err, int errlen);
// Takes the shim slot into the frame history (previous <- current <- slot) and computes the flow between the two; q_render8 = the per-eye
// orientations the frame was rendered with (ipc frameRenderQuat). Returns 1 when two frames exist (interpolation possible), 0 after the
// first frame, -1 on error. The slot may be released as soon as this returns.
// frame_s: the frame's content time (the display time it was rendered for, s; 0 = unknown)
int nvh_fg_ingest(void* nvh, void* ipc, uint32_t slot, const float* q_render8, double frame_s, char* err, int errlen);
// 2.0.4: a marker in the encoder device's command stream, and whether the GPU has reached it: everything queued before the marker has
// then been executed. What the host uses to know that nvh_fg_ingest's history copy of a ring slot has run (the copy is only queued when
// the ingest returns) before it gives the slot back; the library knows nothing of slots (tools/host/src/slots.rs keeps the marker with
// the lease). nvh_gpu_marker: the marker's id, or -1 when none could be made (the caller takes it as reached). nvh_gpu_marker_reached:
// 1 = reached (the id is free again: do not ask twice), 0 = not yet; flush 0 asks without submitting the queued commands (after an
// encode), 1 submits them first (no encode coming). Encoder thread only (the device's immediate context).
int nvh_gpu_marker(void* nvh);
int nvh_gpu_marker_reached(void* nvh, int marker, int flush);
// Encodes a generated frame through the foveation pass + NVENC: mode 0 = the newest rendered frame rotated to q_out4 (x y z w, the head
// orientation of the tracking sample the frame is stamped with), mode 1 = the frame at fraction t between the two newest rendered frames
// (0.5 = midpoint), rotated likewise. Returns the time in ms (render + encode), < 0 on error.
double nvh_fg_encode(void* nvh, void* ipc, int mode, double t, const float* q_out4, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen);
void nvh_fg_reset(void* nvh);   // the app is gone: forget the frame history
// JSON of the generator's counters and timings (the keys: nvh.cpp nvh_fg_stats)
int nvh_fg_stats(void* nvh, char* buf, int len);
// Shim diagnostics: submit mode (0 GPU wait on the app thread, 1 publisher thread) and how frame timestamps were chosen.
void nvh_ipc_shim_stats(void* ipc, uint32_t* submit_mode, uint32_t* ts_matched, uint32_t* ts_fallback);
// 2.0.3 (IPC 42): the controller model the games are told (VDXR's HmdModel: 0 Touch, 12 Steam Frame); the game's GPU time (VDXR's measure), running sum and count
void nvh_ipc_set_controller_model(void* ipc, uint32_t model);
void nvh_ipc_game_gpu(void* ipc, double* ms_sum, uint64_t* frames);
// Ring-slot ownership (ipc.h slotBusyMask): set while the host holds a slot (newest published frame, or being read by the encoder).
void nvh_ipc_slot_busy(void* ipc, uint32_t slot, int busy);
// Compositor pacing shared with the shim: the running-start margin (0 = release at the tick).
void nvh_ipc_set_running_start(void* ipc, float running_start_ms);
void nvh_ipc_set_eye_height(void* ipc, float eye_height_m);   // the eye height games get (OVR_KEY_EYE_HEIGHT), see ipc.h eyeHeightM
// Hand pose offset per side (ipc.h handOffsetQuat/Pos): quat x y z w and position, applied by the shim in the hand's local frame.
void nvh_ipc_set_hand_offset(void* ipc, int side, const float* quat_xyzw, const float* pos);
// Shim pacing diagnostics (see ipc.h ShimToHost).
void nvh_ipc_shim_pacing(void* ipc, uint32_t* slot_busy_waits, float* app_frame_ms, uint64_t* releases, uint64_t* releases_late,
                         uint64_t* gate_holds, uint64_t* gate_suppressed);
// Intake gate (ipc.h HostToShim::intakeWaiting / intakeGate): frames a boundary passed over and still held, and whether the shim holds releases for them.
void nvh_ipc_set_intake(void* ipc, uint32_t waiting);
void nvh_ipc_set_intake_gate(void* ipc, uint32_t on);
// Frame generation pacing (ipc.h appPeriodMul): 2 / 3 = the game is released every 2nd / 3rd compositor boundary; 1 = every boundary.
void nvh_ipc_set_app_period_mul(void* ipc, uint32_t mul);
// The game fps lock: the minimum spacing of the game's releases (us, 0 = none), in every mode.
void nvh_ipc_set_app_min_period(void* ipc, uint32_t min_period_us);
void nvh_ipc_set_drop_duplicates(void* ipc, uint32_t on);
void nvh_ipc_set_lab_identity(void* ipc, uint32_t arm);   // 0 .. 3 (3 = the default): docs/PLAN_UNIVERSAL_OPENXR.md Phase B (ipc.h labIdentity)
// Process-wide GPU scheduling class (D3DKMT): 0 idle .. 4 high, 5 realtime (needs the increase-base-priority privilege, i.e. an
// elevated host). SteamVR's compositor runs realtime, so its copy/encode never queues behind the game's GPU work. Returns the
// NTSTATUS (0 = success).
long nvh_set_gpu_scheduling(int cls);
void nvh_ipc_close(void* ipc);
// The user's display gamma and the debug session folder (UTF-16, may be null) for the shim.
void nvh_ipc_set_user(void* ipc, float user_gamma, int debug_on, const wchar_t* debug_dir);
// The user's colour correction (0 = neutral each), applied by the shim on the encoded output.
void nvh_ipc_set_color(void* ipc, float brightness, float contrast, float saturation, float sharpening);
// The host's log verbosity for the shim (0 error .. 4 debug), and the shim's log ring (ipc.h LogRing): one line per call, 1 = a line was taken, 0 = empty.
// `stamp` 24 bytes, `comp` 32, `text` 192 (all NUL-terminated). `dropped` is the number of lines the shim lost since the host started (ring full, lock busy).
void nvh_ipc_set_log_level(void* ipc, uint32_t level);
int nvh_ipc_log_pop(void* ipc, uint32_t* level, uint32_t* pid, char* stamp, char* comp, char* text);
uint32_t nvh_ipc_log_dropped(void* ipc);
// The app's executable name as published by the shim (UTF-8). Returns bytes written incl. the terminator.
int nvh_ipc_app_exe(void* ipc, char* buf, int len);
// NVML: GPU identity as JSON ({"nvml":1,"name","driver","arch","arch_name","vram_mb"}; arch Ada = 8, Blackwell = 10), and one CSV
// sample row (gpu%,mem%,enc%,dec%,graphics MHz,memory MHz,video MHz,power W,temp C,pstate,vram used MB,clock event reasons).
int nvh_gpu_info(char* buf, int len);
int nvh_gpu_sample(char* buf, int len);
// One CSV row of memory numbers: host private MB, working set MB, handles, free RAM MB, total RAM MB, GPU used MB, GPU total MB, host VRAM MB, VRAM budget MB.
int nvh_mem_sample(char* buf, int len);
// ---- Benchmark quality sweep (bench.cpp) -------------------------------------------------------------------------------------
// The benchmark scene (.vab, tools/bench_scene) rendered in stereo -> ALVR foveation -> NVENC with reconstructed-frame output ->
// the reconstruction un-foveated with the visionOS client's mapping and compared, in display space, with a reference render.
typedef struct NvhBenchConfig {
    int eye_w, eye_h;             // candidate resolution per eye (multiples of 32)
    int ref_w, ref_h;             // reference render per eye: an integer multiple of the display grid (2x, 4x MSAA)
    int disp_w, disp_h;           // display grid per eye the quality is measured on (the headset's recommended size)
    int foveated;                 // ALVR foveated encoding on/off, with its geometry:
    float fov_cs[2], fov_sh[2], fov_er[2];   // center size, center shift, edge ratio (x, y)
    int preset;                   // NVENC P1..P7
    int aq;                       // 0 off, 1 spatial, 2 temporal
    int split;                    // NV_ENC_SPLIT_ENCODE_MODE (0 auto, 1 auto forced, 2 two, 3 three, 15 disabled)
    int qp_map;                   // AirFrameXR's foveal QP delta map
    float bitrate_mbps, fps;
    int warmup, frames;           // frames encoded before measuring, frames measured
    int metric_every;             // quality measured on every n-th measured frame
    int metric_stride;            // reference pixels sampled every n (1 = all)
    int measure_quality;          // 0: timing and size only (no recon, no reference render)
    double t0;                    // scene time of the first frame (s)
    float fov[8];                 // per eye {left, right, up, down} tangents (positive)
    float ipd;                    // m
    // lab (perf-lab-201, 2026-12-13): the encoder options the `nvenc` plan varies; the caller passes today's values otherwise
    int tuning;                   // NV_ENC_TUNING_INFO: 1 high quality, 2 low latency, 3 ultra-low latency
    int multipass;                // NV_ENC_MULTI_PASS: 0 off, 1 quarter resolution, 2 full resolution
    int max_ref_frames;           // -1: the preset's default
    int weighted_pred;            // 0 / 1
    int dump_frames;              // > 0: the bitstream of the first warmup + dump_frames frames to the file of nvh_bench_set_dump
    int motion;                   // the camera on top of the scripted head: 0 look (the script alone), 1 turn (fast head turns), 2 pan (stick turn), 3 walk (strafe)
    int ref_frames;               // > 0: the encoder's input of frames warmup .. warmup + ref_frames - 1 to the file of nvh_bench_set_ref_dump
    int aq_strength;              // spatial AQ strength 1..15, 0 = the driver's
    int unidir_b;                 // 0 off; n > 0: HEVC unidirectional B-frames with frameIntervalP = n (2 = one B between P frames)
    int codec;                    // lab: 0 / 1 = HEVC (the default), 2 = AV1 (the encoder wrapper has its AV1 path). After unidir_b: the
                                  // order of bench_quality.rs Config (until 2026-12-14 night it was before it: "AV1" ran as HEVC unidirectional B)
    // lab (AV1 QP map calibration, 2026-12-14): the map's constants for this run; qp_trans <= 0 keeps the session's. APPEND ONLY, in the same
    // order as bench_quality.rs Config (nvh_bench_config_size is checked against Rust's size at the bench's start)
    int qp_center;
    int qp_edge;
    float qp_trans;
} NvhBenchConfig;
typedef struct NvhBenchResult {
    int enc_w, enc_h;             // the encoded frame
    int recon;                    // 1 if the reconstructed frame was used
    char recon_format[16];
    int luma601;                  // NVENC's RGB->Y matrix found by calibration (0 = BT.709), with Y = gain * Y(rgb) + offset
    float y_gain, y_offset;
    double encode_avg_ms, encode_p50_ms, encode_p95_ms, encode_max_ms;   // foveation pass + NVENC, per frame
    double produced_mbps;         // measured frames' bitstream at fps
    double slices_per_frame;      // > 1 with split encode (or multiple slices)
    int metric_frames;
    double fw_psnr, center_psnr, periphery_psnr;   // display space vs the reference (dB, luma)
    double codec_psnr;            // encoded domain: encoder input vs its reconstruction
    int nvenc_engines;
    char note[256];
    char error[256];
} NvhBenchResult;
void* nvh_bench_open(const char* scene_path, char* err, int errlen);
int nvh_bench_gpu(void* bench, char* buf, int len);
int nvh_bench_preview(void* bench, int eye_w, int eye_h, double t, const float* fov8, float ipd, uint8_t* rgba, int len);
size_t nvh_bench_config_size(void);   // sizeof(NvhBenchConfig): the bench refuses to run when Rust's Config differs
size_t nvh_bench_result_size(void);   // sizeof(NvhBenchResult): the same for Rust's Result (the field order: bench_quality.rs ffi_layout_tests)
int nvh_bench_run(void* bench, const NvhBenchConfig* cfg, NvhBenchResult* result);
void nvh_bench_set_dump(const char* path);   // the next nvh_bench_run's bitstream file (Annex B, decodable from its first frame); null or "" = none
void nvh_bench_set_ref_dump(const char* path);   // the next nvh_bench_run's encoder input as raw frames (+ path.json: pix_fmt, size, first frame, fps)
void nvh_bench_close(void* bench);
// Frame generation judge (tools/host/src/fg_judge.rs): the scene at eye_w x eye_h per eye, side by side, rendered at a scene time, a head position time and a head
// orientation time (frame = times[3*k .. 3*k+2]); RGBA8, 2*eye_w x eye_h. The head's orientation (x y z w) goes to q4 when given.
// the judge's HUD scenario (lab env AIRFRAMEXR_FG_JUDGE_HUD=1): its rectangles, 4 ints each (x0 y0 x1 y1, side-by-side pixels); 0 when the scenario is off
int nvh_bench_fgj_hud_rects(int eye_w, int eye_h, int32_t* out, int max_rects);
int nvh_bench_fgj_frame(void* bench, int eye_w, int eye_h, const double* times3, const float* fov8, float ipd, uint8_t* rgba, float* q4);
// a frame generator (synth 1 edge, 4 neural fields) for the judge; NULL + err when there is no optical-flow engine
// the judge's `pan` scenario: the camera turns at deg_per_s about the world's up axis (times3[0] is then the pan clock, the scene frozen at t_ref, the
// head the generator is told unchanged: a stick turn); 0 = off. warm_frames frames before A, gap_s apart, turning at warm_deg_per_s; the evaluated pair at deg_per_s
void nvh_bench_fgj_pan_seq(double deg_per_s, double t_ref, double warm_deg_per_s, int warm_frames, double gap_s);
// the judge generator's camera-turn state after its last case: measured turn deg, prediction deg, agreement, blocks, CPU ms, measurements,
// corrections, late (not ready at the first output)
int nvh_bench_fgj_turn(void* fgj, float* out8);
// the judge's `walk` scenario: the camera moves sideways at m_per_s (scene metres per second; times3[0] is then the walk clock, the scene frozen at t_ref,
// the head the generator is told unchanged: a stick strafe); 0 = off
void nvh_bench_fgj_walk(double m_per_s, double t_ref);
// the output time the judge's generators render (default 0.5, the midpoint); the caller renders the truth G at that fraction of the pair gap
void nvh_bench_fgj_set_t(double t);
void* nvh_bench_fgj_open(void* bench, int eye_w, int eye_h, int synth, char* err, int errlen);
// renders frame A (times[0..2]) and B (times[3..5]), generates the midpoint for the head pose of times[6..8] and reads it back (RGBA8); info3 = flow ms, synth ms
int nvh_bench_fgj_gen(void* bench, void* fgj, int eye_w, int eye_h, const double* times9, const float* fov8, float ipd, uint8_t* rgba, float* info2, char* err, int errlen);
void nvh_bench_fgj_close(void* fgj);
// the neural generator (synth 4, edge + RIFE 4.4 fields): on, runs, outputs, failures, average GPU ms, last CPU ms; the info text (what runs, or why not)
int nvh_bench_fgj_neural(void* fgj, double* out6, char* info, int infolen);
// the judge generator's optical-flow engine: its hint / grid / ROI capabilities and the session in use, as text (lab)
int nvh_bench_fgj_caps(void* fgj, char* out, int outlen);
#ifdef __cplusplus
}
#endif
