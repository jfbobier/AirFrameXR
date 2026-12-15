//! Hardcoded NVIDIA encoder profile. This project targets NVENC only, so every "video encoder" parameter ALVR would normally
//! interpret from the session is fixed here; everything else in the session (the bitrate's number, buffering, foveation geometry,
//! controllers, network, ...) is still read from session.json and handled by the server core (alvr/) as usual.
//!
//! The bitrate is constant by construction (the refactor after 1.5.4 removed ALVR's adaptive bitrate): NVENC runs CBR with a VBV of 1.1
//! frames (no frame much above the per-frame budget, key frames included: lowDelayKeyFrameScale 1, an endless GOP, an IDR only when the
//! headset asks for one), and the rate fill loop (encoder.rs RateFill) raises NVENC's target when the content leaves the setting
//! unfilled. A session that asks for ALVR's adaptive mode is rewritten to the constant one here (`apply_to_session`).
//!
//! The profile is applied in two places so server_core (which negotiates codec/bit depth/range with the client) and the NVENC
//! code (which reads `openvr_config`-style numeric keys) always agree:
//!  * `apply_to_session`: patches `session_settings.video` on disk before ALVR initialises, logging every value it overrides (and one
//!    value of `session_settings.connection`: ALVR's video queue depth, `VIDEO_QUEUE_FRAMES`).
//!  * `NVH_KEYS`: pushed into the encoder through `nvh_set`.
//! To tune an encoder parameter, change it here (one place). Current values equal the author's session baseline.
use serde_json::{json, Value};
use std::path::Path;

/// (path below `session_settings.video`, forced value)
fn session_profile() -> Vec<(&'static str, Value)> {
    vec![
        ("encoder_config.rate_control_mode.variant", json!("Cbr")),
        ("encoder_config.h264_profile.variant", json!("High")),
        ("encoder_config.entropy_coding.variant", json!("Cabac")),
        ("encoder_config.filler_data", json!(false)),
        ("encoder_config.enable_vbaq", json!(false)),
        ("encoder_config.use_10bit", json!(true)),
        ("encoder_config.server_overrides_use_10bit", json!(true)),
        ("encoder_config.use_full_range", json!(true)),
        ("encoder_config.server_overrides_use_full_range", json!(true)),
        ("encoder_config.hdr.enable_hdr", json!(false)),
        ("encoder_config.hdr.server_overrides_enable_hdr", json!(true)),
        ("encoder_config.hdr.force_hdr_srgb_correction", json!(false)),
        ("encoder_config.hdr.clamp_hdr_extended_range", json!(false)),
        ("encoder_config.nvenc.quality_preset.variant", json!(format!("P{}", nvenc_preset()))),
        ("encoder_config.nvenc.tuning_preset.variant", json!("LowLatency")),
        ("encoder_config.nvenc.multi_pass.variant", json!("Disabled")),
        ("encoder_config.nvenc.adaptive_quantization_mode.variant", json!("Spatial")),
        ("encoder_config.nvenc.low_delay_key_frame_scale", json!(-1)),
        ("encoder_config.nvenc.refresh_rate", json!(-1)),
        ("encoder_config.nvenc.enable_intra_refresh", json!(false)),
        ("encoder_config.nvenc.intra_refresh_period", json!(-1)),
        ("encoder_config.nvenc.intra_refresh_count", json!(-1)),
        ("encoder_config.nvenc.max_num_ref_frames", json!(-1)),
        ("encoder_config.nvenc.gop_length", json!(-1)),
        ("encoder_config.nvenc.p_frame_strategy", json!(-1)),
        ("encoder_config.nvenc.rate_control_mode", json!(-1)),
        ("encoder_config.nvenc.rc_buffer_size", json!(-1)),
        ("encoder_config.nvenc.rc_initial_delay", json!(-1)),
        ("encoder_config.nvenc.rc_max_bitrate", json!(-1)),
        ("encoder_config.nvenc.rc_average_bitrate", json!(-1)),
        ("encoder_config.nvenc.enable_weighted_prediction", json!(false)),
        ("encoder_config.software.force_software_encoding", json!(false)),
        // a constant bitrate at the stream's nominal rate (the mode itself: `constant_bitrate`, below)
        ("bitrate.adapt_to_framerate.enabled", json!(false)),
    ]
}

