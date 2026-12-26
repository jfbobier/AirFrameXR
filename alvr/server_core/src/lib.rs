mod bitrate;
mod connection;
mod haptics;
mod input_mapping;
pub use input_mapping::passthrough_extra_inputs;   // AirFrameXR 2.0.3: the inputs beyond Touch passed through (the host maps them to the shim's bits)
mod sockets;
mod statistics;
mod tracking;

use crate::connection::VideoPacket;
use alvr_common::{
    dbg_server_core,
    glam::Vec2,
    once_cell::sync::Lazy,
    parking_lot::{Mutex, RwLock},
    settings_schema::Switch,
    warn, ConnectionState, DeviceMotion, Fov, LifecycleState, Pose, DEVICE_ID_TO_PATH,
};
use alvr_events::{EventType, HapticsEvent};
use alvr_filesystem as afs;
use alvr_packets::{
    BatteryInfo, ButtonEntry, ClientListAction, DecoderInitializationConfig, Haptics,
    VideoPacketHeader,
};
use alvr_server_io::ServerSessionManager;
use alvr_session::{CodecType, OpenvrProperty};
use alvr_sockets::StreamSender;
use bitrate::{BitrateManager, DynamicEncoderParams};
use statistics::StatisticsManager;
use std::{
    collections::HashSet,
    env, mem,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender, TrySendError},
        Arc, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tracking::TrackingManager;

static FILESYSTEM_LAYOUT: OnceLock<afs::Layout> = OnceLock::new();

// This is lazily initialized when initializing logging or ServerCoreContext. So FILESYSTEM_LAYOUT
// needs to be initialized first using initialize_environment().
// NB: this must remain a global because only one instance should exist for the whole application
// execution time.
static SESSION_MANAGER: Lazy<RwLock<ServerSessionManager>> = Lazy::new(|| {
    RwLock::new(ServerSessionManager::new(
        FILESYSTEM_LAYOUT.get().map(|l| l.session()),
    ))
});

pub fn initialize_environment(layout: afs::Layout) {
    FILESYSTEM_LAYOUT.set(layout).unwrap();

    // This ensures that the session is written to disk
    SESSION_MANAGER.write().session_mut();
}

// todo: use this as the network packet
pub struct ViewsConfig {
    // transforms relative to the head
    pub local_view_transforms: [Pose; 2],
    pub fov: [Fov; 2],
}

pub enum ServerCoreEvent {
    SetOpenvrProperty {
        device_id: u64,
        prop: OpenvrProperty,
    },
    ClientConnected,
    ClientDisconnected,
    Battery(BatteryInfo),
    PlayspaceSync(Vec2),
    ViewsConfig(ViewsConfig),
    Tracking {
        sample_timestamp: Duration,
    },
    Buttons(Vec<ButtonEntry>), // Note: this is after mapping
    RequestIDR,
    // AirFrameXR: the video queue was full and a frame was dropped (it was a RequestIDR): the streamer must send a key frame, as for
    // RequestIDR. A separate event so that a streamer that does not honour the headset's own requests (intra refresh) still honours
    // this one.
    VideoQueueOverflow,
}

pub struct ConnectionContext {
    events_sender: mpsc::Sender<ServerCoreEvent>,
    statistics_manager: RwLock<Option<StatisticsManager>>,
    bitrate_manager: Mutex<BitrateManager>,
    tracking_manager: RwLock<TrackingManager>,
    decoder_config: Mutex<Option<DecoderInitializationConfig>>,
    connection_threads: Mutex<Vec<JoinHandle<()>>>,
    clients_to_be_removed: Mutex<HashSet<String>>,
    video_channel_sender: Mutex<Option<SyncSender<VideoPacket>>>,
    haptics_sender: Mutex<Option<StreamSender<Haptics>>>,
}

/// AirFrameXR: the stream negotiated with the connected headset (the values ALVR also persists in `openvr_config` for a SteamVR driver this project
/// does not have), set by the connection pipeline before it reports `ClientConnected`. The host builds its encoder once per streamer session from the
/// session's settings and checks each headset's negotiation against it here, instead of reading `openvr_config` back from session.json
/// (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.2, 4.6).
#[derive(Clone, Debug, PartialEq)]
pub struct NegotiatedStream {
    pub eye_width: u32,
    pub eye_height: u32,
    pub refresh_rate: f32,
    pub foveated: bool,
    pub codec: CodecType,
    pub use_10bit: bool,
    pub full_range: bool,
    pub enable_hdr: bool,
    pub encoding_gamma: f32,
}

