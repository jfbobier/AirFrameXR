//! The host's command line and what the environment and `config/airframexr.json` add to it. One order for every value
//! (docs/EXPERIMENTAL_SWITCHES.md): the command line, then the environment variable, then the settings file, then what the encode profile
//! implies, then the built-in default. `Args::sources` records where each value came from; `effective_config` is the one line the host
//! logs at its start with every value that is not its default.
use crate::{control, fov, nvidia_profile, pipeline::FgRate, settings};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::PathBuf};

/// Where a value came from (absent from `Args::sources`: the built-in default).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    Flag,
    Env,
    Json,
    /// implied by the encode profile (qp-map: the map on, 3 strips)
    Profile,
}

impl Source {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Source::Flag => "flag",
            Source::Env => "env",
            Source::Json => "json",
            Source::Profile => "profile",
        }
    }
}

/// key (the path in airframexr.json where the value has one) -> where its value came from
pub(crate) type Sources = BTreeMap<&'static str, Source>;

/// `value` goes into `slot` unless a source that ranks higher already gave the key (the callers go in the documented order).
fn fill<T>(sources: &mut Sources, key: &'static str, slot: &mut T, value: Option<T>, source: Source) {
    if let Some(v) = value {
        if !sources.contains_key(key) {
            *slot = v;
            sources.insert(key, source);
        }
    }
}

/// The bounds of the shim's running-start margin (ms): the Advanced window's range.
pub(crate) fn clamp_running_start_ms(ms: f64) -> f64 {
    if ms.is_finite() { ms.clamp(0.0, 10.0) } else { 2.0 }
}

/// The command line, completed from `config/airframexr.json` (`apply_settings`).
pub(crate) struct Args {
    pub(crate) config_dir: PathBuf,
    pub(crate) session: Option<PathBuf>,
    pub(crate) file: PathBuf,
    pub(crate) fps: f64,
    pub(crate) seconds: f64,
    pub(crate) connect_timeout: f64,
    pub(crate) min_frames: usize,
    pub(crate) exit_after_frames: Option<usize>,
    pub(crate) report: Option<PathBuf>,
    pub(crate) live: bool,
    pub(crate) width: Option<i32>,
    pub(crate) height: Option<i32>,
    pub(crate) noise: i32, // 0 smooth test pattern, 1 noisy scrolling pattern, 2 independent random frames (benchmarks)
    pub(crate) frames_csv: Option<PathBuf>,
    pub(crate) bench: Option<usize>,
    pub(crate) bench_sleep_ms: u64,
    pub(crate) gpu_keepalive: Option<i32>,
    pub(crate) shim: bool,
    pub(crate) fps_explicit: bool,
    pub(crate) daemon: bool,
    pub(crate) force_session: bool,
    pub(crate) split_encode: i64,
    /// shim running start: the game is released this margin + its frame-time envelope before the next boundary (0 = at the tick)
    pub(crate) running_start_ms: f64,
    /// frame generation (docs/FRAME_GENERATION.md): the game is paced at half the display rate and the host interpolates the frame in
    /// between from the optical flow of the last two rendered frames. None = settings file (`video.frame_gen`, default off); env
    /// AIRFRAMEXR_FRAME_GEN=1/0 and `--frame-gen on|off` win over it.
    pub(crate) frame_gen: Option<bool>,
    /// frame generation rate (pipeline::FgRate: third | half; docs/FRAME_GENERATION.md; an older two_thirds / uncapped setting runs at half);
    /// None = settings `video.frame_gen_rate` ("half" default). `--frame-gen-rate`, env AIRFRAMEXR_FG_RATE.
    pub(crate) fg_rate: Option<FgRate>,
    /// the game fps lock (`video.frame_gen_cap_fps`): minimum spacing of the game's releases in every mode (0 = none)
    pub(crate) fg_cap_fps: Option<f64>,
    pub(crate) drop_dup_frames: bool,
    /// the shim holds the game's next release while the host's queue stands (`video.intake_gate`, env AIRFRAMEXR_INTAKE_GATE=0; default on)
    pub(crate) intake_gate: bool,
    /// the phase lock (`video.phase_lock`, env AIRFRAMEXR_PHASE_LOCK=0; default on)
    pub(crate) phase_lock: bool,
    /// brightness, contrast, saturation, sharpening from the settings (0 = neutral)
    pub(crate) color: [f32; 4],
    /// where each value that is not its default came from (see `Source`)
    pub(crate) sources: Sources,
    /// lines for the general log from reading the settings (the log does not exist yet when they are read): the caller logs them once it does
    pub(crate) notes: Vec<settings::Note>,
    /// the frame-identity lab arm (ipc.h labIdentity, docs/PLAN_UNIVERSAL_OPENXR.md Phase B): 0 = 1.5, 1 = U1, 2 = U1 + a picture keeps its own
    /// timestamp, 3 = arm 2 + each eye mapped by its own render pose; `--lab-identity N` or stdin `lab_identity N`, no GUI or config file.
    /// Default 3 (owner 2026-11-24: arm 3 is the engine; arm 4 removed); 2 and 0 are the A/B arms
    pub(crate) lab_identity: u32,
    pub(crate) fov_quality: f32,   // 0..1, see fov::render_quality
    /// the restriction (settings video.fov_override + fov_outer .. fov_lower, read at start: one contract per streamer start, 1.4-foundation E4): the tangents
    /// the game is told per edge (outer, inner, upper, lower); None = not restricted
    pub(crate) fov_override: Option<[f32; 4]>,
    /// lab: an airframexr.json read as an installed host reads config\airframexr.json (`--settings <file>`, without --install-dir)
    pub(crate) settings_file: Option<PathBuf>,
    /// 1.4: the box and the sharpening sent to our client (settings video.client_box / client_sharpen)
    pub(crate) client_box: Option<[f64; 4]>,
    pub(crate) client_sharpen: bool,
    /// 4 = neural (the default: the edge synthesis's output pass composing from RIFE 4.4's fields; the edge synthesis draws an output when the
    /// network is not there), 1 = edge, the edge-aware synthesis from the optical flow (the user's fallback) (`video.frame_gen_synthesis`,
    /// `--frame-gen-synthesis`, env AIRFRAMEXR_FG_SYNTH)
    pub(crate) fg_synth: i32,
    /// the neural network's input scale (`video.frame_gen_neural_scale`, computed by the launcher's session compile); None = the generator's 0.5
    pub(crate) fg_neural_scale: Option<f64>,
    /// scripted controller input for unattended runs (harness): (seconds after game start, hand, click mask, trigger)
    pub(crate) auto_input: Vec<(f64, usize, u32, f32)>,
    pub(crate) qp_map: Option<bool>,
    /// HEVC unidirectional B-frames (`video.hevc_unidir_b`, 2.0.3: a setting since the owner's choice of 2026-12-15; env AIRFRAMEXR_NVENC_UNIDIR_B):
    /// both references in the past, coded in display order; the encoder takes it only for HEVC on a GPU that reports the capability
    pub(crate) hevc_unidir_b: bool,
    pub(crate) dump_qpmap: Option<PathBuf>,
    /// the mask (docs/PLAN_1_4_FOUNDATION.md F1): settings `video.encode_mask` (the session compile), or `--encode-mask <file|off>` (the lab; wins)
    pub(crate) encode_mask: Option<fov::EncodeMask>,
    /// F2: the hidden blocks cleared to black before NVENC (`--mask-fill`, settings `video.mask_fill`, stdin `mask_fill`); default off
    pub(crate) mask_fill: Option<bool>,
    pub(crate) idle_rgb: Option<u32>,
    pub(crate) gpu_priority: Option<i64>,
    pub(crate) encode_profile: nvidia_profile::EncodeProfile,
    /// the codec asked for (`video.codec`, `--codec`): AV1 only when this GPU encodes it (main.rs, at the start), else HEVC
    pub(crate) codec: crate::codec::Codec,
    pub(crate) install_dir: Option<PathBuf>,
    pub(crate) debug: Option<bool>,
    pub(crate) log_level: Option<String>,
    pub(crate) gui: bool,
    pub(crate) system_check: bool,
    /// run only the headset discovery for this many seconds (headset_seen events), then exit
    pub(crate) discover: Option<f64>,
    /// the user's display gamma (settings `gamma`, stdin `gamma`)
    pub(crate) gamma: Option<f32>,
    /// headset height above the floor handed to games, metres (0 = the headset's own floor estimate). Games with the action
    /// on the floor by default (Moss, Titan Isles) assume a standing user; the Vision Pro's floor estimate is unreliable, so
    /// the launcher sets a plausible seated height (1.3 m) and the headset's own vertical movement is kept on top of it.
    pub(crate) height_m: f32,
    pub(crate) recenter_key: String,
    /// hand pose convention fix (shim, Oculus-emulation path): local rotation in degrees (XYZ Euler, left hand; right hand mirrors
    /// y and z like ALVR's controller offsets) and local position offset in metres (in the LibOVR frame, after the rotation).
    /// Default (derived 2026-10-13, see docs/permanent_record/progress-log-2026-10-07_to_10-28.md): ALVR's hand motion is the OpenXR grip pose turned by its Quest 2 offset (-15 deg
    /// about X) with its +0.11 m controller offset behind the origin; VDXR's calibration says the LibOVR hand pose is the OpenXR aim frame
    /// and the grip is +60 deg about X from it, so LibOVR = ALVR * Rx(+15) * Rx(-60) = ALVR * Rx(-45 deg), position (0, -0.048, 0.038). The earlier
    /// 180 deg about Y turned the hands to face backwards in every game (OpenXR and LibOVR).
    pub(crate) hand_rotation_deg: [f32; 3],
    pub(crate) hand_position_m: [f32; 3],
    pub(crate) bench_network: Option<Vec<u32>>,
    pub(crate) bench_step_s: f64,
    pub(crate) bench_mbps: Option<u64>,
    pub(crate) bench_quality: bool,
    pub(crate) bq_plan: String,
    pub(crate) bq_frames: i32,
    pub(crate) bq_warmup: i32,
    pub(crate) bq_metric_every: i32,
    pub(crate) bq_stride: i32,
    pub(crate) bq_out: Option<PathBuf>,
    pub(crate) bq_preview: Option<PathBuf>,
    pub(crate) bq_ref_scale: i32,
    /// lab: each configuration's bitstream (first warmup + bq_dump_frames frames) into this folder, for decoding by eye
    pub(crate) bq_dump: Option<PathBuf>,
    pub(crate) bq_dump_frames: i32,
    /// lab: the camera of the quality benchmark (0 look, 1 turn, 2 pan, 3 walk) and, with --bq-dump, the encoder's input frames dumped once
    pub(crate) bq_motion: i32,
    pub(crate) bq_ref_frames: i32,
    /// `--fg-judge <dir>`: frame generation against a rendered ground truth on the benchmark scene (fg_judge.rs); eye size, number of start times, gaps of the rendered pair
    pub(crate) fg_judge: Option<PathBuf>,
    pub(crate) fgj_eye: (i32, i32),
    pub(crate) fgj_starts: usize,
    pub(crate) fgj_gaps: Vec<f64>,
    pub(crate) fgj_speeds: Vec<f64>,
    pub(crate) fgj_pans: Vec<f64>,
    pub(crate) fgj_pan_warm: i32,
    pub(crate) fgj_walks: Vec<f64>,
    pub(crate) fgj_t: f64,
    pub(crate) bench_scene: Option<PathBuf>,
    /// simrig (cargo feature): run the pipeline without a headset against the synthetic client, results in this directory
    #[cfg(feature = "simrig")]
    pub(crate) simrig: Option<PathBuf>,
}

