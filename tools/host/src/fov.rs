//! The field of view and the picture's shape: the views the game is told (the headset's, the box sent to our client, the restriction), the
//! encode mask, and the guard on ALVR's foveation geometry.
use crate::{args::Args, events::event, logs};
use serde_json::{json, Value};
use std::{path::Path, time::Instant};

/// The mask the encoder takes (docs/PLAN_1_4_FOUNDATION.md F1): per eye a convex polygon in the stream eye's unfoveated uv (x = 0 at the eye's outer edge,
/// 1 at its inner edge; y = 0 at the top), and the profile it came from (for the log).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EncodeMask {
    pub(crate) profile: String,
    pub(crate) left: Vec<[f32; 2]>,
    pub(crate) right: Vec<[f32; 2]>,
}

/// `{"kind":"polygon_uv_v1","profile":"...","left":[[x,y],...],"right":[[x,y],...]}`; None for anything else (another kind, fewer than 3 or more than 64
/// points, a value that is not a number or lies well outside the eye)
pub(crate) fn parse_encode_mask(v: &Value) -> Option<EncodeMask> {
    if v["kind"].as_str() != Some("polygon_uv_v1") {
        return None;
    }
    let eye = |k: &str| -> Option<Vec<[f32; 2]>> {
        let pts: Vec<[f32; 2]> = v[k].as_array()?.iter().map(|p| {
            let a = p.as_array()?;
            if a.len() != 2 {
                return None;
            }
            let (x, y) = (a[0].as_f64()? as f32, a[1].as_f64()? as f32);
            (x.is_finite() && y.is_finite() && (-0.05..=1.05).contains(&x) && (-0.05..=1.05).contains(&y)).then_some([x, y])
        }).collect::<Option<Vec<_>>>()?;
        (3..=64).contains(&pts.len()).then_some(pts)
    };
    Some(EncodeMask { profile: v["profile"].as_str().unwrap_or("").to_string(), left: eye("left")?, right: eye("right")? })
}

/// The one JSON line our client takes over `ServerControlPacket::Reserved` (1.4, docs/FOV_CONTRACT_PLAN.md; the format of the 1.4 research line):
/// `{"airframexr":1,"view":{"left":[o,i,u,d],"right":[o,i,u,d]},"sharpen":true}`; without a box no `view` (the client declares its whole frustum).
pub(crate) fn client_message(b: Option<[f64; 4]>, sharpen: bool) -> String {
    match b {
        Some(v) => json!({ "airframexr": 1, "view": { "left": v, "right": v }, "sharpen": sharpen }).to_string(),
        None => json!({ "airframexr": 1, "sharpen": sharpen }).to_string(),
    }
}
/// The visionOS app's stand-in views: before its immersive space renders it declares Apple's raw view frustum with both eyes at one point (fake tracking,
/// `WorldTracker.sendFakeTracking`). A game that started on them would keep, for its whole run, a render size and eye offsets that are not the headset's.
pub(crate) fn is_placeholder_views(off6: &[f32; 6]) -> bool {
    ((off6[3] - off6[0]).powi(2) + (off6[4] - off6[1]).powi(2) + (off6[5] - off6[2]).powi(2)).sqrt() < 0.001
}
/// 1.4: the views a headset app that takes the streamer's box declares (outer, inner, upper, lower; the right eye mirrored), as fov8 (left eye l r u d, right
/// eye l r u d), with the eye offsets of the last real views, or a 63 mm IPD without any. They stand in for the app's views from the connection until its real
/// ones arrive, so a game that starts in between gets the box's render size and real stereo.
pub(crate) fn box_views(b: [f64; 4], known: Option<&([f32; 8], [f32; 6])>) -> ([f32; 8], [f32; 6]) {
    let (o, i, u, l) = (b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32);
    let off6 = match known {
        Some(v) if !is_placeholder_views(&v.1) => v.1,
        _ => [-0.0315, 0.0, 0.0, 0.0315, 0.0, 0.0],
    };
    ([o, i, u, l, i, o, u, l], off6)
}
/// 0..1 for a quality given in the settings, the lab flag or the command; anything else is the floor
pub(crate) fn render_quality(v: f64) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 }
}
/// The per-edge fractions of the headset's field of view for an override given as tangents (outer, inner, upper, lower): the headset's tangents (fov8 = left eye l r u d,
/// right eye l r u d) are averaged over the two eyes per edge (outer = the left eye's left and the right eye's right), a value above the headset's is the headset's
/// (the game is never told more than the stream covers), below a fifth of it a fifth.
pub(crate) fn fov_scale_from(t: &[f32; 4], fov8: &[f32; 8]) -> [f32; 4] {
    let client = [(fov8[0] + fov8[5]) / 2.0, (fov8[1] + fov8[4]) / 2.0, (fov8[2] + fov8[6]) / 2.0, (fov8[3] + fov8[7]) / 2.0];
    let mut s = [1.0f32; 4];
    for k in 0..4 {
        // within the two-decimal mask of the headset's own value (what an untouched field shows) is the headset's own: nothing is restricted
        if t[k] > 0.0 && client[k] > 0.0 && t[k] + 0.005 < client[k] {
            s[k] = (t[k] / client[k]).clamp(0.2, 1.0);
        }
    }
    s
}