pub static NEGOTIATED_STREAM: Mutex<Option<NegotiatedStream>> = Mutex::new(None);

// Set at startup and by hmd_debug. Only the next stream negotiation reads this value.
static HEADSET_DEBUG: AtomicBool = AtomicBool::new(false);

pub fn set_headset_debug(enabled: bool) {
    HEADSET_DEBUG.store(enabled, Ordering::Relaxed);
}

/// AirFrameXR: the last connection's negotiated stream (None before the first headset connected).
pub fn negotiated_stream() -> Option<NegotiatedStream> {
    NEGOTIATED_STREAM.lock().clone()
}

/// AirFrameXR (tools/patches/headset-view-message.patch): the one JSON line the host wants every connected client to have
/// (`{"airframexr":1,"view":{...}}`, docs/PICTURE_EDGES_DESIGN.md section 8), sent as `ServerControlPacket::Reserved` right after the stream starts and
/// again whenever it changes. None = nothing to send.
pub static HEADSET_VIEW_MESSAGE: Mutex<Option<String>> = Mutex::new(None);

pub fn set_headset_view_message(message: Option<String>) {
    *HEADSET_VIEW_MESSAGE.lock() = message;
}

/// AirFrameXR: the warning for a dropped video packet, at most one line a second per reason with the number dropped since the last
/// line (it was one line per packet: a stalled link wrote the frame rate in warnings).
struct DropWarning {
    reason: &'static str,
    // when the last line was written, packets dropped since
    state: Mutex<(Option<Instant>, u64)>,
}

impl DropWarning {
    const fn new(reason: &'static str) -> Self {
        Self {
            reason,
            state: Mutex::new((None, 0)),
        }
    }

    /// One more packet dropped at `now`: the number to report in a line now, None while the last line is less than a second old.
    fn count_at(&self, now: Instant) -> Option<u64> {
        let mut state = self.state.lock();
        state.1 += 1;
        if state
            .0
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(1))
        {
            return None;
        }
        state.0 = Some(now);
        Some(mem::take(&mut state.1))
    }

    fn dropped(&self) {
        match self.count_at(Instant::now()) {
            Some(1) => warn!("Dropping video packet. Reason: {}", self.reason),
            Some(n) => warn!(
                "Dropping video packet. Reason: {} ({n} packets since the last line)",
                self.reason
            ),
            None => (),
        }
    }
}

/// AirFrameXR: every thread of the core has a name (the debugger's and the profiler's thread list).
pub(crate) fn spawn_named<T: Send + 'static>(
    name: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> JoinHandle<T> {
    thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .expect("failed to spawn thread")
}

/// AirFrameXR: THREAD_PRIORITY_HIGHEST for the calling thread, what the streamer's clock, intake and encoder threads run at. For the
/// pose chain (stream receive, tracking receive) and the video send thread: at the default priority a busy game could hold a pose or
/// a frame's packets behind its own threads. Windows only; the declarations are kernel32's (no crate for two functions).
pub(crate) fn raise_thread_priority() {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const THREAD_PRIORITY_HIGHEST: i32 = 2;
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
    }
}

pub struct ServerCoreContext {
    lifecycle_state: Arc<RwLock<LifecycleState>>,
    connection_context: Arc<ConnectionContext>,
    connection_thread: Arc<RwLock<Option<JoinHandle<()>>>>,
}

impl ServerCoreContext {
    pub fn new() -> (Self, mpsc::Receiver<ServerCoreEvent>) {
        dbg_server_core!("Creating");

        if SESSION_MANAGER
            .read()
            .settings()
            .extra
            .logging
            .prefer_backtrace
        {
            env::set_var("RUST_BACKTRACE", "1");
        }

        SESSION_MANAGER.write().clean_client_list();

        let (events_sender, events_receiver) = mpsc::channel();

        // Create a temporary StatisticsManager until a headset connects
        let initial_settings = SESSION_MANAGER.read().settings().clone();
        let stats = StatisticsManager::new(
            initial_settings.connection.statistics_history_size,
            Duration::from_secs_f32(1.0 / 90.0),
            if let Switch::Enabled(config) = &initial_settings.headset.controllers {
                config.steamvr_pipeline_frames
            } else {
                0.0
            },
        );

        let connection_context = Arc::new(ConnectionContext {
            events_sender,
            statistics_manager: RwLock::new(Some(stats)),
            bitrate_manager: Mutex::new(BitrateManager::new(60.0)),
            tracking_manager: RwLock::new(TrackingManager::new(
                initial_settings.connection.statistics_history_size,
            )),
            decoder_config: Mutex::new(None),
            connection_threads: Mutex::new(Vec::new()),
            clients_to_be_removed: Mutex::new(HashSet::new()),
            video_channel_sender: Mutex::new(None),
            haptics_sender: Mutex::new(None),
        });

        (
            Self {
                lifecycle_state: Arc::new(RwLock::new(LifecycleState::StartingUp)),
                connection_context,

                connection_thread: Arc::new(RwLock::new(None)),
            },
            events_receiver,
        )
    }

