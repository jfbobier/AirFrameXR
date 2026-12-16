//! The thread that takes server_core's events: the headset's tracking samples (head and hands published to the shim, the display rate they
//! reveal handed to the host's clock), controller input, the headset's views, connection events.
use crate::{
    clock::{FOLLOW_RATE, NOMINAL_PERIOD_NS},
    control, display_clock,
    events::event,
    fov, logs, nvh, phase, session,
    stats::{push_bounded, TRACKING_GAP_MS},
    system, telemetry, timing, Shared,
};
use alvr_common::{BUTTON_INFO, HAND_LEFT_ID, HAND_RIGHT_ID, HEAD_ID};
use alvr_packets::ButtonValue;
use alvr_server_core::{ServerCoreContext, ServerCoreEvent};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

/// the client's tracking cadence was judged not to be a display rate (logged once per connection)
static RATE_IGNORED: AtomicBool = AtomicBool::new(false);
/// when the last tracking packet arrived (ns since the host started; 0 = none yet): the spacing goes to TRACKING_GAP_MS
static LAST_TRACKING_NS: AtomicU64 = AtomicU64::new(0);

/// Per-hand input state in the Touch layout (see ovrshim/ipc.h).
#[derive(Default, Clone, Copy)]
struct HandInputState {
    clicks: u32,
    touches: u32,
    trigger: f32,
    squeeze: f32,
    stick_x: f32,
    stick_y: f32,
}

impl HandInputState {
    fn apply(&mut self, input: &str, value: &ButtonValue) {
        let on = match value {
            ButtonValue::Binary(b) => *b,
            ButtonValue::Scalar(v) => *v > 0.5,
        };
        let v = match value {
            ButtonValue::Scalar(v) => *v,
            ButtonValue::Binary(b) => *b as u32 as f32,
        };
        let set = |mask: &mut u32, bit: u32| {
            if on {
                *mask |= bit
            } else {
                *mask &= !bit
            }
        };
        match input {
            "a/click" | "x/click" => set(&mut self.clicks, 1),
            "b/click" | "y/click" => set(&mut self.clicks, 2),
            "thumbstick/click" => set(&mut self.clicks, 4),
            "menu/click" => set(&mut self.clicks, 8),
            "system/click" => set(&mut self.clicks, 16),
            // 2.0.3 (docs/PLAN_CONTROLLER_DPAD.md, ipc.h kClickDpadUp..kClickBumper): passed through by ALVR for any client that sends them
            "dpad_up/click" => set(&mut self.clicks, 32),
            "dpad_down/click" => set(&mut self.clicks, 64),
            "dpad_left/click" => set(&mut self.clicks, 128),
            "dpad_right/click" => set(&mut self.clicks, 256),
            "view/click" => set(&mut self.clicks, 512),
            "bumper/click" => set(&mut self.clicks, 1024),
            "a/touch" | "x/touch" => set(&mut self.touches, 1),
            "b/touch" | "y/touch" => set(&mut self.touches, 2),
            "thumbstick/touch" => set(&mut self.touches, 4),
            "trigger/touch" => set(&mut self.touches, 8),
            "thumbrest/touch" => set(&mut self.touches, 16),
            "trigger/value" => self.trigger = v,
            "squeeze/value" => self.squeeze = v,
            "thumbstick/x" => self.stick_x = v,
            "thumbstick/y" => self.stick_y = v,
            _ => {}
        }
    }
}

/// Keeps the last tracking samples for the frame generator (see `Shared::recent_samples`); a clock restart (the headset reconnected) clears it.
pub(crate) fn push_recent_sample(shared: &Shared, ts: Duration, q: [f32; 4]) {
    {
        let mut ring = shared.recent_samples.lock();
        if ring.back().map(|(t, _)| ts > *t).unwrap_or(true) {
            ring.push_back((ts, q));
            while ring.len() > 48 {
                ring.pop_front();
            }
        } else if ring.back().map(|(t, _)| ts + Duration::from_secs(1) < *t).unwrap_or(false) {
            ring.clear();
            ring.push_back((ts, q));
        } else {
            return;
        }
    }
    shared.sample_wake.notify();   // frame generation may be waiting for this sample (pipeline.rs `fg_pick_sample`)
}