pub(crate) fn parse_args() -> Result<Args, String> {
    parse_args_from(std::env::args().skip(1), &|k| std::env::var(k).ok())
}

/// The built-in defaults.
fn defaults() -> Args {
    Args {
        config_dir: PathBuf::from("host_config"),
        session: None,
        file: PathBuf::new(),
        fps: 90.0,
        seconds: 30.0,
        connect_timeout: 60.0,
        min_frames: 0,
        exit_after_frames: None,
        report: None,
        live: false,
        width: None,
        height: None,
        noise: 0,
        frames_csv: None,
        bench: None,
        bench_sleep_ms: 0,
        gpu_keepalive: None,
        shim: false,
        fps_explicit: false,
        daemon: false,
        force_session: false,
        // forced 3-strip split-frame encoding: NVENC's auto mode only splits frames >= ~2000 lines high (measured on an RTX
        // 5090 with a split-encode probe, since removed from tools/), so the foveated 4224x1664 frame stayed on one engine (6.9 ms vs 2.5 ms). NVENC uses
        // min(3, engines) strips, so this is also right on 1- and 2-engine GPUs.
        split_encode: 3,
        running_start_ms: 2.0,
        frame_gen: None,
        fg_rate: None,
        fg_cap_fps: None,
        drop_dup_frames: false,
        intake_gate: true,
        phase_lock: true,
        color: [0.0; 4],
        sources: Sources::new(),
        notes: vec![],
        lab_identity: 3,
        fov_quality: 0.0,
        fov_override: None,
        client_box: None,
        client_sharpen: true,
        settings_file: None,
        fg_synth: 4,
        fg_neural_scale: None,
        auto_input: vec![],
        qp_map: None,
        hevc_unidir_b: false,
        encode_mask: None,
        mask_fill: None,
        dump_qpmap: None,
        idle_rgb: None,
        gpu_priority: None,
        encode_profile: nvidia_profile::EncodeProfile::Session,
        codec: crate::codec::Codec::Hevc,
        install_dir: None,
        debug: None,
        log_level: None,
        gui: false,
        system_check: false,
        discover: None,
        gamma: None,
        height_m: 1.3,
        recenter_key: "End".to_string(),
        hand_rotation_deg: [-45.0, 0.0, 0.0],
        hand_position_m: [0.0, -0.048, 0.038],
        bench_network: None,
        bench_step_s: 8.0,
        bench_mbps: None,
        bench_quality: false,
        bq_plan: "full".into(),
        bq_frames: 90,
        bq_warmup: 20,
        bq_metric_every: 10,
        bq_stride: 1,
        bq_out: None,
        fg_judge: None,
        fgj_eye: (1032, 1104),
        fgj_starts: 6,
        fgj_gaps: vec![22.2, 33.3, 44.4],
        fgj_speeds: vec![1.0, 8.0, 24.0],
        fgj_pans: vec![],
        fgj_pan_warm: 0,
        fgj_walks: vec![],
        fgj_t: 0.5,
        bq_preview: None,
        bq_ref_scale: 1,
        bq_dump: None,
        bq_dump_frames: 10,
        bq_motion: 0,
        bq_ref_frames: 0,
        bench_scene: None,
        #[cfg(feature = "simrig")]
        simrig: None,
    }
}

/// The configuration of a host started with no flag, no variable and no settings file: what `effective_config` compares with.
pub(crate) fn default_config() -> Args {
    let mut d = defaults();
    apply_settings(&mut d, &settings::Settings::default());
    d
}

