//! Headless mock ALVR client for the harness: no window, no real decoder.
//!
//! Behaves like a headset as far as the ALVR protocol goes (discovery, stream config, scripted head pose,
//! frame/compositor/submit statistics), and writes the received video bitstream to a file. A JSON report and
//! the exit code say whether it worked.
//!
//! Exit codes: 0 = pass, 1 = streaming ran but fewer than --min-frames arrived, 2 = never connected,
//! 3 = bad arguments.
use alvr_client_core::{ClientCapabilities, ClientCoreContext, ClientCoreEvent};
use alvr_common::{
    glam::{Quat, UVec2, Vec3},
    parking_lot::Mutex,
    DeviceMotion, Fov, Pose, RelaxedAtomic, ViewParams, HAND_LEFT_ID, HAND_RIGHT_ID, HEAD_ID, LEFT_SQUEEZE_VALUE_ID, LEFT_TRIGGER_VALUE_ID,
    LEFT_THUMBSTICK_X_ID, LEFT_THUMBSTICK_Y_ID, LEFT_X_CLICK_ID, QUEST_CONTROLLER_PROFILE_ID, RIGHT_A_CLICK_ID,
    RIGHT_B_CLICK_ID, RIGHT_SQUEEZE_VALUE_ID, RIGHT_TRIGGER_VALUE_ID, LEFT_DPAD_UP_CLICK_ID, LEFT_DPAD_DOWN_CLICK_ID, LEFT_DPAD_LEFT_CLICK_ID,
    LEFT_DPAD_RIGHT_CLICK_ID, LEFT_VIEW_CLICK_ID, LEFT_BUMPER_CLICK_ID, RIGHT_BUMPER_CLICK_ID,
};
use alvr_packets::{ButtonEntry, ButtonValue, FaceData};
use serde_json::json;
use std::{
    collections::VecDeque,
    collections::HashMap,
    fs::File,
    io::Write,
    sync::{Arc, Weak},
    thread,
    time::{Duration, Instant},
};