/// The headset disconnected: its poses are not the next connection's. The latest sample, and (2.0.4) the recent samples: a headset whose
/// clock goes on (the same app run, back after a link loss) does not trip the ring's own "clock restarted" reset, and with frame generation
/// the first frame of the new connection was stamped with the last pose of the old one (`pick_fresh` keeps the newest sample in hand).
pub(crate) fn forget_connection_poses(shared: &Shared) {
    *shared.latest_sample_ts.lock() = None;
    shared.recent_samples.lock().clear();
}

/// Starts the event thread and returns it. It runs until `stop` is set (checked at every event and every 100 ms without one): the host
/// joins it before it closes the shim's IPC block, which this thread publishes the poses to. `vsync_period_ns` is the host clock's period (this thread sets it from the headset's cadence), `height_m` the headset
/// height handed to games (0 = the headset's own floor estimate; `height <m>` on stdin changes it), `ipc_addr` the shim's IPC block (0 = no shim).
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn(events: mpsc::Receiver<ServerCoreEvent>, origin: Instant, ctx: Arc<ServerCoreContext>, shared: Arc<Shared>, vsync_period_ns: Arc<AtomicU64>, session_path: PathBuf,
                    height_m: f32, ipc_addr: usize, stop: Arc<AtomicBool>) -> thread::JoinHandle<()> {
    let mut height_target = height_m;
    thread::Builder::new().name("events".into()).spawn(move || {
        timing::set_thread_priority(2); // THREAD_PRIORITY_HIGHEST, as the clock / intake / encoder threads: every head and hand pose goes through here
        let ipc = ipc_addr as *mut std::ffi::c_void;
        let mut hands = [HandInputState::default(); 2];
        // Height calibration. VDXR treats our LibOVR as an eye-level-origin runtime (no Virtual Desktop server running): LOCAL space is the head
        // pose as published, STAGE / LOCAL_FLOOR add the eye height we report (OVR_KEY_EYE_HEIGHT). So, like Oculus' runtime: the anchored head
        // (at connect, after a short settle, and whenever the launcher sends a new height) is published at y = 0 (eye-level origin) with the
        // headset's own vertical movement on top, and the eye height games get is `height_target` (0 = the headset's own floor estimate: its y
        // at the anchor). Floor-level games then see the player at that height, eye-level games at the origin (before this a floor-level game saw
        // height + 1.675 m and an eye-level game a head 1.3 m above its origin: the scene looked far too low).
        let mut height_offset = 0f32;
        let mut height_anchored = false;
        // `recenter` (the launcher, for a headset whose own forward is the room's, not the player's): the published tracking space is
        // turned so the head's forward at that moment is -Z and its position the origin; height as above. Nothing until asked.
        let mut recenter: Option<(alvr_common::glam::Quat, alvr_common::glam::Vec3)> = None;
        let mut recenter_pending = false;
        let mut samples_since_connect = 0u32;
        let mut rate_est = display_clock::RateEstimator::new();
        // the display period measured from the headset's timestamps (display_clock.rs): the grid's period once it is known
        let mut display_clock = display_clock::DisplayClock::new();
        let mut clock_applied = false;
        let mut buttons_seen = 0usize;
        let mut invalid_views = 0usize;
        loop {
            let ev = match events.recv_timeout(Duration::from_millis(100)) {
                Ok(ev) => ev,
                Err(mpsc::RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if stop.load(Ordering::Relaxed) {
                break; // the host is stopping: nothing more is published (the IPC block is about to be closed)
            }
            match ev {
                ServerCoreEvent::ClientConnected => {
                    phase::reset();
                    height_anchored = false;
                    samples_since_connect = 0;
                    rate_est.reset();
                    display_clock.reset();
                    clock_applied = false;
                    RATE_IGNORED.store(false, Ordering::Relaxed);
                    recenter = None;
                    recenter_pending = false;
                    shared.connect_pending.store(true, Ordering::SeqCst);
                    shared.client_connected.store(true, Ordering::SeqCst);
                    shared.restart_from_idr.store(true, Ordering::SeqCst);
                    let hs = session::headset(&session_path, true);
                    if let Some((h, name, ip)) = &hs {
                        logs::general("INFO", &format!("headset connected: {name} ({h}) at {ip}"));
                    }
                    *shared.headset.lock() = hs.clone();
                    // the controller the games are told (controllers.rs): set before the shim sees the connection
                    let model = hs.as_ref().map(|(_, n, _)| crate::controllers::model_for(n)).unwrap_or(0);
                    if !ipc.is_null() {
                        unsafe { nvh::nvh_ipc_set_controller_model(ipc, model) };
                    }
                    if model != 0 {
                        logs::general("INFO", &format!("controllers: the games are offered this headset's own controller profile (VDXR HmdModel {model})"));
                    }
                    event(origin, "client_connected", json!(hs.map(|(h, n, ip)| json!({ "hostname": h, "name": n, "ip": ip, "controller_model": model }))));
                }
                ServerCoreEvent::ClientDisconnected => {
                    shared.client_connected.store(false, Ordering::SeqCst);
                    shared.stream_ready.store(false, Ordering::SeqCst);
                    // 2.0.4: nothing of this connection reaches the next one (the poses here, the controllers below)
                    forget_connection_poses(&shared);
                    // The controllers: the buttons arrive as changes, so what was held when the link went (a trigger, a pushed stick) stayed
                    // held in the game for as long as the headset was away, and after it until that input changed again.
                    hands = [HandInputState::default(); 2];
                    if !ipc.is_null() {
                        unsafe { nvh::nvh_ipc_set_connected(ipc, 0) };
                        unsafe { nvh::nvh_ipc_set_controller_model(ipc, 0) };
                        for side in 0..2 {
                            unsafe { nvh::nvh_ipc_publish_input(ipc, side, 0, 0, 0.0, 0.0, 0.0, 0.0) };
                        }
                    }
                    logs::general("INFO", "headset disconnected");
                    event(origin, "client_disconnected", json!(null));
                }
                ServerCoreEvent::Tracking { sample_timestamp } => {
                    let nominal_period_ns = NOMINAL_PERIOD_NS.load(Ordering::Relaxed);
                    let n = shared.tracking_events.fetch_add(1, Ordering::Relaxed);
                    let now_ns = origin.elapsed().as_nanos() as u64;
                    let prev_ns = LAST_TRACKING_NS.swap(now_ns, Ordering::Relaxed);
                    if prev_ns != 0 {
                        push_bounded(&TRACKING_GAP_MS, now_ns.saturating_sub(prev_ns) as f64 / 1e6);
                    }
                    *shared.latest_sample_ts.lock() = Some(sample_timestamp);
                    {
                        if let Some(period) = rate_est.push(sample_timestamp.as_nanos() as u64) {
                            // only a cadence that is one of the refresh rates the headset declared at the handshake is its display's
                            // (Vision Pro: 100 / 96 / 90, Quest 3: 72 / 80 / 90 / 120); a headset that tracks faster than it displays
                            // (Quest 3: 270 Hz for a 90 Hz panel) says nothing about its display period this way
                            let hz = 1e9 / period as f64;
                            let declared = logs::client_refresh_rates();
                            let known: &[f64] = if declared.is_empty() { &[60.0, 72.0, 80.0, 90.0, 96.0, 100.0, 120.0, 144.0] } else { &declared };
                            if !known.iter().any(|r| (hz - r).abs() / r < 0.03) {
                                if !RATE_IGNORED.swap(true, Ordering::Relaxed) {
                                    logs::general("INFO", &format!("client tracking cadence {hz:.1} Hz is none of the headset's refresh rates ({}): several samples per frame, host clock stays on the nominal {:.1} Hz",
                                        known.iter().map(|r| format!("{r:.0}")).collect::<Vec<_>>().join(" / "), 1e9 / nominal_period_ns as f64));
                                    event(origin, "display_rate", json!({ "client_period_ms": period as f64 / 1e6, "client_hz": hz, "host_period_ms": nominal_period_ns as f64 / 1e6, "following": false, "ignored": true, "declared_hz": known }));
                                }
                                // only the rate update is skipped: the sample itself (its pose, the display clock) is handled below like any other.
                                // Until 2.0.1 a `continue` here dropped the sample: one pose in 90 not published on a Quest 3 tracking at 270 Hz
                                // (threading review, 2026-12-10)
                            } else {
                                let cur = vsync_period_ns.load(Ordering::Relaxed);
                                let off_nominal = (period as f64 - nominal_period_ns as f64).abs() / nominal_period_ns as f64 > 0.025;
                                let target = if off_nominal { period } else { nominal_period_ns };
                                if (target as f64 - cur as f64).abs() / cur as f64 > 0.005 {
                                    vsync_period_ns.store(target, Ordering::Relaxed);
                                    FOLLOW_RATE.store(off_nominal, Ordering::Relaxed);
                                    event(origin, "display_rate", json!({ "client_period_ms": period as f64 / 1e6, "client_hz": 1e9 / period as f64,
                                        "host_period_ms": target as f64 / 1e6, "following": off_nominal }));
                                    logs::general("INFO", &format!("client display rate {:.1} Hz: host clock {}", 1e9 / period as f64,
                                        if off_nominal { "follows it" } else { "back on the nominal grid" }));
                                }
                            }
                        }
                    }
                    if let Some(e) = display_clock.push(sample_timestamp.as_nanos() as u64, now_ns as f64, nominal_period_ns) {
                        let cur = vsync_period_ns.load(Ordering::Relaxed) as f64;
                        let free = !FOLLOW_RATE.load(Ordering::Relaxed) && !RATE_IGNORED.load(Ordering::Relaxed);
                        if e.usable(nominal_period_ns) && free && (!clock_applied || (e.host_period_ns - cur).abs() > 50.0) {
                            if !clock_applied {
                                logs::general("INFO", &format!("display clock: the host's grid at {:.5} ms (the headset's display {:.5} ms, clocks {:+.1} ppm)",
                                    e.host_period_ns / 1e6, e.client_period_ns / 1e6, e.clock_ppm));
                            }
                            clock_applied = true;
                            vsync_period_ns.store(e.host_period_ns.round() as u64, Ordering::Relaxed);
                            event(origin, "display_clock", json!({ "from_ms": cur / 1e6, "to_ms": e.host_period_ns / 1e6, "client_period_ms": e.client_period_ns / 1e6, "clock_ppm": e.clock_ppm }));
                        }
                    }
                    if !ipc.is_null() {
                        // server_core hands out angular velocity in the device's own frame (what OpenVR wants); OVR/OpenXR report
                        // it in tracking space (VDXR passes it to the app as a base-space velocity): rotate it back
                        let world_av = |m: &alvr_common::DeviceMotion| (m.pose.orientation * m.angular_velocity).to_array();
                        samples_since_connect = samples_since_connect.saturating_add(1);
                        let req = control::HEIGHT_REQ.swap(0, Ordering::SeqCst);
                        if req != 0 {
                            let h = f32::from_bits(req);
                            height_target = if h <= f32::MIN_POSITIVE { 0.0 } else { h };
                            height_anchored = false;
                        }
                        if control::RECENTER_REQ.swap(false, Ordering::SeqCst) {
                            recenter_pending = true;
                        }
                        if let Some(m) = ctx.get_device_motion(*HEAD_ID, sample_timestamp) {
                            if recenter_pending && samples_since_connect >= 45 {
                                use alvr_common::glam::{Quat, Vec3};
                                let mut fwd = m.pose.orientation * Vec3::NEG_Z;
                                fwd.y = 0.0;
                                if fwd.length() > 0.1 {
                                    let r = Quat::from_rotation_arc(fwd.normalize(), Vec3::NEG_Z);
                                    let anchor = Vec3::new(m.pose.position.x, 0.0, m.pose.position.z);
                                    let turned = fwd.normalize().x.atan2(-fwd.normalize().z).to_degrees();
                                    recenter = Some((r, anchor));
                                    logs::general("INFO", &format!("recenter: forward turned {turned:+.0} deg, origin at the head (x {:.2} z {:.2})", anchor.x, anchor.z));
                                    event(origin, "recenter", json!({ "turned_deg": turned, "anchor_x": anchor.x, "anchor_z": anchor.z }));
                                }
                                recenter_pending = false;
                            }
                            if !height_anchored && samples_since_connect >= 45 {
                                // half a second of tracking after connect: the pose is real, anchor the height on it
                                let eye_height = if height_target > 0.0 { height_target } else { m.pose.position.y.max(0.3) };
                                height_offset = -m.pose.position.y;
                                height_anchored = true;
                                unsafe { nvh::nvh_ipc_set_eye_height(ipc, eye_height) };
                                // dragging the eye-height slider re-anchors many times a second (429 lines in the gears 2026-10-20 log): one line a second
                                static HEIGHT_LOGGED_NS: AtomicU64 = AtomicU64::new(0);
                                let now_ns = origin.elapsed().as_nanos() as u64;
                                let last_ns = HEIGHT_LOGGED_NS.load(Ordering::Relaxed);
                                if last_ns == 0 || now_ns.saturating_sub(last_ns) >= 1_000_000_000 {
                                    HEIGHT_LOGGED_NS.store(now_ns.max(1), Ordering::Relaxed);
                                    logs::general("INFO", &format!("height: headset at {:.2} m -> eye-level origin (published y {:+.2}), eye height {:.2} m for floor-level games",
                                        m.pose.position.y, m.pose.position.y + height_offset, eye_height));
                                }
                                event(origin, "height_calibrated", json!({ "target_m": height_target, "headset_y": m.pose.position.y, "offset_m": height_offset, "eye_height_m": eye_height }));
                            }
                            // Head: pose only, zero velocity, exactly like ALVR's SteamVR driver (Hmd::OnPoseUpdated). The
                            // visionOS client sends a finite-difference velocity of two ARKit poses (noisy); extrapolating
                            // the head with it over ~25 ms made the view bob, and the headset reprojects against the
                            // un-extrapolated pose anyway.
                            let (mut q, mut p) = (m.pose.orientation.to_array(), m.pose.position.to_array());
                            if let Some((r, anchor)) = recenter {
                                q = (r * m.pose.orientation).to_array();
                                p = (r * (m.pose.position - anchor)).to_array();
                            }
                            p[1] += height_offset;
                            push_recent_sample(&shared, sample_timestamp, q);
                            let (lv, av) = ([0f32; 3], [0f32; 3]);
                            unsafe { nvh::nvh_ipc_publish_head(ipc, sample_timestamp.as_nanos() as u64, q.as_ptr(), p.as_ptr(), lv.as_ptr(), av.as_ptr()) };
                            telemetry::head_sample(sample_timestamp.as_nanos() as u64, q, p);
                        }
                        for (side, id) in [(0, *HAND_LEFT_ID), (1, *HAND_RIGHT_ID)] {
                            match ctx.get_device_motion(id, sample_timestamp) {
                                Some(m) => {
                                    let (mut q, mut p) = (m.pose.orientation.to_array(), m.pose.position.to_array());
                                    let (mut lv, mut av) = (m.linear_velocity.to_array(), world_av(&m));
                                    if let Some((r, anchor)) = recenter {
                                        q = (r * m.pose.orientation).to_array();
                                        p = (r * (m.pose.position - anchor)).to_array();
                                        lv = (r * m.linear_velocity).to_array();
                                        av = (r * alvr_common::glam::Vec3::from_array(av)).to_array();
                                    }
                                    p[1] += height_offset; // hands move with the head's frame
                                    unsafe { nvh::nvh_ipc_publish_hand(ipc, side, 1, q.as_ptr(), p.as_ptr(), lv.as_ptr(), av.as_ptr()) };
                                }
                                None => unsafe { nvh::nvh_ipc_publish_hand(ipc, side, 0, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null()) },
                            }
                        }
                    }
                    if n % 270 == 0 {
                        let head = ctx.get_device_motion(*HEAD_ID, sample_timestamp);
                        event(origin, "tracking", json!({
                            "n": n, "sample_ts_ns": sample_timestamp.as_nanos() as u64,
                            "head_orientation": head.map(|m| m.pose.orientation.to_array()),
                        }));
                    }
                }
                ServerCoreEvent::Buttons(entries) => {
                    // after ALVR's own mapping: paths are in the emulated (Quest/Touch) profile
                    for e in &entries {
                        if let Some(info) = BUTTON_INFO.get(&e.path_id) {
                            let side = if info.device_id == *HAND_LEFT_ID { 0 } else { 1 };
                            if let Some(input) = info.path.split("/input/").nth(1) {
                                hands[side].apply(input, &e.value);
                            }
                        }
                    }
                    buttons_seen += entries.len();
                    if !ipc.is_null() {
                        for side in 0..2 {
                            let h = hands[side];
                            unsafe { nvh::nvh_ipc_publish_input(ipc, side as i32, h.clicks, h.touches, h.trigger, h.squeeze, h.stick_x, h.stick_y) };
                        }
                    }
                    if buttons_seen % 200 < entries.len() {
                        event(origin, "buttons", json!({ "seen": buttons_seen }));
                    }
                }
                ServerCoreEvent::RequestIDR => {
                    shared.idr_requests.fetch_add(1, Ordering::Relaxed);
                    shared.restart_from_idr.store(true, Ordering::SeqCst);
                }
                // ALVR's video queue was full and a frame was dropped: a key frame (with `avoid_video_glitching` the core lets nothing
                // through until one comes)
                ServerCoreEvent::VideoQueueOverflow => {
                    shared.video_queue_drops.fetch_add(1, Ordering::Relaxed);
                    shared.idr_requests.fetch_add(1, Ordering::Relaxed);
                    shared.restart_from_idr.store(true, Ordering::SeqCst);
                }
                ServerCoreEvent::ViewsConfig(cfg) if !ipc.is_null() => {
                    // ALVR FOV is in radians (left/down negative); OVR wants positive tangents.
                    let t = |f: &alvr_common::Fov| [(-f.left).tan(), f.right.tan(), f.up.tan(), (-f.down).tan()];
                    let (l, r) = (t(&cfg.fov[0]), t(&cfg.fov[1]));
                    let fov8 = [l[0], l[1], l[2], l[3], r[0], r[1], r[2], r[3]];
                    if !fov8.iter().all(|x| x.is_finite() && *x > 0.0) {
                        // the visionOS client sends placeholder views (NaN FoV) about 10x/s until the user enters its
                        // immersive space: not a FoV, keep the last good one
                        let n = invalid_views;
                        invalid_views += 1;
                        if n == 0 || n.is_power_of_two() {
                            event(origin, "views_config_ignored", json!({ "count": n + 1, "reason": "non-finite or non-positive FoV" }));
                        }
                        continue;
                    }
                    let (a, b) = (cfg.local_view_transforms[0].position.to_array(), cfg.local_view_transforms[1].position.to_array());
                    let off6 = [a[0], a[1], a[2], b[0], b[1], b[2]];
                    // the main loop applies it: it may have to rebuild the encoder for the negotiated stream parameters first
                    *shared.pending_views.lock() = Some((fov8, off6));
                    // the app's stand-in (both eyes at one point) has its own event: the lab's analysis reads views_config as the headset's real views
                    event(origin, if fov::is_placeholder_views(&off6) { "views_placeholder" } else { "views_config" }, json!({ "fov_tan": fov8, "eye_offsets": off6 }));
                }
                ServerCoreEvent::ViewsConfig(cfg) => event(origin, "views_config", json!({
                    "ipd_m": cfg.local_view_transforms[1].position.x - cfg.local_view_transforms[0].position.x,
                    "fov": cfg.fov.iter().map(|f| [f.left, f.right, f.up, f.down]).collect::<Vec<_>>(),
                })),
                ServerCoreEvent::SetOpenvrProperty { prop, .. }
                    if matches!(prop.key, alvr_session::OpenvrPropKey::AudioDefaultPlaybackDeviceIdString) =>
                {
                    // server_core's game-audio thread names the playback device it loop-back captures (and the default device
                    // again when it stops). SteamVR would make that device the Windows default; nothing does here, so games
                    // must already play to it: warn if it is not the default (a configured `game_audio.device`).
                    let default_id = system::default_playback_device_id();
                    let n = shared.audio_device_events.fetch_add(1, Ordering::Relaxed);
                    event(origin, "audio_device", json!({
                        "n": n, "device_id": prop.value, "windows_default_id": default_id,
                        "is_windows_default": default_id.as_deref() == Some(prop.value.as_str()),
                    }));
                }
                _ => {}
            }
        }
    }).expect("event thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dpad_view_and_bumpers_set_their_bits_and_touch_keeps_its_own() {
        let mut h = HandInputState::default();
        // the seven paths of docs/PLAN_CONTROLLER_DPAD.md (the left d-pad and View, each hand's bumper) and their ipc.h bits
        for (input, bit) in [("dpad_up/click", 32), ("dpad_down/click", 64), ("dpad_left/click", 128), ("dpad_right/click", 256), ("view/click", 512), ("bumper/click", 1024)] {
            h.apply(input, &ButtonValue::Binary(true));
            assert_eq!(h.clicks & bit, bit, "{input}");
            h.apply(input, &ButtonValue::Binary(false));
            assert_eq!(h.clicks & bit, 0, "{input} released");
        }
        // Touch's inputs keep their bits
        for (input, bit) in [("a/click", 1), ("y/click", 2), ("thumbstick/click", 4), ("menu/click", 8), ("system/click", 16)] {
            h.apply(input, &ButtonValue::Binary(true));
            assert_eq!(h.clicks, bit, "{input}");
            h.apply(input, &ButtonValue::Binary(false));
        }
        // every input ALVR passes through (input_mapping.rs) is one ALVR knows, and the host turns it into a bit
        for id in alvr_server_core::passthrough_extra_inputs() {
            let info = BUTTON_INFO.get(&id).expect("a known path");
            let mut h = HandInputState::default();
            h.apply(info.path.split("/input/").nth(1).unwrap(), &ButtonValue::Binary(true));
            assert_ne!(h.clicks, 0, "{} sets no bit", info.path);
        }
    }
}