/// The command line `argv` (without the program name) and the environment `env` (a lookup, so the tests need not change the process's).
pub(crate) fn parse_args_from(argv: impl Iterator<Item = String>, env: &dyn Fn(&str) -> Option<String>) -> Result<Args, String> {
    let mut a = defaults();
    let mut it = argv;
    while let Some(k) = it.next() {
        let mut v = || it.next().ok_or(format!("missing value for {k}"));
        // the flags that have a settings key or an environment twin: given on the command line, nothing below overrides them
        if let Some((_, key)) = FLAG_KEYS.iter().find(|(f, _)| *f == k) {
            a.sources.insert(key, Source::Flag);
        }
        match k.as_str() {
            "--config-dir" => a.config_dir = v()?.into(),
            "--session" => a.session = Some(v()?.into()),
            "--file" => a.file = v()?.into(),
            "--fps" => {
                a.fps = v()?.parse().map_err(|e| format!("{e}"))?;
                a.fps_explicit = true;
            }
            "--seconds" => a.seconds = v()?.parse().map_err(|e| format!("{e}"))?,
            "--connect-timeout" => a.connect_timeout = v()?.parse().map_err(|e| format!("{e}"))?,
            "--min-frames" => a.min_frames = v()?.parse().map_err(|e| format!("{e}"))?,
            "--exit-after-frames" => a.exit_after_frames = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--report" => a.report = Some(v()?.into()),
            "--live" => a.live = true,
            "--width" => a.width = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--height" => a.height = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--noise" => a.noise = 1,
            "--noise-temporal" => a.noise = 2,
            // AirFrameXR portable install: config/ and logs/ inside this folder, settings from config/airframexr.json
            "--install-dir" => a.install_dir = Some(v()?.into()),
            "--debug" => a.debug = Some(true),
            "--log-level" => a.log_level = Some(v()?.to_string()),
            "--gui" => a.gui = true, // started by AirFrameXR.exe: control commands on stdin, end of stdin = quit
            "--system-check" => a.system_check = true,
            "--discover" => a.discover = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--height-m" => a.height_m = v()?.parse().map_err(|e| format!("{e}"))?,
            "--benchmark-network" => {
                a.bench_network = Some(v()?.split(',').map(|x| x.trim().parse::<u32>().map_err(|e| format!("--benchmark-network: {e}"))).collect::<Result<_, _>>()?);
                a.live = true;
                a.noise = 2;
            }
            "--bench-step-s" => a.bench_step_s = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bench-mbps" => a.bench_mbps = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            // benchmark phase 2: local quality sweep on the benchmark scene (no headset; see bench_quality.rs)
            "--benchmark-quality" => a.bench_quality = true,
            "--bq-plan" => a.bq_plan = v()?,
            "--bq-frames" => a.bq_frames = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bq-warmup" => a.bq_warmup = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bq-metric-every" => a.bq_metric_every = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bq-stride" => a.bq_stride = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bq-out" => a.bq_out = Some(v()?.into()),
            "--bq-preview" => a.bq_preview = Some(v()?.into()),
            "--bq-ref-scale" => a.bq_ref_scale = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bq-dump" => a.bq_dump = Some(v()?.into()),
            "--bq-dump-frames" => a.bq_dump_frames = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bq-motion" => {
                let m = v()?;
                a.bq_motion = match m.as_str() { "look" => 0, "turn" => 1, "pan" => 2, "walk" => 3, _ => return Err(format!("--bq-motion {m}: look | turn | pan | walk")) };
            }
            "--bq-ref-frames" => a.bq_ref_frames = v()?.parse().map_err(|e| format!("{e}"))?,
            "--fg-judge" => a.fg_judge = Some(v()?.into()),
            "--fgj-eye" => {
                let t = v()?;
                let (w, h) = t.split_once(['x', 'X']).ok_or("--fgj-eye WxH")?;
                a.fgj_eye = (w.parse().map_err(|e| format!("{e}"))?, h.parse().map_err(|e| format!("{e}"))?);
            }
            "--fgj-starts" => a.fgj_starts = v()?.parse().map_err(|e| format!("{e}"))?,
            "--fgj-speeds" => a.fgj_speeds = v()?.split(',').map(|x| x.trim().parse::<f64>().map_err(|e| format!("{e}"))).collect::<Result<_, _>>()?,
            "--fgj-pan-warm" => a.fgj_pan_warm = v()?.parse().map_err(|e| format!("{e}"))?,
            "--fgj-pans" => a.fgj_pans = v()?.split(',').map(|x| x.trim().parse::<f64>().map_err(|e| format!("{e}"))).collect::<Result<_, _>>()?,
            "--fgj-t" => a.fgj_t = v()?.parse().map_err(|e| format!("{e}"))?,
            "--fgj-walks" => a.fgj_walks = v()?.split(',').map(|x| x.trim().parse::<f64>().map_err(|e| format!("{e}"))).collect::<Result<_, _>>()?,
            "--fgj-gaps" => a.fgj_gaps = v()?.split(',').map(|x| x.trim().parse::<f64>().map_err(|e| format!("{e}"))).collect::<Result<_, _>>()?,
            #[cfg(feature = "simrig")]
            "--simrig" => {
                a.simrig = Some(v()?.into());
                a.shim = true;
                a.live = true;
            }
            "--bench-scene" => a.bench_scene = Some(v()?.into()),
            "--encode-profile" => a.encode_profile = nvidia_profile::EncodeProfile::parse(&v()?)?,
            "--codec" => { let s = v()?; a.codec = crate::codec::Codec::parse(&s).ok_or(format!("--codec hevc|av1, got {s}"))? }
            // NVENC split-frame encoding across several NVENC engines (single session, single bitstream)
            "--split-encode" => a.split_encode = parse_split(&v()?)?,
            "--qp-map" => {
                a.qp_map = Some(match v()?.as_str() {
                    "on" | "1" => true,
                    "off" | "0" => false,
                    o => return Err(format!("--qp-map on|off, got {o}")),
                })
            }
            "--hevc-unidir-b" => {
                a.hevc_unidir_b = match v()?.as_str() {
                    "on" | "1" => true,
                    "off" | "0" => false,
                    o => return Err(format!("--hevc-unidir-b on|off, got {o}")),
                }
            }
            "--dump-qpmap" => a.dump_qpmap = Some(v()?.into()),
            "--encode-mask" => {
                let f = v()?;
                a.encode_mask = if f == "off" {
                    None
                } else {
                    let t = fs::read_to_string(&f).map_err(|e| format!("--encode-mask {f}: {e}"))?;
                    let j: serde_json::Value = serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|e| format!("--encode-mask {f}: {e}"))?;
                    Some(fov::parse_encode_mask(&j).ok_or_else(|| format!("--encode-mask {f}: not a polygon_uv_v1 mask (kind, left, right: 3-64 [x, y] points in 0..1)"))?)
                };
            }
            "--mask-fill" => a.mask_fill = Some(parse_on_off("--mask-fill", &v()?)?),
            "--idle-rgb" => a.idle_rgb = Some(parse_rgb(&v()?)?),
            "--gpu-priority" => a.gpu_priority = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--running-start-ms" => a.running_start_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--drop-duplicate-frames" => a.drop_dup_frames = true,
            "--lab-identity" => a.lab_identity = v()?.parse::<u32>().map_err(|e| format!("--lab-identity: {e}"))?.min(3),
            "--frame-gen" => a.frame_gen = Some(parse_on_off("--frame-gen", &v()?)?),
            "--frame-gen-rate" => a.fg_rate = Some(FgRate::parse(&v()?).ok_or("--frame-gen-rate: third | half")?),
            "--settings" => a.settings_file = Some(v()?.into()),   // lab: the settings file of an installed host, without --install-dir (1.4-foundation E4)
            "--fov-scale" | "--fov-override" | "--fov-ceiling" => {
                return Err(format!("{k} was removed in 1.4-foundation (E4): the restriction comes from the settings (video.fov_override, fov_outer .. fov_lower; lab: --settings <file>)"));
            }
            "--fov-quality" => {   // lab: where the game's render size sits between the floor and the ceiling, 0..1
                a.fov_quality = fov::render_quality(v()?.parse::<f64>().map_err(|e| format!("{e}"))?);
            }
            "--client-box" => {
                // lab (1.4): the box sent to the headset app, "outer,inner,upper,lower" (the settings give it as video.client_box)
                let p: Vec<f64> = v()?.split(',').map(|x| x.trim().parse::<f64>().map_err(|e| format!("{e}"))).collect::<Result<_, _>>()?;
                if p.len() != 4 || !p.iter().all(|t| t.is_finite() && *t > 0.05) {
                    return Err("--client-box outer,inner,upper,lower (tangents)".into());
                }
                a.client_box = Some([p[0], p[1], p[2], p[3]]);
            }
            "--frame-gen-cap" => a.fg_cap_fps = Some(v()?.parse::<f64>().map_err(|e| format!("{e}"))?.clamp(0.0, 240.0)),
            "--frame-gen-synthesis" => a.fg_synth = parse_fg_synth(&v()?)?,
            "--auto-input" => {
                // "20:rA,26:rA,40:lT": at 20 s and 26 s after the game starts press A on the right controller, at 40 s the left
                // trigger. Buttons: A/X primary, B/Y secondary, S thumbstick, M menu, H system, T trigger.
                for item in v()?.split(',').filter(|x| !x.trim().is_empty()) {
                    let (t, rest) = item.trim().split_once(':').ok_or_else(|| format!("--auto-input: expected s:hB, got {item}"))?;
                    let t: f64 = t.parse().map_err(|e| format!("--auto-input time {t}: {e}"))?;
                    let mut ch = rest.chars();
                    let side = match ch.next() { Some('l') | Some('L') => 0, Some('r') | Some('R') => 1, _ => return Err(format!("--auto-input: hand l/r in {item}")) };
                    let (mut mask, mut trigger) = (0u32, 0f32);
                    for b in ch {
                        match b.to_ascii_uppercase() {
                            'A' | 'X' => mask |= 1,
                            'B' | 'Y' => mask |= 2,
                            'S' => mask |= 4,
                            'M' => mask |= 8,
                            'H' => mask |= 16,
                            'T' => trigger = 1.0,
                            o => return Err(format!("--auto-input: unknown button {o} in {item}")),
                        }
                    }
                    a.auto_input.push((t, side, mask, trigger));
                }
            }
            "--force-session" => a.force_session = true,
            "--daemon" => a.daemon = true, // run until stopped: no connect/stream time limits (reconnects are handled)
            "--shim" => {
                a.shim = true;
                a.live = true;
            }
            "--gpu-keepalive" => a.gpu_keepalive = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--bench-sleep-ms" => a.bench_sleep_ms = v()?.parse().map_err(|e| format!("{e}"))?,
            "--bench" => a.bench = Some(v()?.parse().map_err(|e| format!("{e}"))?),
            "--frames-csv" => a.frames_csv = Some(v()?.into()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    // environment equivalents (the lab sets them without touching a scenario's command line): below the command line, above the settings file
    let gpu_priority = match env("AIRFRAMEXR_GPU_PRIORITY") {
        Some(v) => Some(Some(v.parse::<i64>().map_err(|e| format!("AIRFRAMEXR_GPU_PRIORITY: {e}"))?)),
        None => None,
    };
    fill(&mut a.sources, "video.gpu_priority", &mut a.gpu_priority, gpu_priority, Source::Env);
    let on = |v: String| v != "0" && !v.eq_ignore_ascii_case("off") && !v.eq_ignore_ascii_case("false");
    fill(&mut a.sources, "video.frame_gen", &mut a.frame_gen, env("AIRFRAMEXR_FRAME_GEN").map(on).map(Some), Source::Env);
    fill(&mut a.sources, "video.frame_gen_rate", &mut a.fg_rate, env("AIRFRAMEXR_FG_RATE").and_then(|v| FgRate::parse(&v)).map(Some), Source::Env);
    fill(&mut a.sources, "video.frame_gen_cap_fps", &mut a.fg_cap_fps, env("AIRFRAMEXR_FG_CAP_FPS").and_then(|v| v.parse::<f64>().ok()).map(|v| Some(v.clamp(0.0, 240.0))), Source::Env);
    fill(&mut a.sources, "video.frame_gen_synthesis", &mut a.fg_synth, env("AIRFRAMEXR_FG_SYNTH").and_then(|v| parse_fg_synth(&v).ok()), Source::Env);
    let qp_map = env("AIRFRAMEXR_QP_MAP").and_then(|v| match v.as_str() {
        "0" | "off" => Some(false),
        "1" | "on" => Some(true),
        _ => None,
    });
    fill(&mut a.sources, "video.qp_map", &mut a.qp_map, qp_map.map(Some), Source::Env);
    let unidir = env("AIRFRAMEXR_NVENC_UNIDIR_B").and_then(|v| match v.trim() {
        "0" | "off" => Some(false),
        "1" | "on" => Some(true),
        _ => None,
    });
    fill(&mut a.sources, "video.hevc_unidir_b", &mut a.hevc_unidir_b, unidir, Source::Env);
    fill(&mut a.sources, "video.intake_gate", &mut a.intake_gate, env("AIRFRAMEXR_INTAKE_GATE").map(|v| v != "0"), Source::Env);
    fill(&mut a.sources, "video.phase_lock", &mut a.phase_lock, env("AIRFRAMEXR_PHASE_LOCK").map(|v| v != "0"), Source::Env);
    if !a.live && a.file.as_os_str().is_empty() && !a.system_check && !a.bench_quality && a.fg_judge.is_none() && a.discover.is_none() {
        return Err("--file <annexb.hevc> is required unless --live".into());
    }
    Ok(a)
}

fn parse_on_off(flag: &str, v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "yes" => Ok(true),
        "off" | "0" | "false" | "no" => Ok(false),
        o => Err(format!("{flag} on|off, got {o}")),
    }
}