struct Args {
    out: Option<String>,
    report: Option<String>,
    frames_csv: Option<String>,
    seconds: f64,
    connect_timeout: f64,
    min_frames: usize,
    exit_after_frames: Option<usize>,
    yaw_amp: f32,
    yaw_hz: f32,
    height: f32,
    refresh: f32,
    /// the display's real rate when it differs from the refresh rate the host asked for (visionOS ran 100 Hz against a 90 Hz hint)
    display_hz: Option<f32>,
    res: UVec2,
    prefer_10bit: bool,
    /// lab (2026-12-15): declare AV1 decoding (`--av1`): server_core negotiates AV1 when the session prefers it (the streamer's AV1 path end to end)
    av1: bool,
    foveated: bool,
    decode_ms: u64,
    controllers: bool,
    controllers_csv: Option<String>,
    views_after_first_frame: bool,
    /// the headset's real views no earlier than this long after streaming starts (2.0.5 lab: a game that starts before them, e2e_views_own_box)
    views_delay_ms: u64,
    encoding_gamma: f32,
    /// Vision Pro display emulation: a display tick at `refresh` Hz with the visionOS client's frame rule (poll the decoded
    /// queue up to poll_ms, re-present the last frame otherwise, queue capped at queue_max), tracking once per tick with the
    /// next presentation time as timestamp, ALVR client statistics reported from the emulated display (not at arrival)
    display_sim: bool,
    poll_ms: f64,
    queue_max: usize,
    display_csv: Option<String>,
    /// head motion profile: yaw (sine, default) | still | turn (constant yaw rate) | nod (pitch sine)
    motion: String,
    /// orientation noise added to every sample (millidegrees, uniform), models tracking jitter
    noise_mdeg: f32,
    /// > 0: every other tracking sample is held and sent together with the next one (Wi-Fi bunching)
    bunch: bool,
    /// "p:ms": each tracking sample is delayed by `ms` with probability p (FIFO: later samples queue behind it), plus 0-2 ms of
    /// jitter: the headset's uplink arriving late and bunched (measured on the real headset: gaps p95 13-16 ms, max 40)
    track_late: String,
    /// latency model (all 0 = the old ideal client): network transit before the decoder sees a frame (mean + Gaussian sd, clamped at 0, and with
    /// probability p an extra spike, "p:ms"; FIFO, so a late frame holds the ones behind it), decode time = decode_ms mean + Gaussian sd,
    /// and the draw (CPU + GPU, mean + Gaussian sd) between the pick and the submission: a frame whose draw ends after the presentation tick is lost to the compositor
    /// (the tick repeats the previous picture). Values from the field logs: network 0.6-4 ms, decode 5.4-8.9 ms.
    /// "t:hz": the emulated display changes its rate to hz t seconds after the stream started (the system switching 100 -> 90 Hz)
    display_switch: String,
    net_ms: f64,
    net_sd_ms: f64,
    net_spike: String,
    decode_sd_ms: f64,
    draw_ms: f64,
    draw_sd_ms: f64,
    /// "start:dur[:frame][,start:dur[:frame]...]" (seconds after the stream started): the tracking uplink goes silent for `dur` seconds (stability
    /// harness). With `:frame` tracking only resumes once a new frame has arrived after the silence (the visionOS client sends views and tracking
    /// only while it is being fed frames: a host that waits for a pose before sending anything then never gets one)
    track_blackout: String,
    /// the tracking uplink starts (and views are sent) only once a frame has arrived since the stream (re)started, like the visionOS client
    /// after a reconnect (gears 2026-10-20: 0 samples for 10 s while the host skipped every boundary for want of one)
    track_after_frame: bool,
    /// how many frames "a frame has arrived" means for --track-after-frame and the `:frame` blackouts (default 1; a keepalive frame every few seconds is not a stream)
    track_frames_needed: usize,
    /// timestamp jitter (ns, sd) on the tracking samples' target timestamps, quantised to 1/24 us like the real client's
    ts_jitter_ns: f64,
    /// every tracking sample sent: target timestamp, yaw, send time
    poses_csv: Option<String>,
    /// replay a recorded head trace (host head_samples.csv: t,ts_ns,qx..qw,px..pz): the real poses, timestamps and uplink timing
    replay: Option<String>,
    /// the Vision Pro's real view geometry (eye offsets +-31 mm, asymmetric FoV) instead of zero offsets and a symmetric 1 rad FoV
    real_views: bool,
    /// the box the headset declares per edge (outer, inner, upper, lower tangents; the right eye mirrored), e.g. the calibrated Vision Pro window: `--views-tan 0.96,0.71,0.69,0.61`
    views_tan: Option<[f32; 4]>,
    /// replay waits for this file to exist (a hold pose is sent meanwhile): lets the harness start the game first
    replay_start_file: Option<String>,
    /// finish (and write the reports) when this file appears
    stop_file: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        out: None,
        report: None,
        frames_csv: None,
        seconds: 20.0,
        connect_timeout: 60.0,
        min_frames: 0,
        exit_after_frames: None,
        yaw_amp: 0.5,
        yaw_hz: 0.25,
        height: 1.5,
        refresh: 90.0,
        display_hz: None,
        // Vision Pro defaults (what the visionOS client advertises): 3552x3200 per eye, 90 Hz, 10-bit, foveated encoding
        res: UVec2::new(3552, 3200),
        prefer_10bit: true,
        av1: false,
        foveated: true,
        decode_ms: 2,
        controllers: false,
        controllers_csv: None,
        views_after_first_frame: false,
        views_delay_ms: 0,
        display_sim: false,
        poll_ms: 5.0,
        queue_max: 2,
        display_csv: None,
        motion: "yaw".into(),
        noise_mdeg: 0.0,
        bunch: false,
        track_late: String::new(),
        display_switch: String::new(),
        net_ms: 0.0,
        net_sd_ms: 0.0,
        net_spike: String::new(),
        decode_sd_ms: 0.0,
        draw_ms: 0.0,
        draw_sd_ms: 0.0,
        track_blackout: String::new(),
        track_after_frame: false,
        track_frames_needed: 1,
        ts_jitter_ns: 0.0,
        poses_csv: None,
        replay: None,
        real_views: false,
        views_tan: None,
        replay_start_file: None,
        stop_file: None,
        encoding_gamma: 1.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().ok_or(format!("missing value for {k}"));
        match k.as_str() {
            "--out" => a.out = Some(v()?),
            "--report" => a.report = Some(v()?),
            "--frames-csv" => a.frames_csv = Some(v()?),
            "--seconds" => a.seconds = v()?.parse().map_err(|e| format!("{e}"))?,
            "--connect-timeout" => a.connect_timeout = v()?.parse().map_err(|e| format!("{e}"))?,
            "--min-frames" => a.min_frames = v()?.parse().map_err(|e| format!("{e}"))?,
            "--exit-after-frames" => a.exit_after_frames = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--yaw-amp" => a.yaw_amp = v()?.parse().map_err(|e| format!("{e}"))?,
            "--yaw-hz" => a.yaw_hz = v()?.parse().map_err(|e| format!("{e}"))?,
            "--height" => a.height = v()?.parse().map_err(|e| format!("{e}"))?,
            "--display-hz" => a.display_hz = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--refresh" => a.refresh = v()?.parse().map_err(|e| format!("{e}"))?,
            "--decode-ms" => a.decode_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--res" => {
                let s = v()?;
                let (w, h) = s.split_once('x').ok_or("--res WxH")?;
                a.res = UVec2::new(w.parse().map_err(|e| format!("{e}"))?, h.parse().map_err(|e| format!("{e}"))?);
            }
            "--controllers" => a.controllers = true,
            // like the stock visionOS client once it is in its immersive space: ViewsConfig only after the first decoded frame
            "--views-after-first-frame" => a.views_after_first_frame = true,
            // and no earlier than this many ms after streaming starts: a game that starts before the headset's views (the host's saved views stand in)
            "--views-delay-ms" => a.views_delay_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            // the visionOS client asks for 1.5 (ALVR uses it unless the session sets server_overrides_encoding_gamma)
            "--encoding-gamma" => a.encoding_gamma = v()?.parse().map_err(|e| format!("{e}"))?,
            "--controllers-csv" => a.controllers_csv = Some(v()?),
            "--display-sim" => a.display_sim = true,
            "--poll-ms" => a.poll_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--queue-max" => a.queue_max = v()?.parse().map_err(|e| format!("{e}"))?,
            "--display-csv" => a.display_csv = Some(v()?),
            "--motion" => a.motion = v()?,
            "--noise-mdeg" => a.noise_mdeg = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bunch" => a.bunch = true,
            "--track-late" => a.track_late = v()?,
            "--display-switch" => a.display_switch = v()?,
            "--net-ms" => a.net_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--net-sd-ms" => a.net_sd_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--net-spike" => a.net_spike = v()?,
            "--decode-sd-ms" => a.decode_sd_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--draw-ms" => a.draw_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--draw-sd-ms" => a.draw_sd_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--track-blackout" => a.track_blackout = v()?,
            "--track-after-frame" => a.track_after_frame = true,
            "--track-frames-needed" => a.track_frames_needed = v()?.parse().map_err(|e| format!("{e}"))?,
            "--ts-jitter-ns" => a.ts_jitter_ns = v()?.parse().map_err(|e| format!("{e}"))?,
            "--stop-file" => a.stop_file = Some(v()?),
            "--replay-start-file" => a.replay_start_file = Some(v()?),
            "--real-views" => a.real_views = true,
            "--views-tan" => {
                let p: Vec<f32> = v()?.split(',').map(|x| x.trim().parse::<f32>().map_err(|e| format!("{e}"))).collect::<Result<_, _>>()?;
                if p.len() != 4 || p.iter().any(|x| !(*x > 0.0)) {
                    return Err("--views-tan outer,inner,upper,lower (positive tangents)".into());
                }
                a.views_tan = Some([p[0], p[1], p[2], p[3]]);
            }
            "--replay" => a.replay = Some(v()?),
            "--poses-csv" => a.poses_csv = Some(v()?),
            "--no-10bit" => a.prefer_10bit = false,
            "--av1" => a.av1 = true,
            "--no-foveation" => a.foveated = false,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

struct FrameRec {
    ts_ns: u128,
    arrival_ns: u128,
    len: usize,
    yaw: Option<f32>,
    /// the sent yaw of the nearest sample within 3 us (the client's own lookup would need an exact timestamp)
    yaw_near: Option<f32>,
    decoded_ns: u128,
    queue_dropped: bool,
}

/// A decoded frame waiting for the emulated display.
struct Queued {
    ts: Duration,
    decoded_at: Instant,
}

/// One emulated display tick.
struct DisplayRec {
    tick_ns: u128,
    shown_ts_ns: u128,
    repeat: bool,
    dwell_ms: f64,
    queue_len: usize,
}

#[derive(Default)]
struct Shared {
    sent_yaw: std::collections::BTreeMap<u128, f32>,
    sent_log: Vec<(u128, f32, u128, [f32; 7], u128)>,
    queue: VecDeque<Queued>,
    dropped: usize,
    display: Vec<DisplayRec>,
    poses_sent: usize,
    frames: Vec<FrameRec>,
    bytes: usize,
    decoder_config_bytes: usize,
    controller_log: Vec<String>,
    haptics: Vec<(f64, u64, u64, f32, f32)>, // t_ms, device, duration_ms, frequency, amplitude
    views_sent_at_ms: Option<f64>,
    /// the headset view V the host sent (`{"airframexr":1,"view":{"left":[o,i,u,d],"right":[...]}}`, the picture-edges design, archived in docs/permanent_record/1.4_research_line.md, section 8): per eye outer, inner, upper, lower tangents
    headset_view: Option<[[f32; 4]; 2]>,
}

/// The views the client declares: its panel's, cut to the host's headset view V per eye and edge (min of the two tangents); the panel's when no message came.
fn declared_views(vps: [ViewParams; 2], v: Option<[[f32; 4]; 2]>) -> [ViewParams; 2] {
    let Some(v) = v else { return vps };
    let mut out = vps;
    for e in 0..2 {
        let f = &vps[e].fov;
        let (tl, tr, tu, td) = ((-f.left).tan(), f.right.tan(), f.up.tan(), (-f.down).tan());
        let (outer, inner) = (v[e][0], v[e][1]);   // V per eye: outer (away from the nose), inner, upper, lower
        let (vl, vr) = if e == 0 { (outer, inner) } else { (inner, outer) };
        out[e].fov = Fov { left: -tl.min(vl).atan(), right: tr.min(vr).atan(), up: tu.min(v[e][2]).atan(), down: -td.min(v[e][3]).atan() };
    }
    out
}

fn event(origin: Instant, name: &str, extra: serde_json::Value) {
    println!("{}", json!({ "t_ms": origin.elapsed().as_secs_f64() * 1000.0, "event": name, "data": extra }));
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn stats(mut v: Vec<f64>) -> serde_json::Value {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    json!({ "n": v.len(), "p50": pct(&v, 0.5), "p95": pct(&v, 0.95), "max": v.last().copied().unwrap_or(0.0) })
}

/// The received stream as a file the harness decodes (--out). HEVC: Annex B at the path given, the decoder config first. AV1 (2.0.3): IVF at the
/// path with the extension .ivf (the harness's stream_file finds it), from the first temporal unit that carries a sequence header: a decoder
/// starts there, and ffmpeg's raw-OBU reader stops at frames it cannot place (the 5090's AV1 run, 2026-12-15).
struct StreamDump {
    file: File,
    ivf: bool,
    started: bool,
    frames: u64,
}

impl StreamDump {
    fn open(path: &str, codec: alvr_session::CodecType, config: &[u8]) -> std::io::Result<Self> {
        let ivf = codec == alvr_session::CodecType::AV1;
        let mut file = File::create(if ivf { std::path::Path::new(path).with_extension("ivf") } else { path.into() })?;
        if ivf {
            // the IVF file header (32 bytes): the size fields 0 (the sequence header gives it), the frame count 0 (unknown; readers go by the data)
            let mut h = b"DKIF".to_vec();
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&32u16.to_le_bytes());
            h.extend_from_slice(b"AV01");
            h.extend_from_slice(&[0u8; 4]);   // width, height
            h.extend_from_slice(&90u32.to_le_bytes());   // timebase denominator, numerator: one tick per frame
            h.extend_from_slice(&1u32.to_le_bytes());
            h.extend_from_slice(&[0u8; 8]);   // frame count, unused
            file.write_all(&h)?;
        } else {
            file.write_all(config)?;
        }
        Ok(Self { file, ivf, started: !ivf, frames: 0 })
    }

    fn frame(&mut self, data: &[u8]) {
        if !self.ivf {
            self.file.write_all(data).ok();
            return;
        }
        if !self.started {
            self.started = av1_has_sequence_header(data);
            if !self.started {
                return;
            }
        }
        let mut h = (data.len() as u32).to_le_bytes().to_vec();
        h.extend_from_slice(&self.frames.to_le_bytes());
        self.file.write_all(&h).ok();
        self.file.write_all(data).ok();
        self.frames += 1;
    }
}

/// Whether an AV1 temporal unit (low-overhead OBUs, each with its size field) carries a sequence header (OBU type 1).
fn av1_has_sequence_header(tu: &[u8]) -> bool {
    let mut i = 0;
    while i < tu.len() {
        let h = tu[i];
        if (h >> 3) & 0x0f == 1 {
            return true;
        }
        if (h >> 1) & 1 == 0 {
            return false;   // no size field: cannot walk on
        }
        let mut j = i + 1 + ((h >> 2) & 1) as usize;
        let (mut size, mut shift) = (0usize, 0);
        loop {
            let Some(&b) = tu.get(j) else { return false };
            size |= ((b & 0x7f) as usize) << shift;
            j += 1;
            shift += 7;
            if b & 0x80 == 0 || shift > 56 {
                break;
            }
        }
        i = j + size;
    }
    false
}

fn main() {
    env_logger::init();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(3);
        }
    };
    let origin = Instant::now();

    let capabilities = ClientCapabilities {
        default_view_resolution: args.res,
        refresh_rates: vec![args.refresh],
        foveated_encoding: args.foveated,
        encoder_high_profile: true,
        encoder_10_bits: true,
        encoder_av1: args.av1,
        prefer_10bit: args.prefer_10bit,
        prefer_full_range: true,
        preferred_encoding_gamma: args.encoding_gamma,
        prefer_hdr: false,
    };
    let ctx = Arc::new(ClientCoreContext::new(capabilities));
    ctx.resume();

    let shared = Arc::new(Mutex::new(Shared::default()));
    let streaming = Arc::new(RelaxedAtomic::new(false));
    let mut tracking_thread = None;
    let mut config_json = serde_json::Value::Null;
    let mut codec = String::from("none");
    let mut connected_at: Option<f64> = None;
    let mut stream_started = false;
    let mut got_decoder_config = false; // ALVR: all DecoderConfig events after the first are ignored until reconnection
    // --out: the received stream, opened when the codec is known (StreamDump)
    let mut out_file: Option<Arc<Mutex<StreamDump>>> = None;

    let deadline_connect = Duration::from_secs_f64(args.connect_timeout);
    let mut stream_started_at = origin;
    loop {
        while let Some(ev) = ctx.poll_event() {
            match ev {
                ClientCoreEvent::UpdateHudMessage(m) => event(origin, "hud", json!(m)),
                ClientCoreEvent::StreamingStarted(cfg) => {
                    stream_started = true;
                    got_decoder_config = false;
                    stream_started_at = Instant::now();
                    connected_at = Some(origin.elapsed().as_secs_f64());
                    config_json = serde_json::to_value(&cfg.negotiated_config).unwrap_or_default();
                    event(origin, "streaming_started", config_json.clone());
                    streaming.set(true);
                    let fps = args.display_hz.unwrap_or(cfg.negotiated_config.refresh_rate_hint);
                    let (c, s, sh) = (Arc::clone(&ctx), Arc::clone(&streaming), Arc::clone(&shared));
                    let (amp, hz, h) = (args.yaw_amp, args.yaw_hz, args.height);
                    let controllers = args.controllers;
                    let late_views = args.views_after_first_frame;
                    VIEWS_DELAY_MS.store(args.views_delay_ms, std::sync::atomic::Ordering::Relaxed);
                    let motion = Motion { profile: args.motion.clone(), amp, hz, height: h, noise_mdeg: args.noise_mdeg };
                    if args.display_sim {
                        let (poll, bunch) = (args.poll_ms, args.bunch);
                        let replay_samples: Arc<Vec<ReplaySample>> = Arc::new(args.replay.as_deref().map(load_replay).unwrap_or_default());
                        let (replay_gate_arg, real_views_arg, views_tan_arg) = (args.replay_start_file.clone(), args.real_views, args.views_tan);
                        let late: (f64, f64) = args.track_late.split_once(':').map(|(p, m)| (p.parse().unwrap_or(0.0), m.parse().unwrap_or(0.0))).unwrap_or((0.0, 0.0));
                        let blackouts = parse_blackouts(&args.track_blackout);
                        let after_frame = args.track_after_frame;
                        let need = args.track_frames_needed.max(1);
                        let draw = (args.draw_ms, args.draw_sd_ms);
                        let dswitch: Option<(f64, f64)> = args.display_switch.split_once(':').and_then(|(t, h)| Some((t.parse().ok()?, h.parse().ok()?)));
                        tracking_thread = Some(thread::spawn(move || display(c, s, sh, origin, fps, motion, poll, bunch, late, args.ts_jitter_ns, replay_samples, replay_gate_arg, real_views_arg, views_tan_arg, late_views, blackouts, after_frame, need, draw, dswitch)));
                    } else {
                        let views_tan_arg = args.views_tan;
                        tracking_thread = Some(thread::spawn(move || tracking(c, s, sh, origin, fps, motion, controllers, late_views, views_tan_arg)));
                    }
                }
                ClientCoreEvent::StreamingStopped => {
                    event(origin, "streaming_stopped", json!(null));
                    streaming.set(false);
                    if let Some(t) = tracking_thread.take() {
                        t.join().ok();
                    }
                }
                ClientCoreEvent::DecoderConfig { .. } if got_decoder_config => {}
                ClientCoreEvent::DecoderConfig { codec: c, config_nal } => {
                    got_decoder_config = true;
                    codec = format!("{c:?}");
                    shared.lock().decoder_config_bytes = config_nal.len();
                    event(origin, "decoder_config", json!({ "codec": codec, "config_nal_bytes": config_nal.len() }));
                    if let Some(p) = &args.out {
                        out_file = Some(Arc::new(Mutex::new(StreamDump::open(p, c, &config_nal).expect("create --out"))));
                    }
                    let weak: Weak<ClientCoreContext> = Arc::downgrade(&ctx);
                    let (sh, of, decode_ms) = (Arc::clone(&shared), out_file.clone(), args.decode_ms);
                    let (display_sim, queue_max) = (args.display_sim, args.queue_max);
                    let (net_ms, net_sd_ms, decode_sd_ms) = (args.net_ms, args.net_sd_ms, args.decode_sd_ms);
                    let net_spike: (f64, f64) = args.net_spike.split_once(':').map(|(p, m)| (p.parse().unwrap_or(0.0), m.parse().unwrap_or(0.0))).unwrap_or((0.0, 0.0));
                    ctx.set_decoder_input_callback(Box::new(move |ts, data| {
                        // network transit: the callback runs on the receive thread, so a delayed frame holds the ones behind it (bunching)
                        let mut net = gauss_ms(net_ms, net_sd_ms);
                        if net_spike.0 > 0.0 && model_rand() < net_spike.0 {
                            net += net_spike.1;
                        }
                        if net > 0.0 {
                            thread::sleep(Duration::from_secs_f64(net / 1000.0));
                        }
                        let arrival = origin.elapsed();
                        if let Some(f) = &of {
                            f.lock().frame(data);
                        }
                        {
                            let mut s = sh.lock();
                            let t = ts.as_nanos();
                            let yaw = s.sent_yaw.get(&t).copied();
                            let yaw_near = s.sent_yaw.range(t.saturating_sub(3000)..=t + 3000).next().map(|(_, y)| *y);
                            s.frames.push(FrameRec { ts_ns: t, arrival_ns: arrival.as_nanos(), len: data.len(), yaw, yaw_near, decoded_ns: 0, queue_dropped: false });
                            s.bytes += data.len();
                        }
                        if let Some(c) = weak.upgrade() {
                            thread::sleep(Duration::from_secs_f64(gauss_ms(decode_ms as f64, decode_sd_ms) / 1000.0));
                            c.report_frame_decoded(ts);
                            {
                                let mut s = sh.lock();
                                let t = ts.as_nanos();
                                if let Some(f) = s.frames.iter_mut().rev().take(16).find(|f| f.ts_ns == t && f.decoded_ns == 0) {
                                    f.decoded_ns = origin.elapsed().as_nanos();
                                }
                            }
                            if display_sim {
                                // like the visionOS client: decoded frames queue for the display thread, oldest dropped past the cap
                                let mut s = sh.lock();
                                s.queue.push_back(Queued { ts, decoded_at: Instant::now() });
                                while s.queue.len() > queue_max {
                                    if let Some(d) = s.queue.pop_front() {
                                        let t = d.ts.as_nanos();
                                        if let Some(f) = s.frames.iter_mut().rev().take(32).find(|f| f.ts_ns == t && !f.queue_dropped) {
                                            f.queue_dropped = true;
                                        }
                                    }
                                    s.dropped += 1;
                                }
                            } else {
                                c.report_compositor_start(ts);
                                c.report_submit(ts, Duration::from_millis(1));
                            }
                        }
                        true
                    }));
                }
                ClientCoreEvent::Haptics { device_id, duration, frequency, amplitude } => {
                    shared.lock().haptics.push((origin.elapsed().as_secs_f64() * 1000.0, device_id, duration.as_millis() as u64, frequency, amplitude));
                    event(origin, "haptics", json!({ "device": device_id, "ms": duration.as_millis() as u64, "freq": frequency, "amp": amplitude }))
                }
                ClientCoreEvent::RealTimeConfig(_) => event(origin, "realtime_config", json!(null)),
                ClientCoreEvent::ReservedMessage(text) => {
                    // the host's headset view message (the client declares min(panel, V) per eye, like our visionOS client)
                    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                    let eye = |k: &str| -> Option<[f32; 4]> { let a = v["view"][k].as_array()?; Some([a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32, a.get(2)?.as_f64()? as f32, a.get(3)?.as_f64()? as f32]) };
                    let view = eye("left").map(|l| [l, eye("right").unwrap_or(l)]);
                    event(origin, "reserved_message", json!({ "text": text, "view": view }));
                    if v["airframexr"] == 1 { shared.lock().headset_view = view; }
                }
            }
        }

        let nframes = shared.lock().frames.len();
        if !stream_started && origin.elapsed() > deadline_connect {
            break;
        }
        if stream_started {
            if stream_started_at.elapsed().as_secs_f64() > args.seconds || args.stop_file.as_deref().map_or(false, |f| std::path::Path::new(f).exists()) {
                break;
            }
            if let Some(n) = args.exit_after_frames {
                if nframes >= n {
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(5));
    }

    // ALVR's own running average of tracking-sent -> frame-displayed (what it uses for head prediction)
    let pipeline_latency_ms = ctx.get_total_prediction_offset().as_secs_f64() * 1000.0;
    streaming.set(false);
    if let Some(t) = tracking_thread.take() {
        t.join().ok();
    }
    ctx.pause();
    if out_file.take().is_none() {
        if let Some(p) = &args.out {
            File::create(p).ok();   // no stream: an empty file, as before
        }
    }

    let s = shared.lock();
    let n = s.frames.len();
    let span = match (s.frames.first(), s.frames.last()) {
        (Some(a), Some(b)) if n > 1 => (b.arrival_ns - a.arrival_ns) as f64 / 1e9,
        _ => 0.0,
    };
    let inter: Vec<f64> = s.frames.windows(2).map(|w| (w[1].arrival_ns - w[0].arrival_ns) as f64 / 1e6).collect();
    let lat: Vec<f64> = s.frames.iter().map(|f| (f.arrival_ns as f64 - f.ts_ns as f64) / 1e6).collect();
    let monotonic = s.frames.windows(2).all(|w| w[1].ts_ns >= w[0].ts_ns);
    let dup = s.frames.windows(2).filter(|w| w[1].ts_ns == w[0].ts_ns).count();
    let matched = s.frames.iter().filter(|f| f.yaw_near.is_some()).count();
    let matched_exact = s.frames.iter().filter(|f| f.yaw.is_some()).count();
    let pass = stream_started && n >= args.min_frames && (args.min_frames == 0 || matched == n);
    let report = json!({
        "pass": pass,
        "connected": stream_started,
        "connected_at_s": connected_at,
        "codec": codec,
        "negotiated_config": config_json,
        "decoder_config_nal_bytes": s.decoder_config_bytes,
        "frames": n,
        "bytes": s.bytes,
        "span_s": span,
        "fps_measured": if span > 0.0 { (n as f64 - 1.0) / span } else { 0.0 },
        "mbps_measured": if span > 0.0 { s.bytes as f64 * 8.0 / span / 1e6 } else { 0.0 },
        "interarrival_ms": stats(inter),
        "arrival_minus_timestamp_ms": stats(lat),
        "timestamps_monotonic": monotonic,
        "duplicate_timestamps": dup,
        "frames_with_matching_sent_pose": matched,
        "frames_with_exact_sent_pose": matched_exact,
        "poses_sent": s.poses_sent,
        "total_pipeline_latency_ms": pipeline_latency_ms,
        "views_after_first_frame": args.views_after_first_frame,
        "views_delay_ms": args.views_delay_ms,
        "display": if args.display_sim { display_report(&s, 1000.0 / args.display_hz.unwrap_or(args.refresh) as f64) } else { serde_json::Value::Null },
        "views_sent_at_ms": s.views_sent_at_ms,
        "haptics": {
            "count": s.haptics.len(),
            "max_amplitude": s.haptics.iter().map(|h| h.4).fold(0.0f32, f32::max),
            "devices": s.haptics.iter().map(|h| h.1).collect::<std::collections::BTreeSet<_>>(),
            "first": s.haptics.iter().take(12).map(|h| json!({ "t_ms": h.0, "device": h.1, "duration_ms": h.2, "frequency": h.3, "amplitude": h.4 })).collect::<Vec<_>>(),
        },
    });
    if let Some(p) = &args.controllers_csv {
        let mut f = File::create(p).expect("create --controllers-csv");
        writeln!(f, "ts_ns,trigger_r,squeeze_l,a_r,stick_lx,stick_ly,x_l,rx,ry,rz,lx,ly,lz,squeeze_r,b_r,wall_ns").ok();
        for l in &s.controller_log {
            writeln!(f, "{l}").ok();
        }
    }
    if let Some(p) = &args.report {
        std::fs::write(p, serde_json::to_string_pretty(&report).unwrap()).ok();
    }
    if let Some(p) = &args.display_csv {
        let mut f = File::create(p).expect("create --display-csv");
        writeln!(f, "tick_ns,shown_ts_ns,repeat,dwell_ms,queue_len").ok();
        for r in &s.display {
            writeln!(f, "{},{},{},{:.3},{}", r.tick_ns, r.shown_ts_ns, r.repeat as u8, r.dwell_ms, r.queue_len).ok();
        }
    }
    if let Some(p) = &args.frames_csv {
        let mut f = File::create(p).expect("create --frames-csv");
        writeln!(f, "ts_ns,arrival_ns,len,yaw,yaw_near,decoded_ns,queue_dropped").ok();
        for r in &s.frames {
            writeln!(f, "{},{},{},{},{},{},{}", r.ts_ns, r.arrival_ns, r.len, r.yaw.map(|y| y.to_string()).unwrap_or_default(),
                r.yaw_near.map(|y| y.to_string()).unwrap_or_default(), r.decoded_ns, r.queue_dropped as u8).ok();
        }
    }
    if let Some(p) = &args.poses_csv {
        let mut f = File::create(p).expect("create --poses-csv");
        writeln!(f, "target_ts_ns,yaw,send_ns,qx,qy,qz,qw,px,py,pz,wall_ns").ok();
        for (t, y, sn, p, wall) in &s.sent_log {
            writeln!(f, "{t},{y},{sn},{},{},{},{},{},{},{},{wall}", p[0], p[1], p[2], p[3], p[4], p[5], p[6]).ok();
        }
    }
    println!("{}", json!({ "event": "report", "data": report }));
    std::process::exit(if !stream_started { 2 } else if pass { 0 } else { 1 });
}

#[derive(Clone)]
struct Motion {
    profile: String,
    amp: f32,
    hz: f32,
    height: f32,
    noise_mdeg: f32,
}

impl Motion {
    /// Head pose at time `t` (seconds): the yaw the harness compares with what the app saw, and the full orientation.
    fn pose(&self, t: f32, seed: u64) -> (f32, Quat) {
        use std::f32::consts::TAU;
        let (yaw, pitch) = match self.profile.as_str() {
            "still" => (0.0, 0.0),
            "turn" => ((self.amp * t) % TAU, 0.0), // constant yaw rate amp rad/s (a slow look-around)
            "nod" => (0.0, self.amp * (TAU * self.hz * t).sin()),
            _ => (self.amp * (TAU * self.hz * t).sin(), 0.0),
        };
        let mut q = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
        if self.noise_mdeg > 0.0 {
            // deterministic uniform noise (xorshift) so runs are reproducible
            let mut x = seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xD1B54A32D192ED03;
            let mut r = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0 };
            let n = self.noise_mdeg.to_radians() / 1000.0;
            q = Quat::from_euler(alvr_common::glam::EulerRot::YXZ, r() * n, r() * n, r() * n) * q;
        }
        (yaw, q.normalize())
    }
}

