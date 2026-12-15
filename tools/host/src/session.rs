//! ALVR's `session.json` as the host reads it: the user's settings (`session_settings`), from which the stream is derived once per streamer session,
//! and the paired headsets (`client_connections`). ALVR's `openvr_config` (its cache of the last negotiation, for a SteamVR driver this project does not
//! have) is not read (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md 4.6).
use crate::{codec::Codec, nvidia_profile, system};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    thread,
    time::Duration,
};

/// Why the session could not be loaded (the message is the underlying error's).
#[derive(Debug)]
pub(crate) enum LoadError {
    Read(std::io::Error),
    Parse(serde_json::Error),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Read(e) => e.fmt(f),
            LoadError::Parse(e) => e.fmt(f),
        }
    }
}

/// A read is tried this many times, this far apart, before it counts as failed.
const ATTEMPTS: usize = 3;
const RETRY_PAUSE: Duration = Duration::from_millis(25);

/// The one reader of session.json: read, parse, and try again when either fails, because the streamer's windows replace the file while the host
/// runs (field 2026-11-07: a read that hit that moment made a session run with ALVR's default gamma). Returns the session and the attempt that
/// succeeded (0 = the first), or the last error once the attempts are spent.
fn load_inner(path: &Path, strip_bom: bool) -> Result<(Value, usize), LoadError> {
    let read = || -> Result<Value, LoadError> {
        let t = fs::read_to_string(path).map_err(LoadError::Read)?;
        // a UTF-8 BOM (Windows PowerShell's Set-Content, older Notepad) makes serde_json refuse the whole file
        serde_json::from_str(if strip_bom { t.trim_start_matches('\u{feff}') } else { t.as_str() }).map_err(LoadError::Parse)
    };
    let mut attempt = 0;
    loop {
        match read() {
            Ok(v) => return Ok((v, attempt)),
            Err(e) if attempt + 1 >= ATTEMPTS => return Err(e),
            Err(_) => {}
        }
        attempt += 1;
        thread::sleep(RETRY_PAUSE);
    }
}

/// The session as JSON (a BOM stripped, the read retried: `load_inner`).
pub(crate) fn load(path: &Path) -> Result<Value, LoadError> {
    load_inner(path, true).map(|(v, _)| v)
}

/// First start of a fresh install: `config/session.json` from the shipped `config/session.default.json`.
pub(crate) fn seed_session(config: &Path) -> bool {
    let s = config.join("session.json");
    let d = config.join("session.default.json");
    !s.exists() && d.exists() && fs::copy(&d, &s).is_ok()
}

/// The headset's address may change (DHCP). ALVR re-finds a trusted headset through its discovery broadcasts and records the
/// new `current_ip`; put it first in `manual_ips` so the next start dials it directly. Returns the changes made.
pub(crate) fn refresh_manual_ips(session: &Path) -> Vec<String> {
    let Ok(mut s) = load(session) else { return vec![] };
    let mut changes = vec![];
    if let Some(clients) = s["client_connections"].as_object_mut() {
        for (host, c) in clients.iter_mut() {
            let Some(cur) = c["current_ip"].as_str().map(str::to_string) else { continue };
            let ips = c["manual_ips"].as_array().cloned().unwrap_or_default();
            if ips.first().and_then(Value::as_str) != Some(cur.as_str()) {
                let mut new = vec![json!(cur)];
                new.extend(ips.into_iter().filter(|i| i.as_str() != Some(cur.as_str())));
                c["manual_ips"] = json!(new);
                changes.push(format!("{host}: manual IP {cur} first"));
            }
        }
    }
    if !changes.is_empty() {
        alvr_common::write_atomic(session, serde_json::to_string_pretty(&s).unwrap().as_bytes()).ok();
    }
    changes
}

