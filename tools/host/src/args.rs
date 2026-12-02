//! The host's command line and what `config/airframexr.json` adds to it: flags win over the settings file, the settings file over the defaults.
use crate::{fov, nvidia_profile, phase, pipeline::FgRate, settings};
use std::{fs, path::PathBuf};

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
    pub(crate) drop_dup_frames_flag: bool,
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
    pub(crate) fov_quality_explicit: bool,
    /// 4 = neural (the default: the edge synthesis's output pass composing from RIFE 4.4's fields; the edge synthesis draws an output when the
    /// network is not there), 1 = edge, the edge-aware synthesis from the optical flow (the user's fallback) (`video.frame_gen_synthesis`,
    /// `--frame-gen-synthesis`, env AIRFRAMEXR_FG_SYNTH)
    pub(crate) fg_synth: i32,
    /// the neural network's input scale (`video.frame_gen_neural_scale`, computed by the launcher's session compile); None = the generator's 0.5
    pub(crate) fg_neural_scale: Option<f64>,
    /// scripted controller input for unattended runs (harness): (seconds after game start, hand, click mask, trigger)
    pub(crate) auto_input: Vec<(f64, usize, u32, f32)>,
    pub(crate) qp_map: Option<bool>,
    pub(crate) dump_qpmap: Option<PathBuf>,
    /// the mask (docs/PLAN_1_4_FOUNDATION.md F1): settings `video.encode_mask` (the session compile), or `--encode-mask <file|off>` (the lab; wins)
    pub(crate) encode_mask: Option<fov::EncodeMask>,
    pub(crate) encode_mask_explicit: bool,
    /// F2: the hidden blocks cleared to black before NVENC (`--mask-fill`, settings `video.mask_fill`, stdin `mask_fill`); default off
    pub(crate) mask_fill: Option<bool>,
    pub(crate) idle_rgb: Option<u32>,
    pub(crate) gpu_priority: Option<i64>,
    pub(crate) encode_profile: nvidia_profile::EncodeProfile,
    pub(crate) split_explicit: bool,
    pub(crate) profile_explicit: bool,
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
    let mut a = Args {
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
        drop_dup_frames_flag: false,
        lab_identity: 3,
        fov_quality: 0.0,
        fov_override: None,
        client_box: None,
        client_sharpen: true,
        settings_file: None,
        fov_quality_explicit: false,
        fg_synth: 4,
        fg_neural_scale: None,
        auto_input: vec![],
        qp_map: None,
        encode_mask: None,
        encode_mask_explicit: false,
        mask_fill: None,
        dump_qpmap: None,
        idle_rgb: None,
        gpu_priority: None,
        encode_profile: nvidia_profile::EncodeProfile::Session,
        split_explicit: false,
        profile_explicit: false,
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
        bench_scene: None,
        #[cfg(feature = "simrig")]
        simrig: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().ok_or(format!("missing value for {k}"));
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
            "--encode-profile" => {
                a.encode_profile = nvidia_profile::EncodeProfile::parse(&v()?)?;
                a.profile_explicit = true;
            }
            "--split-encode" => {
                // NVENC split-frame encoding across several NVENC engines (single session, single bitstream)
                a.split_explicit = true;
                a.split_encode = parse_split(&v()?)?;
            }
            "--qp-map" => {
                a.qp_map = Some(match v()?.as_str() {
                    "on" | "1" => true,
                    "off" | "0" => false,
                    o => return Err(format!("--qp-map on|off, got {o}")),
                })
            }
            "--dump-qpmap" => a.dump_qpmap = Some(v()?.into()),
            "--encode-mask" => {
                let f = v()?;
                a.encode_mask_explicit = true;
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
            "--drop-duplicate-frames" => a.drop_dup_frames_flag = true,
            "--lab-identity" => a.lab_identity = v()?.parse::<u32>().map_err(|e| format!("--lab-identity: {e}"))?.min(3),
            "--frame-gen" => a.frame_gen = Some(parse_on_off("--frame-gen", &v()?)?),
            "--frame-gen-rate" => a.fg_rate = Some(FgRate::parse(&v()?).ok_or("--frame-gen-rate: third | half")?),
            "--settings" => a.settings_file = Some(v()?.into()),   // lab: the settings file of an installed host, without --install-dir (1.4-foundation E4)
            "--fov-scale" | "--fov-override" | "--fov-ceiling" => {
                return Err(format!("{k} was removed in 1.4-foundation (E4): the restriction comes from the settings (video.fov_override, fov_outer .. fov_lower; lab: --settings <file>)"));
            }
            "--fov-quality" => {   // lab: where the game's render size sits between the floor and the ceiling, 0..1
                a.fov_quality = fov::render_quality(v()?.parse::<f64>().map_err(|e| format!("{e}"))?);
                a.fov_quality_explicit = true;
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
    // environment equivalents (the lab sets them without touching a scenario's command line)
    if a.gpu_priority.is_none() {
        if let Ok(v) = std::env::var("AIRFRAMEXR_GPU_PRIORITY") {
            a.gpu_priority = Some(v.parse().map_err(|e| format!("AIRFRAMEXR_GPU_PRIORITY: {e}"))?);
        }
    }
    if a.frame_gen.is_none() {
        if let Ok(v) = std::env::var("AIRFRAMEXR_FRAME_GEN") {
            a.frame_gen = Some(v != "0" && !v.eq_ignore_ascii_case("off") && !v.eq_ignore_ascii_case("false"));
        }
    }
    if a.fg_rate.is_none() {
        if let Ok(v) = std::env::var("AIRFRAMEXR_FG_RATE") {
            a.fg_rate = FgRate::parse(&v);
        }
    }
    if a.fg_cap_fps.is_none() {
        a.fg_cap_fps = std::env::var("AIRFRAMEXR_FG_CAP_FPS").ok().and_then(|v| v.parse::<f64>().ok()).map(|v| v.clamp(0.0, 240.0));
    }
    if let Some(v) = std::env::var("AIRFRAMEXR_FG_SYNTH").ok().and_then(|v| parse_fg_synth(&v).ok()) {
        a.fg_synth = v;
    }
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

fn parse_fg_synth(v: &str) -> Result<i32, String> {
    match v.to_ascii_lowercase().as_str() {
        "neural" | "4" => Ok(4),
        "edge" | "1" => Ok(1),
        // removed in 1.5.0 (the edge synthesis beat them: docs/FRAME_GENERATION.md): an older setting draws with the edge synthesis
        "edge-blend" | "2" | "classic" | "crossfade" | "0" => Ok(1),
        o => Err(format!("--frame-gen-synthesis neural|edge, got {o}")),
    }
}

fn parse_split(v: &str) -> Result<i64, String> {
    Ok(match v {
        "auto" => 0,
        "auto-forced" => 1,
        "2" | "two" => 2,
        "3" | "three" => 3,
        "off" => 15,
        o => return Err(format!("--split-encode auto|auto-forced|2|3|off, got {o}")),
    })
}

/// Fills what the command line left open from `config/airframexr.json`, then applies the encode profile's implications.
pub(crate) fn apply_settings(a: &mut Args, st: &settings::Settings) {
    if let Some(v) = st.running_start_ms {
        a.running_start_ms = v;
    }
    a.drop_dup_frames = a.drop_dup_frames_flag || st.drop_duplicate_frames.unwrap_or(false);
    if let Some(v) = st.intake_gate {
        if std::env::var_os("AIRFRAMEXR_INTAKE_GATE").is_none() {
            std::env::set_var("AIRFRAMEXR_INTAKE_GATE", if v { "1" } else { "0" });
        }
    }
    // video.phase_margin_ms (written by the Diagnose window's margin advice until 1.5.0) is no longer read: it was computed for the old lock's
    // statistic (the earliest arrivals), which 1.5.1 replaced (phase.rs); AIRFRAMEXR_PHASE_MARGIN_MS stays for tests
    if a.gpu_keepalive.is_none() {
        a.gpu_keepalive = st.gpu_keepalive.map(|d| d as i32);
    }
    phase::configure(st.phase_lock.unwrap_or(true));
    if a.frame_gen.is_none() {
        a.frame_gen = st.frame_gen;
    }
    if a.fg_rate.is_none() {
        a.fg_rate = st.frame_gen_rate.as_deref().and_then(FgRate::parse);
    }
    if a.fg_cap_fps.is_none() {
        a.fg_cap_fps = st.frame_gen_cap_fps.map(|v| v.clamp(0.0, 240.0));
    }
    if let (Some(true), Some(o), Some(i), Some(u), Some(l)) = (st.fov_override, st.fov_outer, st.fov_inner, st.fov_upper, st.fov_lower) {
        a.fov_override = Some([o as f32, i as f32, u as f32, l as f32]);
    }
    if !a.fov_quality_explicit {
        // the slider counts with a restriction or with a ceiling above the stream (the stream fitted to the headset's window), so it is read whatever the override
        if let Some(q) = st.fov_render_quality {
            a.fov_quality = fov::render_quality(q);
        }
    }
    if a.client_box.is_none() {
        a.client_box = st.client_box;   // the lab flag --client-box wins
    }
    a.client_sharpen = st.client_sharpen.unwrap_or(true);
    if let Some(v) = st.frame_gen_synthesis.as_deref().and_then(|v| parse_fg_synth(v).ok()) {
        a.fg_synth = v;
    }
    if a.fg_neural_scale.is_none() {
        a.fg_neural_scale = st.frame_gen_neural_scale.map(|v| v.clamp(0.1, 1.0));
    }
    if a.idle_rgb.is_none() {
        a.idle_rgb = st.idle_rgb;
    }
    if a.gpu_priority.is_none() {
        a.gpu_priority = st.gpu_priority;
    }
    if a.qp_map.is_none() {
        a.qp_map = st.qp_map;
    }
    if !a.encode_mask_explicit {
        a.encode_mask = st.encode_mask.clone();
    }
    if a.mask_fill.is_none() {
        a.mask_fill = st.mask_fill;
    }
    if !a.split_explicit {
        if let Some(m) = st.split_encode.as_deref().and_then(|m| parse_split(m).ok()) {
            a.split_encode = m;
            a.split_explicit = true;
        }
    }
    if !a.profile_explicit {
        if let Some(p) = st.encode_profile.as_deref().and_then(|p| nvidia_profile::EncodeProfile::parse(p).ok()) {
            a.encode_profile = p;
        }
    }
    if a.debug.is_none() {
        a.debug = st.debug;
    }
    if a.log_level.is_none() {
        a.log_level = st.log_level.clone();
    }
    if a.gamma.is_none() {
        a.gamma = st.gamma;
    }
    if let Some(k) = st.recenter_key.clone() {
        a.recenter_key = k;
    }
    if let Some(h) = st.height_m {
        a.height_m = h;
    }
    if let Some(r) = st.hand_rotation_deg {
        a.hand_rotation_deg = r;
    }
    if let Some(p) = st.hand_position_m {
        a.hand_position_m = p;
    }
    if a.encode_profile == nvidia_profile::EncodeProfile::FullSplit {
        // whole frame, straight to the encoder engines: no QP map, 3 strips (explicit --qp-map / --split-encode still win)
        if a.qp_map.is_none() {
            a.qp_map = Some(false);
        }
        if !a.split_explicit {
            a.split_encode = 3;
        }
        // no foveation means no mask either (the owner's two choices: foveated from the mask, or none); the lab flag still wins
        if !a.encode_mask_explicit {
            a.encode_mask = None;
        }
    }
    if a.encode_profile == nvidia_profile::EncodeProfile::QpMap {
        // the whole frame, foveated by the QP map alone: the map on (an explicit --qp-map off still wins: then only the mask's QP is left),
        // 3 strips like full-split, and the mask kept (it travels in the same map)
        if a.qp_map.is_none() {
            a.qp_map = Some(true);
        }
        if !a.split_explicit {
            a.split_encode = 3;
        }
    }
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