/// The session's bitrate mode made constant: a session that says `Adaptive` (imported ALVR settings, a hand edit) is given the constant
/// mode at its maximum throughput when that is set, else at its own constant value. Returns the line to log when it changed something.
fn constant_bitrate(video: &mut Value) -> Option<String> {
    let mode = &mut video["bitrate"]["mode"];
    if mode["variant"].as_str() != Some("Adaptive") {
        return None;
    }
    let max = &mode["Adaptive"]["max_throughput_mbps"];
    let (mbps, from) = match (max["enabled"].as_bool(), max["content"].as_u64()) {
        (Some(true), Some(m)) if m > 0 => (m, "its maximum throughput"),
        _ => (mode["ConstantMbps"].as_u64().filter(|m| *m > 0).unwrap_or(100), "its constant value"),
    };
    mode["variant"] = json!("ConstantMbps");
    mode["ConstantMbps"] = json!(mbps);
    Some(format!("bitrate.mode: session=Adaptive forced=ConstantMbps {mbps} ({from}; AirFrameXR streams at a constant bitrate)"))
}

/// The NVENC preset in force: the profile's (P4) or env AIRFRAMEXR_NVENC_PRESET=1..7 (3 = the 2.0.x value, for a headset A/B).
pub fn nvenc_preset() -> i64 {
    std::env::var("AIRFRAMEXR_NVENC_PRESET").ok().and_then(|v| v.trim().parse::<i64>().ok()).filter(|p| (1..=7).contains(p))
        .unwrap_or_else(|| NVH_KEYS.iter().find(|(k, _)| *k == "nvenc_quality_preset").map(|(_, v)| *v).unwrap_or(4))
}

/// HEVC unidirectional B-frames (both references in the past, coded in display order): off unless env AIRFRAMEXR_NVENC_UNIDIR_B=1. Experimental:
/// measured +0.4 dB over P4 for +0.3..0.6 ms on the 5090 (2026-12-14), the headsets' decoders not yet tried; with P3 it loses 0.7 dB.
pub fn nvenc_unidir_b() -> i64 {
    std::env::var("AIRFRAMEXR_NVENC_UNIDIR_B").ok().and_then(|v| v.trim().parse::<i64>().ok()).filter(|v| *v == 1).unwrap_or(0)
}

/// Numeric keys for the NVENC code (same names as ALVR's `openvr_config`). Booleans are 0/1.
pub const NVH_KEYS: &[(&str, i64)] = &[
    ("codec", 1), // HEVC
    ("use_10bit_encoder", 1),
    ("use_full_range_encoding", 1),
    ("enable_hdr", 0),
    ("nvenc_quality_preset", 4), // P4 (the 5090 and 3080 Ti benches of 2026-12-14: +1 dB at the same encode time on the 5090; env AIRFRAMEXR_NVENC_PRESET=1..7 overrides)
    ("rate_control_mode", 0),    // CBR
    ("filler_data", 0),
    ("entropy_coding", 0), // CABAC
    ("nvenc_tuning_preset", 2), // low latency
    ("nvenc_multi_pass", 0),
    ("nvenc_adaptive_quantization_mode", 1), // spatial
    ("nvenc_low_delay_key_frame_scale", -1),
    ("nvenc_refresh_rate", -1),
    ("enable_intra_refresh", 0),
    ("intra_refresh_period", -1),
    ("intra_refresh_count", -1),
    ("max_num_ref_frames", -1),
    ("gop_length", -1),
    ("p_frame_strategy", -1),
    ("nvenc_rate_control_mode", -1),
    ("rc_buffer_size", -1),
    ("rc_initial_delay", -1),
    ("rc_max_bitrate", -1),
    ("rc_average_bitrate", -1),
    ("nvenc_enable_weighted_prediction", 0),
];

