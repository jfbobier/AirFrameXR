use alvr_common::{info, DeviceMotion, Pose};
use alvr_packets::{ButtonValue, ClientStatistics, VideoStreamingCapabilities};
use alvr_session::SessionConfig;
use serde::{Deserialize, Serialize};
use std::{sync::OnceLock, time::Duration};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StatisticsSummary {
    pub video_packets_total: usize,
    pub video_packets_per_sec: usize,
    pub video_mbytes_total: usize,
    pub video_mbits_per_sec: f32,
    pub total_latency_ms: f32,
    pub network_latency_ms: f32,
    pub encode_latency_ms: f32,
    pub decode_latency_ms: f32,
    pub packets_lost_total: usize,
    pub packets_lost_per_sec: usize,
    pub client_fps: u32,
    pub server_fps: u32,
    pub battery_hmd: u32,
    pub hmd_plugged: bool,
}

// Bitrate statistics minus the empirical output value
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct BitrateDirectives {
    pub scaled_calculated_throughput_bps: Option<f32>,
    pub decoder_latency_limiter_bps: Option<f32>,
    pub network_latency_limiter_bps: Option<f32>,
    pub encoder_latency_limiter_bps: Option<f32>,
    pub manual_max_throughput_bps: Option<f32>,
    pub manual_min_throughput_bps: Option<f32>,
    pub requested_bitrate_bps: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct GraphStatistics {
    pub total_pipeline_latency_s: f32,
    pub game_time_s: f32,
    pub server_compositor_s: f32,
    pub encoder_s: f32,
    pub network_s: f32,
    pub decoder_s: f32,
    pub decoder_queue_s: f32,
    pub client_compositor_s: f32,
    pub vsync_queue_s: f32,
    pub client_fps: f32,
    pub server_fps: f32,
    pub bitrate_directives: BitrateDirectives,
    pub throughput_bps: f32,
    pub bitrate_bps: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TrackingEvent {
    pub device_motions: Vec<(String, DeviceMotion)>,
    pub hand_skeletons: [Option<[Pose; 26]>; 2],
    pub eye_gazes: [Option<Pose>; 2],
    pub fb_face_expression: Option<Vec<f32>>,
    pub htc_eye_expression: Option<Vec<f32>>,
    pub htc_lip_expression: Option<Vec<f32>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ButtonEvent {
    pub path: String,
    pub value: ButtonValue,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HapticsEvent {
    pub path: String,
    pub duration: Duration,
    pub frequency: f32,
    pub amplitude: f32,
}

// AirFrameXR: the events the streamer's code still produces. The variants only ALVR's dashboard, web server and logging backend produced
// (Log, DebugGroup, DriversList, ServerRequestsSelfRestart, Adb, NewVersionFound) and the dashboard's `Event` wrapper are gone with them.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "id", content = "data")]
pub enum EventType {
    Session(Box<SessionConfig>),
    StatisticsSummary(StatisticsSummary),
    GraphStatistics(GraphStatistics),
    Tracking(Box<TrackingEvent>),
    Buttons(Vec<ButtonEvent>),
    Haptics(HapticsEvent),
}

/// AirFrameXR: what the core hands the streamer, typed (until the refactor these travelled as JSON text in `info!` lines that the host's
/// logger parsed back, so the statistics, and the phase lock they feed, depended on the log level).
pub enum Record<'a> {
    /// one of ALVR's events (`send_event`)
    Event(&'a EventType),
    /// what the headset advertised at the handshake
    ClientCapabilities(&'a VideoStreamingCapabilities),
    /// the headset's raw report for one frame it displayed
    ClientFrameStatistics(&'a ClientStatistics),
}

type RecordHook = Box<dyn Fn(Record) + Send + Sync>;
static RECORD_HOOK: OnceLock<RecordHook> = OnceLock::new();

/// The streamer's receiver of the core's records. It is called on the core's own threads (the statistics thread for the per-frame
/// records, after the statistics lock is released), in order: it must not block. Set once, before the core starts.
pub fn set_record_hook(hook: impl Fn(Record) + Send + Sync + 'static) {
    let _ = RECORD_HOOK.set(Box::new(hook));
}

/// Hands `record` to the streamer's hook; false when none is installed.
pub fn send_record(record: Record) -> bool {
    match RECORD_HOOK.get() {
        Some(hook) => {
            hook(record);
            true
        }
        None => false,
    }
}

/// An event goes to the streamer's hook; with no hook installed it is logged as JSON text, as ALVR did.
pub fn send_event(event_type: EventType) {
    if !send_record(Record::Event(&event_type)) {
        info!("{}", serde_json::to_string(&event_type).unwrap());
    }
}
