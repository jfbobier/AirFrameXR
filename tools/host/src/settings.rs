//! `config/airframexr.json`: the settings configure.exe and AirFrameXR.exe write and the host reads at its start (their meaning:
//! docs/EXPERIMENTAL_SWITCHES.md). The command line and the environment win over them (args.rs `apply_settings`).
//!
//! What the file says and the host cannot use is said, not swallowed: a file that is not valid JSON, a key the host knows with a value it
//! cannot use (a wrong type, a name it does not know), and the keys it does not know at all under the sections it reads (a misspelled
//! key). The lines are returned as notes: the settings are read before the log exists (the log level is one of them), the caller logs
//! them once it does. The defaults and every key are pinned by harness/fixtures/settings_parity.json (args.rs tests).
use crate::{
    args::{parse_fg_synth, parse_split},
    fov::{parse_encode_mask, EncodeMask},
    nvidia_profile::EncodeProfile,
    pipeline::FgRate,
};
use serde_json::Value;
use std::{fs, path::Path};

/// A line for the general log, kept until the log exists: (level: "INFO" | "WARN", text).
pub(crate) type Note = (&'static str, String);

/// `config/airframexr.json`, written by configure.exe / AirFrameXR.exe. Command-line flags win over it.
#[derive(Default, Debug)]
pub(crate) struct Settings {
    pub(crate) idle_rgb: Option<u32>,
    pub(crate) encode_profile: Option<String>,
    pub(crate) codec: Option<String>,
    pub(crate) hevc_unidir_b: Option<bool>,
    pub(crate) qp_map: Option<bool>,
    pub(crate) split_encode: Option<String>,
    pub(crate) gpu_priority: Option<i64>,
    /// shim running start margin in ms (0 = release the game at the display tick)
    pub(crate) running_start_ms: Option<f64>,
    /// the shim holds the game's next release while the host's queue holds a frame a boundary passed over (drains a standing queue without
    /// dropping a rendered frame; pipeline.rs / ovrshim WaitForVsync); default on
    pub(crate) intake_gate: Option<bool>,
    /// game frame pacing fix: a frame submitted with the same render poses as the one before is not composed or published (ovrshim SubmitFrame); default off
    pub(crate) drop_duplicate_frames: Option<bool>,
    /// slide the host's display grid so frames arrive just before the headset's tick (phase.rs); default on
    pub(crate) phase_lock: Option<bool>,
    /// GPU keepalive duty in percent (a laptop GPU that drops to a low power state while streaming; --gpu-keepalive wins)
    pub(crate) gpu_keepalive: Option<i64>,
    /// frame generation (docs/FRAME_GENERATION.md): half-rate pacing + optical-flow interpolated frames; default off
    pub(crate) frame_gen: Option<bool>,
    /// "neural" (default) | "edge" (the optical flow's synthesis, the fallback): how generated frames are drawn (nvenc/hostlib/framegen.cpp);
    /// an older "classic" / "edge-blend" draws with edge
    pub(crate) frame_gen_synthesis: Option<String>,
    /// "half" (x2, default) | "third" (x3): the game paced at that fraction of the display rate; an older "two_thirds" / "uncapped" runs at half
    pub(crate) frame_gen_rate: Option<String>,
    /// the game fps lock: minimum spacing of the game's releases in every mode (0 = none)
    pub(crate) frame_gen_cap_fps: Option<f64>,
    /// the neural network's input scale, a fraction of the eye (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8, rule B): written by the launcher's session compile from the
    /// box and the stream size at every streamer start; absent = the generator's own 0.5. The lab's env AIRFRAMEXR_FG_NEURAL_SCALE overrides it (framegen.cpp).
    pub(crate) frame_gen_neural_scale: Option<f64>,
    /// the field of view the game is told, set from the streamer (Advanced picture and FOV settings): override on/off and, per edge, the tangents the game gets
    /// (outer = the side away from the nose, inner, upper, lower; never more than the headset's own, see `fov_scale_from`). Off: the headset's, untouched.
    pub(crate) fov_override: Option<bool>,
    pub(crate) fov_outer: Option<f64>,
    pub(crate) fov_inner: Option<f64>,
    pub(crate) fov_upper: Option<f64>,
    pub(crate) fov_lower: Option<f64>,
    /// 0..1: where the game's render size sits between the floor (the stream's pixel density over the restricted view) and the stream's eye size (0 = the floor)
    pub(crate) fov_render_quality: Option<f64>,
    /// 1.4 (docs/FOV_CONTRACT_PLAN.md): the box our client declares (outer, inner, upper, lower tangents, mirrored for the right eye), written by the launcher's
    /// session compile; absent = the client declares its own whole frustum. Sent over ServerControlPacket::Reserved (alvr/server_core's set_headset_view_message).
    pub(crate) client_box: Option<[f64; 4]>,
    /// 1.4: our client's sharpening of the magnified picture (AMD FidelityFX CAS in its video pass); default on, `client_sharpen on|off` live
    pub(crate) client_sharpen: Option<bool>,
    /// 1.4-foundation (docs/PLAN_1_4_FOUNDATION.md F1): the visible outline of the profile in use, per eye, in the stream eye's uv, written by the launcher's
    /// session compile when the encoding is foveated and the profile has a mask; absent = no mask. Outside it the encoder's QP climbs to the highest
    /// across a band (nvidia_profile::MASK_QP_BAND).
    pub(crate) encode_mask: Option<EncodeMask>,
    /// F2 lab switch: the hidden blocks are also cleared to black before NVENC (default off; `mask_fill on|off` live)
    pub(crate) mask_fill: Option<bool>,
    pub(crate) debug: Option<bool>,
    /// verbosity of AirFrameXR.log: error | warn | info (default) | verbose | debug (docs/EXPERIMENTAL_SWITCHES.md)
    pub(crate) log_level: Option<String>,
    pub(crate) gamma: Option<f32>,
    /// headset height above the floor handed to games (m); 0 = the headset's own floor estimate
    pub(crate) height_m: Option<f32>,
    /// key combination that recentres while playing (`controls.recenter_key`, e.g. "Ctrl+Alt+R", "F9", "Insert"; "off" disables)
    pub(crate) recenter_key: Option<String>,
    /// hand pose convention fix for the Oculus-emulation path: rotation (deg, XYZ Euler, left hand; the right mirrors y/z) and
    /// position offset (m) applied in the hand's local frame by the shim; defaults [-45, 0, 0] and [0, -0.048, 0.038] (args.rs Args::hand_rotation_deg)
    pub(crate) hand_rotation_deg: Option<[f32; 3]>,
    pub(crate) hand_position_m: Option<[f32; 3]>,
    /// brightness, contrast, saturation, sharpening (0 = neutral)
    pub(crate) color: [f32; 4],
}

fn arr3(v: &Value) -> Option<[f32; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32, a[2].as_f64()? as f32])
}