/// QP delta map (HEVC per-CTB QP offsets): lower QP in the foveal region, higher in the periphery; rate control keeps the bitrate,
/// so the center gains quality at the periphery's expense. Overridable at run time: `--qp-map on|off` or env `AIRFRAMEXR_QP_MAP=0|1`.
pub const QP_MAP_ENABLED: bool = true;
pub const QP_MAP_CENTER_DELTA: i64 = -3;
pub const QP_MAP_EDGE_DELTA: i64 = 6;
/// The map's constants are HEVC QP; AV1's map is in AV1's q index, about four times as fine: four times the constants give the same centre gain for
/// less periphery loss (5090 calibration 2026-12-14, `qpcal` plan: whole frame HEVC -3/+6 centre +4.20 / periphery -1.12 dB, AV1 -12/+24 +4.24 /
/// -0.93; warped +2.14 against +2.07; docs/PLAN_CODEC_GENERIC_ENCODER.md 4.3).
pub const QP_MAP_AV1_SCALE: i64 = 4;
pub fn qp_map_center_delta(codec: crate::codec::Codec) -> i64 {
    QP_MAP_CENTER_DELTA * if codec == crate::codec::Codec::Av1 { QP_MAP_AV1_SCALE } else { 1 }
}
pub fn qp_map_edge_delta(codec: crate::codec::Codec) -> i64 {
    QP_MAP_EDGE_DELTA * if codec == crate::codec::Codec::Av1 { QP_MAP_AV1_SCALE } else { 1 }
}
/// width of the center->edge ramp, in units of the center region's half size (0.3 = hard edge, 1.0 = gentle)
pub const QP_MAP_TRANSITION: f64 = 1.0;
/// The same ramp for the whole frame (the `qp-map` profile), where the map is the only foveation: at equal bits the narrower ramp gave the
/// centre +4.3 dB and the periphery -1.2 dB against +3.3 / -1.5 for 1.0 (RTX 5090, 2026-12-04, docs/QP_MAP_TUNING.md: better on both; owner:
/// "pick the one that gets a slight advantage"). Measured on the unwarped frame only, so the warp's map keeps 1.0. Not judged on a headset.
pub const QP_MAP_TRANSITION_FULL_FRAME: f64 = 0.25;

/// The band past the encode mask's outline, as a fraction of the eye's source width, over which a hidden block's QP climbs from its own ramp
/// value to +51 (nvh.cpp nvh_build_qp_map); frame generation draws the same band (framegen.cpp SetMask). 0 = 1.4.1's cliff (+51 right past the
/// outline, and frame generation stopped 2 px past it: the corners kept an old frame). Owner 2026-11-21 after Gears of War E-Day: "too aggressive,
/// a little bit more gradual"; 0.10 = about 190 source px on the Vision Pro's 1920 px stream eye. Lab A/B: env AIRFRAMEXR_MASK_BAND=<fraction>.
pub const MASK_QP_BAND: f64 = 0.10;

/// The cap of the rate fill loop (encoder.rs RateFill; owner 2026-11-21: "the encoder fills the setting", the loop chosen over a fixed factor).
/// NVENC's low-latency CBR with ALVR's VBV of 1.1 frames (VideoEncoderNVENC.cpp) keeps every frame under 1.1 x the per-frame budget and produced
/// about 77 % of its target in games: the medians of the 10 s windows at 275 Mbps / 100 Hz on the 5090 were 0.78 (Gears of War E-Day, 2026-11-21),
/// 0.77 (SWGR, 11-14), 0.76 (AC Black Flag, 10-30), windows 0.53-0.99; the bench scene fills 0.96-1.00 (1920 x 2368 per eye, 100-357 Mbps). With a
/// constant bitrate the loop gives NVENC the setting x k, k in [1, RATE_FILL], so the stream averages the setting; content that already fills it
/// gets k = 1 (no overshoot). Not applied to the benchmarks (their bitrate is the
/// measurement). Lab A/B: env AIRFRAMEXR_RATE_FILL=<cap> (1 = off).
/// The cap was 1.30 until 2026-12-04: on SWGR (RTX 5090, 275 Mbps, 2026-12-03) the loop sat at it and the stream still averaged 236-249 Mbps
/// with the warp and 216 with the whole frame (the QP map's deltas are added after rate control). 2.0 since (owner: "stay close to the constant
/// bitrate defined in settings"); lab, RTX 5090, 250 Mbps at 100 Hz: 247.7 and 248.6 Mbps produced, frames p95 1.13 / p99 1.20 x the budget, the
/// same distribution as before. The loop comes down in one window when the content gets harder (RateFill::update). Tried the same day and
/// removed: the VBV held at 1.1 frames of the setting while the target rose; it changed no frame size and needed k 1.55-1.78 where 1.03 did.
pub const RATE_FILL: f64 = 2.0;