/// One recorded head sample (a row of the host's head_samples.csv): when it arrived (seconds from the first), its timestamp and pose.
#[derive(Clone)]
struct ReplaySample {
    at: f64,
    ts: Duration,
    q: Quat,
    p: Vec3,
}

fn load_replay(path: &str) -> Vec<ReplaySample> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("--replay {path}: {e}"));
    let mut out: Vec<ReplaySample> = vec![];
    let mut t0 = None;
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        if f.len() < 9 {
            continue;
        }
        let (Ok(t), Ok(ts)) = (f[0].parse::<f64>(), f[1].parse::<u64>()) else { continue };
        let v: Vec<f32> = f[2..9].iter().map(|x| x.parse().unwrap_or(0.0)).collect();
        let base = *t0.get_or_insert(t);
        out.push(ReplaySample { at: t - base, ts: Duration::from_nanos(ts), q: Quat::from_xyzw(v[0], v[1], v[2], v[3]).normalize(), p: Vec3::new(v[4], v[5], v[6]) });
    }
    out
}

/// Sends every replay sample that is due (their original arrival times, relative to the first one). With a start file, nothing is replayed
/// until it exists: the first pose is held (timestamps running 10 ms apart, well before the trace's own) so the headset stays alive.
fn replay_flush(rs: &[ReplaySample], idx: &mut usize, start: &mut Instant, started: &mut bool, hold_k: &mut u64, gate: &Option<String>, ctx: &ClientCoreContext, shared: &Mutex<Shared>, origin: Instant) {
    let face = || FaceData { eye_gazes: [None, None], fb_face_expression: None, htc_eye_expression: None, htc_lip_expression: None };
    if !*started {
        match gate {
            Some(g) if !std::path::Path::new(g).exists() => {
                // hold: one sample per 10 ms of wall time
                let due = (start.elapsed().as_secs_f64() / 0.010) as u64;
                while *hold_k < due {
                    let r = &rs[0];
                    let m = DeviceMotion { pose: Pose { orientation: r.q, position: r.p }, linear_velocity: Vec3::ZERO, angular_velocity: Vec3::ZERO };
                    let ts = r.ts.saturating_sub(Duration::from_secs(3600)) + Duration::from_millis(10 * *hold_k);
                    ctx.send_tracking(ts, vec![(*HEAD_ID, m)], [None, None], face());
                    *hold_k += 1;
                }
                return;
            }
            _ => {
                *started = true;
                *start = Instant::now();
            }
        }
    }
    let now = start.elapsed().as_secs_f64();
    while *idx < rs.len() && rs[*idx].at <= now {
        let r = &rs[*idx];
        let m = DeviceMotion { pose: Pose { orientation: r.q, position: r.p }, linear_velocity: Vec3::ZERO, angular_velocity: Vec3::ZERO };
        let yaw = (2.0 * (r.q.w * r.q.y + r.q.x * r.q.z)).atan2(1.0 - 2.0 * (r.q.y * r.q.y + r.q.x * r.q.x));
        {
            let mut s = shared.lock();
            s.sent_yaw.insert(r.ts.as_nanos(), yaw);
            s.poses_sent += 1;
            s.sent_log.push((r.ts.as_nanos(), yaw, origin.elapsed().as_nanos(), p7(&m), wall_ns()));
        }
        ctx.send_tracking(r.ts, vec![(*HEAD_ID, m)], [None, None], face());
        *idx += 1;
    }
}