/// settings of 1.0 that were removed because they measured no benefit (docs/PERFORMANCE_KNOBS.md, "Removed on purpose"): ignored, said once
const RETIRED: [&str; 11] = ["send_pacing", "intake_depth", "pick_policy", "client_queue_drain", "follow_client_rate", "boundary_offset_ms", "frame_gen_flow_scale",
    "frame_gen_hold_age", "frame_gen_perf", "frame_gen_lag_ms", "gpu_sched_class"];

/// Every key the host reads, as its path in the file, with what it must be (for the line that says a value was not usable). The loader
/// below and this table are held together by the parity fixture's test: a key read but not listed, or listed but not read, fails it.
pub(crate) const HOST_KEYS: [(&str, &str); 38] = [
    ("video.idle_rgb", "a colour as \"rrggbb\""),
    ("video.encode_profile", "session, foveated, qp-map or full-frame"),
    ("video.codec", "hevc or av1"),
    ("video.hevc_unidir_b", "true or false"),
    ("video.qp_map", "true or false"),
    ("video.split_encode", "\"auto\", \"auto-forced\", \"2\", \"3\" or \"off\""),
    ("video.gpu_priority", "a whole number"),
    ("video.running_start_ms", "a number (ms)"),
    ("video.intake_gate", "true or false"),
    ("video.drop_duplicate_frames", "true or false"),
    ("video.phase_lock", "true or false"),
    ("video.gpu_keepalive", "a whole number (percent)"),
    ("video.frame_gen", "true or false"),
    ("video.frame_gen_synthesis", "\"neural\" or \"edge\""),
    ("video.frame_gen_rate", "\"half\" or \"third\""),
    ("video.frame_gen_cap_fps", "a number (fps, 0 = none)"),
    ("video.frame_gen_neural_scale", "a number above 0"),
    ("video.fov_override", "true or false"),
    ("video.fov_outer", "a number (tangent)"),
    ("video.fov_inner", "a number (tangent)"),
    ("video.fov_upper", "a number (tangent)"),
    ("video.fov_lower", "a number (tangent)"),
    ("video.fov_render_quality", "a number, 0 to 1"),
    ("video.client_box", "four tangents [outer, inner, upper, lower], each above 0.05 and below 10"),
    ("video.client_sharpen", "true or false"),
    ("video.encode_mask", "a polygon_uv_v1 mask (kind, left, right: 3 to 64 [x, y] points in 0..1)"),
    ("video.mask_fill", "true or false"),
    ("debug", "true or false"),
    ("log_level", "error, warn, info, verbose or debug"),
    ("display.gamma", "a number"),
    ("display.brightness", "a number"),
    ("display.contrast", "a number"),
    ("display.saturation", "a number"),
    ("display.sharpening", "a number"),
    ("headset.height_m", "a number (metres)"),
    ("controls.recenter_key", "a key combination as text"),
    ("controllers.hand_rotation_deg", "three numbers"),
    ("controllers.hand_position_m", "three numbers"),
];