fn env_f64(name: &str) -> Option<f64> {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

/// The mask band in force: AIRFRAMEXR_MASK_BAND (0..1) or MASK_QP_BAND.
pub fn mask_band() -> f64 {
    env_f64("AIRFRAMEXR_MASK_BAND").map(|v| v.clamp(0.0, 1.0)).unwrap_or(MASK_QP_BAND)
}

/// The rate fill loop's cap for a constant bitrate: AIRFRAMEXR_RATE_FILL (1..2; 1 = no loop) or RATE_FILL.
pub fn rate_fill() -> f64 {
    env_f64("AIRFRAMEXR_RATE_FILL").map(|v| v.clamp(1.0, 2.0)).unwrap_or(RATE_FILL)
}

/// Encode profiles (`--encode-profile`): which frame NVENC gets.
///  * `session`    (default): whatever the session says (today: ALVR foveated encoding + the QP map).
///  * `foveated`:  forces ALVR foveated encoding on (written to the session, it stays on afterwards).
///  * `qp-map`: the whole 2 x eye frame, no foveation warp, NVENC split-frame encoding forced to 3 strips, foveated by the encoder's QP
///    alone (owner 2026-12-02: "foveation is all about accepting that the edges get less mbps, exactly how doesn't matter so much"): the
///    QP delta map on (its ramp around the sharp region the session's foveation centre size and shift describe: nvh_build_qp_map follows
///    them without the warp) and the encode mask kept (the hidden blocks climb to +51 across the band, as with the warp). The headset
///    decodes the full frame; only the bits move. It costs NVENC the pixels the warp would have removed (docs/QP_MAP_TUNING.md). The
///    windows' second Encoding choice since 2026-12-04.
///  * `full-frame` (owner 2026-12-15, docs/PLAN_CODEC_GENERIC_ENCODER.md 5): the whole frame as rendered: no warp, no QP map, no mask, split
///    encode on (3 strips). For a high bandwidth, AV1 especially. Never proposed by the wizard.
///  * `full-split` (retired 2026-12-04, owner): the same frame as `full-frame`, retired when the map was found to cost no encode time; the name
///    is still read, as `qp-map`, so no saved configuration changes meaning.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum EncodeProfile {
    Session,
    Foveated,
    QpMap,
    FullFrame,
}

impl EncodeProfile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Foveated => "foveated",
            Self::QpMap => "qp-map",
            Self::FullFrame => "full-frame",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "session" => Ok(Self::Session),
            "foveated" => Ok(Self::Foveated),
            "qp-map" | "qp_map" => Ok(Self::QpMap),
            "full-frame" | "full_frame" => Ok(Self::FullFrame),
            s if Self::retired(s) => Ok(Self::QpMap),
            o => Err(format!("--encode-profile session|foveated|qp-map|full-frame, got {o}")),
        }
    }

    /// A retired name that is still read (as `qp-map`): `full-split`, the whole frame without the QP map and the mask, until 2026-12-04.
    pub fn retired(s: &str) -> bool {
        matches!(s, "full-split" | "full_split")
    }
}