/// unix time in ns (to line the mock's sends up with logs of other processes on the same machine)
fn wall_ns() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// orientation (x y z w) and position of a motion, for the pose logs
fn p7(m: &DeviceMotion) -> [f32; 7] {
    let q = m.pose.orientation;
    let p = m.pose.position;
    [q.x, q.y, q.z, q.w, p.x, p.y, p.z]
}

fn head_motion(m: &Motion, ts: Duration, seed: u64) -> (f32, DeviceMotion) {
    let (_nominal_yaw, q) = m.pose(ts.as_secs_f32(), seed);
    // the yaw of the pose actually sent (noise included), so the harness compares against what the client really had
    let yaw = (2.0 * (q.w * q.y + q.x * q.z)).atan2(1.0 - 2.0 * (q.y * q.y + q.x * q.x));
    (yaw, DeviceMotion { pose: Pose { orientation: q, position: Vec3::new(0.0, m.height, 0.0) }, linear_velocity: Vec3::ZERO, angular_velocity: Vec3::ZERO })
}

/// Vision Pro display emulation (see Args::display_sim). One thread: at every display tick it sends the tracking sample for
/// the next presentation (what the visionOS client does once per display frame) and picks the frame to show with the client's
/// rule (poll the decoded queue up to poll_ms, else re-present the last frame), reporting ALVR's client statistics from that.
#[allow(clippy::too_many_arguments)]
/// xorshift in [0,1) shared by the latency model (not for anything that needs quality)
fn model_rand() -> f64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static S: AtomicU64 = AtomicU64::new(0x2545F4914F6CDD1D);
    let mut x = S.load(Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    S.store(x, Ordering::Relaxed);
    (x >> 11) as f64 / 9007199254740992.0
}