/// Keys under the sections the host reads that belong to the windows alone (tools/gui: Settings.cs, Advanced.cs, FovPanel.cs,
/// SessionCompiler.cs): not the host's, not reported as unknown. `video.phase_margin_ms` was the Diagnose window's advice until 1.5.0.
const GUI_KEYS: [&str; 22] = [
    "video.foveation_manual", "video.fov_for", "video.fov_for_headset", "video.fov_profile", "video.fov_set_aside", "video.frame_gen_recommended",
    "video.render_allow_above", "video.render_reference_eye", "video.render_spend_pct", "video.stream_density", "video.stream_fit_eye",
    "video.stream_fit_window", "video.stream_keep_panel_size", "video.stream_reference_eye", "video.stream_reference_fov", "video.stream_size_manual",
    "video.phase_margin_ms", "display.height_mode", "display.mirror_desktop", "headset.hostname", "headset.name", "headset.ip",
];
/// the sections the host reads keys from, and the top-level sections that are the windows' own
const HOST_SECTIONS: [&str; 5] = ["video", "display", "headset", "controls", "controllers"];
const GUI_SECTIONS: [&str; 4] = ["audio", "logs", "chroma", "system"];

/// A JSON value in a few words, for a log line.
fn brief(v: &Value) -> String {
    let t = v.to_string();
    let kind = match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    };
    if t.chars().count() > 40 { format!("{}... ({kind})", t.chars().take(40).collect::<String>()) } else { format!("{t} ({kind})") }
}

/// Reads the settings file. A missing file is every default, silently (a fresh folder, the lab); anything else that keeps the host from
/// using what the file says is a note (see the module's comment).
pub(crate) fn load(path: &Path, notes: &mut Vec<Note>) -> Settings {
    // before 1.0 the project was called VisionALVR and its settings file visionalvr.json: a folder carried over keeps its settings (the old file stays as a backup)
    if !path.exists() {
        let old = path.with_file_name("visionalvr.json");
        if old.exists() && fs::copy(&old, path).is_ok() {
            notes.push(("INFO", "settings carried over from config/visionalvr.json (the name before 1.0)".into()));
        }
    }
    let name = path.display();
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
        Err(e) => {
            notes.push(("WARN", format!("settings: {name} cannot be read ({e}): every setting is at its default")));
            return Settings::default();
        }
    };
    // A UTF-8 BOM (Windows PowerShell's Set-Content / older Notepad) made serde_json reject the whole file and silently
    // dropped every setting (seen 2026-10-10): strip it.
    match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(v) if v.is_object() => from_value(&v, notes),
        Ok(v) => {
            notes.push(("WARN", format!("settings: {name} is not a JSON object but {}: every setting is at its default", brief(&v))));
            Settings::default()
        }
        Err(e) => {
            notes.push(("WARN", format!("settings: {name} is not valid JSON ({e}): every setting is at its default")));
            Settings::default()
        }
    }
}