pub(crate) fn parse_fg_synth(v: &str) -> Result<i32, String> {
    match v.to_ascii_lowercase().as_str() {
        "neural" | "4" => Ok(4),
        "edge" | "1" => Ok(1),
        // removed in 1.5.0 (the edge synthesis beat them: docs/FRAME_GENERATION.md): an older setting draws with the edge synthesis
        "edge-blend" | "2" | "classic" | "crossfade" | "0" => Ok(1),
        o => Err(format!("--frame-gen-synthesis neural|edge, got {o}")),
    }
}

pub(crate) fn parse_split(v: &str) -> Result<i64, String> {
    Ok(match v {
        "auto" => 0,
        "auto-forced" => 1,
        "2" | "two" => 2,
        "3" | "three" => 3,
        "off" => 15,
        o => return Err(format!("--split-encode auto|auto-forced|2|3|off, got {o}")),
    })
}

/// The flags whose value also has a settings key or an environment variable, with the key their source is recorded under.
const FLAG_KEYS: [(&str, &str); 21] = [
    ("--running-start-ms", "video.running_start_ms"), ("--height-m", "headset.height_m"), ("--frame-gen-synthesis", "video.frame_gen_synthesis"),
    ("--qp-map", "video.qp_map"), ("--drop-duplicate-frames", "video.drop_duplicate_frames"), ("--frame-gen", "video.frame_gen"),
    ("--frame-gen-rate", "video.frame_gen_rate"), ("--frame-gen-cap", "video.frame_gen_cap_fps"), ("--gpu-priority", "video.gpu_priority"),
    ("--gpu-keepalive", "video.gpu_keepalive"), ("--idle-rgb", "video.idle_rgb"), ("--encode-mask", "video.encode_mask"), ("--mask-fill", "video.mask_fill"),
    ("--split-encode", "video.split_encode"), ("--encode-profile", "video.encode_profile"), ("--debug", "debug"), ("--log-level", "log_level"),
    ("--fov-quality", "video.fov_render_quality"), ("--client-box", "video.client_box"), ("--codec", "video.codec"),
    ("--hevc-unidir-b", "video.hevc_unidir_b"),
];