/// a latency in ms: mean + Gaussian(sd), never negative (Box-Muller on the shared xorshift)
fn gauss_ms(mean: f64, sd: f64) -> f64 {
    if sd <= 0.0 {
        return mean.max(0.0);
    }
    let (u1, u2) = (model_rand().max(1e-12), model_rand());
    (mean + sd * (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()).max(0.0)
}

/// --views-delay-ms, for the tracking threads
static VIEWS_DELAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn display(
    ctx: Arc<ClientCoreContext>,
    streaming: Arc<RelaxedAtomic>,
    shared: Arc<Mutex<Shared>>,
    origin: Instant,
    fps: f32,
    motion: Motion,
    poll_ms: f64,
    bunch: bool,
    late: (f64, f64),
    ts_jitter: f64,
    replay: Arc<Vec<ReplaySample>>,
    replay_gate: Option<String>,
    real_views: bool,
    views_tan: Option<[f32; 4]>,
    late_views: bool,
    blackouts: Vec<Blackout>,
    after_frame: bool,
    need: usize,
    draw: (f64, f64),
    dswitch: Option<(f64, f64)>,
) {
    let started_at = Instant::now();
    let frames0 = shared.lock().frames.len(); // frames of earlier stream sessions of this process do not count
    let mut dark: Option<(usize, usize, Instant)> = None; // (blackout index, frames at its start, when it started)
    let mut done = vec![false; blackouts.len()];
    let mut period = Duration::from_secs_f64(1.0 / fps as f64);
    let mut switched = false;
    let vp = ViewParams { pose: Pose::default(), fov: Fov { left: -1.0, right: 1.0, up: 1.0, down: -1.0 } };
    // what the Vision Pro client reports (host_events views_config of a real session): +-31.06 mm, asymmetric FoV (tangents l r u d)
    let mk = |x: f32, t: [f32; 4]| ViewParams {
        pose: Pose { orientation: Quat::IDENTITY, position: Vec3::new(x, 0.0, 0.0) },
        fov: Fov { left: -t[0].atan(), right: t[1].atan(), up: t[2].atan(), down: -t[3].atan() },
    };
    let vps: [ViewParams; 2] = if let Some(t) = views_tan {
        // a headset that declares a given box per eye (outer, inner, upper, lower; the right eye mirrored): the AirFrameXR client declaring the calibrated window
        [mk(-0.031057563, [t[0], t[1], t[2], t[3]]), mk(0.031057563, [t[1], t[0], t[2], t[3]])]
    } else if real_views {
        [mk(-0.031057563, [1.7873597, 1.0204625, 1.2193560, 1.0204629]), mk(0.031057563, [1.0250684, 1.8000171, 1.2255949, 1.0250684])]
    } else {
        [vp, vp]
    };
    let mut views_sent = false;
    let views_from = Instant::now() + Duration::from_millis(VIEWS_DELAY_MS.load(std::sync::atomic::Ordering::Relaxed));   // --views-delay-ms
    let mut rstart = Instant::now();
    let mut ridx = 0usize;
    let mut rstarted = replay_gate.is_none();
    let mut rhold = 0u64;
    let mut tick = Instant::now();
    let mut tick_idx = 0u64;
    let mut last_shown: Option<Duration> = None;
    let mut held: Option<(Duration, DeviceMotion, f32)> = None;
    // tracking samples waiting for their (late) send time, FIFO
    let mut outq: std::collections::VecDeque<(Instant, Duration, DeviceMotion, f32)> = std::collections::VecDeque::new();
    let mut rng: u64 = 0x9E3779B97F4A7C15;
    let mut next_f = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f64 / 9007199254740992.0
    };
    let face = || FaceData { eye_gazes: [None, None], fb_face_expression: None, htc_eye_expression: None, htc_lip_expression: None };
    while streaming.value() {
        // the stability harness's silences: the whole tracking path (views stay sent) stops, queued samples are lost like a stalled uplink's
        {
            let t = started_at.elapsed().as_secs_f64();
            let frames_now = shared.lock().frames.len();
            if let Some((i, f0, t0)) = dark {
                let b = &blackouts[i];
                let over = t >= b.start + b.dur && (!b.until_frame || frames_now >= f0 + need);
                if over {
                    event(origin, "tracking_resumed", json!({ "blackout": i, "silent_s": t0.elapsed().as_secs_f64(), "frames_during": frames_now - f0 }));
                    dark = None;
                    done[i] = true;
                }
            } else if let Some(i) = (0..blackouts.len()).find(|&i| !done[i] && t >= blackouts[i].start) {
                event(origin, "tracking_blackout", json!({ "blackout": i, "dur_s": blackouts[i].dur, "until_frame": blackouts[i].until_frame }));
                dark = Some((i, frames_now, Instant::now()));
            }
        }
        if dark.is_some() {
            outq.clear();
            held = None;
        }
        // tracking for the frame that will be presented at the next tick
        let fed = shared.lock().frames.len() >= frames0 + need;
        if !views_sent && (!(late_views || after_frame) || fed) && Instant::now() >= views_from {
            ctx.send_view_params(declared_views(vps, shared.lock().headset_view));
            views_sent = true;
            shared.lock().views_sent_at_ms = Some(origin.elapsed().as_secs_f64() * 1000.0);
        }
        if replay.is_empty() && dark.is_none() && (!after_frame || fed) {
            let nominal = tick.duration_since(origin) + period;
            let (yaw, m) = head_motion(&motion, nominal, tick_idx);
            // the real client's target timestamps jitter by a few tens of ns around the regular grid (quantised to 1/24 us)
            let target = if ts_jitter > 0.0 {
                let g = (next_f() + next_f() + next_f() + next_f() - 2.0) * 1.7320508; // ~N(0,1)
                let q = ((g * ts_jitter) / 41.6667).round() * 41.6667;
                Duration::from_nanos((nominal.as_nanos() as i64 + q as i64).max(0) as u64)
            } else {
                nominal
            };
            {
                let mut s = shared.lock();
                s.sent_yaw.insert(target.as_nanos(), yaw);
                s.poses_sent += 1;
            }
            if bunch && tick_idx % 2 == 1 {
                held = Some((target, m, yaw)); // sent with the next sample: two packets back to back, then a gap
            } else {
                if let Some((hts, hm, hy)) = held.take() {
                    shared.lock().sent_log.push((hts.as_nanos(), hy, origin.elapsed().as_nanos(), p7(&hm), wall_ns()));
                    ctx.send_tracking(hts, vec![(*HEAD_ID, hm)], [None, None], face());
                }
                if late.0 > 0.0 {
                    let extra = next_f() * 2.0 + if next_f() < late.0 { late.1 } else { 0.0 };
                    let mut due = Instant::now() + Duration::from_secs_f64(extra / 1000.0);
                    if let Some(last) = outq.back() {
                        due = due.max(last.0); // FIFO: a late sample holds the ones behind it
                    }
                    outq.push_back((due, target, m, yaw));
                } else {
                    shared.lock().sent_log.push((target.as_nanos(), yaw, origin.elapsed().as_nanos(), p7(&m), wall_ns()));
                    ctx.send_tracking(target, vec![(*HEAD_ID, m)], [None, None], face());
                }
            }

        }
        // the frame for this tick: poll the decoded queue up to poll_ms
        let deadline = tick + Duration::from_secs_f64(poll_ms / 1000.0);
        let mut picked: Option<Queued> = None;
        loop {
            {
                let mut s = shared.lock();
                if let Some(q) = s.queue.pop_front() {
                    picked = Some(q);
                    break;
                }
            }
            if !replay.is_empty() {
                replay_flush(&replay, &mut ridx, &mut rstart, &mut rstarted, &mut rhold, &replay_gate, &ctx, &shared, origin);
            }
            while outq.front().map_or(false, |f| f.0 <= Instant::now()) {
                let (_, t, mm, yy) = outq.pop_front().unwrap();
                shared.lock().sent_log.push((t.as_nanos(), yy, origin.elapsed().as_nanos(), p7(&mm), wall_ns()));
                ctx.send_tracking(t, vec![(*HEAD_ID, mm)], [None, None], face());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_micros(200));
        }
        let now = Instant::now();
        let queue_len = shared.lock().queue.len();
        match picked {
            Some(q) => {
                let dwell = now.duration_since(q.decoded_at);
                let modelled_draw = draw.0 > 0.0 || draw.1 > 0.0;
                // draw model: CPU + GPU work between the pick and the submission; the compositor presents at tick + period
                let (late_draw, submit_dwell) = if modelled_draw {
                    let d = Duration::from_secs_f64(gauss_ms(draw.0, draw.1) / 1000.0);
                    ctx.report_compositor_start(q.ts);
                    thread::sleep(d);
                    let present = tick + period;
                    let after = Instant::now();
                    (after > present, present.saturating_duration_since(after))
                } else {
                    (false, dwell)
                };
                if late_draw {
                    // submitted after the presentation: the compositor shows the previous picture again, this frame is lost
                    shared.lock().display.push(DisplayRec { tick_ns: now.duration_since(origin).as_nanos(), shown_ts_ns: last_shown.map(|t| t.as_nanos()).unwrap_or(0), repeat: true, dwell_ms: 0.0, queue_len });
                } else {
                    if !modelled_draw {
                        ctx.report_compositor_start(q.ts);
                    }
                    ctx.report_submit(q.ts, submit_dwell);
                    last_shown = Some(q.ts);
                    shared.lock().display.push(DisplayRec { tick_ns: now.duration_since(origin).as_nanos(), shown_ts_ns: q.ts.as_nanos(), repeat: false, dwell_ms: dwell.as_secs_f64() * 1000.0, queue_len });
                }
            }
            None => {
                shared.lock().display.push(DisplayRec { tick_ns: now.duration_since(origin).as_nanos(), shown_ts_ns: last_shown.map(|t| t.as_nanos()).unwrap_or(0), repeat: true, dwell_ms: 0.0, queue_len });
            }
        }
        if let Some((at, hz)) = dswitch {
            if !switched && started_at.elapsed().as_secs_f64() >= at {
                switched = true;
                period = Duration::from_secs_f64(1.0 / hz);
                event(origin, "display_rate_switch", json!({ "at_s": at, "hz": hz }));
            }
        }
        tick += period;
        tick_idx += 1;
        while Instant::now() < tick {
            if !replay.is_empty() {
                replay_flush(&replay, &mut ridx, &mut rstart, &mut rstarted, &mut rhold, &replay_gate, &ctx, &shared, origin);
            }
            while outq.front().map_or(false, |f| f.0 <= Instant::now()) {
                let (_, t, mm, yy) = outq.pop_front().unwrap();
                shared.lock().sent_log.push((t.as_nanos(), yy, origin.elapsed().as_nanos(), p7(&mm), wall_ns()));
                ctx.send_tracking(t, vec![(*HEAD_ID, mm)], [None, None], face());
            }
            thread::sleep(Duration::from_micros(200).min(tick.saturating_duration_since(Instant::now())));
        }
    }
}

