//! `config/airframexr.json`: the settings configure.exe and AirFrameXR.exe write and the host reads at its start (their meaning:
//! docs/EXPERIMENTAL_SWITCHES.md). The command line wins over them (args.rs `apply_settings`).
use crate::fov::{parse_encode_mask, EncodeMask};
use serde_json::Value;
use std::{fs, path::Path};

/// `config/airframexr.json`, written by configure.exe / AirFrameXR.exe. Command-line flags win over it.
#[derive(Default, Debug)]
pub(crate) struct Settings {
    pub(crate) idle_rgb: Option<u32>,
    pub(crate) encode_profile: Option<String>,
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

pub(crate) fn load(path: &Path) -> Settings {
    // before 1.0 the project was called VisionALVR and its settings file visionalvr.json: a folder carried over keeps its settings (the old file stays as a backup)
    if !path.exists() {
        let old = path.with_file_name("visionalvr.json");
        if old.exists() && fs::copy(&old, path).is_ok() {
            crate::logs::general("INFO", "settings carried over from config/visionalvr.json (the name before 1.0)");
        }
    }
    // A UTF-8 BOM (Windows PowerShell's Set-Content / older Notepad) made serde_json reject the whole file and silently
    // dropped every setting (seen 2026-10-10): strip it.
    let v: Value = fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default();
    let video = &v["video"];
    // settings of 1.0 that were removed because they measured no benefit (docs/PERFORMANCE_KNOBS.md, "Removed on purpose"): ignored, said once
    const RETIRED: [&str; 11] = ["send_pacing", "intake_depth", "pick_policy", "client_queue_drain", "follow_client_rate", "boundary_offset_ms", "frame_gen_flow_scale",
        "frame_gen_hold_age", "frame_gen_perf", "frame_gen_lag_ms", "gpu_sched_class"];
    let found: Vec<&str> = RETIRED.iter().copied().filter(|k| !video[*k].is_null()).collect();
    if !found.is_empty() {
        crate::logs::general("INFO", &format!("settings ignored (removed in 1.0.1, the built-in value is used): {}", found.join(", ")));
    }
    Settings {
        idle_rgb: video["idle_rgb"].as_str().and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok()),
        encode_profile: video["encode_profile"].as_str().map(str::to_string),
        qp_map: video["qp_map"].as_bool(),
        split_encode: video["split_encode"].as_str().map(str::to_string),
        gpu_priority: video["gpu_priority"].as_i64(),
        running_start_ms: video["running_start_ms"].as_f64(),
        intake_gate: video["intake_gate"].as_bool(),
        drop_duplicate_frames: video["drop_duplicate_frames"].as_bool(),
        phase_lock: video["phase_lock"].as_bool(),
        gpu_keepalive: video["gpu_keepalive"].as_i64(),
        frame_gen: video["frame_gen"].as_bool(),
        frame_gen_synthesis: video["frame_gen_synthesis"].as_str().map(str::to_string),
        frame_gen_rate: video["frame_gen_rate"].as_str().map(str::to_string),
        frame_gen_cap_fps: video["frame_gen_cap_fps"].as_f64(),
        frame_gen_neural_scale: video["frame_gen_neural_scale"].as_f64().filter(|v| v.is_finite() && *v > 0.0),
        fov_override: video["fov_override"].as_bool(),
        fov_outer: video["fov_outer"].as_f64(),
        fov_inner: video["fov_inner"].as_f64(),
        fov_upper: video["fov_upper"].as_f64(),
        fov_lower: video["fov_lower"].as_f64(),
        fov_render_quality: video["fov_render_quality"].as_f64(),
        client_box: video["client_box"].as_array().and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3)?.as_f64()?]))
            .filter(|b| b.iter().all(|t| t.is_finite() && *t > 0.05 && *t < 10.0)),
        client_sharpen: video["client_sharpen"].as_bool(),
        encode_mask: parse_encode_mask(&video["encode_mask"]),
        mask_fill: video["mask_fill"].as_bool(),
        debug: v["debug"].as_bool(),
        log_level: v["log_level"].as_str().map(str::to_string),
        gamma: v["display"]["gamma"].as_f64().map(|g| g as f32),
        height_m: v["headset"]["height_m"].as_f64().map(|g| g as f32),
        recenter_key: v["controls"]["recenter_key"].as_str().map(str::to_string),
        hand_rotation_deg: arr3(&v["controllers"]["hand_rotation_deg"]),
        hand_position_m: arr3(&v["controllers"]["hand_position_m"]),
        color: ["brightness", "contrast", "saturation", "sharpening"].map(|k| v["display"][k].as_f64().unwrap_or(0.0) as f32),
    }
}