/// The per-edge fractions the game's field of view is scaled by: the restriction (tangents, converted against the headset's views), else 1.
pub(crate) fn effective_fov_scale(a: &Args, fov8: &[f32; 8]) -> [f32; 4] {
    match &a.fov_override {
        Some(t) => fov_scale_from(t, fov8),
        None => [1.0; 4],
    }
}

/// The field of view the game is told (percent of the headset's, per edge), logged at the start and whenever it changes.
pub(crate) fn log_fov_restriction(origin: Instant, s: &[f32; 4], quality: f32, why: &str) {
    let p = s.map(|v| (v * 100.0).round());
    logs::general("INFO", &format!("field of view the game is told ({why}): outer {} %, inner {} %, upper {} %, lower {} % of the headset's, render quality {:.2}; a game takes it when it starts", p[0], p[1], p[2], p[3], quality));
    event(origin, "fov_restrict", json!({ "why": why, "outer": s[0], "inner": s[1], "upper": s[2], "lower": s[3], "render_quality": quality }));
}

/// Vision Pro views measured in the pilot (airframexr_views.json): used until the headset has sent its own.
const AVP_DEFAULT_FOV: [f32; 8] = [1.7823, 1.0186, 1.2169, 1.0186, 1.0249, 1.7995, 1.2253, 1.0249];
const AVP_DEFAULT_IPD: f32 = 0.0623;

/// The headset's last views (FoV tangents, eye offsets), kept across runs so an OpenXR app can start before this connection's
/// ViewsConfig arrives (the visionOS client sends it after its first decoded frame).
pub(crate) fn load_views(path: &Path) -> Option<([f32; 8], [f32; 6])> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let arr = |k: &str| -> Option<Vec<f32>> { v[k].as_array()?.iter().map(|x| x.as_f64().map(|f| f as f32)).collect() };
    Some((arr("fov_tan")?.try_into().ok()?, arr("eye_offsets")?.try_into().ok()?))
}

/// The headset's own views (`own_fov_tan`): the last ones it declared with no box sent to its app. 2.0.5 (audit 2026-12-17, Q1): a 1.4 app declares the box it
/// is sent (a field-of-view restriction), and those views were all the file kept: a start after the restriction was switched off sized the stream for the
/// restriction's box. None in a file written before 2.0.5.
pub(crate) fn load_own_fov(path: &Path) -> Option<[f32; 8]> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let f: Vec<f32> = v["own_fov_tan"].as_array()?.iter().map(|x| x.as_f64().map(|f| f as f32)).collect::<Option<_>>()?;
    let f: [f32; 8] = f.try_into().ok()?;
    f.iter().all(|x| x.is_finite() && *x > 0.0).then_some(f)
}

/// Keeps the headset's views for the next start (`load_views`): the last ones (`fov_tan`, `eye_offsets`), the box sent to its app when they were declared
/// (`sent_box`, absent when none), and its own views (`own_fov_tan`, `load_own_fov`). The window sizes the stream from the own views when no box is sent.
pub(crate) fn save_views(path: &Path, v: &([f32; 8], [f32; 6]), own: Option<&[f32; 8]>, sent_box: Option<[f64; 4]>) {
    let mut j = json!({ "fov_tan": v.0, "eye_offsets": v.1 });
    if let Some(o) = own {
        j["own_fov_tan"] = json!(o);
    }
    if let Some(b) = sent_box {
        j["sent_box"] = json!(b);
    }
    alvr_common::write_atomic(path, j.to_string().as_bytes()).ok();
}