struct Blackout {
    start: f64,
    dur: f64,
    until_frame: bool,
}

/// "start:dur[:frame],..." -> silences of the tracking uplink (see Args::track_blackout)
fn parse_blackouts(spec: &str) -> Vec<Blackout> {
    let mut v: Vec<Blackout> = spec.split(',').filter_map(|p| {
        let f: Vec<&str> = p.trim().split(':').collect();
        if f.len() < 2 {
            return None;
        }
        Some(Blackout { start: f[0].parse().ok()?, dur: f[1].parse().ok()?, until_frame: f.get(2) == Some(&"frame") })
    }).collect();
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    v
}

/// Repeats / skips / dwell of the emulated display: the headset-side numbers that separate a smooth stream from a juddering one.
fn display_report(s: &Shared, period_ms: f64) -> serde_json::Value {
    let d = &s.display;
    let warm = d.len().min(90);
    let d = &d[warm..];
    let shown: Vec<&DisplayRec> = d.iter().filter(|r| !r.repeat).collect();
    let repeats = d.iter().filter(|r| r.repeat && r.shown_ts_ns != 0).count();
    let steps: Vec<f64> = shown.windows(2).map(|w| (w[1].shown_ts_ns as f64 - w[0].shown_ts_ns as f64) / 1e6 / period_ms).collect();
    let skips = steps.iter().filter(|x| **x >= 1.5).count();
    let mut dwell: Vec<f64> = shown.iter().map(|r| r.dwell_ms).collect();
    dwell.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let span_s = match (d.first(), d.last()) {
        (Some(a), Some(b)) if d.len() > 1 => (b.tick_ns - a.tick_ns) as f64 / 1e9,
        _ => 0.0,
    };
    json!({
        "ticks": d.len(), "shown": shown.len(), "repeats": repeats, "repeat_pct": 100.0 * repeats as f64 / d.len().max(1) as f64,
        "skips": skips, "skip_pct": 100.0 * skips as f64 / steps.len().max(1) as f64,
        "dropped_in_queue": s.dropped,
        "dwell_ms": { "p05": pct(&dwell, 0.05), "p50": pct(&dwell, 0.5), "p95": pct(&dwell, 0.95) },
        "display_fps": if span_s > 0.0 { (d.len() as f64 - 1.0) / span_s } else { 0.0 },
        "warmup_ticks_skipped": warm,
    })
}