/// Fills what the command line and the environment left open from `config/airframexr.json`, then applies the encode profile's implications
/// and the bounds. Called once, after `parse_args` (with `Settings::default()` when there is no settings file).
pub(crate) fn apply_settings(a: &mut Args, st: &settings::Settings) {
    let src = &mut a.sources;
    fill(src, "video.running_start_ms", &mut a.running_start_ms, st.running_start_ms, Source::Json);
    // --drop-duplicate-frames has no "off" form: given, it is on; else the settings file decides (flag, then json, as everything else)
    fill(src, "video.drop_duplicate_frames", &mut a.drop_dup_frames, st.drop_duplicate_frames, Source::Json);
    fill(src, "video.intake_gate", &mut a.intake_gate, st.intake_gate, Source::Json);
    // video.phase_margin_ms (written by the Diagnose window's margin advice until 1.5.0) is no longer read: it was computed for the old lock's
    // statistic (the earliest arrivals), which 1.5.1 replaced (phase.rs); AIRFRAMEXR_PHASE_MARGIN_MS stays for tests
    fill(src, "video.gpu_keepalive", &mut a.gpu_keepalive, st.gpu_keepalive.map(|d| Some(d as i32)), Source::Json);
    fill(src, "video.phase_lock", &mut a.phase_lock, st.phase_lock, Source::Json);
    fill(src, "video.frame_gen", &mut a.frame_gen, st.frame_gen.map(Some), Source::Json);
    fill(src, "video.frame_gen_rate", &mut a.fg_rate, st.frame_gen_rate.as_deref().and_then(FgRate::parse).map(Some), Source::Json);
    fill(src, "video.frame_gen_cap_fps", &mut a.fg_cap_fps, st.frame_gen_cap_fps.map(|v| Some(v.clamp(0.0, 240.0))), Source::Json);
    let fov = match (st.fov_override, st.fov_outer, st.fov_inner, st.fov_upper, st.fov_lower) {
        (Some(true), Some(o), Some(i), Some(u), Some(l)) => Some(Some([o as f32, i as f32, u as f32, l as f32])),
        _ => None,
    };
    fill(src, "video.fov_override", &mut a.fov_override, fov, Source::Json);
    if a.fov_override.is_some() {
        for key in ["video.fov_outer", "video.fov_inner", "video.fov_upper", "video.fov_lower"] {
            src.insert(key, Source::Json);   // (the four tangents come with the override, from the settings file only)
        }
    }
    // the slider counts with a restriction or with a ceiling above the stream (the stream fitted to the headset's window), so it is read whatever the override
    fill(src, "video.fov_render_quality", &mut a.fov_quality, st.fov_render_quality.map(fov::render_quality), Source::Json);
    fill(src, "video.client_box", &mut a.client_box, st.client_box.map(Some), Source::Json);   // the lab flag --client-box wins
    fill(src, "video.client_sharpen", &mut a.client_sharpen, st.client_sharpen, Source::Json);
    fill(src, "video.frame_gen_synthesis", &mut a.fg_synth, st.frame_gen_synthesis.as_deref().and_then(|v| parse_fg_synth(v).ok()), Source::Json);
    fill(src, "video.frame_gen_neural_scale", &mut a.fg_neural_scale, st.frame_gen_neural_scale.map(|v| Some(v.clamp(0.1, 1.0))), Source::Json);
    fill(src, "video.idle_rgb", &mut a.idle_rgb, st.idle_rgb.map(Some), Source::Json);
    fill(src, "video.gpu_priority", &mut a.gpu_priority, st.gpu_priority.map(Some), Source::Json);
    fill(src, "video.qp_map", &mut a.qp_map, st.qp_map.map(Some), Source::Json);
    fill(src, "video.encode_mask", &mut a.encode_mask, st.encode_mask.clone().map(Some), Source::Json);
    fill(src, "video.mask_fill", &mut a.mask_fill, st.mask_fill.map(Some), Source::Json);
    fill(src, "video.split_encode", &mut a.split_encode, st.split_encode.as_deref().and_then(|m| parse_split(m).ok()), Source::Json);
    fill(src, "video.encode_profile", &mut a.encode_profile, st.encode_profile.as_deref().and_then(|p| nvidia_profile::EncodeProfile::parse(p).ok()), Source::Json);
    fill(src, "video.codec", &mut a.codec, st.codec.as_deref().and_then(crate::codec::Codec::parse), Source::Json);
    fill(src, "video.hevc_unidir_b", &mut a.hevc_unidir_b, st.hevc_unidir_b, Source::Json);
    fill(src, "debug", &mut a.debug, st.debug.map(Some), Source::Json);
    fill(src, "log_level", &mut a.log_level, st.log_level.clone().map(Some), Source::Json);
    fill(src, "display.gamma", &mut a.gamma, st.gamma.map(Some), Source::Json);
    fill(src, "controls.recenter_key", &mut a.recenter_key, st.recenter_key.clone(), Source::Json);
    fill(src, "headset.height_m", &mut a.height_m, st.height_m, Source::Json);
    fill(src, "controllers.hand_rotation_deg", &mut a.hand_rotation_deg, st.hand_rotation_deg, Source::Json);
    fill(src, "controllers.hand_position_m", &mut a.hand_position_m, st.hand_position_m, Source::Json);
    a.color = st.color;
    for (k, key) in ["display.brightness", "display.contrast", "display.saturation", "display.sharpening"].into_iter().enumerate() {
        if a.color[k] != 0.0 {
            src.insert(key, Source::Json);
        }
    }
    if st.encode_profile.as_deref().is_some_and(nvidia_profile::EncodeProfile::retired) && src.get("video.encode_profile") == Some(&Source::Json) {
        a.notes.push(("INFO", "video.encode_profile \"full-split\" is retired: read as \"qp-map\" (the whole frame, now with the QP map and the mask)".to_string()));
    }
    if a.encode_profile == nvidia_profile::EncodeProfile::QpMap {
        // the whole frame, foveated by the QP map alone: the map on (an explicit qp_map off still wins: then only the mask's QP is left),
        // 3 strips, and the mask kept (it travels in the same map)
        fill(src, "video.qp_map", &mut a.qp_map, Some(Some(true)), Source::Profile);
        fill(src, "video.split_encode", &mut a.split_encode, Some(3), Source::Profile);
    }
    if a.encode_profile == nvidia_profile::EncodeProfile::FullFrame {
        // the whole frame as rendered: no map (an explicit qp_map on from the lab's flag or env still wins), 3 strips, and no mask (the mask travels in the
        // QP map: it would bring the map back). 2.0.5 (audit 2026-12-17, Q2): not from the settings file: `video.qp_map` left the windows in 2.0 (a 1.x Advanced
        // window saved it), Full frame is the window's choice of "no map", and a leftover true brought the map back with no sign of it in the window
        if src.get("video.qp_map") == Some(&Source::Json) && a.qp_map == Some(true) {
            a.qp_map = Some(false);
            src.insert("video.qp_map", Source::Profile);
            a.notes.push(("INFO", "video.qp_map true in airframexr.json not used: the encode profile full-frame sends the frame without a QP map (the key is retired since 2.0)".to_string()));
        }
        fill(src, "video.qp_map", &mut a.qp_map, Some(Some(false)), Source::Profile);
        fill(src, "video.split_encode", &mut a.split_encode, Some(3), Source::Profile);
        if a.encode_mask.take().is_some() {
            a.notes.push(("INFO", "video.encode_mask not used: the encode profile full-frame sends the frame as rendered (no QP map, no mask)".to_string()));
            src.insert("video.encode_mask", Source::Profile);
        }
    }
    // the bounds, the same as the live commands' (control.rs): a value outside them is brought back in, and said
    let rs = clamp_running_start_ms(a.running_start_ms);
    if rs != a.running_start_ms {
        a.notes.push(("WARN", format!("running_start_ms {} is outside 0 to 10 ms: using {rs}", a.running_start_ms)));
        a.running_start_ms = rs;
    }
    let h = control::clamp_height_m(a.height_m);
    if h != a.height_m {
        a.notes.push(("WARN", format!("height_m {} is outside 0.5 to 2.5 m (0 = the headset's own floor estimate): using {h}", a.height_m)));
        a.height_m = h;
    }
}

/// Every setting the host takes from `airframexr.json`, by its path in the file, with the value in force (as the file would write it;
/// null = none). The defaults of harness/fixtures/settings_parity.json are this list for a host started with no flag, no variable and no file.
pub(crate) fn config_values(a: &Args) -> Vec<(&'static str, Value)> {
    let r = |v: f32| json!(((v as f64) * 1e6).round() / 1e6);   // an f32 as the decimal it was written as
    let arr = |v: &[f32]| Value::Array(v.iter().map(|x| r(*x)).collect());
    let fov = |k: usize| a.fov_override.map(|t| r(t[k])).unwrap_or(Value::Null);
    let split = match a.split_encode {
        0 => "auto",
        1 => "auto-forced",
        2 => "2",
        15 => "off",
        _ => "3",
    };
    let mask = a.encode_mask.as_ref().map(|m| {
        let eye = |pts: &Vec<[f32; 2]>| Value::Array(pts.iter().map(|p| arr(p)).collect());
        json!({ "kind": "polygon_uv_v1", "profile": m.profile, "left": eye(&m.left), "right": eye(&m.right) })
    });
    vec![
        ("video.idle_rgb", json!(format!("{:06x}", a.idle_rgb.unwrap_or(0x00FF00)))),
        ("video.encode_profile", json!(a.encode_profile.name())),
        ("video.codec", json!(a.codec.key())),
        ("video.hevc_unidir_b", json!(a.hevc_unidir_b)),
        ("video.qp_map", json!(a.qp_map.unwrap_or(nvidia_profile::QP_MAP_ENABLED))),
        ("video.split_encode", json!(split)),
        ("video.gpu_priority", json!(a.gpu_priority.unwrap_or(0))),
        ("video.running_start_ms", json!(a.running_start_ms)),
        ("video.intake_gate", json!(a.intake_gate)),
        ("video.drop_duplicate_frames", json!(a.drop_dup_frames)),
        ("video.phase_lock", json!(a.phase_lock)),
        ("video.gpu_keepalive", json!(a.gpu_keepalive)),
        ("video.frame_gen", json!(a.frame_gen.unwrap_or(false))),
        ("video.frame_gen_synthesis", json!(if a.fg_synth == 4 { "neural" } else { "edge" })),
        ("video.frame_gen_rate", json!(a.fg_rate.unwrap_or(FgRate::Half).name())),
        ("video.frame_gen_cap_fps", json!(a.fg_cap_fps.unwrap_or(0.0))),
        ("video.frame_gen_neural_scale", json!(a.fg_neural_scale)),
        ("video.fov_override", json!(a.fov_override.is_some())),
        ("video.fov_outer", fov(0)),
        ("video.fov_inner", fov(1)),
        ("video.fov_upper", fov(2)),
        ("video.fov_lower", fov(3)),
        ("video.fov_render_quality", r(a.fov_quality)),
        ("video.client_box", json!(a.client_box)),
        ("video.client_sharpen", json!(a.client_sharpen)),
        ("video.encode_mask", json!(mask)),
        ("video.mask_fill", json!(a.mask_fill.unwrap_or(false))),
        ("debug", json!(a.debug.unwrap_or(false))),
        ("log_level", json!(a.log_level.as_deref().unwrap_or("info"))),
        ("display.gamma", r(a.gamma.unwrap_or(1.0))),
        ("display.brightness", r(a.color[0])),
        ("display.contrast", r(a.color[1])),
        ("display.saturation", r(a.color[2])),
        ("display.sharpening", r(a.color[3])),
        ("headset.height_m", r(a.height_m)),
        ("controls.recenter_key", json!(a.recenter_key)),
        ("controllers.hand_rotation_deg", arr(&a.hand_rotation_deg)),
        ("controllers.hand_position_m", arr(&a.hand_position_m)),
    ]
}

