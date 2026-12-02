// The stream's bitrate. AirFrameXR streams at a constant bitrate: the user's setting (`video.bitrate.mode.ConstantMbps`) goes to the encoder
// with the stream's nominal frame rate, once per connection and again when the setting changes. NVENC holds it per frame (CBR with a VBV of
// 1.1 frames, nvenc/encoder VideoEncoderNVENC.cpp), and the host's rate fill loop (tools/host/src/encoder.rs RateFill) raises the encoder's
// target when the content leaves the setting unfilled.
//
// ALVR's adaptive bitrate lived here until the refactor after 1.5.4: a throughput estimate from the client's network latency with encoder
// and decoder latency limiters, and a frame-rate follower. No AirFrameXR window ever wrote the adaptive mode, and the host forces the constant
// one into the session at start (tools/host/src/nvidia_profile.rs). The session schema keeps the mode's fields (a v20 headset decodes the
// whole session); a session that still says `Adaptive` here is streamed at its maximum throughput when that is set, else at the default below.
use alvr_events::BitrateDirectives;
use alvr_session::{settings_schema::Switch, BitrateConfig, BitrateMode};

/// What an `Adaptive` session without a maximum throughput is streamed at (Mbps): ALVR's own default for the adaptive mode's maximum.
const ADAPTIVE_WITHOUT_MAX_MBPS: f32 = 100.0;

pub struct DynamicEncoderParams {
    pub bitrate_bps: f32,
    pub framerate: f32,
}

pub struct BitrateManager {
    framerate: f32,
    previous_config: Option<BitrateConfig>,
}

/// The constant bitrate a session's bitrate mode means, in bits per second.
pub fn constant_bitrate_bps(mode: &BitrateMode) -> f32 {
    match mode {
        BitrateMode::ConstantMbps(mbps) => *mbps as f32 * 1e6,
        BitrateMode::Adaptive { max_throughput_mbps: Switch::Enabled(max), .. } => *max as f32 * 1e6,
        BitrateMode::Adaptive { .. } => ADAPTIVE_WITHOUT_MAX_MBPS * 1e6,
    }
}

impl BitrateManager {
    pub fn new(framerate: f32) -> Self {
        Self { framerate, previous_config: None }
    }

    /// The encoder's parameters when they are new: at the first call of a connection, and when the session's bitrate settings changed.
    pub fn get_encoder_params(&mut self, config: &BitrateConfig) -> Option<(DynamicEncoderParams, BitrateDirectives)> {
        if self.previous_config.as_ref() == Some(config) {
            return None;
        }
        self.previous_config = Some(config.clone());
        let bitrate_bps = constant_bitrate_bps(&config.mode);
        Some((
            DynamicEncoderParams { bitrate_bps, framerate: self.framerate },
            BitrateDirectives { requested_bitrate_bps: bitrate_bps, ..Default::default() },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_reaches_the_encoder_once_and_again_when_it_changes() {
        let mut config: BitrateConfig = alvr_session::SessionConfig::default().to_settings().video.bitrate;
        config.mode = BitrateMode::ConstantMbps(275);
        let mut m = BitrateManager::new(100.0);
        let (p, d) = m.get_encoder_params(&config).expect("the first call of a connection");
        assert_eq!((p.bitrate_bps, p.framerate, d.requested_bitrate_bps), (275e6, 100.0, 275e6));
        assert!(m.get_encoder_params(&config).is_none(), "nothing new: the encoder is not reconfigured");
        config.mode = BitrateMode::ConstantMbps(150);
        assert_eq!(m.get_encoder_params(&config).map(|(p, _)| p.bitrate_bps), Some(150e6));
    }
}