#[allow(clippy::too_many_arguments)]
fn tracking(
    ctx: Arc<ClientCoreContext>,
    streaming: Arc<RelaxedAtomic>,
    shared: Arc<Mutex<Shared>>,
    origin: Instant,
    fps: f32,
    motion: Motion,
    controllers: bool,
    late_views: bool,
    views_tan: Option<[f32; 4]>,
) {
    if controllers {
        // Announce the Quest/Touch profile (what ALVR emulates) for both hands.
        ctx.send_active_interaction_profile(*HAND_LEFT_ID, *QUEST_CONTROLLER_PROFILE_ID);
        ctx.send_active_interaction_profile(*HAND_RIGHT_ID, *QUEST_CONTROLLER_PROFILE_ID);
    }
    let mut last_buttons: [Option<ButtonValue>; 11] = Default::default();
    // MOCK_DPAD=1 (2.0.3, docs/PLAN_CONTROLLER_DPAD.md): with the scripted controllers, the seven inputs beyond Touch held in turn, 0.5 s each, then 0.5 s of none
    let dpad = std::env::var("MOCK_DPAD").map(|v| v == "1").unwrap_or(false);
    let vp = ViewParams { pose: Pose::default(), fov: Fov { left: -1.0, right: 1.0, up: 1.0, down: -1.0 } };
    // --views-tan: a headset declaring a given box per eye (outer, inner, upper, lower; the right eye mirrored), +-31 mm like the Vision Pro client
    let vps: [ViewParams; 2] = match views_tan {
        Some(t) => {
            let mk = |x: f32, t: [f32; 4]| ViewParams {
                pose: Pose { orientation: Quat::IDENTITY, position: Vec3::new(x, 0.0, 0.0) },
                fov: Fov { left: -t[0].atan(), right: t[1].atan(), up: t[2].atan(), down: -t[3].atan() },
            };
            [mk(-0.031057563, [t[0], t[1], t[2], t[3]]), mk(0.031057563, [t[1], t[0], t[2], t[3]])]
        }
        None => [vp, vp],
    };
    if std::env::var("MOCK_PLACEHOLDER_VIEWS").map(|v| v == "1").unwrap_or(false) {
        // the visionOS app's stand-in before its immersive space renders (WorldTracker.sendFakeTracking): Apple's raw frustum with the vertical swapped
        // (1.73 / 1.00 / 1.00 / 1.19, the right eye mirrored) and both eyes at one point; its real views follow (after the first frame with late views)
        let f = |t: [f32; 4]| Fov { left: -t[0].atan(), right: t[1].atan(), up: t[2].atan(), down: -t[3].atan() };
        ctx.send_view_params([
            ViewParams { pose: Pose::default(), fov: f([1.732, 1.0, 1.0, 1.192]) },
            ViewParams { pose: Pose::default(), fov: f([1.0, 1.732, 1.0, 1.192]) },
        ]);
        event(origin, "placeholder_views_sent", json!({}));
    }
    let mut views_sent = false;
    let views_from = Instant::now() + Duration::from_millis(VIEWS_DELAY_MS.load(std::sync::atomic::Ordering::Relaxed));   // --views-delay-ms
    let mut next = Instant::now();
    while streaming.value() {
        if !views_sent && (!late_views || !shared.lock().frames.is_empty()) && Instant::now() >= views_from {
            ctx.send_view_params(declared_views(vps, shared.lock().headset_view));
            views_sent = true;
            shared.lock().views_sent_at_ms = Some(origin.elapsed().as_secs_f64() * 1000.0);
        }
        let ts = origin.elapsed();
        let (yaw, head) = head_motion(&motion, ts, ts.as_nanos() as u64);
        shared.lock().sent_yaw.insert(ts.as_nanos(), yaw);
        shared.lock().poses_sent += 1;
        let mut motions = vec![(*HEAD_ID, head)];
        if controllers {
            // Scripted controllers, deterministic in time so the harness can compare what the app sees.
            let t = ts.as_secs_f32();
            let tri = |t: f32, period: f32| {
                let p = (t / period).fract();
                if p < 0.5 { p * 2.0 } else { 2.0 - p * 2.0 }
            };
            // MOCK_HAND_YAW_DEG: the hands' orientation about the vertical
            // MOCK_HAND_PITCH_DEG: the hands' pitch (the runtime's aim pose is the sent pose turned 45 degrees down: a hand sent pitched 45 degrees up aims straight ahead)
            let env_deg = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0).to_radians();
            let hand_q = Quat::from_rotation_y(env_deg("MOCK_HAND_YAW_DEG")) * Quat::from_rotation_x(env_deg("MOCK_HAND_PITCH_DEG"));
            let lpos = Vec3::new(-0.25, 1.2 + 0.05 * (t * 1.3).sin(), -0.3);
            let rpos = Vec3::new(0.25 + 0.1 * (std::f32::consts::TAU * 0.5 * t).sin(), 1.3, -0.3 + 0.05 * (t * 0.7).cos());
            for (id, pos) in [(*HAND_LEFT_ID, lpos), (*HAND_RIGHT_ID, rpos)] {
                motions.push((id, DeviceMotion { pose: Pose { orientation: hand_q, position: pos }, linear_velocity: Vec3::ZERO, angular_velocity: Vec3::ZERO }));
            }
            // MOCK_HAND_SCRIPT=left: a left-handed user (the desktop mirror): the left trigger is pressed for 0.4 s every 4 s (the first press takes the beam, later ones change nothing: the app may start late), the right controller stays quiet
            let left_hand = std::env::var("MOCK_HAND_SCRIPT").map(|v| v == "left").unwrap_or(false);
            let trigger_r = if left_hand { 0.0 } else { tri(t, 4.0) };
            let trigger_l = if left_hand && (3.0..3.4).contains(&(t % 4.0)) { 1.0 } else { 0.0 };
            let squeeze_l = tri(t + 1.0, 3.0) * 0.6;   // under the desktop mirror's take-over level (0.7): the left grip is scripted but must not move its beam
            let a_r = !left_hand && (t as i64) % 2 == 1;
            let squeeze_r = if left_hand { 0.0 } else { tri(t + 2.0, 5.0) * 0.9 };
            let b_r = !left_hand && (t as i64) % 3 == 1;
            let stick = ((std::f32::consts::TAU * t / 3.0).sin(), (std::f32::consts::TAU * t / 3.0).cos() * 0.5);
            let x_l = (t as i64) % 3 == 2;
            // continuous values every tick, clicks only on change (like the headset)
            let mut entries = vec![
                ButtonEntry { path_id: *RIGHT_TRIGGER_VALUE_ID, value: ButtonValue::Scalar(trigger_r) },
                ButtonEntry { path_id: *LEFT_TRIGGER_VALUE_ID, value: ButtonValue::Scalar(trigger_l) },
                ButtonEntry { path_id: *LEFT_SQUEEZE_VALUE_ID, value: ButtonValue::Scalar(squeeze_l) },
                ButtonEntry { path_id: *RIGHT_SQUEEZE_VALUE_ID, value: ButtonValue::Scalar(squeeze_r) },
                ButtonEntry { path_id: *LEFT_THUMBSTICK_X_ID, value: ButtonValue::Scalar(stick.0) },
                ButtonEntry { path_id: *LEFT_THUMBSTICK_Y_ID, value: ButtonValue::Scalar(stick.1) },
            ];
            let slot = ((t / 0.5) as i64).rem_euclid(8);   // MOCK_DPAD: which of the seven is held now (7 = none)
            let held = |k: i64| dpad && slot == k;
            for (i, (path, on)) in [(*RIGHT_A_CLICK_ID, a_r), (*LEFT_X_CLICK_ID, x_l), (*RIGHT_B_CLICK_ID, b_r),
                (*LEFT_DPAD_UP_CLICK_ID, held(0)), (*LEFT_DPAD_DOWN_CLICK_ID, held(1)), (*LEFT_DPAD_LEFT_CLICK_ID, held(2)), (*LEFT_DPAD_RIGHT_CLICK_ID, held(3)),
                (*LEFT_VIEW_CLICK_ID, held(4)), (*LEFT_BUMPER_CLICK_ID, held(5)), (*RIGHT_BUMPER_CLICK_ID, held(6))].into_iter().enumerate() {
                if i >= 3 && !dpad {
                    continue;   // without MOCK_DPAD the mock sends what it always sent
                }
                let v = ButtonValue::Binary(on);
                let changed = match (&last_buttons[i], &v) {
                    (Some(ButtonValue::Binary(p)), ButtonValue::Binary(n)) => p != n,
                    _ => true,
                };
                if changed {
                    entries.push(ButtonEntry { path_id: path, value: ButtonValue::Binary(on) });
                    last_buttons[i] = Some(v);
                }
            }
            ctx.send_buttons(entries);
            shared.lock().controller_log.push(format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                ts.as_nanos(), trigger_r, squeeze_l, a_r as u8, stick.0, stick.1, x_l as u8, rpos.x, rpos.y, rpos.z, lpos.x, lpos.y, lpos.z,
                squeeze_r, b_r as u8, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
            ));
        }
        ctx.send_tracking(
            ts,
            motions,
            [None, None],
            FaceData { eye_gazes: [None, None], fb_face_expression: None, htc_eye_expression: None, htc_lip_expression: None },
        );
        next += Duration::from_secs_f32(1.0 / fps / 3.0);
        thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}