/// Two JSON values that say the same (2 and 2.0 are the same number; an f32 and the decimal it was written as).
pub(crate) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() < 1e-6,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| same_value(p, q))),
        _ => a == b,
    }
}

/// The host's effective configuration, for one log line and one event at its start: every setting that is not at its built-in default
/// with where it came from (`defaults` = `parse_args_from` of nothing, with `Settings::default()` applied), the frame-identity lab arm
/// and an explicit --fps likewise, and every AIRFRAMEXR_* / OVRSHIM_* variable of the environment (`env_vars`: also the ones the C++
/// library and the shim's lab switches read by themselves). Returns (the line, the event's data).
pub(crate) fn effective_config(a: &Args, defaults: &Args, env_vars: &[(String, String)]) -> (String, Value) {
    let mut changed: Vec<(String, Value, &'static str)> = vec![];
    for ((key, value), (_, default)) in config_values(a).into_iter().zip(config_values(defaults)) {
        if !same_value(&value, &default) {
            // (a value that differs with no source recorded cannot happen: every assignment records one; "default" would say so)
            changed.push((key.to_string(), value, a.sources.get(key).map(|s| s.name()).unwrap_or("default")));
        }
    }
    if a.lab_identity != defaults.lab_identity {
        changed.push(("lab_identity".into(), json!(a.lab_identity), "flag"));
    }
    if a.fps_explicit {
        changed.push(("fps".into(), json!(a.fps), "flag"));
    }
    let mut env: Vec<&(String, String)> = env_vars.iter().filter(|(k, _)| k.starts_with("AIRFRAMEXR_") || k.starts_with("OVRSHIM_")).collect();
    env.sort();
    // the mask is 30 to 130 points: its profile name stands for it in the line (the event has it whole)
    let short = |k: &str, v: &Value| if k == "video.encode_mask" { format!("mask of '{}'", v["profile"].as_str().unwrap_or("")) } else { v.to_string() };
    let line = format!("effective configuration: {}; environment: {}",
        if changed.is_empty() { "every setting at its default".to_string() } else { changed.iter().map(|(k, v, s)| format!("{k}={} ({s})", short(k, v))).collect::<Vec<_>>().join(", ") },
        if env.is_empty() { "no AIRFRAMEXR_* or OVRSHIM_* variable".to_string() } else { env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ") });
    let data = json!({
        "changed": changed.iter().map(|(k, v, s)| json!({ "key": k, "value": v, "source": s })).collect::<Vec<_>>(),
        "environment": env.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<String, Value>>(),
    });
    (line, data)
}

/// "r,g,b" (0-255 each) or "RRGGBB" -> 0xRRGGBB
fn parse_rgb(v: &str) -> Result<u32, String> {
    let parts: Vec<&str> = v.split(',').map(str::trim).collect();
    match parts.as_slice() {
        [r, g, b] => {
            let c = |x: &str| x.parse::<u8>().map(u32::from).map_err(|e| format!("--idle-rgb {v}: {e}"));
            Ok((c(r)? << 16) | (c(g)? << 8) | c(b)?)
        }
        [hex] if hex.len() == 6 => u32::from_str_radix(hex, 16).map_err(|e| format!("--idle-rgb {v}: {e}")),
        _ => Err(format!("--idle-rgb r,g,b or RRGGBB, got {v}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Source::{Env, Flag, Json, Profile};

    /// A host's configuration from a command line, an environment and a settings file (the file's content), as main.rs builds it.
    fn resolved(flags: &[&str], env: &[(&str, &str)], settings: Value) -> Args {
        let argv = ["--live"].iter().chain(flags).map(|s| s.to_string());
        let mut a = parse_args_from(argv, &|k| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())).unwrap();
        let st = settings::from_value(&settings, &mut a.notes);
        apply_settings(&mut a, &st);
        a
    }

    fn value_of(a: &Args, key: &str) -> Value {
        config_values(a).into_iter().find(|(k, _)| *k == key).unwrap_or_else(|| panic!("{key} is not a configuration key")).1
    }

    /// `{"video": {"x": v}}` for "video.x", `{"x": v}` for "x"
    fn file_with(key: &str, v: Value) -> Value {
        match key.split_once('.') {
            Some((section, name)) => json!({ section: { name: v } }),
            None => json!({ key: v }),
        }
    }

    /// One way to give a key a value, and the value it must then have.
    struct Way {
        source: Source,
        flags: &'static [&'static str],
        env: Option<(&'static str, &'static str)>,
        json: Option<Value>,
        expected: Value,
    }
    fn flag(flags: &'static [&'static str], expected: Value) -> Way { Way { source: Flag, flags, env: None, json: None, expected } }
    fn env(name: &'static str, value: &'static str, expected: Value) -> Way { Way { source: Env, flags: &[], env: Some((name, value)), json: None, expected } }
    fn file(v: Value, expected: Value) -> Way { Way { source: Json, flags: &[], env: None, json: Some(v), expected } }
    fn same(v: Value) -> Way { file(v.clone(), v) }

    #[test]
    fn every_key_follows_flag_then_environment_then_settings_file_then_default() {
        let mask = json!({ "kind": "polygon_uv_v1", "profile": "t", "left": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]], "right": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]] });
        // every key with more than one source, its sources in the documented order (the highest first); the values differ between
        // neighbours wherever the key has more than two values
        let table: Vec<(&str, Vec<Way>)> = vec![
            ("video.running_start_ms", vec![flag(&["--running-start-ms", "1"], json!(1.0)), same(json!(4.0))]),
            ("headset.height_m", vec![flag(&["--height-m", "1.6"], json!(1.6)), same(json!(1.8))]),
            ("video.frame_gen_synthesis", vec![flag(&["--frame-gen-synthesis", "edge"], json!("edge")), env("AIRFRAMEXR_FG_SYNTH", "neural", json!("neural")), same(json!("edge"))]),
            ("video.qp_map", vec![flag(&["--qp-map", "off"], json!(false)), env("AIRFRAMEXR_QP_MAP", "1", json!(true)), same(json!(false))]),
            ("video.qp_map", vec![flag(&["--qp-map", "on"], json!(true)), env("AIRFRAMEXR_QP_MAP", "off", json!(false)), same(json!(true))]),
            ("video.drop_duplicate_frames", vec![flag(&["--drop-duplicate-frames"], json!(true)), same(json!(false))]),
            ("video.drop_duplicate_frames", vec![same(json!(true))]),
            ("video.intake_gate", vec![env("AIRFRAMEXR_INTAKE_GATE", "0", json!(false)), same(json!(true))]),
            ("video.intake_gate", vec![env("AIRFRAMEXR_INTAKE_GATE", "1", json!(true)), same(json!(false))]),
            ("video.phase_lock", vec![env("AIRFRAMEXR_PHASE_LOCK", "0", json!(false)), same(json!(true))]),
            ("video.phase_lock", vec![env("AIRFRAMEXR_PHASE_LOCK", "1", json!(true)), same(json!(false))]),
            ("video.frame_gen", vec![flag(&["--frame-gen", "on"], json!(true)), env("AIRFRAMEXR_FRAME_GEN", "0", json!(false)), same(json!(true))]),
            ("video.frame_gen_rate", vec![flag(&["--frame-gen-rate", "third"], json!("third")), env("AIRFRAMEXR_FG_RATE", "half", json!("half")), same(json!("third"))]),
            ("video.frame_gen_cap_fps", vec![flag(&["--frame-gen-cap", "30"], json!(30)), env("AIRFRAMEXR_FG_CAP_FPS", "40", json!(40)), same(json!(50))]),
            ("video.gpu_priority", vec![flag(&["--gpu-priority", "2"], json!(2)), env("AIRFRAMEXR_GPU_PRIORITY", "3", json!(3)), same(json!(4))]),
            ("video.gpu_keepalive", vec![flag(&["--gpu-keepalive", "30"], json!(30)), same(json!(50))]),
            ("video.idle_rgb", vec![flag(&["--idle-rgb", "010203"], json!("010203")), same(json!("0a0b0c"))]),
            ("video.mask_fill", vec![flag(&["--mask-fill", "on"], json!(true)), same(json!(false))]),
            ("video.split_encode", vec![flag(&["--split-encode", "2"], json!("2")), same(json!("off"))]),
            ("video.encode_profile", vec![flag(&["--encode-profile", "foveated"], json!("foveated")), same(json!("qp-map"))]),
            ("video.codec", vec![flag(&["--codec", "hevc"], json!("hevc")), same(json!("av1"))]),
            ("video.hevc_unidir_b", vec![flag(&["--hevc-unidir-b", "off"], json!(false)), env("AIRFRAMEXR_NVENC_UNIDIR_B", "1", json!(true)), same(json!(false))]),
            ("video.hevc_unidir_b", vec![flag(&["--hevc-unidir-b", "on"], json!(true)), env("AIRFRAMEXR_NVENC_UNIDIR_B", "0", json!(false)), same(json!(true))]),
            ("debug", vec![flag(&["--debug"], json!(true)), same(json!(false))]),
            ("log_level", vec![flag(&["--log-level", "warn"], json!("warn")), same(json!("verbose"))]),
            ("video.fov_render_quality", vec![flag(&["--fov-quality", "0.25"], json!(0.25)), same(json!(0.75))]),
            ("video.client_box", vec![flag(&["--client-box", "1,1,1,1"], json!([1.0, 1.0, 1.0, 1.0])), same(json!([1.5, 1.5, 1.5, 1.5]))]),
            ("video.encode_mask", vec![flag(&["--encode-mask", "off"], Value::Null), same(mask)]),
        ];
        let defaults = default_config();
        for (key, ways) in &table {
            // every combination of the key's sources: the highest one present decides, and is recorded as the source
            for subset in 0u32..(1 << ways.len()) {
                let present: Vec<&Way> = ways.iter().enumerate().filter(|(i, _)| subset & (1 << i) != 0).map(|(_, w)| w).collect();
                let flags: Vec<&str> = present.iter().flat_map(|w| w.flags.iter().copied()).collect();
                let envs: Vec<(&str, &str)> = present.iter().filter_map(|w| w.env).collect();
                let settings = present.iter().find_map(|w| w.json.clone()).map(|v| file_with(key, v)).unwrap_or(json!({}));
                let a = resolved(&flags, &envs, settings);
                let names: Vec<&str> = present.iter().map(|w| w.source.name()).collect();
                match present.first() {
                    Some(winner) => {
                        assert!(same_value(&value_of(&a, key), &winner.expected), "{key} given by {names:?}: {} instead of {}", value_of(&a, key), winner.expected);
                        assert_eq!(a.sources.get(key), Some(&winner.source), "{key} given by {names:?}");
                    }
                    None => {
                        assert!(same_value(&value_of(&a, key), &value_of(&defaults, key)), "{key} with no source: {}", value_of(&a, key));
                        assert_eq!(a.sources.get(key), None, "{key} with no source");
                    }
                }
                assert!(a.notes.is_empty(), "{key} given by {names:?}: {:?}", a.notes);
            }
        }
        // the table has every key that a flag or a variable can give
        for (_, key) in FLAG_KEYS {
            assert!(table.iter().any(|(k, _)| k == &key), "{key} has a flag and is not in the precedence table");
        }
    }

    #[test]
    fn full_frame_sends_the_frame_as_rendered_and_the_codec_is_a_setting() {
        let mask = json!({ "kind": "polygon_uv_v1", "profile": "p", "left": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]], "right": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]] });
        let a = resolved(&[], &[], json!({ "video": { "encode_profile": "full-frame", "encode_mask": mask, "codec": "AV1" } }));
        assert_eq!(a.encode_profile, nvidia_profile::EncodeProfile::FullFrame);
        assert_eq!((value_of(&a, "video.qp_map"), a.encode_mask.is_none(), a.split_encode), (json!(false), true, 3));
        assert!(a.notes.iter().any(|(_, n)| n.contains("full-frame")), "the dropped mask is said: {:?}", a.notes);
        assert_eq!((a.codec, value_of(&a, "video.codec")), (crate::codec::Codec::Av1, json!("av1")));
        let a = resolved(&["--codec", "hevc"], &[], json!({ "video": { "codec": "av1" } }));
        assert_eq!(a.codec, crate::codec::Codec::Hevc, "the flag wins over the file");
        // 2.0.5 (audit 2026-12-17, Q2): a leftover qp_map true in the settings file does not bring the map back; the lab's flag and env still do
        let a = resolved(&[], &[], json!({ "video": { "encode_profile": "full-frame", "qp_map": true } }));
        assert_eq!(value_of(&a, "video.qp_map"), json!(false), "the retired key does not win over Full frame");
        assert!(a.notes.iter().any(|(_, n)| n.contains("video.qp_map true")), "and that is said: {:?}", a.notes);
        let a = resolved(&["--qp-map", "on"], &[], json!({ "video": { "encode_profile": "full-frame", "qp_map": false } }));
        assert_eq!(value_of(&a, "video.qp_map"), json!(true), "the lab's flag still wins over the profile");
        let a = resolved(&[], &[("AIRFRAMEXR_QP_MAP", "1")], json!({ "video": { "encode_profile": "full-frame" } }));
        assert_eq!(value_of(&a, "video.qp_map"), json!(true), "the lab's env still wins over the profile");
        let a = resolved(&[], &[], json!({ "video": { "encode_profile": "qp-map", "qp_map": false } }));
        assert_eq!(value_of(&a, "video.qp_map"), json!(false), "qp-map with an explicit off: only the mask's QP (unchanged)");
    }

    #[test]
    fn what_the_encode_profile_implies_ranks_below_every_explicit_source() {
        let mask = json!({ "kind": "polygon_uv_v1", "profile": "t", "left": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]], "right": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]] });
        // qp-map: the map on, 3 strips, the mask kept
        let a = resolved(&[], &[], json!({ "video": { "encode_profile": "qp-map", "encode_mask": mask.clone() } }));
        assert_eq!((value_of(&a, "video.qp_map"), a.sources.get("video.qp_map")), (json!(true), Some(&Profile)));
        assert_eq!((value_of(&a, "video.split_encode"), a.sources.get("video.split_encode")), (json!("3"), Some(&Profile)));
        assert!(same_value(&value_of(&a, "video.encode_mask"), &mask));
        // ... unless the settings file, the environment or the command line says otherwise
        let a = resolved(&[], &[], json!({ "video": { "encode_profile": "qp-map", "qp_map": false, "split_encode": "2" } }));
        assert_eq!((value_of(&a, "video.qp_map"), a.sources.get("video.qp_map")), (json!(false), Some(&Json)));
        assert_eq!((value_of(&a, "video.split_encode"), a.sources.get("video.split_encode")), (json!("2"), Some(&Json)));
        let a = resolved(&["--encode-profile", "qp-map"], &[("AIRFRAMEXR_QP_MAP", "0")], json!({}));
        assert_eq!((value_of(&a, "video.qp_map"), a.sources.get("video.qp_map")), (json!(false), Some(&Env)));
        // the retired full-split is read as qp-map (the map on, the mask kept), from the file with a note, from the command line too
        let a = resolved(&[], &[], json!({ "video": { "encode_profile": "full-split", "encode_mask": mask.clone() } }));
        assert_eq!((a.encode_profile, value_of(&a, "video.qp_map"), a.sources.get("video.qp_map")), (nvidia_profile::EncodeProfile::QpMap, json!(true), Some(&Profile)));
        assert!(same_value(&value_of(&a, "video.encode_mask"), &mask) && a.notes.iter().any(|(l, t)| *l == "INFO" && t.contains("full-split") && t.contains("qp-map")));
        let a = resolved(&["--encode-profile", "full_split"], &[], json!({}));
        assert_eq!(a.encode_profile, nvidia_profile::EncodeProfile::QpMap);
        let a = resolved(&["--qp-map", "off"], &[], json!({ "video": { "encode_profile": "qp-map" } }));
        assert_eq!((value_of(&a, "video.qp_map"), a.sources.get("video.qp_map")), (json!(false), Some(&Flag)));
    }

    #[test]
    fn the_start_values_have_the_live_commands_bounds() {
        // the running-start margin: 0 to 10 ms (the Advanced window's range)
        let a = resolved(&["--running-start-ms", "50"], &[], json!({}));
        assert_eq!(a.running_start_ms, 10.0);
        assert!(a.notes.iter().any(|(l, t)| *l == "WARN" && t.contains("running_start_ms 50 is outside 0 to 10 ms: using 10")), "{:?}", a.notes);
        assert_eq!(resolved(&[], &[], json!({ "video": { "running_start_ms": -3 } })).running_start_ms, 0.0);
        assert_eq!((clamp_running_start_ms(0.0), clamp_running_start_ms(2.5), clamp_running_start_ms(10.0), clamp_running_start_ms(f64::NAN)), (0.0, 2.5, 10.0, 2.0));
        // the height: 0 (the headset's own floor estimate) or 0.5 to 2.5 m, as the `height` command
        for (given, used) in [(0.0f32, 0.0f32), (-1.0, 0.0), (0.2, 0.5), (1.3, 1.3), (9.0, 2.5)] {
            assert_eq!(control::clamp_height_m(given), used);
            let a = resolved(&[], &[], json!({ "headset": { "height_m": given } }));
            assert_eq!(a.height_m, used, "height_m {given}");
            assert_eq!(a.notes.iter().any(|(l, _)| *l == "WARN"), given != used, "height_m {given}: {:?}", a.notes);
        }
        assert!(resolved(&[], &[], json!({})).notes.is_empty());
    }

    #[test]
    fn the_effective_configuration_names_what_differs_and_where_it_came_from() {
        let d = default_config();
        let (line, data) = effective_config(&d, &d, &[("PATH".into(), "x".into())]);
        assert_eq!(line, "effective configuration: every setting at its default; environment: no AIRFRAMEXR_* or OVRSHIM_* variable");
        assert_eq!(data, json!({ "changed": [], "environment": {} }));
        let a = resolved(&["--running-start-ms", "1", "--lab-identity", "2", "--fps", "100"], &[("AIRFRAMEXR_QP_MAP", "0")],
            json!({ "video": { "frame_gen": true, "frame_gen_rate": "third", "encode_profile": "qp-map", "running_start_ms": 4 }, "display": { "gamma": 1.2, "sharpening": 0.5 } }));
        let env_vars: Vec<(String, String)> = [("OVRSHIM_TRACE", "1"), ("PATH", "x"), ("AIRFRAMEXR_QP_MAP", "0"), ("AIRFRAMEXR_FG_MASK", "0")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let (line, data) = effective_config(&a, &d, &env_vars);
        assert_eq!(line, "effective configuration: video.encode_profile=\"qp-map\" (json), video.qp_map=false (env), video.running_start_ms=1.0 (flag), \
video.frame_gen=true (json), video.frame_gen_rate=\"third\" (json), display.gamma=1.2 (json), display.sharpening=0.5 (json), lab_identity=2 (flag), fps=100.0 (flag); \
environment: AIRFRAMEXR_FG_MASK=0, AIRFRAMEXR_QP_MAP=0, OVRSHIM_TRACE=1");
        assert_eq!(data["changed"].as_array().unwrap().len(), 9);
        assert_eq!(data["changed"][1], json!({ "key": "video.qp_map", "value": false, "source": "env" }));
        assert_eq!(data["environment"], json!({ "AIRFRAMEXR_FG_MASK": "0", "AIRFRAMEXR_QP_MAP": "0", "OVRSHIM_TRACE": "1" }));
        // the mask is named, not printed, in the line
        let mask = json!({ "kind": "polygon_uv_v1", "profile": "avp", "left": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]], "right": [[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]] });
        let (line, data) = effective_config(&resolved(&[], &[], json!({ "video": { "encode_mask": mask.clone() } })), &d, &[]);
        assert!(line.contains("video.encode_mask=mask of 'avp' (json)"), "{line}");
        assert!(same_value(&data["changed"][0]["value"], &mask));
    }

    // ---- harness/fixtures/settings_parity.json: the host's keys and defaults, shared with the windows' self-test ------------------

    fn parity() -> Value {
        serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../harness/fixtures/settings_parity.json"))).expect("settings_parity.json")
    }

    /// the keys of a settings file as paths ("video.frame_gen", "debug")
    fn paths(settings: &Value) -> Vec<(String, Value)> {
        let mut out = vec![];
        for (k, v) in settings.as_object().unwrap() {
            match v.as_object() {
                Some(section) if ["video", "display", "headset", "controls", "controllers"].contains(&k.as_str()) => out.extend(section.iter().map(|(n, x)| (format!("{k}.{n}"), x.clone()))),
                _ => out.push((k.clone(), v.clone())),
            }
        }
        out
    }

    #[test]
    fn the_parity_fixture_lists_exactly_the_keys_the_host_reads() {
        let p = parity();
        let sorted = |mut v: Vec<String>| { v.sort(); v };
        let host = sorted(settings::HOST_KEYS.iter().map(|(k, _)| k.to_string()).collect());
        assert_eq!(sorted(config_values(&default_config()).iter().map(|(k, _)| k.to_string()).collect()), host, "config_values against settings::HOST_KEYS");
        assert_eq!(sorted(paths(&p["settings"]).into_iter().map(|(k, _)| k).collect()), host, "the fixture's settings against the keys the host reads");
        assert_eq!(sorted(p["host_defaults"].as_object().unwrap().keys().cloned().collect()), host, "the fixture's host_defaults against the keys the host reads");
        for k in p["notes"].as_object().unwrap().keys() {
            assert!(host.contains(k), "a note for {k}, which the host does not read");
        }
    }

    #[test]
    fn the_parity_fixture_settings_are_all_read_and_none_is_a_default() {
        let p = parity();
        let a = resolved(&[], &[], p["settings"].clone());
        assert!(a.notes.is_empty(), "the fixture's settings must all be usable: {:?}", a.notes);
        for (key, written) in paths(&p["settings"]) {
            let got = value_of(&a, &key);
            assert!(same_value(&got, &written), "{key}: the file says {written}, the host has {got} (a key the loader misspells or does not read)");
            assert!(!same_value(&written, &p["host_defaults"][&key]), "{key}: the fixture's value {written} is the host's default");
            assert_eq!(a.sources.get(key.as_str()), Some(&Json), "{key}");
        }
    }

    #[test]
    fn the_parity_fixture_defaults_are_the_hosts() {
        let p = parity();
        let a = resolved(&[], &[], json!({}));
        for (key, value) in config_values(&a) {
            assert!(same_value(&value, &p["host_defaults"][key]), "{key}: the host's default is {value}, the fixture says {}", p["host_defaults"][key]);
        }
        assert!(a.sources.is_empty(), "{:?}", a.sources);
        // and it is what `effective_config` compares with
        assert!(config_values(&a).iter().zip(config_values(&default_config())).all(|((_, x), (_, y))| same_value(x, &y)));
    }
}
