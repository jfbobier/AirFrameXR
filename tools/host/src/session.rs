//! ALVR's `session.json` as the host reads it: the stream ALVR negotiated (`openvr_config`), the user's settings (`session_settings`) and the
//! paired headsets (`client_connections`).
use crate::{logs, nvidia_profile, system};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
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

/// `load` for the readers that cannot go on without the session (the encoder's configuration, the negotiated stream): once the retries are spent
/// the host stops with a message that names the file.
pub(crate) fn load_or_panic(path: &Path) -> Value {
    load(path).unwrap_or_else(|e| panic!("cannot read the session {}: {e}", path.display()))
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

/// The negotiated stream in one line for the general log (ALVR persists it in `openvr_config` before it reports the connection).
pub(crate) fn stream_summary(session: &Path, encoded: (i32, i32)) -> String {
    let s = load(session).unwrap_or_default();
    let c = &s["openvr_config"];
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
        c["eye_resolution_width"], c["eye_resolution_height"], c["refresh_rate"],
        match c["codec"].as_i64() { Some(0) => "H.264", Some(1) => "HEVC", Some(2) => "AV1", _ => "?" },
        if c["use_10bit_encoder"] == true { 10 } else { 8 },
        if c["enable_foveated_encoding"] == true { "foveated" } else { "full frame" },
        encoded.0, encoded.1, c["encoding_gamma"],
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

/// The session's encoding gamma (`openvr_config.encoding_gamma`, negotiated and persisted by ALVR at connect): what the shim encodes with (it sends
/// pow(v, 1/gamma), as ALVR's SteamVR compositor does in FrameRender.fx; the client decodes with pow(v, gamma)). A session without the key is ALVR's 1.0.
/// When the session cannot be read even after the loader's retries, the last good value is kept; that, and a read that needed a retry, is said in the log.
pub(crate) fn read_encoding_gamma(session_path: &Path) -> f32 {
    static LAST_GOOD: AtomicU32 = AtomicU32::new(0);
    match load_inner(session_path, true) {
        Ok((s, attempt)) => {
            let v = s["openvr_config"]["encoding_gamma"].as_f64().filter(|g| *g > 0.1 && *g < 10.0).unwrap_or(1.0) as f32;
            if attempt > 0 {
                logs::general("INFO", &format!("encoding gamma {v:.2} read at the attempt {} (session.json was being replaced)", attempt + 1));
            }
            LAST_GOOD.store(v.to_bits(), Ordering::Relaxed);
            v
        }
        Err(last_err) => {
            let last = f32::from_bits(LAST_GOOD.load(Ordering::Relaxed));
            let v = if last > 0.0 { last } else { 1.0 };
            logs::general("WARN", &format!("encoding gamma: session.json could not be read ({last_err}); using {v:.2} ({})", if last > 0.0 { "the last value read" } else { "ALVR's default" }));
            v
        }
    }
}

/// Stream parameters ALVR writes into the session's `openvr_config` when it negotiates with a client (it persists them at connect,
/// before the headset sends its views). Everything the encoder and the shim's frame ring are built from.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct StreamCfg {
    pub(crate) eye_w: i64,
    pub(crate) eye_h: i64,
    pub(crate) fps: f64,
    pub(crate) foveated: bool,
    pub(crate) geom: [f64; 6],
}

/// The negotiated stream as the session holds it now (read at the start and at every connect).
pub(crate) fn read_stream_cfg(session_path: &Path) -> StreamCfg {
    let s = load_or_panic(session_path);
    let c = &s["openvr_config"];
    let g = |k: &str| c[k].as_f64().unwrap_or(0.0);
    StreamCfg {
        eye_w: c["eye_resolution_width"].as_i64().unwrap_or(0),
        eye_h: c["eye_resolution_height"].as_i64().unwrap_or(0),
        fps: g("refresh_rate"),
        foveated: c["enable_foveated_encoding"].as_bool().unwrap_or(false),
        // the geometry only matters (and ALVR only keeps it) while foveation is on
        geom: if c["enable_foveated_encoding"].as_bool().unwrap_or(false) {
            [
                g("foveation_center_size_x"), g("foveation_center_size_y"), g("foveation_center_shift_x"),
                g("foveation_center_shift_y"), g("foveation_edge_ratio_x"), g("foveation_edge_ratio_y"),
            ]
        } else {
            [0.0; 6]
        },
    }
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
        let p = file("bom.json", b"\xef\xbb\xbf{\"openvr_config\":{\"refresh_rate\":100}}");
        let (s, attempt) = load_inner(&p, true).unwrap();
        assert_eq!((s["openvr_config"]["refresh_rate"].as_i64(), attempt), (Some(100), 0));
        assert_eq!(read_stream_cfg(&p).fps, 100.0);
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