    pub fn start_connection(&self) {
        dbg_server_core!("start_connection");

        // Note: Idle state is not used on the server side
        *self.lifecycle_state.write() = LifecycleState::Resumed;

        let connection_context = Arc::clone(&self.connection_context);
        let lifecycle_state = Arc::clone(&self.lifecycle_state);
        *self.connection_thread.write() = Some(spawn_named("alvr-handshake", move || {
            connection::handshake_loop(connection_context, lifecycle_state);
        }));
    }

    pub fn get_device_motion(
        &self,
        device_id: u64,
        sample_timestamp: Duration,
    ) -> Option<DeviceMotion> {
        dbg_server_core!("get_device_motion: dev={device_id} sample_ts={sample_timestamp:?}");

        self.connection_context
            .tracking_manager
            .read()
            .get_device_motion(device_id, sample_timestamp)
    }

    pub fn get_tracker_pose_time_offset(&self) -> Duration {
        dbg_server_core!("get_tracker_pose_time_offset");

        self.connection_context
            .statistics_manager
            .read()
            .as_ref()
            .map(|stats| stats.tracker_pose_time_offset())
            .unwrap_or_default()
    }

    pub fn send_haptics(&self, haptics: Haptics) {
        dbg_server_core!("send_haptics");

        let haptics_config = {
            let session_manager_lock = SESSION_MANAGER.read();

            if session_manager_lock.settings().extra.logging.log_haptics {
                alvr_events::send_event(EventType::Haptics(HapticsEvent {
                    path: DEVICE_ID_TO_PATH.get(&haptics.device_id).map_or_else(
                        || format!("Unknown (ID: {:#16x})", haptics.device_id),
                        |p| (*p).to_owned(),
                    ),
                    duration: haptics.duration,
                    frequency: haptics.frequency,
                    amplitude: haptics.amplitude,
                }))
            }

            session_manager_lock
                .settings()
                .headset
                .controllers
                .as_option()
                .and_then(|c| c.haptics.as_option().cloned())
        };

        if let (Some(config), Some(sender)) = (
            haptics_config,
            &mut *self.connection_context.haptics_sender.lock(),
        ) {
            sender
                .send_header(&haptics::map_haptics(&config, haptics))
                .ok();
        }
    }

    pub fn set_video_config_nals(&self, config_buffer: Vec<u8>, codec: CodecType) {
        dbg_server_core!("set_video_config_nals");

        *self.connection_context.decoder_config.lock() = Some(DecoderInitializationConfig {
            codec,
            config_buffer,
        });
    }

    /// Returns whether the packet went into the network queue: false with no connection, a full queue, or a frame dropped while the
    /// stream waits for a key frame (AirFrameXR: the host counts only the frames that went out, 2026-12-10)
    pub fn send_video_nal(&self, target_timestamp: Duration, nal_buffer: Vec<u8>, is_idr: bool) -> bool {
        self.send_video_nal_with_kind(target_timestamp, nal_buffer, is_idr, alvr_packets::picture::PictureKind::Unknown)
    }

    /// Metadata travels in the same bounded channel as its access unit. Only the per-connection
    /// socket thread knows whether the peer negotiated the extension.
    pub fn send_video_nal_with_kind(
        &self,
        target_timestamp: Duration,
        nal_buffer: Vec<u8>,
        is_idr: bool,
        picture_kind: alvr_packets::picture::PictureKind,
    ) -> bool {
        dbg_server_core!("send_video_nal");
        let mut queued = false;

        // start in the corrupts state, the client didn't receive the initial IDR yet.
        static STREAM_CORRUPTED: AtomicBool = AtomicBool::new(true);

        if let Some(sender) = &*self.connection_context.video_channel_sender.lock() {
            let buffer_size = nal_buffer.len();

            if is_idr {
                STREAM_CORRUPTED.store(false, Ordering::SeqCst);
            }

            if !STREAM_CORRUPTED.load(Ordering::SeqCst)
                || !SESSION_MANAGER
                    .read()
                    .settings()
                    .connection
                    .avoid_video_glitching
            {
                match sender.try_send(VideoPacket {
                    header: VideoPacketHeader {
                        timestamp: target_timestamp,
                        is_idr,
                    },
                    picture_kind,
                    payload: nal_buffer,
                }) {
                    Ok(()) => queued = true,
                    Err(TrySendError::Full(_)) => {
                        STREAM_CORRUPTED.store(true, Ordering::SeqCst);
                        self.connection_context
                            .events_sender
                            .send(ServerCoreEvent::VideoQueueOverflow)
                            .ok();
                        static DROPPED: DropWarning = DropWarning::new("Can't push to network");
                        DROPPED.dropped();
                    }
                    Err(_) => {}
                }
            } else {
                static DROPPED: DropWarning = DropWarning::new("Waiting for IDR frame");
                DROPPED.dropped();
            }

            if let Some(stats) = &mut *self.connection_context.statistics_manager.write() {
                stats.report_frame_encoded(target_timestamp, buffer_size);
            }
        }
        queued
    }