/// (hostname, display name, ip) of the client ALVR is streaming to (connection_state "Streaming"), else the first trusted one.
pub(crate) fn headset(session: &Path, streaming_only: bool) -> Option<(String, String, String)> {
    let s = load(session).ok()?;
    let clients = s["client_connections"].as_object()?;
    let pick = clients.iter().find(|(_, c)| c["connection_state"] == "Streaming")
        .or_else(|| if streaming_only { None } else { clients.iter().find(|(_, c)| c["trusted"] == true) })?;
    let (h, c) = pick;
    let ip = c["current_ip"].as_str().map(str::to_string)
        .or_else(|| c["manual_ips"].as_array().and_then(|a| a.first()).and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    Some((h.clone(), c["display_name"].as_str().unwrap_or(h).to_string(), ip))
}

/// The stream in one line for the general log: what the encoder was built with, and the headset's negotiation (bit depth, encoding gamma) at connect.
pub(crate) fn stream_summary(session: &Path, cfg: &StreamCfg, neg: Option<&alvr_server_core::NegotiatedStream>, encoded: (i32, i32)) -> String {
    let s = load(session).unwrap_or_default();
    let bitrate = &s["session_settings"]["video"]["bitrate"]["mode"];
    let br = match bitrate["variant"].as_str() {
        Some("ConstantMbps") => {
            let fill = nvidia_profile::rate_fill();
            let mbps = bitrate["ConstantMbps"].as_f64().unwrap_or(0.0);
            if fill > 1.0 { format!("{mbps} Mbps constant (rate fill: NVENC's target up to x{fill:.2} until the stream averages the setting)") } else { format!("{mbps} Mbps constant") }
        }
        Some(v) => format!("bitrate {v}"),
        None => "bitrate ?".into(),
    };
    format!(
        "stream: {}x{} per eye @ {} Hz, {}, {}-bit, {}, encoded {}x{}, {br}, encoding gamma {}",
        cfg.eye_w, cfg.eye_h, cfg.fps, cfg.codec.name(),
        if neg.map_or(true, |n| n.use_10bit) { 10 } else { 8 },
        if cfg.foveated { "foveated" } else { "full frame" },
        encoded.0, encoded.1, neg.map_or(1.0, |n| n.encoding_gamma),
    )
}

/// The session ALVR, the encoder and the benchmarks read: present and valid JSON, else a message that says what to do. Read as ALVR's own reader will
/// (a BOM is NOT stripped here: server_core's parser refuses it and would reset the session, the pairing with it).
pub(crate) fn check(path: &Path, installed: bool) -> Result<(), String> {
    match load_inner(path, false) {
        Ok((v, _)) if v.is_object() => Ok(()),
        Ok(_) => Err(format!("{} is not an ALVR session (expected a JSON object)", path.display())),
        Err(LoadError::Read(_)) if installed => Err("config\\session.json is missing and there is no config\\session.default.json to create it from: this \
                                                 AirFrameXR folder is incomplete. Unzip the release again (you can keep your config\\ folder)."
            .into()),
        Err(LoadError::Read(e)) => Err(format!("cannot read the session {}: {e} (pass --session <file> or --install-dir <AirFrameXR folder>)", path.display())),
        Err(LoadError::Parse(e)) => Err(format!(
            "{} is not valid JSON ({e}). Fix the edit, or delete the file to start again from config\\session.default.json \
             (your headset pairing is stored in it: pair again with configure.exe).",
            path.display()
        )),
    }
}

/// The stream the encoder and the shim's frame ring are built from, once per streamer session (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.2): derived from the
/// session's settings at the start, the way ALVR's server_core will negotiate it with the headset (`alvr/server_core/src/connection.rs`
/// connection_pipeline). A headset whose negotiation differs gets no stream (`differences`): changing it needs a streamer restart.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct StreamCfg {
    pub(crate) eye_w: i64,
    pub(crate) eye_h: i64,
    pub(crate) fps: f64,
    pub(crate) foveated: bool,
    /// the foveation geometry (centre size x / y, centre shift x / y, edge ratio x / y) from the session's settings, used by the warp and by the QP
    /// map (which follows it with or without the warp)
    pub(crate) geom: [f64; 6],
    pub(crate) codec: Codec,
}

impl StreamCfg {
    /// The `stream_built` event's data: what the encoder was built with, once per streamer session (the harness's oracles read the stream here,
    /// not from ALVR's openvr_config cache).
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let g = self.geom;
        serde_json::json!({ "eye_width": self.eye_w, "eye_height": self.eye_h, "fps": self.fps, "foveated": self.foveated, "codec": self.codec.name(),
            "center_size_x": g[0], "center_size_y": g[1], "center_shift_x": g[2], "center_shift_y": g[3], "edge_ratio_x": g[4], "edge_ratio_y": g[5] })
    }
}

/// ALVR's `align32` (connection.rs): the stream's eye size is a multiple of 32, rounded down.
fn align32(v: f64) -> i64 {
    ((v / 32.0).floor() * 32.0) as i64
}

/// The stream as the session's settings define it (see `StreamCfg`). The eye size must be ALVR's Absolute variant with its height set (what the settings
/// window and the wizard write: the compiled golden session); a Scale size or a missing height depends on the headset and cannot be known before it
/// connects: an error that says so.
pub(crate) fn stream_from_settings(session_path: &Path) -> Result<StreamCfg, String> {
    let s = load(session_path).map_err(|e| format!("session.json cannot be read: {e}"))?;
    Ok(stream_from_session(&s)?)
}