/// The views the benchmarks render with: the headset's last ones (`config/airframexr_views.json`), else the Vision Pro's defaults, as
/// (FoV tangents, IPD in metres).
pub(crate) fn views_or_default(config_dir: &Path) -> ([f32; 8], f32) {
    match load_views(&config_dir.join("airframexr_views.json")) {
        Some((f, o)) if f.iter().all(|x| x.is_finite() && *x > 0.0) => (f, (o[3] - o[0]).abs().max(0.04)),
        _ => (AVP_DEFAULT_FOV, AVP_DEFAULT_IPD),
    }
}

/// One axis of ALVR's foveation as FFR.cpp aligns it (float32) and as its compress shader (CompressAxisAlignedPixelShader.hlsl) then uses it:
/// `lo = c0 (shift + 1) / c2`, `hi = c0 (shift - 1) / c2 + 1`, divisions by `lo` and by `1 - hi`. A shift that the alignment rounds to exactly +-1 (or within a float's
/// last digit of it) makes one of them 0: every uv is NaN and the headset shows black or garbage (a tester's report, 2026-11-10; the launcher's session compile avoids it
/// since 1.3.9, this is the same test for a session that did not come from it). True when both are clear of 0 by at least 1e-4. Mirrors `PipelineModel.RateMapFoveation.SafeShift`.
pub(crate) fn foveation_shift_is_clear(size: f32, center: f32, shift: f32, ratio: f32) -> bool {
    if center >= 0.999 || ratio <= 1.0 || !(size >= 2.0) || !shift.is_finite() { return true; }   // no compressed edge: nothing to divide
    let e = size - center * size;
    let ca = (1.0f64 - (e as f64 / (ratio as f64 * 2.0)).ceil() * (ratio as f64 * 2.0) / size as f64) as f32;
    let ea = size - ca * size;
    if !(ea > 0.0) { return true; }
    let sa = (((shift * ea) as f64 / (ratio as f64 * 2.0)).ceil() * (ratio as f64 * 2.0) / ea as f64) as f32;
    let c0 = (1.0 - ca) / 2.0;
    let c2 = (ratio - 1.0) * ca + 1.0;
    let lo = c0 * (sa + 1.0) / c2;
    let hi = c0 * (sa - 1.0) / c2 + 1.0;
    (1.0 - hi).abs() >= 1e-4 && lo.abs() >= 1e-4
}

/// The shift taken towards 0 in 0.001 steps until `foveation_shift_is_clear` (the numbers reach the session with 3 decimals).
pub(crate) fn foveation_safe_shift(size: f32, center: f32, shift: f32, ratio: f32) -> f32 {
    let r3 = |v: f32| (v * 1000.0).round() / 1000.0;
    let (center, ratio) = (r3(center), r3(ratio));
    let mut s = r3(shift);
    for _ in 0..2000 {
        if foveation_shift_is_clear(size, center, s, ratio) { break; }
        s = r3(s - s.signum() * 0.001);
    }
    s
}

/// Before ALVR reads the session: a centre shift whose aligned value would divide by zero in the compress shader is taken off +-1 (see `foveation_shift_is_clear`), in
/// the session's foveation settings, which both the encoder (the stream is derived from them, `session::stream_from_settings`) and the headset (ALVR sends
/// the session) read. Returns one log line per change, empty when the session is fine, absent, or has no foveation. A file it cannot read or write is
/// left alone.
pub(crate) fn guard_foveation_session(session: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    let Ok(mut s) = crate::session::load(session) else { return lines };
    let Ok(cfg) = crate::session::stream_from_session(&s) else { return lines };
    if !cfg.foveated { return lines; }
    let mut changed = false;
    for (i, axis, size) in [(0usize, "x", cfg.eye_w as f32), (1, "y", cfg.eye_h as f32)] {
        let (cs, sh, er) = (cfg.geom[i] as f32, cfg.geom[2 + i] as f32, cfg.geom[4 + i] as f32);
        if !(cs > 0.0 && er > 0.0) { continue; }
        if foveation_shift_is_clear(size, cs, sh, er) { continue; }
        let fixed = foveation_safe_shift(size, cs, sh, er);
        lines.push(format!("foveation: the centre shift {axis} {sh:.3} would divide by zero in ALVR's compress shader (black or garbage on the headset); using {fixed:.3}"));
        let v = &mut s["session_settings"]["video"]["foveated_encoding"]["content"][format!("center_shift_{axis}")];
        if v.is_number() { *v = json!(fixed as f64); }
        changed = true;
    }
    if changed {
        let _ = alvr_common::write_atomic(session, serde_json::to_string_pretty(&s).unwrap_or_default().as_bytes());
    }
    lines
}

#[cfg(test)]
mod foveation_guard_tests {
    use super::*;

