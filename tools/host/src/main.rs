#![recursion_limit = "256"]
//! alvr_host: the SteamVR-free ALVR streamer host.
//!
//! Embeds `alvr_server_core` with an isolated config dir. Video comes from the OpenXR shim's frames (`--shim`, the product: pipeline.rs),
//! from the encoder's own test pattern (`--live`, benchmarks) or from a pre-encoded Annex-B HEVC file (`--file`, protocol tests without a
//! GPU). Frames are stamped with the latest tracking timestamp the client sent (what ALVR's own driver does), so the client's
//! timestamp-echo accounting works.
//!
//! This file is the start-up sequence and the main loop. Around it: args.rs (command line + settings), session.rs (ALVR's session.json),
//! encoder.rs (NVENC), pipeline.rs (the frame path's threads), frame_gen.rs, tracking.rs (ALVR's events), clock.rs / display_clock.rs /
//! phase.rs / timing.rs (the display clock), fov.rs (views, mask, foveation guard), control.rs (stdin + hotkey), games.rs (run records),
//! stats.rs / client_stats.rs (statistics), events.rs / logs.rs / logsink.rs (events and logs), nvh.rs (the C++ side), the benchmarks
//! (bench_network.rs, bench_quality.rs, fg_judge.rs).
//!
//! Exit codes: 0 = pass (client connected and --min-frames sent), 1 = connected but fewer frames, 2 = no client
//! within --connect-timeout, 3 = bad arguments.
mod annexb;
mod args;
mod bench_network;
mod bench_quality;
mod client_stats;
mod clock;
mod control;
mod discovery;
mod display_clock;
mod encoder;
mod events;
mod fg_judge;
mod fov;
mod frame_gen;
mod games;
mod logs;
mod logsink;
mod nvh;
mod nvidia_profile;
mod phase;
mod pipeline;
mod session;
mod settings;
#[cfg(feature = "simrig")]
mod simrig;
mod stats;
mod system;
mod telemetry;
mod timing;
mod tracking;
mod vision;
mod watchdog;