/// Writes the profile's foveation choice into the session (before server_core reads it). Returns what changed.
pub fn apply_encode_profile(path: &Path, profile: EncodeProfile) -> Result<Vec<String>, String> {
    let want = match profile {
        EncodeProfile::Session => return Ok(vec![]),
        EncodeProfile::Foveated => true,
        EncodeProfile::QpMap | EncodeProfile::FullFrame => false,
    };
    let mut s = crate::session::load(path).map_err(|e| e.to_string())?;
    let node = &mut s["session_settings"]["video"]["foveated_encoding"]["enabled"];
    if node.as_bool() == Some(want) {
        return Ok(vec![]);
    }
    let old = node.clone();
    *node = json!(want);
    alvr_common::write_atomic(path, serde_json::to_string_pretty(&s).unwrap().as_bytes()).map_err(|e| e.to_string())?;
    Ok(vec![format!("foveated_encoding.enabled: session={old} forced={want}")])
}

/// ALVR's queue of encoded frames in front of its video send thread (`session_settings.connection.max_queued_server_video_frames`), forced
/// to this many frames. The session ships 1024: behind a link that stalls (TCP over USB, a Wi-Fi outage) ALVR kept about 10 s of frames
/// and sent them all, late, before anything was dropped. At 6 the backlog is 60 ms at 100 Hz; a full queue drops the frame and asks for
/// a key frame (alvr/server_core `send_video_nal`), which is what a stalled link needs. Lab, RTX 5090, 2026-12-04: `client_freeze_5s` and
/// `reconnect_storm` (harness/stability) pass at 6; the lab variable that gave another depth went with them.
pub const VIDEO_QUEUE_FRAMES: u64 = 6;

/// The forced values in a session (its JSON): the encoder profile under `session_settings.video`, the constant bitrate, and ALVR's video
/// queue depth under `session_settings.connection`. Returns "path: session=<old> forced=<new>" for each value that differed.
fn force_session(s: &mut Value, queue_frames: u64, codec: crate::codec::Codec) -> Vec<String> {
    let mut changed = vec![];
    let mut force = |root: &mut Value, shown: String, path: &str, v: Value| {
        let mut node = root;
        let keys: Vec<&str> = path.split('.').collect();
        for k in &keys[..keys.len() - 1] {
            node = &mut node[*k];
        }
        let last = keys[keys.len() - 1];
        if node[last] != v {
            changed.push(format!("{shown}: session={} forced={}", node[last], v));
            node[last] = v;
        }
    };
    for (p, v) in session_profile() {
        force(&mut s["session_settings"]["video"], p.to_string(), p, v);
    }
    // the codec the encoder is built with (chosen at the start: main.rs), offered to the headset by server_core (it falls back to HEVC for a
    // headset without AV1, which the host then refuses: docs/PLAN_CODEC_GENERIC_ENCODER.md 4.2)
    force(&mut s["session_settings"]["video"], "preferred_codec.variant".to_string(), "preferred_codec.variant", json!(codec.session_variant()));
    force(&mut s["session_settings"]["connection"], "connection.max_queued_server_video_frames".to_string(), "max_queued_server_video_frames", json!(queue_frames));
    if let Some(line) = constant_bitrate(&mut s["session_settings"]["video"]) {
        changed.push(line);
    }
    changed
}