    #[test]
    fn a_shift_that_aligns_to_exactly_one_is_taken_off_it() {
        // the tester's stream 2848 x 2624, centre 0.812 x 0.854, edge ratio 3.2 / 4, shift 1.0 on both axes: both aligned to +-1 (hiBound exactly 1)
        assert!(!foveation_shift_is_clear(2848.0, 0.812, 1.0, 3.2));
        assert!(!foveation_shift_is_clear(2624.0, 0.854, 1.0, 4.0));
        assert!(!foveation_shift_is_clear(2624.0, 0.854, -1.0, 4.0));
        let (x, y) = (foveation_safe_shift(2848.0, 0.812, 1.0, 3.2), foveation_safe_shift(2624.0, 0.854, 1.0, 4.0));
        assert!(x < 1.0 && x > 0.95 && y < 1.0 && y > 0.95, "{x} {y}");
        assert!(foveation_shift_is_clear(2848.0, 0.812, x, 3.2) && foveation_shift_is_clear(2624.0, 0.854, y, 4.0));
    }

    #[test]
    fn the_shipped_shapes_are_left_alone() {
        // the Vision Pro performance restriction's compile (x pinned at 1.0 aligns to 1.0244, y 0.267) and the stock foveation
        assert!(foveation_shift_is_clear(2784.0, 0.906, 1.0, 3.2));
        assert!(foveation_shift_is_clear(2560.0, 0.807, 0.267, 4.0));
        assert!(foveation_shift_is_clear(4064.0, 0.495, 0.539, 2.826));
        assert!(foveation_shift_is_clear(2624.0, 1.0, 0.0, 1.0), "no compressed edge: nothing to divide");
        assert_eq!(foveation_safe_shift(2560.0, 0.807, 0.267, 4.0), 0.267);
    }