/// The settings in `v` (the file's content, an object). See `load` for the notes.
pub(crate) fn from_value(v: &Value, notes: &mut Vec<Note>) -> Settings {
    let video = &v["video"];
    let found: Vec<&str> = RETIRED.iter().copied().filter(|k| !video[*k].is_null()).collect();
    if !found.is_empty() {
        notes.push(("INFO", format!("settings ignored (removed in 1.0.1, the built-in value is used): {}", found.join(", "))));
    }
    // a key the host knows whose value it cannot use: said, and the built-in value (or the next source) is used
    let mut unusable = |key: &str, raw: &Value, usable: bool| {
        if !raw.is_null() && !usable {
            let expected = HOST_KEYS.iter().find(|(k, _)| *k == key).map(|(_, e)| *e).unwrap_or("another value");
            notes.push(("WARN", format!("settings: {key} is {}, expected {expected}: ignored", brief(raw))));
        }
    };
    macro_rules! key {
        // $section[$name] parsed by $parse (Value -> Option<T>); a value that is there and does not parse is reported
        ($section:expr, $path:literal, $name:literal, $parse:expr) => {{
            let raw = &$section[$name];
            let parsed = $parse(raw);
            unusable($path, raw, parsed.is_some());
            parsed
        }};
    }
    let boolean = |x: &Value| x.as_bool();
    let number = |x: &Value| x.as_f64();
    let whole = |x: &Value| x.as_i64();
    let text = |x: &Value| x.as_str().map(str::to_string);
    let named = |ok: fn(&str) -> bool| move |x: &Value| x.as_str().filter(|s| ok(s)).map(str::to_string);
    let st = Settings {
        idle_rgb: key!(video, "video.idle_rgb", "idle_rgb", |x: &Value| x.as_str().and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())),
        encode_profile: key!(video, "video.encode_profile", "encode_profile", named(|s| EncodeProfile::parse(s).is_ok())),
        codec: key!(video, "video.codec", "codec", named(|s| crate::codec::Codec::parse(s).is_some())),
        hevc_unidir_b: key!(video, "video.hevc_unidir_b", "hevc_unidir_b", boolean),
        qp_map: key!(video, "video.qp_map", "qp_map", boolean),
        split_encode: key!(video, "video.split_encode", "split_encode", named(|s| parse_split(s).is_ok())),
        gpu_priority: key!(video, "video.gpu_priority", "gpu_priority", whole),
        running_start_ms: key!(video, "video.running_start_ms", "running_start_ms", number),
        intake_gate: key!(video, "video.intake_gate", "intake_gate", boolean),
        drop_duplicate_frames: key!(video, "video.drop_duplicate_frames", "drop_duplicate_frames", boolean),
        phase_lock: key!(video, "video.phase_lock", "phase_lock", boolean),
        gpu_keepalive: key!(video, "video.gpu_keepalive", "gpu_keepalive", whole),
        frame_gen: key!(video, "video.frame_gen", "frame_gen", boolean),
        frame_gen_synthesis: key!(video, "video.frame_gen_synthesis", "frame_gen_synthesis", named(|s| parse_fg_synth(s).is_ok())),
        frame_gen_rate: key!(video, "video.frame_gen_rate", "frame_gen_rate", named(|s| FgRate::parse(s).is_some())),
        frame_gen_cap_fps: key!(video, "video.frame_gen_cap_fps", "frame_gen_cap_fps", number),
        frame_gen_neural_scale: key!(video, "video.frame_gen_neural_scale", "frame_gen_neural_scale", |x: &Value| x.as_f64().filter(|v| v.is_finite() && *v > 0.0)),
        fov_override: key!(video, "video.fov_override", "fov_override", boolean),
        fov_outer: key!(video, "video.fov_outer", "fov_outer", number),
        fov_inner: key!(video, "video.fov_inner", "fov_inner", number),
        fov_upper: key!(video, "video.fov_upper", "fov_upper", number),
        fov_lower: key!(video, "video.fov_lower", "fov_lower", number),
        fov_render_quality: key!(video, "video.fov_render_quality", "fov_render_quality", number),
        client_box: key!(video, "video.client_box", "client_box", |x: &Value| x.as_array()
            .and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3)?.as_f64()?]))
            .filter(|b| b.iter().all(|t| t.is_finite() && *t > 0.05 && *t < 10.0))),
        client_sharpen: key!(video, "video.client_sharpen", "client_sharpen", boolean),
        encode_mask: key!(video, "video.encode_mask", "encode_mask", parse_encode_mask),
        mask_fill: key!(video, "video.mask_fill", "mask_fill", boolean),
        debug: key!(v, "debug", "debug", boolean),
        log_level: key!(v, "log_level", "log_level", named(|s| crate::logs::Level::parse(s).is_some())),
        gamma: key!(v["display"], "display.gamma", "gamma", number).map(|g| g as f32),
        height_m: key!(v["headset"], "headset.height_m", "height_m", number).map(|g| g as f32),
        recenter_key: key!(v["controls"], "controls.recenter_key", "recenter_key", text),
        hand_rotation_deg: key!(v["controllers"], "controllers.hand_rotation_deg", "hand_rotation_deg", arr3),
        hand_position_m: key!(v["controllers"], "controllers.hand_position_m", "hand_position_m", arr3),
        color: [
            key!(v["display"], "display.brightness", "brightness", number).unwrap_or(0.0) as f32,
            key!(v["display"], "display.contrast", "contrast", number).unwrap_or(0.0) as f32,
            key!(v["display"], "display.saturation", "saturation", number).unwrap_or(0.0) as f32,
            key!(v["display"], "display.sharpening", "sharpening", number).unwrap_or(0.0) as f32,
        ],
    };
    // what the host does not know: at the top level, and under the sections it reads (the windows' own keys and sections apart)
    let mut unknown: Vec<String> = vec![];
    for (k, val) in v.as_object().into_iter().flatten() {
        if HOST_SECTIONS.contains(&k.as_str()) {
            match val.as_object() {
                Some(section) => unknown.extend(section.keys().map(|n| format!("{k}.{n}"))
                    .filter(|path| !HOST_KEYS.iter().any(|(h, _)| h == path) && !GUI_KEYS.contains(&path.as_str()) && !(k == "video" && RETIRED.iter().any(|r| path.ends_with(&format!(".{r}")))))),
                None => notes.push(("WARN", format!("settings: {k} is {}, expected an object of settings: ignored", brief(val)))),
            }
        } else if !GUI_SECTIONS.contains(&k.as_str()) && !HOST_KEYS.iter().any(|(h, _)| h == k) {
            unknown.push(k.clone());
        }
    }
    if !unknown.is_empty() {
        notes.push(("INFO", format!("settings: keys the host does not know (a misspelled key is not applied): {}", unknown.join(", "))));
    }
    st
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn loaded(v: Value) -> (Settings, Vec<Note>) {
        let mut notes = vec![];
        let st = from_value(&v, &mut notes);
        (st, notes)
    }

    #[test]
    fn a_file_that_is_not_json_is_said_with_its_name_and_the_error() {
        let dir = std::env::temp_dir().join(format!("settings_loader_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("airframexr.json");
        fs::write(&p, "{ \"video\": { \"frame_gen\": true, } }").unwrap();   // a trailing comma
        let mut notes = vec![];
        let st = load(&p, &mut notes);
        assert_eq!(st.frame_gen, None, "nothing of a broken file is used");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].0, "WARN");
        assert!(notes[0].1.contains("airframexr.json") && notes[0].1.contains("is not valid JSON") && notes[0].1.contains("line 1"), "{}", notes[0].1);
        // not an object
        fs::write(&p, "[1, 2]").unwrap();
        let mut notes = vec![];
        load(&p, &mut notes);
        assert!(notes.len() == 1 && notes[0].1.contains("is not a JSON object"), "{notes:?}");
        // a BOM is not an error, a missing file says nothing
        fs::write(&p, "\u{feff}{\"video\": {\"frame_gen\": true}}").unwrap();
        let mut notes = vec![];
        assert_eq!(load(&p, &mut notes).frame_gen, Some(true));
        assert!(notes.is_empty(), "{notes:?}");
        let _ = fs::remove_dir_all(&dir);
        let mut notes = vec![];
        load(&dir.join("airframexr.json"), &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_known_key_with_a_value_the_host_cannot_use_is_a_warning() {
        let (st, notes) = loaded(json!({ "video": { "frame_gen": "true", "frame_gen_rate": "quarter", "running_start_ms": "2", "idle_rgb": "green",
            "client_box": [1.0, 1.0, 1.0], "encode_profile": "fast" }, "display": { "gamma": "1.2", "brightness": true }, "log_level": "loud",
            "controllers": { "hand_rotation_deg": [1, 2] } }));
        assert_eq!((st.frame_gen, st.frame_gen_rate.clone(), st.running_start_ms, st.idle_rgb, st.client_box, st.gamma), (None, None, None, None, None, None));
        let warned: Vec<&str> = notes.iter().filter(|(l, _)| *l == "WARN").map(|(_, t)| t.as_str()).collect();
        for key in ["video.frame_gen is \"true\" (a string), expected true or false", "video.frame_gen_rate is \"quarter\"", "video.running_start_ms", "video.idle_rgb",
            "video.client_box", "video.encode_profile is \"fast\"", "display.gamma", "display.brightness", "log_level is \"loud\"", "controllers.hand_rotation_deg"] {
            assert!(warned.iter().any(|t| t.contains(key)), "no warning for {key}: {warned:?}");
        }
        assert_eq!(warned.len(), 10, "{warned:?}");
        // a section that is not an object
        let (_, notes) = loaded(json!({ "video": 3 }));
        assert!(notes.iter().any(|(l, t)| *l == "WARN" && t.contains("video is 3 (a number), expected an object")), "{notes:?}");
    }

    #[test]
    fn unknown_keys_are_listed_once_and_the_windows_own_keys_are_not() {
        let (st, notes) = loaded(json!({
            "video": { "frame_gen": true, "frame_gne_rate": "third", "stream_size_manual": true, "fov_for": [1, 1, 1, 1], "send_pacing": "vsync", "phase_margin_ms": 6 },
            "display": { "gamma": 1.5, "mirror_desktop": true, "gama": 1.1 }, "headset": { "name": "Apple Vision Pro", "ip": "10.0.0.2", "hostname": "x" },
            "audio": { "capture": "process" }, "system": { "power_plan": "" }, "chroma": { "asked": true }, "logs": {}, "vidoe": {} }));
        assert_eq!((st.frame_gen, st.gamma), (Some(true), Some(1.5)));
        assert!(notes.iter().all(|(l, _)| *l == "INFO"), "{notes:?}");
        let unknown: Vec<&str> = notes.iter().map(|(_, t)| t.as_str()).filter(|t| t.contains("does not know")).collect();
        assert_eq!(unknown.len(), 1, "{notes:?}");
        for k in ["display.gama", "video.frame_gne_rate", "vidoe"] { assert!(unknown[0].contains(k), "{k} missing in {}", unknown[0]); }
        for k in ["stream_size_manual", "fov_for", "send_pacing", "phase_margin_ms", "mirror_desktop", "headset", "audio", "system", "chroma", "logs"] {
            assert!(!unknown[0].contains(k), "{k} reported in {}", unknown[0]);
        }
        // the retired keys keep their own line
        assert!(notes.iter().any(|(_, t)| t.starts_with("settings ignored (removed in 1.0.1") && t.ends_with("send_pacing")), "{notes:?}");
        // a clean file says nothing
        assert!(loaded(json!({ "video": { "frame_gen": true }, "debug": false })).1.is_empty());
    }
}