use alvr_common::{parking_lot::Mutex, HAND_LEFT_ID, HAND_RIGHT_ID};
use alvr_packets::Haptics;
use alvr_server_core::ServerCoreContext;
use alvr_session::CodecType;
use annexb::{split_access_units, split_config};
use args::Args;
use clock::{FOLLOW_RATE, NOMINAL_PERIOD_NS};
use encoder::{configure_encoder, describe_encoder, on_packet, on_params, run_bench, session_rate_fill, LiveCtx, NOISE_AMP, NOISE_BLOCK};
use events::{event, exit_now, fatal, flush_events, setup_fail};
use fov::{effective_fov_scale, load_views, log_fov_restriction, save_views};
use frame_gen::{apply_fg_pacing, enable_frame_gen, fg_pacing, log_fg_config, set_frame_gen_live, PerfLog};
use games::{fg_counts, fg_repeats, shim_submitted, GameRun, RunStats};
use pipeline::FgRate;
use serde_json::json;
use stats::{bound_history, interval_stats, pct_floor, pipeline_facts, sort_f64, StatsWindow, ENC_WINDOWS};
use std::{
    fs,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

/// The shim's log lines (its ring buffer in the IPC block) into the host's writer, and the host's log level to the shim. Called every loop turn: a few atomics when nothing is queued.
fn pump_shim_log(ipc: *mut std::ffi::c_void, level_sent: &mut u32, dropped_seen: &mut u32) {
    let lv = logs::level() as u32;
    if lv != *level_sent {
        unsafe { nvh::nvh_ipc_set_log_level(ipc, lv) };
        *level_sent = lv;
    }
    let (mut level, mut pid) = (0u32, 0u32);
    let (mut st, mut co, mut tx) = ([0 as std::ffi::c_char; 24], [0 as std::ffi::c_char; 32], [0 as std::ffi::c_char; 192]);
    for _ in 0..256 {
        if unsafe { nvh::nvh_ipc_log_pop(ipc, &mut level, &mut pid, st.as_mut_ptr(), co.as_mut_ptr(), tx.as_mut_ptr()) } == 0 {
            break;
        }
        logs::shim_line(level, &nvh::cstr(&co), &nvh::cstr(&st), &nvh::cstr(&tx));
    }
    let d = unsafe { nvh::nvh_ipc_log_dropped(ipc) };
    if d != *dropped_seen {
        logs::general("WARN", &format!("shim log: {} lines lost in the ring buffer (host not draining fast enough, or the ring full)", d.wrapping_sub(*dropped_seen)));
        *dropped_seen = d;
    }
}

/// The user's display gamma and the debug session folder, for the shim.
fn push_user(ipc: *mut std::ffi::c_void, gamma: f32, debug: bool) {
    #[cfg(windows)]
    let dir: Vec<u16> = {
        use std::os::windows::ffi::OsStrExt;
        logs::debug_dir().map(|d| d.as_os_str().encode_wide().chain(std::iter::once(0)).collect()).unwrap_or_else(|| vec![0])
    };
    #[cfg(not(windows))]
    let dir: Vec<u16> = vec![0];
    unsafe { nvh::nvh_ipc_set_user(ipc, gamma, debug as i32, dir.as_ptr()) };
}

/// What the host's threads share: the event thread (tracking.rs), the main loop, the pipeline's threads, the watchdog.
#[derive(Default)]
pub(crate) struct Shared {
    /// views (fov tangents, eye offsets) from the latest ViewsConfig event, applied by the main loop (which owns the encoder)
    pending_views: Mutex<Option<([f32; 8], [f32; 6])>>,
    /// ClientConnected seen, not yet handled by the main loop (which checks the encoder against the negotiated stream)
    connect_pending: AtomicBool,
    /// the encoder matches the current connection's negotiated stream: frames may be sent. Deliberately NOT tied to the
    /// headset's ViewsConfig: the stock visionOS client sends its views only after it has decoded a first frame
    stream_ready: AtomicBool,
    audio_device_events: AtomicUsize,
    /// (hostname, name, ip) of the connected headset
    headset: Mutex<Option<(String, String, String)>>,
    latest_sample_ts: Mutex<Option<Duration>>,
    /// the last tracking samples with their head orientation (x y z w), oldest first (at most 48, half a second): frame generation
    /// (pipeline.rs) stamps every generated frame with the newest one newer than the last sent frame and rotates the picture to it
    pub(crate) recent_samples: Mutex<std::collections::VecDeque<(Duration, [f32; 4])>>,
    /// wakes frame generation's wait for a sample newer than the last sent frame when one is stored in `recent_samples`
    pub(crate) sample_wake: timing::Waker,
    client_connected: AtomicBool,
    restart_from_idr: AtomicBool,
    tracking_events: AtomicUsize,
    idr_requests: AtomicUsize,
    /// intra refresh (lab switch AIRFRAMEXR_INTRA_REFRESH): this connection's first key frame went out, and the headset's requests for
    /// another that were not honoured since (the refresh wave heals the picture instead)
    pub(crate) connection_idr_sent: AtomicBool,
    idr_requests_ignored: AtomicUsize,
    frames_sent: AtomicUsize,
    bytes_sent: AtomicU64,
    config_sent: AtomicUsize,
}

fn main() {
    let mut args = match args::parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            exit_now(3);
        }
    };
    let origin = Instant::now();
    events::set_origin(origin);
    let gpu_info: serde_json::Value = {
        let mut b = vec![0 as std::ffi::c_char; 2048];
        unsafe { nvh::nvh_gpu_info(b.as_mut_ptr(), b.len() as i32) };
        serde_json::from_str(&nvh::cstr(&b)).unwrap_or(json!({}))
    };
    if args.system_check {
        let v = system::check(gpu_info);
        println!("{}", json!({ "event": "system_check", "data": v }));
        exit_now(if v["ok"] == true { 0 } else { 6 });
    }
    let install = args.install_dir.as_deref().map(vision::Install::new);
    let mut seeded = false;
    if let Some(i) = &install {
        args.config_dir = i.config.clone();
        fs::create_dir_all(&i.config).ok();
        // an explicit --session (seeded below) wins over the shipped default
        seeded = args.session.is_none() && session::seed_session(&i.config);
        let st = settings::load(&i.config.join("airframexr.json"), &mut args.notes);
        args::apply_settings(&mut args, &st);
        for (k, v) in args.color.iter().enumerate() {
            control::COLOR_REQ[k].store(v.to_bits(), Ordering::SeqCst);
        }
        control::COLOR_PENDING.store(true, Ordering::SeqCst);
    } else if let Some(p) = args.settings_file.clone() {
        // lab (1.4-foundation E4): a settings file read as an installed host reads its own, the command line still wins
        let st = settings::load(&p, &mut args.notes);
        args::apply_settings(&mut args, &st);
        args.color = [0.0; 4];   // the colour correction is the installed host's (as before): not applied here, so not reported either
    } else {
        args::apply_settings(&mut args, &settings::Settings::default());
    }
    phase::configure(args.phase_lock);
    fs::create_dir_all(&args.config_dir).expect("create config dir");
    // 1.4: what our client is told (sent with the first real-time update of every connection, again when it changes)
    alvr_server_core::set_headset_view_message(Some(fov::client_message(args.client_box, args.client_sharpen)));
    let layout = alvr_filesystem::Layout::new(&args.config_dir);
    let logs_dir = install.as_ref().map(|i| i.logs.clone());
    let alvr_log = match &install {
        Some(i) => i.logs.join("alvr.log"),
        None => layout.session_log(),
    };
    fs::create_dir_all(alvr_log.parent().unwrap_or(&args.config_dir)).ok();
    logs::init(logs_dir.as_deref(), Some(&alvr_log), args.debug == Some(true), args.log_level.as_deref().and_then(logs::Level::parse).unwrap_or(logs::Level::Info));
    telemetry::start();
    let mut debug_on = args.debug == Some(true);
    let mut user_gamma = args.gamma.unwrap_or(1.0).clamp(0.5, 2.0);
    event(origin, "host_start", json!({ "version": vision::VERSION, "alvr": env!("CARGO_PKG_VERSION"), "args": std::env::args().skip(1).collect::<Vec<_>>(),
        "install_dir": args.install_dir, "debug_dir": logs::debug_dir(), "gpu": gpu_info, "run_id": logs::run_id() }));
    logs::general("INFO", &format!(
        "AirFrameXR {} host start ({}) | GPU {} ({}, driver {}) | profile {:?} | debug {}{}",
        vision::VERSION, args.install_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| args.config_dir.display().to_string()),
        gpu_info["name"].as_str().unwrap_or("?"), gpu_info["arch_name"].as_str().unwrap_or("?"), gpu_info["driver"].as_str().unwrap_or("?"),
        args.encode_profile, if debug_on { "on: " } else { "off" },
        logs::debug_dir().map(|d| d.display().to_string()).unwrap_or_default(),
    ));
    if seeded {
        logs::general("INFO", "first start: config/session.json created from config/session.default.json");
    }
    // what reading the settings had to say (they are read before the log exists: its level is one of them)
    for (level, text) in std::mem::take(&mut args.notes) {
        logs::general(level, &text);
    }
    {
        // one line with everything that is not at its default and where it came from, and the lab's variables (also the C++ library's)
        let env_vars: Vec<(String, String)> = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect();
        let (line, data) = args::effective_config(&args, &args::default_config(), &env_vars);
        logs::general("INFO", &line);
        event(origin, "effective_config", data);
    }
    if args.gui {
        control::spawn_stdin_control();
    }
    if args.discover.is_none() && !args.recenter_key.eq_ignore_ascii_case("off") {
        control::spawn_recenter_hotkey(&args.recenter_key);
    }
    if let Some(secs) = args.discover {
        // GUI pairing: ALVR's two discovery protocols (mDNS for the Vision Pro, UDP 9943 broadcasts), nothing else runs
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = Arc::clone(&stop);
        if !args.gui {
            control::spawn_stdin_control(); // the GUI closes stdin (or sends "quit") to stop early
        }
        thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs_f64(secs);
            while Instant::now() < until && !control::QUIT.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(100));
            }
            stop2.store(true, Ordering::Relaxed);
        });
        let r = discovery::run(stop, true, &|s| {
            logs::general("INFO", &format!("headset seen ({}): {} at {} (protocol {}{})", s.via, s.hostname, s.ip, s.protocol, if s.compatible { "" } else { ", INCOMPATIBLE" }));
            event(origin, "headset_seen", discovery::event_json(&s));
        });
        if let Err(e) = r {
            event(origin, "discovery_error", json!({ "message": e.to_string() }));
            exit_now(6);
        }
        exit_now(0);
    }
    system::spawn_gpu_sampler(|| {
        let mut b = vec![0 as std::ffi::c_char; 256];
        (unsafe { nvh::nvh_gpu_sample(b.as_mut_ptr(), b.len() as i32) } > 0)
            .then(|| nvh::cstr(&b))
    });
    if let Some(s) = &args.session {
        // The session also holds ALVR's trusted-client list and the user's edits: only seed it, never overwrite.
        let dest = args.config_dir.join("session.json");
        if !dest.exists() || args.force_session {
            if let Err(e) = fs::copy(s, &dest) {
                setup_fail(origin, &format!("cannot copy the session {} to {}: {e}", s.display(), dest.display()));
            }
        }
    }
    if args.live || args.bench_quality {
        if let Err(m) = session::check(&args.config_dir.join("session.json"), install.is_some()) {
            setup_fail(origin, &m);
        }
    }
    if args.live {
        // encoder parameters are fixed (NVIDIA profile); log what differed from the session so nothing is overridden silently
        match nvidia_profile::apply_to_session(&args.config_dir.join("session.json")) {
            Ok(changed) => event(origin, "nvidia_profile", json!({ "overrides": changed })),
            Err(e) => fatal(3, &format!("cannot apply NVIDIA profile to session.json: {e}")),
        }
        // benchmarks try profiles without changing the user's session (they set the encoder's foveation directly)
        let profile_to_session = if args.bench.is_some() || args.bench_network.is_some() { nvidia_profile::EncodeProfile::Session } else { args.encode_profile };
        match nvidia_profile::apply_encode_profile(&args.config_dir.join("session.json"), profile_to_session) {
            Ok(changed) => {
                // F5 (docs/PLAN_1_4_FOUNDATION.md): the effective foveation and where it came from, once per start; a session that disagreed with the
                // encode profile used to be overruled without a word (field 2026-10-12, 2026-10-17)
                let session_on = session::load(&args.config_dir.join("session.json")).ok().and_then(|v| v["session_settings"]["video"]["foveated_encoding"]["enabled"].as_bool());
                let source = match profile_to_session {
                    nvidia_profile::EncodeProfile::Session => "the session".to_string(),
                    p => format!("the encode profile {}", p.name()),
                };
                let qp_only = args.encode_profile == nvidia_profile::EncodeProfile::QpMap && session_on == Some(false);
                let mask = match (&args.encode_mask, session_on) {
                    (Some(m), Some(true)) => format!(", from the mask of the profile '{}'", m.profile),
                    (Some(m), _) if qp_only => format!(", with the mask of the profile '{}'", m.profile),
                    _ => String::new(),
                };
                logs::general("INFO", &format!("foveation {} ({source}{mask})", match session_on {
                    Some(true) => "on",
                    Some(false) if qp_only => "by the QP map only (full frame, no warp)",
                    Some(false) => "off (full frame)",
                    None => "unknown",
                }));
                if !changed.is_empty() {
                    logs::general("WARN", &format!("the session disagreed with {source}, which wins: {}", changed.join("; ")));
                }
                event(origin, "encode_profile", json!({
                    "profile": format!("{:?}", args.encode_profile), "session_changes": changed,
                    "qp_map": args.qp_map, "split_encode_mode": args.split_encode, "foveated": session_on, "mask": args.encode_mask.as_ref().map(|m| m.profile.clone()),
                }))
            }
            Err(e) => fatal(3, &format!("cannot apply the encode profile to session.json: {e}")),
        }
    }
    if args.bench_quality {
        exit_now(bench_quality::run_from_args(origin, &args, &layout, install.as_ref()));
    }
    if let Some(dir) = args.fg_judge.clone() {
        exit_now(fg_judge::run_from_args(origin, &args, install.as_ref(), dir));
    }
    let (aus, idr_count) = if args.live {
        (vec![], 0)
    } else {
        let stream = fs::read(&args.file).expect("read --file");
        let aus = split_access_units(&stream);
        let idr_count = aus.iter().filter(|a| a.is_idr).count();
        event(origin, "source", json!({ "file": args.file, "bytes": stream.len(), "access_units": aus.len(), "idr": idr_count }));
        if aus.is_empty() || !aus[0].is_idr {
            fatal(3, "source must start with an IDR access unit");
        }
        (aus, idr_count)
    };

    if install.is_some() {
        for c in session::refresh_manual_ips(&layout.session()) {
            logs::general("INFO", &format!("headset address updated from ALVR's last connection: {c}"));
        }
        match session::headset(&layout.session(), false) {
            Some((h, name, ip)) => logs::general("INFO", &format!("paired headset: {name} ({h}) at {ip}")),
            None => logs::general("WARN", "no paired headset in config/session.json: run configure.exe"),
        }
    }
    for l in fov::guard_foveation_session(&layout.session()) { logs::general("WARN", &l); }   // before ALVR reads the session (the encoder and the headset get the same numbers)
    alvr_server_core::initialize_environment(layout.clone()); // (logging: logs::init above installed the logger ALVR's crates write to)

    let (ctx, events) = ServerCoreContext::new();
    let ctx = Arc::new(ctx);
    let shared = Arc::new(Shared::default());
    watchdog::start(origin, Arc::clone(&shared));

    // live NVENC encoder (settings from the session's openvr_config, like ALVR's C++ Settings.cpp)
    let mut live: Option<Box<LiveCtx>> = None;
    let mut eye_size = (0i32, 0i32); // per-eye render size the app uses (the shim composes this; the encoder may see less)
    let mut enc_handle: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut enc_size = (0, 0);
    let qp_on = args.qp_map.unwrap_or(nvidia_profile::QP_MAP_ENABLED);   // (flag, env AIRFRAMEXR_QP_MAP, settings, the profile's implication: args.rs)
    let mut nvenc_cfg = json!(null);
    let mut cur_cfg = session::read_stream_cfg(&layout.session());
    let host_keys = [
        (c"idle_rgb", args.idle_rgb.unwrap_or(0x00FF00) as i64),
        (c"gpu_thread_priority", args.gpu_priority.unwrap_or(0)),
        (c"noise_block", NOISE_BLOCK),
        (c"noise_amp", NOISE_AMP),
    ];
    let audio_cfg = session::game_audio_config(&layout.session());
    event(origin, "game_audio", audio_cfg.clone());
    // The default output, the virtual cable and its volume are set up by the streamer (tools/gui/AudioRoute.cs); the capture below is ALVR's.
    let mut reconfigs = 0usize;
    // lab switch, off by default: the packets of a frame spread over a window instead of one burst (ALVR's video send thread)
    let packet_pace_ms = timing::packet_pace_ms(std::env::var("AIRFRAMEXR_PACKET_PACE_MS").ok().as_deref());
    if packet_pace_ms > 0.0 {
        alvr_server_core::set_video_packet_pacing(Duration::from_secs_f64(packet_pace_ms / 1000.0), timing::pace_until);
        logs::general("INFO", &format!("packet pacing on (lab switch AIRFRAMEXR_PACKET_PACE_MS={packet_pace_ms}): the packets of each video frame leave in groups spread over {packet_pace_ms} ms"));
    }
    if args.live && nvidia_profile::intra_refresh_frames() > 0 {
        logs::general("INFO", &format!("intra refresh on (lab switch AIRFRAMEXR_INTRA_REFRESH={0}): the picture is refreshed in a wave of {0} frames, and after the first key frame of a connection the headset's requests for a key frame are not honoured (counted as idr_requests_ignored)",
            nvidia_profile::intra_refresh_frames()));
    }
    if args.live {
        let (w, h, session_fps) = configure_encoder(&layout.session(), args.split_encode, qp_on, args.encode_mask.as_ref(), args.mask_fill.unwrap_or(false), &host_keys);
        eye_size = (w / 2, h);
        if !args.fps_explicit {
            args.fps = session_fps; // the session's refresh rate (what the client is asked for), not a hard-coded 90
        }
        if let Some(m) = &args.encode_mask {
            logs::general("INFO", &format!("encode mask from the profile '{}' ({} / {} outline points, left / right): outside it the QP climbs to the highest across {:.0} % of the eye{}",
                m.profile, m.left.len(), m.right.len(), 100.0 * nvidia_profile::mask_band(), if args.mask_fill.unwrap_or(false) { ", the blocks at the highest are cleared to black (mask fill on)" } else { "" }));
        }
        let benchmarking = args.bench.is_some() || args.bench_network.is_some();
        if benchmarking && args.encode_profile != nvidia_profile::EncodeProfile::Session {
            // no headset negotiated anything yet: the profile decides whether the encoder sees ALVR's foveated layout
            unsafe { nvh::nvh_set(c"enable_foveated_encoding".as_ptr(), (args.encode_profile == nvidia_profile::EncodeProfile::Foveated) as i64) };
        }
        let (w, h) = if args.shim || (benchmarking && args.width.is_none()) {
            // the encoded frame is ALVR's foveated layout when foveation is negotiated, else the full side-by-side frame
            let (mut ew, mut eh) = (0i32, 0i32);
            unsafe { nvh::nvh_encoded_size(&mut ew, &mut eh) };
            (ew, eh)
        } else {
            (args.width.unwrap_or(w), args.height.unwrap_or(h))
        };
        enc_size = (w, h);
        let mut l = Box::new(LiveCtx::new(Arc::clone(&ctx), Arc::clone(&shared), !args.shim, session_rate_fill(), args.fps as f32));
        let mut err = [0 as std::ffi::c_char; 256];
        enc_handle = unsafe {
            nvh::nvh_create(w, h, args.noise, on_packet, on_params, &mut *l as *mut LiveCtx as *mut _, err.as_mut_ptr(), 256)
        };
        if enc_handle.is_null() {
            let msg = nvh::cstr(&err);
            // a setup problem, not a crash: restarting cannot help (2026-10-24: a resolution scale of 1.21 made an 8576-pixel-wide frame, NVENC
            // takes 8192 at most, and the streamer window restarted the host in a loop)
            setup_fail(origin, &format!("NVENC cannot encode a {w}x{h} frame: {msg}. HEVC encodes at most 8192 pixels across (4096 per eye side by side): lower the per-eye size in the settings."));
        }
        // network benchmark: no game keeps the GPU clocked, and a lightly loaded GPU downclocks NVENC (~3x slower on the laptop)
        let keepalive = args.gpu_keepalive.or(if args.bench_network.is_some() { Some(90) } else { None });
        if let Some(duty) = keepalive {
            unsafe { nvh::nvh_keepalive(enc_handle, 1, duty) };
        }
        event(origin, "encoder", json!({ "width": w, "height": h, "noise": args.noise, "gpu_keepalive_duty_pct": args.gpu_keepalive }));
        nvenc_cfg = describe_encoder(origin, enc_handle, &args.dump_qpmap);
        system::save_gpu_info(&args.config_dir.join("airframexr_gpu.json"), &gpu_info, &nvenc_cfg);
        live = Some(l);
    }
    let mut ipc: *mut std::ffi::c_void = std::ptr::null_mut();
    if args.shim {
        ipc = unsafe { nvh::nvh_ipc_open() };
        if ipc.is_null() {
            fatal(4, "cannot open the OVRShim IPC objects");
        }
        event(origin, "ipc", json!({ "shim_alive": unsafe { nvh::nvh_ipc_shim_alive(ipc) } }));
    }
    let ipc_addr = ipc as usize;
    if let (Some(n), Some(l)) = (args.bench, live.as_mut()) {
        exit_now(run_bench(&args, n, l, enc_handle, enc_size, &layout.session()));
    }
    // Shim mode: the staged pipeline owns the encoder from here on (intake / clock pick / encoder / sender threads).
    let mut pipeline: Option<Arc<pipeline::Pipeline>> = None;
    let vsync_period_ns = Arc::new(AtomicU64::new((1e9 / args.fps) as u64));
    NOMINAL_PERIOD_NS.store((1e9 / args.fps) as u64, Ordering::Relaxed);
    let mut fg_active = false;
    if args.shim {
        let l = live.take().expect("live encoder context");
        let h = std::mem::replace(&mut enc_handle, std::ptr::null_mut());
        let p = pipeline::Pipeline::new(
            pipeline::Config { origin, period_ns: Arc::clone(&vsync_period_ns), daemon: args.daemon, fps: args.fps, frame_rows: args.frames_csv.is_some(), intake_gate: args.intake_gate },
            ipc_addr, Arc::clone(&ctx), Arc::clone(&shared), pipeline::Encoder { handle: h, live: l });
        logs::set_clock(Instant::now(), unsafe { nvh::nvh_qpc_seconds() });
        logs::clock_line(origin, "start");   // the logs, the events and the CSVs on one timeline
        unsafe { nvh::nvh_ipc_set_running_start(ipc, args.running_start_ms as f32) };
        unsafe { nvh::nvh_ipc_set_intake_gate(ipc, if args.intake_gate { 1 } else { 0 }) };
        unsafe { nvh::nvh_ipc_set_drop_duplicates(ipc, if args.drop_dup_frames { 1 } else { 0 }) };
        unsafe { nvh::nvh_ipc_set_lab_identity(ipc, args.lab_identity) };
        if args.lab_identity != 0 {
            logs::general("INFO", &format!("lab identity arm {} (docs/PLAN_UNIVERSAL_OPENXR.md Phase B)", args.lab_identity));
            event(origin, "lab_identity", json!({ "arm": args.lab_identity, "why": "start" }));
        }
        {
            // hand pose convention fix (see Args::hand_rotation_deg); the right hand mirrors y and z like ALVR's own offsets
            fn apply_hand_offset(ipc: *mut std::ffi::c_void, rot_deg: [f32; 3], pos_m: [f32; 3]) {
                use alvr_common::glam::{EulerRot, Quat};
                let r = rot_deg.map(f32::to_radians);
                for (side, (ry, rz, px)) in [(0, (r[1], r[2], pos_m[0])), (1, (-r[1], -r[2], -pos_m[0]))] {
                    let q = Quat::from_euler(EulerRot::XYZ, r[0], ry, rz).to_array();
                    let p = [px, pos_m[1], pos_m[2]];
                    unsafe { nvh::nvh_ipc_set_hand_offset(ipc, side, q.as_ptr(), p.as_ptr()) };
                }
            }
            apply_hand_offset(ipc, args.hand_rotation_deg, args.hand_position_m);
            event(origin, "hand_offset", json!({ "rotation_deg": args.hand_rotation_deg, "position_m": args.hand_position_m }));
        }
        p.set_gpu_scheduling(5);   // realtime, what SteamVR's compositor gets (0 was clearly worse: stream 70-86 fps, headset holes 25 %)
        // frame generation: the generator lives on the encoder; the shim paces the game at half rate only while it runs
        if args.frame_gen.unwrap_or(false) {
            fg_active = enable_frame_gen(origin, p.enc.lock().handle, &args);
            p.set_frame_gen(fg_active);
        }
        p.set_frame_gen_rate(args.fg_rate.unwrap_or(FgRate::Half));
        apply_fg_pacing(ipc, &args, fg_active);
        log_fg_config(origin, &args, fg_active, "start");
        p.start();
        event(origin, "pacing_config", json!({ "running_start_ms": args.running_start_ms,
            "ring_slots": 6,
            "frame_gen": fg_active, "rate": args.fg_rate.unwrap_or(FgRate::Half).name(), "app_period_mul": fg_pacing(&args, fg_active).0 }));
        #[cfg(feature = "simrig")]
        if let Some(dir) = &args.simrig {
            simrig::set_ipc(ipc_addr);
            simrig::init(&dir.to_string_lossy(), ipc_addr, p.enc.lock().handle, &shared, &vsync_period_ns, session::read_encoding_gamma(&layout.session()));
        }
        pipeline = Some(p);
    }
    let app_alive = || pipeline.as_ref().map(|p| p.app_alive.load(Ordering::Relaxed)).unwrap_or(false);
    let mut encode_ms: Vec<f64> = vec![];
    let mut compose_ms: Vec<f64> = vec![];
    let mut ffr_ms: Vec<f64> = vec![];
    let mut frame_rows: Vec<String> = vec![]; // header added when written
    if !args.shim {
        logs::clock_line(origin, "start");   // (shim mode: said where the QPC clock is set, above)
    }
    ctx.start_connection();
    event(origin, "listening", json!({ "config_dir": args.config_dir, "run_id": logs::run_id() }));
    let discovery_stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&discovery_stop);
        thread::spawn(move || {
            if let Err(e) = discovery::run(stop, false, &|s| event(origin, "headset_seen", discovery::event_json(&s))) {
                logs::general("WARN", &format!("headset discovery (mDNS) not running: {e}"));
            }
        });
    }

    // the ALVR event thread: tracking, controller input, views, connection events (tracking.rs)
    let events_stop = Arc::new(AtomicBool::new(false));
    let events_thread = tracking::spawn(events, origin, Arc::clone(&ctx), Arc::clone(&shared), Arc::clone(&vsync_period_ns), layout.session(), args.height_m, ipc_addr, Arc::clone(&events_stop));

    // the display clock's thread (clock.rs)
    let vsync_stop = Arc::new(AtomicBool::new(false));
    let vsync_thread = if args.shim {
        Some(clock::spawn(origin, Arc::clone(&ctx), ipc_addr, Arc::clone(&vsync_period_ns), Arc::clone(&vsync_stop), args.daemon, pipeline.clone()))
    } else {
        None
    };
    let mut stats_win = StatsWindow::new();
    let mut intake_ms: Vec<f64> = vec![];

    // sender (the "compositor + encoder" stand-in)
    let period = Duration::from_secs_f64(1.0 / args.fps);
    let mut idx = 0usize;
    let mut next = Instant::now();
    let mut connected_at: Option<Instant> = None;
    let mut dropped_no_ts = 0usize;
    #[derive(Clone, Copy)]
    struct HapticState {
        seq: u32,
        freq: f32,
        amp: f32,
        last_change: Instant,
        last_send: Instant,
    }
    let mut haptic_state = [HapticState { seq: 0, freq: 0.0, amp: 0.0, last_change: Instant::now() - Duration::from_secs(10), last_send: Instant::now() - Duration::from_secs(10) }; 2];
    let mut haptics_sent = 0usize;
    let mut green_active = false;
    let mut green_frames = 0usize;
    let min_idr_interval = Duration::from_millis(100);
    let mut last_idr_restart = Instant::now() - min_idr_interval;
    let mut idr_restarts_honoured = 0usize;
    let mut sent_ts: Vec<u64> = vec![];
    let views_path = args.config_dir.join("airframexr_views.json");
    let mut last_views = load_views(&views_path);
    let mut real_views_seen = false;   // this connection's real views arrived (not the app's stand-in)
    let mut placeholders_ignored = 0usize;
    let mut logged_fov = ([1.0f32; 4], 0.0f32);   // the field-of-view restriction last logged (a change, or the first publish with one, is logged once)
    let mut views_published = false;
    let mut deferred_reconfig = false;
    let mut encode_errors = 0usize;
    if !ipc.is_null() {
        push_user(ipc, user_gamma, debug_on);
    }
    let mut game: Option<GameRun> = None;
    // the run record (games.json): one (headset repeated share, host repeat share) sample per status tick (10 s) while a game runs
    let mut run_windows: Vec<(f64, f64, f64)> = Vec::new();
    let mut run_stats = RunStats::default();
    let mut run_client0 = (0u64, 0u64);
    let mut run_rep0 = (0u64, 0u64);
    // scripted input (--auto-input): index of the next event to fire and the release instant of a pressed one
    let mut auto_next = 0usize;
    let mut auto_release: Option<(Instant, usize)> = None;
    // the level changed during a run (the launcher, or the user): the segment played so far is recorded under the level it ran at (20 s or
    // more; the 2/3 segment of a Gears of War run was lost without this, 2026-10-17) and the record restarts here: a record belongs to one level
    let restart_segment = |game: &mut Option<GameRun>, pipeline: &Option<std::sync::Arc<pipeline::Pipeline>>, ipc: *mut std::ffi::c_void, windows: &mut Vec<(f64, f64, f64)>, client0: &mut (u64, u64), rep0: &mut (u64, u64), old_level: &str, args: &Args, stats: &mut RunStats, facts: serde_json::Value| {
        if let Some(g) = game.as_mut() {
            let (s, o) = fg_counts(pipeline);
            let seg_secs = g.seg_start.elapsed().as_secs_f64();
            if seg_secs > 20.0 {
                let (ds, d_o) = (s.wrapping_sub(g.seg_skips0), o.wrapping_sub(g.seg_outputs0));
                let skipped = if ds + d_o > 0 { ds as f64 / (ds + d_o) as f64 } else { 0.0 };
                let seg_frames = shared.frames_sent.load(Ordering::Relaxed) - g.seg_frames0;
                let seg_submitted = shim_submitted(ipc).wrapping_sub(g.seg_submitted0);
                let headset = shared.headset.lock().clone().map(|(_, n, _)| n).unwrap_or_default();
                let hz = pipeline.as_ref().map(|p| 1.0 / p.period().as_secs_f64()).unwrap_or(args.fps);
                games::record_run(args, origin, &g.exe, &headset, hz, old_level, seg_secs, seg_submitted as f64 / seg_secs, seg_frames as f64 / seg_secs, windows, skipped, stats, &gpu_info, facts, true);
            }
            g.seg_start = Instant::now();
            g.seg_frames0 = shared.frames_sent.load(Ordering::Relaxed);
            g.seg_submitted0 = shim_submitted(ipc);
            g.seg_skips0 = s;
            g.seg_outputs0 = o;
            windows.clear();
            stats.restart();
            *client0 = client_stats::client_frames_missed();
            *rep0 = fg_repeats(pipeline);
        }
    };
    let mut status_at = Instant::now();
    let (mut shim_log_level, mut shim_log_dropped) = (u32::MAX, 0u32);   // the host's log level as the shim last saw it, lines the shim lost so far
    let mut fg_perf = PerfLog::default();
    let mut bench: Option<bench_network::BenchState> = None;
    // the run record's `pipeline` block from the loop's state at that moment (recorded where a run segment ends: the level changes, the game ends)
    macro_rules! facts_now {
        () => {
            pipeline_facts(last_views.as_ref(), &args, ipc, eye_size, enc_size, &cur_cfg, fg_active, pipeline.as_ref().map(|p| p.fg_stats_json()), &nvenc_cfg, &run_stats.enc, &compose_ms)
        };
    }
    let (mut st_frames, mut st_bytes, mut st_submitted, mut st_lost) = (0usize, 0u64, 0u32, 0usize);
    loop {
        watchdog::main_beat(origin);
        if control::QUIT.load(Ordering::SeqCst) {
            logs::general("INFO", "stop requested (AirFrameXR.exe closed or sent quit)");
            break;
        }
        if !ipc.is_null() {
            pump_shim_log(ipc, &mut shim_log_level, &mut shim_log_dropped);
            // live settings from AirFrameXR.exe
            if control::COLOR_PENDING.swap(false, Ordering::SeqCst) {
                let c = [0, 1, 2, 3].map(|k| f32::from_bits(control::COLOR_REQ[k].load(Ordering::SeqCst)));
                unsafe { nvh::nvh_ipc_set_color(ipc, c[0], c[1], c[2], c[3]) };
                event(origin, "color", json!({ "brightness": c[0], "contrast": c[1], "saturation": c[2], "sharpening": c[3] }));
            }
            let g = control::GAMMA_REQ.swap(0, Ordering::SeqCst);
            let d = control::DEBUG_REQ.swap(-1, Ordering::SeqCst);
            if g != 0 || d >= 0 {
                if g != 0 {
                    user_gamma = f32::from_bits(g);
                }
                if d >= 0 && (d == 1) != debug_on {
                    debug_on = d == 1;
                    logs::set_debug(debug_on);
                    logs::general("INFO", &format!("debug logging {}", logs::debug_dir().map(|p| format!("on: {}", p.display())).unwrap_or_else(|| "off".into())));
                }
                push_user(ipc, user_gamma, debug_on);
                event(origin, "user_settings", json!({ "gamma": user_gamma, "debug": debug_on, "debug_dir": logs::debug_dir() }));
            }
            // frame generation on/off from AirFrameXR.exe: the generator is created or dropped on the running encoder (under the encoder lock, so
            // never while a frame is being encoded) and the shim's pacing follows at the next boundary; the setting is also what the next start reads
            let fgr = control::FRAME_GEN_REQ.swap(-1, Ordering::SeqCst);
            if fgr >= 0 {
                let want = fgr == 1;
                let old_level = if fg_active { args.fg_rate.unwrap_or(FgRate::Half).name() } else { "off" };
                args.frame_gen = Some(want);
                if let Some(p) = pipeline.as_ref() {
                    set_frame_gen_live(origin, p.as_ref(), &args, want, &mut fg_active, ipc, "frame_gen");
                }
                {
                    let facts = facts_now!();
                    restart_segment(&mut game, &pipeline, ipc, &mut run_windows, &mut run_client0, &mut run_rep0, old_level, &args, &mut run_stats, facts);
                }
            }
            // frame generation rate and the game fps lock from AirFrameXR.exe (live; the settings are read at start too)
            let rate = control::FG_RATE_REQ.swap(-1, Ordering::SeqCst);
            if rate >= 0 {
                let r = FgRate::from_index(rate);
                let old_level = if fg_active { args.fg_rate.unwrap_or(FgRate::Half).name() } else { "off" };
                args.fg_rate = Some(r);
                if let Some(p) = pipeline.as_ref() {
                    p.set_frame_gen_rate(r);
                }
                apply_fg_pacing(ipc, &args, fg_active);
                log_fg_config(origin, &args, fg_active, "frame_gen_rate");
                {
                    let facts = facts_now!();
                    restart_segment(&mut game, &pipeline, ipc, &mut run_windows, &mut run_client0, &mut run_rep0, old_level, &args, &mut run_stats, facts);
                }
            }
            let cap = control::FG_CAP_REQ.swap(-1, Ordering::SeqCst);
            if cap >= 0 {
                args.fg_cap_fps = Some(cap as f64);
                apply_fg_pacing(ipc, &args, fg_active);
                log_fg_config(origin, &args, fg_active, "frame_gen_cap");
            }
            // game start / end, for the general log and the GUI
            let alive = app_alive();
            let mut b = [0 as std::ffi::c_char; 256];
            unsafe { nvh::nvh_ipc_app_exe(ipc, b.as_mut_ptr(), b.len() as i32) };
            let exe = nvh::cstr(&b);
            let exe = if exe.is_empty() { "(unknown app)".to_string() } else { exe };
            // the desktop mirror holds the headset between games; a game that starts takes over while the session stays alive (the mirror leaves a moment later):
            // that ends the mirror's run and starts the game's, instead of the game being counted as the mirror
            let is_mirror = |e: &str| e.eq_ignore_ascii_case("mirrordesktop.exe");
            let displaced = alive && game.as_ref().map_or(false, |g| is_mirror(&g.exe)) && !is_mirror(&exe);
            if alive && game.is_none() {
                logs::general("INFO", &format!("game started: {exe}"));
                if !is_mirror(&exe) {
                    logs::game_start(&exe);   // the run's timeline lines go to logs/games/<exe>/<time>.log from here to the game's end
                } else {
                    logs::forget_run_log();   // the desktop mirror has no run log: its record must not point at the last game's
                }
                event(origin, "game_started", json!({ "exe": exe }));
                logs::clock_line(origin, "game_started");   // in the run's log too: its lines, the events and the CSVs on one timeline
                control::RECENTER_REQ.store(true, Ordering::SeqCst);   // the player's forward and position at game start are the game's forward and origin, on every headset, with or without the launcher
                run_windows.clear();
                run_stats = RunStats::default();
                if let Ok(mut g) = ENC_WINDOWS.lock() { g.clear(); }   // the run's encoder windows start with the game
                run_client0 = client_stats::client_frames_missed();
                run_rep0 = fg_repeats(&pipeline);
                let (skips0, outputs0) = fg_counts(&pipeline);
                let (frames0, submitted0, now) = (shared.frames_sent.load(Ordering::Relaxed), shim_submitted(ipc), Instant::now());
                game = Some(GameRun { exe, start: now, frames0, submitted0, skips0, outputs0, seg_start: now, seg_frames0: frames0, seg_submitted0: submitted0, seg_skips0: skips0, seg_outputs0: outputs0 });
            } else if (!alive || displaced) && game.is_some() {
                let g = game.take().unwrap();
                games::log_ended(origin, &g, &shared, &pipeline, ipc, false);
                let seg_secs = g.seg_start.elapsed().as_secs_f64();
                if seg_secs > 2.0 {
                    let (s0, o0) = fg_counts(&pipeline);
                    let (s, o) = (s0.wrapping_sub(g.seg_skips0), o0.wrapping_sub(g.seg_outputs0));
                    let skipped = if s + o > 0 { s as f64 / (s + o) as f64 } else { 0.0 };
                    let seg_frames = shared.frames_sent.load(Ordering::Relaxed) - g.seg_frames0;
                    let seg_submitted = shim_submitted(ipc).wrapping_sub(g.seg_submitted0);
                    let level = if fg_active { args.fg_rate.unwrap_or(FgRate::Half).name() } else { "off" };
                    let headset = shared.headset.lock().clone().map(|(_, n, _)| n).unwrap_or_default();
                    let hz = pipeline.as_ref().map(|p| 1.0 / p.period().as_secs_f64()).unwrap_or(args.fps);
                    let facts = facts_now!();
                    games::record_run(&args, origin, &g.exe, &headset, hz, level, seg_secs, seg_submitted as f64 / seg_secs, seg_frames as f64 / seg_secs, &run_windows, skipped, &run_stats, &gpu_info, facts, seg_secs > 20.0);
                }
            }
            if let Some(g) = &game {
                if let Some((until, side)) = auto_release {
                    if Instant::now() >= until {
                        unsafe { nvh::nvh_ipc_publish_input(ipc, side as i32, 0, 0, 0.0, 0.0, 0.0, 0.0) };
                        auto_release = None;
                    }
                }
                if auto_release.is_none() && auto_next < args.auto_input.len() && g.start.elapsed().as_secs_f64() >= args.auto_input[auto_next].0 {
                    let (t, side, mask, trigger) = args.auto_input[auto_next];
                    unsafe { nvh::nvh_ipc_publish_input(ipc, side as i32, mask, mask, trigger, 0.0, 0.0, 0.0) };
                    auto_release = Some((Instant::now() + Duration::from_millis(150), side));
                    event(origin, "auto_input", json!({ "t": t, "hand": side, "clicks": mask, "trigger": trigger }));
                    auto_next += 1;
                }
            }
        }
        if status_at.elapsed() >= Duration::from_secs(10) {
            // every 10 s for AirFrameXR.exe's status lines (the logs have the 2 s detail)
            let secs = status_at.elapsed().as_secs_f64();
            let (frames, bytes, submitted, lost) = (shared.frames_sent.load(Ordering::Relaxed), shared.bytes_sent.load(Ordering::Relaxed),
                shim_submitted(ipc), client_stats::packets_lost_total());
            let rendered = submitted.wrapping_sub(st_submitted) as usize;
            let streamed = frames - st_frames;
            let client_window = client_stats::take(1);
            let lost_delta = lost.saturating_sub(st_lost);
            event(origin, "status", json!({
                "connected": shared.client_connected.load(Ordering::SeqCst),
                "headset": shared.headset.lock().clone().map(|(h, n, ip)| json!({ "hostname": h, "name": n, "ip": ip })),
                "game": game.as_ref().map(|g| g.exe.clone()),
                "app_fps": rendered as f64 / secs, "stream_fps": streamed as f64 / secs,
                "frames_not_streamed": rendered.saturating_sub(streamed),
                "mbps": (bytes - st_bytes) as f64 * 8.0 / secs / 1e6,
                "packets_lost": lost.saturating_sub(st_lost),
                "client": client_window,
                "gamma": user_gamma, "debug": debug_on,
                "fg_on": fg_active, "fg_rate": args.fg_rate.unwrap_or(FgRate::Half).name(),
            }));
            (st_frames, st_bytes, st_submitted, st_lost) = (frames, bytes, submitted, lost);
            status_at = Instant::now();
            if let Some(g) = game.as_ref() {
                if let Some(w) = client_window.clone() { run_stats.net.push(w); }
                run_stats.lost += lost_delta as u64;
                if let Ok(mut g) = ENC_WINDOWS.lock() { run_stats.enc.extend(std::mem::take(&mut *g)); }
                if run_stats.meta.as_ref().map(|m| m.title.is_empty()).unwrap_or(true) { run_stats.meta = games::find_meta(&g.exe).or(run_stats.meta.take()); }
            }
            if game.is_some() {
                // one window of the run record: the headset's repeated display periods (its own statistics) and the host's repeats
                let (cf, cm) = client_stats::client_frames_missed();
                let (d_f, d_m) = (cf.saturating_sub(run_client0.0), cm.saturating_sub(run_client0.1));
                run_client0 = (cf, cm);
                let (rep, out) = fg_repeats(&pipeline);
                let (d_r, d_o) = (rep.saturating_sub(run_rep0.0), out.saturating_sub(run_rep0.1));
                run_rep0 = (rep, out);
                if d_f + d_m > 0 {
                    run_windows.push((d_m as f64 / (d_f + d_m) as f64, if d_o + d_r > 0 { d_r as f64 / (d_o + d_r) as f64 } else { 0.0 }, rendered as f64 / secs));
                }
            }
            if fg_active {
                if let Some(p) = pipeline.as_ref() {
                    fg_perf.log(origin, p, ipc, &args, rendered, streamed, secs);
                }
            }
        }
        if args.shim {
            // Connect: ALVR persisted the negotiated stream (openvr_config) before it reported ClientConnected, so the encoder is
            // checked against it right here, before any frame. Frames do NOT wait for the headset's ViewsConfig: the stock
            // visionOS client sends its views only after it has decoded a first frame (when it is already in its immersive
            // space), so waiting for them would deadlock. Views only feed the shim (FoV/IPD for the OpenXR app).
            let connect = shared.connect_pending.swap(false, Ordering::SeqCst);
            if connect {
                views_published = false;
                real_views_seen = false;
                if let Some(p) = pipeline.as_ref() {
                    p.on_connect();   // the headset's timestamps start over (before stream_ready lets frames out again)
                }
            }
            if connect || (deferred_reconfig && !app_alive()) {
                // Rebuild the encoder if the negotiated stream (resolution, refresh rate, foveation) differs from what it was built
                // from (a stale `openvr_config` cache). Not while an app runs: its swapchain/ring sizes are fixed; then it is
                // retried as soon as the app has exited.
                let want = session::read_stream_cfg(&layout.session());
                if want == cur_cfg {
                    deferred_reconfig = false;
                } else if app_alive() {
                    if !deferred_reconfig {
                        logs::general("WARN", "the headset negotiated a different stream while a game runs: the encoder is rebuilt when the game exits (restart the game)");
                        event(origin, "reconfigure_deferred", json!({ "running": format!("{cur_cfg:?}"), "negotiated": format!("{want:?}") }));
                    }
                    deferred_reconfig = true;
                } else {
                    let mut g = pipeline.as_ref().expect("pipeline").enc.lock();
                    unsafe { nvh::nvh_destroy(g.handle) };
                    let (w, h, session_fps) = configure_encoder(&layout.session(), args.split_encode, qp_on, args.encode_mask.as_ref(), args.mask_fill.unwrap_or(false), &host_keys);
                    eye_size = (w / 2, h);
                    if !args.fps_explicit {
                        args.fps = session_fps;
                    }
                    let (mut ew, mut eh) = (0i32, 0i32);
                    unsafe { nvh::nvh_encoded_size(&mut ew, &mut eh) };
                    let user = &mut *g.live as *mut LiveCtx as *mut std::ffi::c_void;
                    let mut err = [0 as std::ffi::c_char; 256];
                    g.handle = unsafe { nvh::nvh_create(ew, eh, args.noise, on_packet, on_params, user, err.as_mut_ptr(), 256) };
                    if g.handle.is_null() {
                        fatal(4, &format!("NVENC re-init failed: {}", nvh::cstr(&err)));
                    }
                    if let Some(duty) = args.gpu_keepalive {
                        unsafe { nvh::nvh_keepalive(g.handle, 1, duty) };
                    }
                    if args.frame_gen.unwrap_or(false) {
                        // a new encoder: the generator is created again for the new frame size
                        fg_active = enable_frame_gen(origin, g.handle, &args);
                        let p = pipeline.as_ref().expect("pipeline");
                        p.set_frame_gen(fg_active);
                        apply_fg_pacing(ipc, &args, fg_active);
                    }
                    nvenc_cfg = describe_encoder(origin, g.handle, &args.dump_qpmap);
                    system::save_gpu_info(&args.config_dir.join("airframexr_gpu.json"), &gpu_info, &nvenc_cfg);
                    logs::general("INFO", &format!("encoder rebuilt for the negotiated stream: {ew}x{eh} (was {}x{})", enc_size.0, enc_size.1));
                    event(origin, "reconfigured", json!({
                        "from": format!("{cur_cfg:?}"), "to": format!("{want:?}"),
                        "encoder": [ew, eh], "was": [enc_size.0, enc_size.1], "was_deferred": deferred_reconfig,
                    }));
                    enc_size = (ew, eh);
                    vsync_period_ns.store((1e9 / args.fps) as u64, Ordering::Relaxed);
                    NOMINAL_PERIOD_NS.store((1e9 / args.fps) as u64, Ordering::Relaxed);
                    FOLLOW_RATE.store(false, Ordering::Relaxed); // the grid is on the new stream's nominal period; the rate check follows again if the display is elsewhere
                    cur_cfg = want;
                    reconfigs += 1;
                    idx = 0;
                    deferred_reconfig = false;
                    views_published = false; // new eye size for the shim
                }
                if connect {
                    logs::general("INFO", &session::stream_summary(&layout.session(), enc_size));
                    logs::general("INFO", &format!("sent to the headset app: {}", fov::client_message(args.client_box, args.client_sharpen)));
                    shared.stream_ready.store(true, Ordering::SeqCst);
                }
            }
            if control::FOV_OVERRIDE_IGNORED.swap(false, Ordering::SeqCst) {
                // 1.4-foundation E4: the field of view is one contract per streamer start (the box, the stream size, the foveation and the mask are compiled then);
                // a live change made the next game disagree with them
                logs::general("INFO", "fov_override ignored: the field of view is set at the streamer start (restart the streamer to change it)");
                event(origin, "command_ignored", json!({ "command": "fov_override", "why": "compiled per streamer start" }));
            }
            let li = control::LAB_IDENTITY_REQ.swap(-1, Ordering::SeqCst);
            if li >= 0 && !ipc.is_null() {
                args.lab_identity = li as u32;
                unsafe { nvh::nvh_ipc_set_lab_identity(ipc, args.lab_identity) };
                logs::general("INFO", &format!("lab identity arm {} (docs/PLAN_UNIVERSAL_OPENXR.md Phase B)", args.lab_identity));
                event(origin, "lab_identity", json!({ "arm": args.lab_identity, "why": "lab_identity" }));
            }
            let mf = control::MASK_FILL_REQ.swap(-1, Ordering::SeqCst);
            if mf >= 0 {
                args.mask_fill = Some(mf == 1);
                let on = mf == 1 && args.encode_mask.is_some();
                unsafe { nvh::nvh_set(c"mask_fill".as_ptr(), on as i64) };
                logs::general("INFO", &format!("mask fill {}{}", if on { "on" } else { "off" }, if mf == 1 && !on { " (no mask in force)" } else { "" }));
                event(origin, "mask_fill", json!({ "on": on }));
            }
            let cs = control::CLIENT_SHARPEN_REQ.swap(-1, Ordering::SeqCst);
            if cs >= 0 && (cs == 1) != args.client_sharpen {
                args.client_sharpen = cs == 1;
                alvr_server_core::set_headset_view_message(Some(fov::client_message(args.client_box, args.client_sharpen)));
                logs::general("INFO", &format!("headset sharpening {} (sent to the client)", if args.client_sharpen { "on" } else { "off" }));
            }
            if let Some(v) = shared.pending_views.lock().take() {
                let stand_in = fov::is_placeholder_views(&v.1);
                if stand_in && (args.client_box.is_some() || last_views.is_some_and(|k| !fov::is_placeholder_views(&k.1))) {
                    // the app's stand-in views (Apple's raw frustum, both eyes at one point) never replace the box sent to the app or the headset's last
                    // real views: a game starting now would keep their render size and no stereo for its whole run (field 2026-11-20, SWGR)
                    if placeholders_ignored == 0 {
                        logs::general("INFO", "the headset app's stand-in views are not used (they come before its real ones): a game that starts now gets the box sent to the app, or the headset's last real views");
                    }
                    placeholders_ignored += 1;
                } else {
                    real_views_seen |= !stand_in;
                    last_views = Some(v);
                    if !stand_in {
                        save_views(&views_path, &v);   // only real views are kept for the next start
                    }
                    views_published = false;
                }
            }
            if !views_published && shared.stream_ready.load(Ordering::SeqCst) {
                // the shim presents the device to an OpenXR app only once it has the FoV: this connection's views, or the ones
                // the same headset sent last time (they arrive again right after the first decoded frame). 1.4: with a box sent to
                // the headset app, that box until the app's real views arrive (a 1.4 app declares exactly the box)
                let views = match (args.client_box, real_views_seen) {
                    (Some(b), false) => Some(fov::box_views(b, last_views.as_ref())),
                    _ => last_views,
                };
                if let Some((fov8, off6)) = views {
                    let fov_scale = effective_fov_scale(&args, &fov8);
                    let fov_quality = if fov_scale.iter().any(|v| *v < 1.0) { args.fov_quality } else { 0.0 };   // nothing to choose without a restriction
                    if (fov_scale, fov_quality) != logged_fov {
                        log_fov_restriction(origin, &fov_scale, fov_quality, if args.fov_override.is_some() { "override" } else { "none" });
                        logged_fov = (fov_scale, fov_quality);
                    }
                    unsafe {
                        nvh::nvh_ipc_config(ipc, pipeline.as_ref().map(|p| p.enc.lock().handle).unwrap_or(enc_handle), args.fps, eye_size.0, eye_size.1, fov8.as_ptr(), off6.as_ptr(), 10, session::read_encoding_gamma(&layout.session()), fov_scale.as_ptr(), fov_quality);
                        nvh::nvh_ipc_set_connected(ipc, 1); // after the config: the shim waits for this flag
                    }
                    views_published = true;
                }
            }
        }
        let connected = shared.client_connected.load(Ordering::SeqCst);
        if let Some(p) = &pipeline {
            p.active.store(connected && shared.stream_ready.load(Ordering::SeqCst), Ordering::Relaxed);
        }
        if connected && connected_at.is_none() {
            connected_at = Some(Instant::now());
        }
        if !args.daemon {
            if !connected && connected_at.is_none() && origin.elapsed().as_secs_f64() > args.connect_timeout {
                break;
            }
            if let Some(t) = connected_at {
                if t.elapsed().as_secs_f64() > args.seconds {
                    break;
                }
            }
        }
        #[cfg(feature = "simrig")]
        if simrig::finished() {
            break;
        }
        if let Some(n) = args.exit_after_frames {
            if shared.frames_sent.load(Ordering::Relaxed) >= n {
                break;
            }
        }

        if args.shim {
            // Display clock + frame intake. The shim (inside the OpenXR app) waits on our vsync and posts composed
            // side-by-side frames; each one is encoded as soon as it arrives.
            // App vibration (ovr_SetControllerVibration) -> ALVR haptic pulses for the headset's controllers.
            for side in 0..2usize {
                let (mut seq, mut freq, mut amp) = (0u32, 0f32, 0f32);
                unsafe { nvh::nvh_ipc_poll_haptic(ipc, side as i32, &mut seq, &mut freq, &mut amp) };
                let st = &mut haptic_state[side];
                if seq != st.seq {
                    st.seq = seq;
                    st.last_change = Instant::now();
                    st.freq = freq;
                    st.amp = amp;
                }
                let active = st.amp > 0.0 && st.last_change.elapsed() < Duration::from_millis(150);
                if active && connected && st.last_send.elapsed() >= Duration::from_millis(30) {
                    st.last_send = Instant::now();
                    haptics_sent += 1;
                    ctx.send_haptics(Haptics {
                        device_id: if side == 0 { *HAND_LEFT_ID } else { *HAND_RIGHT_ID },
                        duration: Duration::from_millis(40),
                        frequency: if st.freq > 1.0 { st.freq } else if st.freq > 0.0 { st.freq * 320.0 } else { 160.0 }, // VDXR passes Hz; OVR docs say 0..1
                        amplitude: st.amp,
                    });
                }
            }
            if !connected || !shared.stream_ready.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            // The pipeline threads do intake / pick / encode / send; this loop keeps the bookkeeping and the statistics.
            let p = pipeline.as_ref().expect("pipeline");
            if let Some(msg) = p.failed.lock().clone() {
                eprintln!("encode failed: {msg}");   // (the encoder thread logged it as an ERROR)
                break;
            }
            let d = p.drain();
            encode_ms.extend(d.encode_ms);
            compose_ms.extend(d.compose_ms);
            ffr_ms.extend(d.ffr_ms);
            intake_ms.extend(d.intake_ms);
            frame_rows.extend(d.frame_rows);
            sent_ts.extend(d.sent_ts);
            green_frames = p.green_frames.load(Ordering::Relaxed) as usize;
            green_active = p.green_frames.load(Ordering::Relaxed) > 0 && !app_alive();
            idr_restarts_honoured = p.idr_restarts.load(Ordering::Relaxed) as usize;
            encode_errors = p.encode_errors.load(Ordering::Relaxed) as usize;
            dropped_no_ts = p.frames_before_first_tracking.load(Ordering::Relaxed) as usize;
            if stats_win.due() {
                // once per window, not per pass of this loop: the counters' JSON is built here, and the encoder lock (held by the encoder thread
                // for a whole encode) is taken here
                let slices = { let g = p.enc.lock(); (g.live.slice_samples, g.live.slices) };
                let shim_stats = {
                    let (mut m, mut a, mut b) = (0u32, 0u32, 0u32);
                    unsafe { nvh::nvh_ipc_shim_stats(ipc, &mut m, &mut a, &mut b) };
                    (m, a, b)
                };
                stats_win.tick(origin, &encode_ms, shared.bytes_sent.load(Ordering::Relaxed), Some(slices), Some(shim_stats), &intake_ms, &ffr_ms, Some(p.stats_json()));
            }
            if args.daemon {
                // a streamer left running for days: keep the per-frame histories bounded
                stats_win.first_idx = stats_win.first_idx.saturating_sub(bound_history(&mut encode_ms));
                bound_history(&mut compose_ms);
                bound_history(&mut ffr_ms);
                bound_history(&mut frame_rows);
                bound_history(&mut sent_ts);
                bound_history(&mut intake_ms);
            }
            thread::sleep(Duration::from_millis(2));
            continue;
        }

        next += period;
        thread::sleep(next.saturating_duration_since(Instant::now()));
        if !connected {
            continue;
        }
        if let (Some(steps), Some(l)) = (&args.bench_network, live.as_mut()) {
            if bench_network::step(&mut bench, steps, l, &shared, origin, args.fps, args.bench_step_s) {
                break;
            }
        }
        // Like ALVR's own driver, keep sending even before tracking arrives (this also opens the return path
        // through firewalls that only admit UDP replies to flows the server started). Until the first real
        // tracking packet, stamp frames with time since connect.
        let ts = match *shared.latest_sample_ts.lock() {
            Some(ts) => ts,
            None => {
                dropped_no_ts += 1;
                connected_at.map(|t| t.elapsed()).unwrap_or_default()
            }
        };
        if shared.restart_from_idr.load(Ordering::SeqCst) && last_idr_restart.elapsed() >= min_idr_interval {
            shared.restart_from_idr.store(false, Ordering::SeqCst);
            shared.connection_idr_sent.store(true, Ordering::SeqCst);
            last_idr_restart = Instant::now();
            idr_restarts_honoured += 1;
            idx = 0;
        }
        if let Some(l) = live.as_mut() {
            // idx was reset to 0 by an honoured IDR request (or first frame after connect)
            let force_idr = idx == 0;
            let frame_no = shared.frames_sent.load(Ordering::Relaxed);
            idx += 1;
            l.packet_bytes = 0;
            l.packet_idr = false;
            let mut err = [0 as std::ffi::c_char; 256];
            let ms = unsafe { nvh::nvh_encode(enc_handle, frame_no as u32, ts.as_nanos() as u64, force_idr as i32, err.as_mut_ptr(), 256) };
            if ms < 0.0 {
                eprintln!("encode failed: {}", nvh::cstr(&err));
                logs::general("ERROR", &format!("encode failed: {}", nvh::cstr(&err)));
                break;
            }
            encode_ms.push(ms);
            stats_win.tick(origin, &encode_ms, shared.bytes_sent.load(Ordering::Relaxed) + l.packet_bytes as u64, Some((l.slice_samples, l.slices)), None, &[], &[], None);
            frame_rows.push(format!("{frame_no},{},{},{},{ms:.2}", ts.as_nanos(), l.packet_bytes, l.packet_idr as u8));
            sent_ts.push(ts.as_nanos() as u64);
            shared.frames_sent.fetch_add(1, Ordering::Relaxed);
            shared.bytes_sent.fetch_add(l.packet_bytes as u64, Ordering::Relaxed);
            continue;
        }
        let au = &aus[idx % aus.len()];
        idx += 1;
        let (config, frame) = split_config(&au.data);
        if let Some(c) = config {
            ctx.set_video_config_nals(c.to_vec(), CodecType::Hevc);
            shared.config_sent.fetch_add(1, Ordering::Relaxed);
        }
        ctx.send_video_nal(ts, frame.to_vec(), au.is_idr);
        ctx.report_composed(ts, Duration::from_millis(1));
        ctx.report_present(ts, Duration::from_millis(1));
        sent_ts.push(ts.as_nanos() as u64);
        shared.frames_sent.fetch_add(1, Ordering::Relaxed);
        shared.bytes_sent.fetch_add(frame.len() as u64, Ordering::Relaxed);
    }

    watchdog::main_stopped();
    if let Some(g) = game.take() {
        // the host stops while a game still runs (AirFrameXR.exe closed mid-game): its summary still belongs in the log
        games::log_ended(origin, &g, &shared, &pipeline, ipc, true);
    }
    let frames = shared.frames_sent.load(Ordering::Relaxed);
    let connected = connected_at.is_some();
    let distinct_ts = {
        let mut v = sent_ts.clone();
        v.dedup();
        v.len()
    };
    vsync_stop.store(true, Ordering::Relaxed);
    discovery_stop.store(true, Ordering::Relaxed);
    let vsync_intervals = vsync_thread.map(|t| t.join().unwrap_or_default()).unwrap_or_default();
    let mut pipeline_report = json!(null);
    if let Some(p) = pipeline.take() {
        p.stop();
        pipeline_report = p.stats_json();
        let d = p.drain();
        encode_ms.extend(d.encode_ms);
        frame_rows.extend(d.frame_rows);
        sent_ts.extend(d.sent_ts);
        match Arc::try_unwrap(p) {
            Ok(p) => {
                let e = p.enc.into_inner();
                enc_handle = e.handle;
                live = Some(e.live);
            }
            Err(p) => {
                enc_handle = p.enc.lock().handle; // threads are joined: nobody else uses it any more
                std::mem::forget(p);
            }
        }
    }
    let vsync_intervals_json = interval_stats(&vsync_intervals, 1000.0 / args.fps);
    let encoder_json = if args.live {
        let mut v = encode_ms.clone();
        sort_f64(&mut v);
        json!({
            "width": enc_size.0, "height": enc_size.1,
            "shim_compose_ms_avg": compose_ms.iter().sum::<f64>() / compose_ms.len().max(1) as f64,
            "ffr_gpu_ms_avg": ffr_ms.iter().sum::<f64>() / ffr_ms.len().max(1) as f64,
            "nvenc_engines": unsafe { nvh::nvh_encoder_engines(enc_handle) },
            "split_encode_mode": args.split_encode,
            "slices_per_frame": live.as_ref().map(|l| l.slices as f64 / l.slice_samples.max(1) as f64),
            "callback_ms_avg": live.as_ref().map(|l| l.cb_ns as f64 / 1e6 / l.packets.max(1) as f64),
            "params_ms_avg": live.as_ref().map(|l| l.params_ns as f64 / 1e6 / encode_ms.len().max(1) as f64),
            "encode_ms": {
                "n": v.len(),
                "avg": v.iter().sum::<f64>() / v.len().max(1) as f64,
                "p50": pct_floor(&v, 0.5),
                "p95": pct_floor(&v, 0.95),
                "max": v.last().copied().unwrap_or(0.0),
            },
        })
    } else {
        json!(null)
    };
    let pass = connected && frames >= args.min_frames;
    let report = json!({
        "pass": pass,
        "connected": connected,
        "frames_sent": frames,
        "bytes_sent": shared.bytes_sent.load(Ordering::Relaxed),
        "distinct_timestamps_sent": distinct_ts,
        "config_nal_sends": shared.config_sent.load(Ordering::Relaxed),
        "idr_requests": shared.idr_requests.load(Ordering::Relaxed),
        "idr_requests_ignored": shared.idr_requests_ignored.load(Ordering::Relaxed),
        "packet_pacing": json!({ "window_ms": packet_pace_ms, "frames_paced": alvr_server_core::video_frames_paced() }),
        "idr_restarts_honoured": idr_restarts_honoured,
        "tracking_events": shared.tracking_events.load(Ordering::Relaxed),
        "frames_before_first_tracking": dropped_no_ts,
        "source_access_units": aus.len(),
        "source_idr": idr_count,
        "fps_target": args.fps,
        "refresh_hz": args.fps,
        "live": args.live,
        "haptics_sent": haptics_sent,
        "green_frames_sent": green_frames,
        "green_active_at_exit": green_active,
        "reconfigurations": reconfigs,
        "reconfigure_still_deferred": deferred_reconfig,
        "encode_errors": encode_errors,
        "audio": json!({ "config": audio_cfg, "device_events": shared.audio_device_events.load(Ordering::Relaxed) }),
        "shim": if ipc.is_null() { json!(null) } else {
            let (mut m, mut a, mut b) = (0u32, 0u32, 0u32);
            unsafe { nvh::nvh_ipc_shim_stats(ipc, &mut m, &mut a, &mut b) };
            json!({ "submit_mode": if m == 1 { "async" } else { "sync" }, "ts_matched": a, "ts_fallback": b })
        },
        "nvenc_config": nvenc_cfg,
        "qp_map": qp_on,
        "pacing": json!({ "vsync_ticks": clock::VSYNC_TICKS.load(Ordering::Relaxed), "vsync_interval_ms": vsync_intervals_json, "frame_intake_ms": interval_stats(&intake_ms, 1000.0 / args.fps) }),
        "encoder": encoder_json,
        "pipeline": pipeline_report,
    });
    if let Some(p) = &args.frames_csv {
        fs::write(p, format!("frame,ts_ns,bytes,idr,encode_ms\n{}", frame_rows.join("\n"))).ok();
    }
    if !ipc.is_null() {
        unsafe { nvh::nvh_ipc_set_connected(ipc, 0) };
    }
    if !enc_handle.is_null() {
        unsafe { nvh::nvh_destroy(enc_handle) };
    }
    // The shim's IPC block is closed last, once nothing can use it any more. Its users: this thread, the clock thread and the pipeline's
    // threads (joined above), and the event thread, which publishes the head and hand poses for every tracking sample: stopped and joined
    // here. (Until the refactor the block was closed while that thread still ran: it held the context, so the context's drop below never
    // ended it, and a pose published after the close wrote through a dangling pointer.)
    events_stop.store(true, Ordering::Relaxed);
    events_thread.join().ok();
    shared.client_connected.store(false, Ordering::SeqCst);   // the host is stopping: the watchdog expects no tracking and no frame from here on
    drop(live);
    if let Some(p) = &args.report {
        if let Err(e) = fs::write(p, serde_json::to_string_pretty(&report).unwrap()) {
            eprintln!("\ncannot write report {}: {e}", p.display());
            logs::general("ERROR", &format!("cannot write report {}: {e}", p.display()));
        }
    }
    flush_events();
    println!("{}", json!({ "event": "report", "data": report }));
    logs::flush();   // everything so far is on disk before ALVR's threads are stopped (the streamer window kills a host that takes more than 6 s to quit)
    // Dropping ServerCoreContext stops and joins ALVR's threads (the connection is closed, ALVR un-mutes the PC speakers, the session is saved
    // with the stream settings for the next start). With the event thread gone this is the last reference, so the drop really runs here (it
    // never did while that thread held one). Bounded: ALVR's threads poll their stop flags (0.5 to 1 s); a thread that does not stop must not
    // keep the host from exiting.
    let alvr_stop = Instant::now();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    thread::Builder::new().name("alvr-stop".into()).spawn(move || {
        drop(ctx);
        let _ = done_tx.send(());
    }).ok();
    match done_rx.recv_timeout(Duration::from_secs(4)) {
        Ok(()) => logs::log_line(logs::Level::Verbose, "host", format!("ALVR's threads stopped in {:.0} ms", alvr_stop.elapsed().as_secs_f64() * 1000.0)),
        Err(_) => logs::general("WARN", "ALVR's threads did not stop within 4 s: exiting without them"),
    }
    #[cfg(feature = "simrig")]
    let ipc_in_use = simrig::active();   // the rig's synthetic headset thread publishes until the process ends: the block is left to the OS
    #[cfg(not(feature = "simrig"))]
    let ipc_in_use = false;
    if !ipc.is_null() && !ipc_in_use {
        unsafe { nvh::nvh_ipc_close(ipc) };
    }
    logs::general("INFO", &format!("host stop ({} frames streamed{})", frames, if encode_errors > 0 { format!(", {encode_errors} encode errors") } else { String::new() }));
    logs::flush();   // the writer thread owns the files: wait until the last lines are on disk
    exit_now(if !connected { 2 } else if pass { 0 } else { 1 });
}
