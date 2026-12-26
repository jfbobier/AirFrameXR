//! The host's live controls: the command channel from the streamer window (lines on stdin, `--gui`) and the recenter hotkey. Each command
//! leaves a request in a static that the thread concerned takes (the main loop, the tracking thread).
use std::{
    io::BufRead,
    sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering},
    thread,
    time::Duration,
};

pub(crate) static QUIT: AtomicBool = AtomicBool::new(false);
/// headset height request (f32 bits, metres); 0 = none pending
pub(crate) static HEIGHT_REQ: AtomicU32 = AtomicU32::new(0);
/// user display gamma (f32 bits); 0 = unchanged
pub(crate) static GAMMA_REQ: AtomicU32 = AtomicU32::new(0);
/// -1 nothing pending, 0 debug off, 1 debug on
pub(crate) static DEBUG_REQ: AtomicI32 = AtomicI32::new(-1);
/// frame generation on/off from AirFrameXR.exe (-1 none, 0 off, 1 on); applied by the main loop to the running encoder and the shim's pacing
pub(crate) static FRAME_GEN_REQ: AtomicI32 = AtomicI32::new(-1);
/// frame generation rate from AirFrameXR.exe (-1 none, else `pipeline::FgRate::index`: 0 third, 1 half)
pub(crate) static FG_RATE_REQ: AtomicI32 = AtomicI32::new(-1);
/// the game fps lock, -1 none, 0 = no lock
pub(crate) static FG_CAP_REQ: AtomicI32 = AtomicI32::new(-1);
/// `recenter`: turn the published tracking space so the head's forward is -Z and its position the origin (taken at the next tracking sample)
pub(crate) static RECENTER_REQ: AtomicBool = AtomicBool::new(false);
/// colour correction (brightness, contrast, saturation, sharpening as f32 bits) and its "pending" flag
pub(crate) static COLOR_REQ: [AtomicU32; 4] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
pub(crate) static COLOR_PENDING: AtomicBool = AtomicBool::new(false);
/// 1.4-foundation E4: a `fov_override` line (what the 1.4 streamer sent live) is ignored: the field of view is compiled per streamer start. Set when one
/// arrived (the main loop then says so in the log, once per line received).
pub(crate) static FOV_OVERRIDE_IGNORED: AtomicBool = AtomicBool::new(false);
/// `client_sharpen on|off` from the streamer: -1 = nothing new
pub(crate) static CLIENT_SHARPEN_REQ: AtomicI32 = AtomicI32::new(-1);
/// `mask_fill on|off` (F2 lab switch, live): -1 = nothing new
pub(crate) static MASK_FILL_REQ: AtomicI32 = AtomicI32::new(-1);
/// `lab_identity 0..3` (the frame-identity lab arm, live, docs/PLAN_UNIVERSAL_OPENXR.md Phase B): -1 = nothing new
pub(crate) static LAB_IDENTITY_REQ: AtomicI32 = AtomicI32::new(-1);

/// The headset height handed to games (m), within its bounds: 0 (or less, or not a number) = the headset's own floor estimate, else 0.5 to 2.5 m.
/// One rule for the `height` command and for the value the host starts with (`headset.height_m`, `--height-m`).
pub(crate) fn clamp_height_m(h: f32) -> f32 {
    if h > 0.0 { h.clamp(0.5, 2.5) } else { 0.0 }
}

/// Virtual-key codes of a combination like "Ctrl+Alt+R" (modifiers, then one key: a letter or digit, F1-F24, Insert, Delete, Home, End, PageUp,
/// PageDown, Pause); None for "off" or a name that is not understood.
pub(crate) fn parse_hotkey(s: &str) -> Option<Vec<i32>> {
    let mut keys = Vec::new();
    for t in s.split('+').map(|t| t.trim().to_ascii_lowercase()) {
        let vk = match t.as_str() {
            "ctrl" | "control" => 0x11,
            "alt" => 0x12,
            "shift" => 0x10,
            "insert" | "ins" => 0x2D,
            "delete" | "del" => 0x2E,
            "home" => 0x24,
            "end" => 0x23,
            "pageup" => 0x21,
            "pagedown" => 0x22,
            "pause" => 0x13,
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => k.as_bytes()[0].to_ascii_uppercase() as i32,
            k if k.starts_with('f') && k[1..].parse::<i32>().map(|n| (1..=24).contains(&n)).unwrap_or(false) => 0x70 + k[1..].parse::<i32>().unwrap() - 1,
            _ => return None,
        };
        keys.push(vk);
    }
    if keys.is_empty() { None } else { Some(keys) }
}