pub(crate) fn stream_from_session(s: &Value) -> Result<StreamCfg, String> {
    let v = &s["session_settings"]["video"];
    let res = &v["transcoding_view_resolution"];
    if res["variant"].as_str() != Some("Absolute") {
        return Err(format!(
            "the stream's per-eye size is not set as a size (session_settings.video.transcoding_view_resolution is {}): run the wizard or set it in the settings",
            res["variant"]
        ));
    }
    let w = res["Absolute"]["width"].as_f64().filter(|w| *w >= 32.0);
    let h = if res["Absolute"]["height"]["set"].as_bool() == Some(true) { res["Absolute"]["height"]["content"].as_f64().filter(|h| *h >= 32.0) } else { None };
    let (Some(w), Some(h)) = (w, h) else {
        return Err("the stream's per-eye size has no width and height in session.json: run the wizard or set it in the settings".into());
    };
    let fps = v["preferred_fps"].as_f64().filter(|f| *f > 0.0).ok_or("session.json has no refresh rate (session_settings.video.preferred_fps)")?;
    let fov = &v["foveated_encoding"];
    let foveated = fov["enabled"].as_bool().unwrap_or(false);
    let c = &fov["content"];
    let g = |k: &str| c[k].as_f64().unwrap_or(0.0);
    let geom = [g("center_size_x"), g("center_size_y"), g("center_shift_x"), g("center_shift_y"), g("edge_ratio_x"), g("edge_ratio_y")];
    Ok(StreamCfg {
        eye_w: align32(w),
        eye_h: align32(h),
        fps,
        foveated,
        geom,
        codec: Codec::from_session_variant(v["preferred_codec"]["variant"].as_str()),
    })
}

/// What a headset's negotiation changed from the stream the encoder was built with: one phrase per difference, empty when they agree. The host sends
/// such a headset nothing and says this (changing the stream needs a streamer restart).
pub(crate) fn differences(built: &StreamCfg, neg: &alvr_server_core::NegotiatedStream) -> Vec<String> {
    let mut d = vec![];
    if (neg.eye_width as i64, neg.eye_height as i64) != (built.eye_w, built.eye_h) {
        d.push(format!("the headset negotiated {}x{} per eye, the streamer was built for {}x{}", neg.eye_width, neg.eye_height, built.eye_w, built.eye_h));
    }
    if (neg.refresh_rate as f64 - built.fps).abs() > 0.01 {
        d.push(format!("the headset runs {} Hz, the streamer was built for {} Hz (choose a rate the headset has)", neg.refresh_rate, built.fps));
    }
    if neg.foveated != built.foveated {
        d.push(if built.foveated {
            "this headset cannot use the warp: choose QP map in Encoding and foveation".to_string()
        } else {
            "the headset negotiated the warp, the streamer was built without it".to_string()
        });
    }
    match Codec::from_alvr(neg.codec) {
        Some(c) if c == built.codec => {}
        Some(c) => d.push(format!(
            "the headset negotiated {} but the streamer was built for {}{}",
            c.name(), built.codec.name(),
            if built.codec == Codec::Av1 { ": this headset cannot decode AV1, choose HEVC in Encoding and foveation" } else { "" }
        )),
        None => d.push(format!("the headset negotiated {:?}, which the streamer does not encode", neg.codec)),
    }
    d
}

/// `session_settings.audio.game_audio` as ALVR will use it (server_core captures and streams it by itself).
pub(crate) fn game_audio_config(session_path: &Path) -> Value {
    let s = load(session_path).unwrap_or_default();
    let g = &s["session_settings"]["audio"]["game_audio"];
    json!({
        "enabled": g["enabled"].as_bool(),
        "device": if g["content"]["device"]["set"].as_bool() == Some(true) { g["content"]["device"]["content"].clone() } else { json!("windows default output") },
        "mute_when_streaming": g["content"]["mute_when_streaming"].as_bool(),
        "windows_default_id": system::default_playback_device_id(),
    })
}

#[cfg(test)]
mod loader_tests {
    use super::*;