/// Forces the profile and the streamer's codec into the session file. Returns "path: session=<old> forced=<new>" for each value that differed.
pub fn apply_to_session(path: &Path, codec: crate::codec::Codec) -> Result<Vec<String>, String> {
    let mut s = crate::session::load(path).map_err(|e| e.to_string())?;
    let changed = force_session(&mut s, VIDEO_QUEUE_FRAMES, codec);
    if !changed.is_empty() {
        alvr_common::write_atomic(path, serde_json::to_string_pretty(&s).unwrap().as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_parses_from_its_name() {
        for p in [EncodeProfile::Session, EncodeProfile::Foveated, EncodeProfile::QpMap, EncodeProfile::FullFrame] {
            assert_eq!(EncodeProfile::parse(p.name()).unwrap(), p);
        }
        assert_eq!(EncodeProfile::parse("qp_map").unwrap(), EncodeProfile::QpMap);
        assert_eq!((EncodeProfile::parse("full-split").unwrap(), EncodeProfile::parse("full_split").unwrap()), (EncodeProfile::QpMap, EncodeProfile::QpMap));   // retired, still read
        assert!(EncodeProfile::parse("qp").is_err());
    }

    #[test]
    fn the_video_queue_is_forced_to_a_few_frames_with_the_encoder_profile() {
        // the shipped session: 1024 frames (about 10 s behind a stalled link)
        let mut s = json!({ "session_settings": { "video": {}, "connection": { "max_queued_server_video_frames": 1024, "stream_port": 9944 } } });
        let changed = force_session(&mut s, VIDEO_QUEUE_FRAMES, crate::codec::Codec::Hevc);
        assert_eq!(s["session_settings"]["connection"]["max_queued_server_video_frames"], json!(6));
        assert_eq!(s["session_settings"]["connection"]["stream_port"], json!(9944), "nothing else of the connection settings is touched");
        assert!(changed.contains(&"connection.max_queued_server_video_frames: session=1024 forced=6".to_string()), "{changed:?}");
        assert!(changed.iter().any(|c| c.starts_with("preferred_codec.variant: session=null forced=\"Hevc\"")), "the encoder profile is still forced: {changed:?}");
        assert_eq!(s["session_settings"]["video"]["encoder_config"]["nvenc"]["quality_preset"]["variant"], json!("P4"));
        // a second pass changes nothing; the lab's depth is forced the same way
        assert!(force_session(&mut s, VIDEO_QUEUE_FRAMES, crate::codec::Codec::Hevc).is_empty());
        assert_eq!(force_session(&mut s, 64, crate::codec::Codec::Hevc), vec!["connection.max_queued_server_video_frames: session=6 forced=64".to_string()]);
        // the streamer's codec choice is what the session offers the headset
        assert_eq!(force_session(&mut s, 64, crate::codec::Codec::Av1), vec!["preferred_codec.variant: session=\"Hevc\" forced=\"AV1\"".to_string()]);
        // a session without the key (an old file) gets it
        let mut s = json!({ "session_settings": { "video": {} } });
        force_session(&mut s, VIDEO_QUEUE_FRAMES, crate::codec::Codec::Hevc);
        assert_eq!(s["session_settings"]["connection"]["max_queued_server_video_frames"], json!(6));
    }

    #[test]
    fn an_adaptive_session_becomes_constant_at_its_maximum_or_its_constant_value() {
        let mut v = json!({"bitrate": {"mode": {"variant": "Adaptive", "ConstantMbps": 30, "Adaptive": {"max_throughput_mbps": {"enabled": true, "content": 150}}}}});
        assert!(constant_bitrate(&mut v).unwrap().contains("ConstantMbps 150 (its maximum throughput"));
        assert_eq!((v["bitrate"]["mode"]["variant"].as_str(), v["bitrate"]["mode"]["ConstantMbps"].as_u64()), (Some("ConstantMbps"), Some(150)));
        assert!(constant_bitrate(&mut v).is_none(), "a constant session is left alone");
        let mut v = json!({"bitrate": {"mode": {"variant": "Adaptive", "ConstantMbps": 275, "Adaptive": {"max_throughput_mbps": {"enabled": false, "content": 100}}}}});
        assert!(constant_bitrate(&mut v).unwrap().contains("ConstantMbps 275 (its constant value"));
    }

    #[test]
    fn the_qp_map_profile_turns_the_warp_off_in_the_session() {
        let p = std::env::temp_dir().join(format!("afx_profile_{}.json", std::process::id()));
        std::fs::write(&p, serde_json::to_string(&json!({"session_settings": {"video": {"foveated_encoding": {"enabled": true}}}})).unwrap()).unwrap();
        let changed = apply_encode_profile(&p, EncodeProfile::QpMap).unwrap();
        assert_eq!(changed.len(), 1);
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(s["session_settings"]["video"]["foveated_encoding"]["enabled"], json!(false));
        assert!(apply_encode_profile(&p, EncodeProfile::QpMap).unwrap().is_empty(), "a second start changes nothing");
        assert!(apply_encode_profile(&p, EncodeProfile::Session).unwrap().is_empty());
        std::fs::remove_file(&p).ok();
    }
}
