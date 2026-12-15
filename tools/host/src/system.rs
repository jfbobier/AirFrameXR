//! The PC the host runs on: the system check (`--system-check`: an NVIDIA GPU and a driver with the NVENC API the host is built against) and
//! the GPU sampler of a debug session, the GPU facts kept for the launcher, Windows' default playback device.
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// The host is built against NVENC API 12.2 (split-frame encoding needs >= 12.1): the driver must support at least that.
pub(crate) const MIN_NVENC_API: (u32, u32) = (12, 2);

pub(crate) fn check(gpu_info: Value) -> Value {
    let name = gpu_info["name"].as_str().unwrap_or("").to_string();
    let nvenc = gpu_info["nvenc_api"].as_str().unwrap_or("").to_string();
    let api = nvenc.split_once('.').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)));
    let has_nvidia = gpu_info["nvml"].as_i64().unwrap_or(0) == 1 || name.to_lowercase().contains("nvidia");
    let ok = has_nvidia && api.map_or(false, |v| v >= MIN_NVENC_API);
    json!({
        "version": crate::vision::VERSION,
        "alvr_protocol": alvr_common::protocol_id(),
        // what a compatible headset puts in its discovery broadcast (bytes 16..24, little endian), as a string (u64)
        "alvr_protocol_id": alvr_common::protocol_id_u64().to_string(),
        "gpu": gpu_info,
        "nvenc_api": nvenc,
        "ok": ok,
        "reason": if ok { "".to_string() } else if !has_nvidia {
            "AirFrameXR streams with NVIDIA's hardware video encoder (NVENC); no NVIDIA GPU was found".to_string()
        } else if api.is_none() {
            "the NVIDIA video encoder library (nvEncodeAPI64.dll) was not found: install or update the NVIDIA driver".to_string()
        } else {
            format!("the NVIDIA driver supports NVENC API {nvenc}; AirFrameXR needs {}.{} or newer: update the NVIDIA driver", MIN_NVENC_API.0, MIN_NVENC_API.1)
        },
    })
}

/// The GPU sampler of a debug session: one row of `sample` (NVML: utilisation, clocks, power, temperature) per second in the session folder's gpu.csv.
pub(crate) fn spawn_gpu_sampler(sample: fn() -> Option<String>) {
    thread::spawn(move || {
        let mut header_for: Option<PathBuf> = None;
        loop {
            thread::sleep(Duration::from_secs(1));
            let Some(dir) = crate::logs::debug_dir() else { continue };
            if header_for.as_ref() != Some(&dir) {
                crate::logs::debug_file_line("gpu.csv", "time,gpu_pct,mem_pct,enc_pct,dec_pct,graphics_mhz,memory_mhz,video_mhz,power_w,temp_c,pstate,vram_used_mb,clock_event_reasons");
                header_for = Some(dir);
            }
            if let Some(row) = sample() {
                crate::logs::debug_file_line("gpu.csv", &format!("{},{row}", crate::logs::local_time(false, false)));
            }
        }
    });
}

/// The GPU facts the launcher's pipeline model needs before a run (config/airframexr_gpu.json): name, driver, NVENC engines, the split conditions, and
/// whether NVENC encodes AV1 (the settings offer AV1 only then: docs/PLAN_CODEC_GENERIC_ENCODER.md 5).
pub(crate) fn save_gpu_info(path: &Path, gpu: &Value, nvenc_cfg: &Value) {
    let v = json!({ "name": gpu["name"], "driver": gpu["driver"], "nvenc_engines": nvenc_cfg["nvenc"]["split"]["engines"], "split": nvenc_cfg["nvenc"]["split"],
        "caps": nvenc_cfg["nvenc"]["caps"], "av1_encode": nvenc_cfg["nvenc"]["caps"]["av1_encode"].as_i64().map(|v| v == 1), "updated": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) });
    let _ = alvr_common::write_atomic(path, v.to_string().as_bytes());
}

/// The id of Windows' default playback device (what games play to), as ALVR's audio code names devices.
#[cfg(windows)]
pub(crate) fn default_playback_device_id() -> Option<String> {
    alvr_audio::AudioDevice::new_output(None).and_then(|d| alvr_audio::get_windows_device_id(&d)).ok()
}
#[cfg(not(windows))]
pub(crate) fn default_playback_device_id() -> Option<String> {
    None
}