/// Polls the key combination and requests a recenter on every press (any window has the focus: the game does). Windows only.
#[cfg(windows)]
pub(crate) fn spawn_recenter_hotkey(spec: &str) {
    extern "system" {
        fn GetAsyncKeyState(vk: i32) -> i16;
    }
    let Some(keys) = parse_hotkey(spec) else {
        crate::logs::general("WARN", &format!("recenter key '{spec}' is not understood (e.g. Ctrl+Alt+R, F9, Insert): no recenter hotkey"));
        return;
    };
    crate::logs::general("INFO", &format!("recenter hotkey: {spec}"));
    thread::spawn(move || {
        let mut was = false;
        loop {
            let down = keys.iter().all(|&k| unsafe { GetAsyncKeyState(k) } < 0);
            if down && !was {
                RECENTER_REQ.store(true, Ordering::SeqCst);
                crate::logs::general("INFO", "recenter (hotkey)");
            }
            was = down;
            thread::sleep(Duration::from_millis(25));
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn spawn_recenter_hotkey(_spec: &str) {}

/// The control thread. Commands (one per line): `quit`, `gamma <0.5..2.0>`, `log_level error|warn|info|verbose|debug`, `debug on|off`,
/// `hmd_debug on|off` (next connection), `frame_gen on|off`, `frame_gen_rate third|half`, `recenter`, `frame_gen_cap <fps>` (0 = none), `height <m>` (headset height above the floor
/// handed to games, re-anchored to the current pose; 0 = headset floor), `client_sharpen on|off` (our client's sharpening, live),
/// `mask_fill on|off` (the mask's flat fill, live), `lab_identity <0..3>` (the frame-identity lab arm, live),
/// `color <brightness> <contrast> <saturation> <sharpening>`; `fov_override ...` is ignored since 1.4-foundation (the field of view is compiled
/// per streamer start). Anything else is skipped. End of input (the GUI went away) = quit.
pub(crate) fn spawn_stdin_control() {
    thread::spawn(|| {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            let mut w = line.split_whitespace();
            match (w.next(), w.next()) {
                (Some("quit"), _) => break,
                (Some("gamma"), Some(g)) => {
                    if let Ok(g) = g.parse::<f32>() {
                        GAMMA_REQ.store(g.clamp(0.5, 2.0).to_bits(), Ordering::SeqCst);
                    }
                }
                (Some("log_level"), Some(v)) => {
                    if let Some(l) = crate::logs::Level::parse(v) {
                        crate::logs::set_level(l);
                        crate::logs::general("INFO", &format!("log level {}", l.name().to_lowercase()));
                    }
                }
                (Some("debug"), Some(v)) => DEBUG_REQ.store((v == "on" || v == "1") as i32, Ordering::SeqCst),
                (Some("hmd_debug"), Some("on" | "1")) => alvr_server_core::set_headset_debug(true),
                (Some("hmd_debug"), Some("off" | "0")) => alvr_server_core::set_headset_debug(false),
                (Some("frame_gen"), Some(v)) => FRAME_GEN_REQ.store((v == "on" || v == "1") as i32, Ordering::SeqCst),
                (Some("frame_gen_rate"), Some(v)) => {
                    if let Some(r) = crate::pipeline::FgRate::parse(v) {
                        FG_RATE_REQ.store(r.index(), Ordering::SeqCst);
                    }
                }
                (Some("recenter"), _) => RECENTER_REQ.store(true, Ordering::SeqCst),
                (Some("frame_gen_cap"), Some(v)) => {
                    if let Ok(f) = v.parse::<f64>() {
                        FG_CAP_REQ.store(f.clamp(0.0, 240.0).round() as i32, Ordering::SeqCst);
                    }
                }
                (Some("height"), Some(h)) => {
                    if let Ok(h) = h.parse::<f32>() {
                        let h = clamp_height_m(h);
                        HEIGHT_REQ.store(if h == 0.0 { f32::MIN_POSITIVE } else { h }.to_bits(), Ordering::SeqCst);   // (0 bits = nothing pending)
                    }
                }
                (Some("client_sharpen"), Some(v)) => CLIENT_SHARPEN_REQ.store((v == "on" || v == "1") as i32, Ordering::SeqCst),
                (Some("mask_fill"), Some(v)) => MASK_FILL_REQ.store((v == "on" || v == "1") as i32, Ordering::SeqCst),
                (Some("lab_identity"), Some(v)) => {
                    if let Ok(n) = v.parse::<i32>() {
                        LAB_IDENTITY_REQ.store(n.clamp(0, 3), Ordering::SeqCst);
                    }
                }
                (Some("fov_override"), _) => FOV_OVERRIDE_IGNORED.store(true, Ordering::SeqCst),
                (Some("color"), Some(first)) => {
                    let vals: Vec<f32> = std::iter::once(first).chain(w).filter_map(|x| x.parse().ok()).collect();
                    if vals.len() == 4 {
                        for (k, v) in vals.iter().enumerate() {
                            COLOR_REQ[k].store(v.to_bits(), Ordering::SeqCst);
                        }
                        COLOR_PENDING.store(true, Ordering::SeqCst);
                    }
                }
                _ => {}
            }
        }
        QUIT.store(true, Ordering::SeqCst);
    });
}