    #[test]
    fn the_session_settings_are_corrected() {
        let dir = std::env::temp_dir().join(format!("fovguard_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("session.json");
        let s = json!({"session_settings": {"video": {
            "transcoding_view_resolution": {"variant": "Absolute", "Absolute": {"width": 2848, "height": {"set": true, "content": 2624}}},
            "preferred_fps": 90.0,
            "foveated_encoding": {"enabled": true, "content": {"center_size_x": 0.812, "center_size_y": 0.854, "center_shift_x": 1.0, "center_shift_y": 1.0,
                "edge_ratio_x": 3.2, "edge_ratio_y": 4.0}}}}});
        std::fs::write(&p, s.to_string()).unwrap();
        let lines = guard_foveation_session(&p);
        assert_eq!(lines.len(), 2, "{lines:?}");
        let r: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let b = r["session_settings"]["video"]["foveated_encoding"]["content"]["center_shift_y"].as_f64().unwrap();
        assert!(b < 1.0 && b > 0.95, "{b}");
        assert!(r.get("openvr_config").is_none(), "openvr_config is neither read nor written");
        assert!(guard_foveation_session(&p).is_empty(), "a second pass changes nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod fov_tests {
    use super::fov_scale_from;
    #[test]
    fn box_views_stand_in() {
        use super::{box_views, is_placeholder_views};
        assert!(is_placeholder_views(&[0.0; 6]), "both eyes at one point: the app's stand-in");
        assert!(!is_placeholder_views(&[-0.031, 0.0, 0.0, 0.031, 0.0, 0.0]));
        let (f, o) = box_views([1.22, 0.81, 0.9, 0.77], None);
        assert_eq!(f, [1.22, 0.81, 0.9, 0.77, 0.81, 1.22, 0.9, 0.77], "left eye left = outer, right eye right = outer");
        assert_eq!(o, [-0.0315, 0.0, 0.0, 0.0315, 0.0, 0.0], "no real views known: a 63 mm IPD");
        let known = ([1.7; 8], [-0.032, 0.001, 0.0, 0.032, 0.001, 0.0]);
        assert_eq!(box_views([1.0; 4], Some(&known)).1, known.1, "the last real eye offsets");
        assert_eq!(box_views([1.0; 4], Some(&([1.7; 8], [0.0; 6]))).1[3], 0.0315, "a known stand-in's offsets are not used");
        assert!(fov_scale_from(&[1.22, 0.81, 0.9, 0.77], &f).iter().all(|s| *s == 1.0), "the box told against itself: unrestricted, full render size");
    }
    // the Vision Pro's views as the host saved them: left eye l r u d, right eye l r u d
    const AVP: [f32; 8] = super::AVP_DEFAULT_FOV;

    #[test]
    fn the_headsets_own_values_restrict_nothing() {
        // outer (1.7823 + 1.7995) / 2 = 1.7909, inner 1.0218, upper 1.2211, lower 1.0218: the mask shows 1.79 1.02 1.22 1.02
        assert_eq!(fov_scale_from(&[1.79, 1.02, 1.22, 1.02], &AVP), [1.0; 4]);
        assert_eq!(fov_scale_from(&[1.7909, 1.0218, 1.2211, 1.0218], &AVP), [1.0; 4]);
        assert_eq!(fov_scale_from(&[3.0, 2.0, 2.0, 2.0], &AVP), [1.0; 4], "never more than the headset's");
    }

    #[test]
    fn an_override_is_a_fraction_per_edge_clamped_to_a_fifth() {
        let s = fov_scale_from(&[1.5, 1.02, 0.9, 0.1], &AVP);
        assert!((s[0] - 1.5 / 1.7909).abs() < 1e-6 && s[1] == 1.0);
        assert!((s[2] - 0.9 / 1.2211).abs() < 1e-6);
        assert_eq!(s[3], 0.2, "a view cannot be emptied");
        assert_eq!(fov_scale_from(&[0.0, -1.0, f32::NAN, 0.0], &AVP), [1.0; 4], "garbage means not restricted");
    }
}

#[cfg(test)]
mod encode_mask_tests {
    use super::*;

    #[test]
    fn parses_the_compiles_mask() {
        let v = json!({"kind": "polygon_uv_v1", "profile": "AVP optimized trade-off",
            "left": [[0.0, 0.2], [0.1, 0.0], [0.9, 0.0], [1.0, 0.2], [1.0, 1.0], [0.0, 1.0]],
            "right": [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]});
        let m = parse_encode_mask(&v).expect("a mask");
        assert_eq!(m.profile, "AVP optimized trade-off");
        assert_eq!(m.left.len(), 6);
        assert_eq!(m.right[2], [1.0, 1.0]);
    }

    #[test]
    fn refuses_what_is_not_a_mask() {
        assert!(parse_encode_mask(&json!(null)).is_none());
        assert!(parse_encode_mask(&json!({"kind": "corner_fraction_v1", "left": [[0, 0], [1, 0], [1, 1]], "right": [[0, 0], [1, 0], [1, 1]]})).is_none());
        let two = json!({"kind": "polygon_uv_v1", "left": [[0, 0], [1, 0]], "right": [[0, 0], [1, 0], [1, 1]]});
        assert!(parse_encode_mask(&two).is_none(), "fewer than 3 points");
        let far = json!({"kind": "polygon_uv_v1", "left": [[0, 0], [3, 0], [1, 1]], "right": [[0, 0], [1, 0], [1, 1]]});
        assert!(parse_encode_mask(&far).is_none(), "a point far outside the eye");
        let one_eye = json!({"kind": "polygon_uv_v1", "left": [[0, 0], [1, 0], [1, 1]]});
        assert!(parse_encode_mask(&one_eye).is_none(), "both eyes or none");
    }
}

#[cfg(test)]
mod own_views_tests {
    use super::*;

    #[test]
    fn the_headsets_own_views_survive_a_restriction() {
        // audit 2026-12-17 Q1: a restriction's box declared by a 1.4 app is the last views; the views it declared with no box sent stay readable apart
        let dir = std::env::temp_dir().join(format!("afx_views_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("airframexr_views.json");
        let own = [1.79f32, 1.02, 1.22, 1.02, 1.02, 1.79, 1.22, 1.02];
        let boxed = ([0.97f32, 0.71, 0.69, 0.63, 0.71, 0.97, 0.69, 0.63], [-0.031f32, 0.0, 0.0, 0.031, 0.0, 0.0]);
        save_views(&p, &(own, boxed.1), Some(&own), None);
        assert_eq!(load_own_fov(&p), Some(own));
        save_views(&p, &boxed, Some(&own), Some([0.97, 0.71, 0.69, 0.63]));
        assert_eq!(load_views(&p).map(|v| v.0), Some(boxed.0), "the last views are the box's");
        assert_eq!(load_own_fov(&p), Some(own), "the own views are kept");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["sent_box"].as_array().map(|a| a.len()), Some(4));
        std::fs::write(&p, r#"{"fov_tan":[1,1,1,1,1,1,1,1],"eye_offsets":[0,0,0,0,0,0]}"#).unwrap();
        assert_eq!(load_own_fov(&p), None, "a file from before 2.0.5 has none");
        std::fs::remove_dir_all(&dir).ok();
    }
}