    fn file(name: &str, text: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("session_loader_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn a_bom_is_stripped_for_the_host_and_refused_by_the_check() {
        let p = file("bom.json", b"\xef\xbb\xbf{\"session_settings\":{\"video\":{\"preferred_fps\":100.0,\"transcoding_view_resolution\":{\"variant\":\"Absolute\",\"Absolute\":{\"width\":3648,\"height\":{\"set\":true,\"content\":3200}}}}}}");
        let (s, attempt) = load_inner(&p, true).unwrap();
        assert_eq!((s["session_settings"]["video"]["preferred_fps"].as_f64(), attempt), (Some(100.0), 0));
        assert_eq!(stream_from_settings(&p).unwrap().fps, 100.0);
        // ALVR's own reader refuses the file (and would reset the session): the check says so instead of letting it through
        assert!(check(&p, true).unwrap_err().contains("is not valid JSON"));
        let plain = file("plain.json", b"{\"openvr_config\":{}}");
        assert!(check(&plain, true).is_ok());
        assert!(check(&file("list.json", b"[1, 2]"), true).unwrap_err().contains("is not an ALVR session"));
    }

    #[test]
    fn an_atomic_write_replaces_the_file_and_leaves_no_temporary_file() {
        let p = file("atomic.json", b"{\"old\": true, \"padding\": \"a file longer than what replaces it\"}");
        alvr_common::write_atomic(&p, b"{\"new\": 1}").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"{\"new\": 1}");
        // a file that does not exist yet is created
        let fresh = p.with_file_name("atomic_fresh.json");
        let _ = fs::remove_file(&fresh);
        alvr_common::write_atomic(&fresh, b"[]").unwrap();
        assert_eq!(fs::read(&fresh).unwrap(), b"[]");
        let left: Vec<String> = fs::read_dir(p.parent().unwrap()).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp")).collect();
        assert!(left.is_empty(), "temporary files left behind: {left:?}");
        // a folder that does not exist: an error, nothing created
        assert!(alvr_common::write_atomic(&p.parent().unwrap().join("no_such_folder").join("x.json"), b"1").is_err());
    }

    #[test]
    fn a_file_that_stays_unreadable_fails_after_the_retries() {
        let missing = std::env::temp_dir().join(format!("session_loader_{}", std::process::id())).join("missing.json");
        let t0 = std::time::Instant::now();
        assert!(matches!(load_inner(&missing, true), Err(LoadError::Read(_))));
        assert!(t0.elapsed() >= RETRY_PAUSE * (ATTEMPTS as u32 - 1), "every attempt was made");
        assert!(matches!(load(&file("half.json", b"{ \"openvr_config\": ")), Err(LoadError::Parse(_))), "a file caught half written");
        assert!(check(&missing, true).unwrap_err().contains("session.json is missing"));
        assert!(check(&missing, false).unwrap_err().contains("cannot read the session"));
        assert_eq!(headset(&missing, false), None);
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    fn session(variant: &str, w: f64, h: Option<f64>, fps: f64, fov: bool, codec: &str) -> Value {
        json!({ "session_settings": { "video": {
            "transcoding_view_resolution": { "variant": variant, "Scale": 1.0, "Absolute": { "width": w, "height": { "set": h.is_some(), "content": h.unwrap_or(0.0) } } },
            "preferred_fps": fps,
            "foveated_encoding": { "enabled": fov, "content": { "center_size_x": 0.45, "center_size_y": 0.4, "center_shift_x": 0.4, "center_shift_y": 0.1, "edge_ratio_x": 4.0, "edge_ratio_y": 5.0 } },
            "preferred_codec": { "variant": codec },
        } } })
    }

    fn neg(w: u32, h: u32, fps: f32, fov: bool, codec: alvr_session::CodecType) -> alvr_server_core::NegotiatedStream {
        alvr_server_core::NegotiatedStream { eye_width: w, eye_height: h, refresh_rate: fps, foveated: fov, codec, use_10bit: true, full_range: true, enable_hdr: false, encoding_gamma: 1.0 }
    }

    #[test]
    fn the_stream_is_the_settings_aligned_like_alvr() {
        let c = stream_from_session(&session("Absolute", 3650.0, Some(3210.0), 100.0, true, "Hevc")).unwrap();
        assert_eq!((c.eye_w, c.eye_h, c.fps, c.foveated, c.codec), (3648, 3200, 100.0, true, Codec::Hevc));
        assert_eq!(c.geom, [0.45, 0.4, 0.4, 0.1, 4.0, 5.0]);
        assert_eq!(stream_from_session(&session("Absolute", 1664.0, Some(1760.0), 90.0, false, "AV1")).unwrap().codec, Codec::Av1);
    }

    #[test]
    fn a_size_that_depends_on_the_headset_is_refused_at_the_start() {
        assert!(stream_from_session(&session("Scale", 3648.0, Some(3200.0), 90.0, true, "Hevc")).is_err());
        assert!(stream_from_session(&session("Absolute", 3648.0, None, 90.0, true, "Hevc")).is_err());
    }

    #[test]
    fn a_negotiation_that_differs_is_named() {
        let built = stream_from_session(&session("Absolute", 1664.0, Some(1760.0), 90.0, true, "AV1")).unwrap();
        assert!(differences(&built, &neg(1664, 1760, 90.0, true, alvr_session::CodecType::AV1)).is_empty());
        let d = differences(&built, &neg(1664, 1760, 72.0, false, alvr_session::CodecType::Hevc));
        assert_eq!(d.len(), 3, "{d:?}");
        assert!(d[2].contains("cannot decode AV1"));
        assert_eq!(differences(&built, &neg(2048, 2208, 90.0, true, alvr_session::CodecType::AV1)).len(), 1);
    }
}