    pub fn get_dynamic_encoder_params(&self) -> Option<DynamicEncoderParams> {
        dbg_server_core!("get_dynamic_encoder_params");

        let pair = {
            let session_manager_lock = SESSION_MANAGER.read();
            self.connection_context
                .bitrate_manager
                .lock()
                .get_encoder_params(&session_manager_lock.settings().video.bitrate)
        };

        if let Some((params, stats)) = pair {
            if let Some(stats_manager) = &mut *self.connection_context.statistics_manager.write() {
                stats_manager.report_throughput_stats(stats);
            }

            Some(params)
        } else {
            None
        }
    }

    pub fn report_composed(&self, target_timestamp: Duration, offset: Duration) {
        dbg_server_core!("report_composed");

        if let Some(stats) = &mut *self.connection_context.statistics_manager.write() {
            stats.report_frame_composed(target_timestamp, offset);
        }
    }

    pub fn report_present(&self, target_timestamp: Duration, offset: Duration) {
        dbg_server_core!("report_present");

        if let Some(stats) = &mut *self.connection_context.statistics_manager.write() {
            stats.report_frame_present(target_timestamp, offset);
        }
    }

    pub fn duration_until_next_vsync(&self) -> Option<Duration> {
        dbg_server_core!("duration_until_next_vsync");

        self.connection_context
            .statistics_manager
            .write()
            .as_mut()
            .map(|stats| stats.duration_until_next_vsync())
    }
}

impl Drop for ServerCoreContext {
    fn drop(&mut self) {
        dbg_server_core!("Drop");

        // Invoke connection runtimes shutdown
        *self.lifecycle_state.write() = LifecycleState::ShuttingDown;

        dbg_server_core!("Setting clients as Disconnecting");
        {
            let mut session_manager_lock = SESSION_MANAGER.write();

            let hostnames = session_manager_lock
                .client_list()
                .iter()
                .filter(|&(_, info)| {
                    !matches!(
                        info.connection_state,
                        ConnectionState::Disconnected | ConnectionState::Disconnecting
                    )
                })
                .map(|(hostname, _)| hostname.clone())
                .collect::<Vec<_>>();

            for hostname in hostnames {
                session_manager_lock.update_client_list(
                    hostname,
                    ClientListAction::SetConnectionState(ConnectionState::Disconnecting),
                );
            }
        }

        dbg_server_core!("Joining connection thread");
        if let Some(thread) = self.connection_thread.write().take() {
            thread.join().ok();
        }

        // apply openvr config for the next launch
        dbg_server_core!("Setting restart settings chache");
        {
            let mut session_manager_lock = SESSION_MANAGER.write();
            session_manager_lock.session_mut().openvr_config =
                connection::contruct_openvr_config(session_manager_lock.session());
        }

        // todo: check if this is still needed
        while SESSION_MANAGER
            .read()
            .client_list()
            .iter()
            .any(|(_, info)| info.connection_state != ConnectionState::Disconnected)
        {
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_packet_warning_is_one_line_a_second_with_the_count() {
        let w = DropWarning::new("test");
        let t0 = Instant::now();
        // the first drop is reported at once, the next ones inside the second are only counted
        assert_eq!(w.count_at(t0), Some(1));
        assert_eq!(w.count_at(t0 + Duration::from_millis(10)), None);
        assert_eq!(w.count_at(t0 + Duration::from_millis(999)), None);
        // a second later: one line for the three dropped since (the two counted and this one)
        assert_eq!(w.count_at(t0 + Duration::from_millis(1000)), Some(3));
        assert_eq!(w.count_at(t0 + Duration::from_millis(1500)), None);
        assert_eq!(w.count_at(t0 + Duration::from_millis(2100)), Some(2));
    }
}
