//! Cross the real v20 bincode and JSON boundaries, including a reconnect to
//! an old peer. The transport version is selected independently of FG.
use alvr_packets::{
    decode_stream_config, decode_video_streaming_capabilities, encode_stream_config,
    encode_video_streaming_capabilities, picture::VERSION, NegotiatedStreamingConfig,
    StreamConfigPacket, VideoStreamingCapabilitiesLegacy,
};
use alvr_session::SessionConfig;

#[test]
fn only_the_matching_offer_survives_both_directions() {
    let old = VideoStreamingCapabilitiesLegacy {
        default_view_resolution: [1920, 1824].into(),
        supported_refresh_rates_plus_extra_data: vec![90., 100.],
        microphone_sample_rate: 48000,
    };
    for offer in [None, Some(VERSION), Some(2), Some(0), None] {
        let mut caps = decode_video_streaming_capabilities(&old).unwrap();
        assert_eq!(caps.airframexr_picture_kind, None);
        caps.airframexr_picture_kind = offer;
        assert_eq!(caps.airframexr_visionos_telemetry, None);
        caps.airframexr_visionos_telemetry = offer.map(|v| v == VERSION);
        let legacy = encode_video_streaming_capabilities(&caps).unwrap();
        let bytes = bincode::serialize(&legacy).unwrap();
        let received =
            decode_video_streaming_capabilities(&bincode::deserialize(&bytes).unwrap()).unwrap();
        let expected = offer.filter(|&n| n == VERSION);
        assert_eq!(received.airframexr_picture_kind, expected);
        assert_eq!(received.supported_refresh_rates, [90., 100.]);
        let negotiated = NegotiatedStreamingConfig {
            airframexr_picture_kind: received.airframexr_picture_kind,
            airframexr_visionos_telemetry: alvr_packets::visionos::negotiate(
                received.airframexr_visionos_telemetry,
                true,
                None,
            ),
            view_resolution: received.default_view_resolution,
            refresh_rate_hint: 90.,
            game_audio_sample_rate: 48000,
            enable_foveated_encoding: false,
            use_multimodal_protocol: false,
            use_full_range: true,
            encoding_gamma: 1.,
            enable_hdr: false,
            wired: false,
        };
        let config = encode_stream_config(&SessionConfig::default(), &negotiated).unwrap();
        assert_eq!(
            config.negotiated.contains("airframexr_picture_kind"),
            expected.is_some()
        );
        let bytes = bincode::serialize(&config).unwrap();
        let mut response: StreamConfigPacket = bincode::deserialize(&bytes).unwrap();
        assert_eq!(
            decode_stream_config(&response)
                .unwrap()
                .negotiated_config
                .airframexr_picture_kind,
            expected
        );
        let selected = decode_stream_config(&response).unwrap().negotiated_config;
        assert_eq!(
            selected.airframexr_visionos_telemetry,
            expected.map(|_| true)
        );
        assert_eq!(
            config.negotiated.contains("airframexr_visionos_telemetry"),
            expected.is_some()
        );
        for value in ["null", "0", "1", "\"true\"", "{}"] {
            let mut raw: serde_json::Value = serde_json::from_str(&config.negotiated).unwrap();
            raw["airframexr_visionos_telemetry"] = serde_json::from_str(value).unwrap();
            response.negotiated = raw.to_string();
            assert_eq!(
                decode_stream_config(&response)
                    .unwrap()
                    .negotiated_config
                    .airframexr_visionos_telemetry,
                None
            );
        }
        // Legacy server ignores even a valid offer. Unsupported confirmations
        // and malformed versions also leave the feature off.
        for reply in [None, Some(2)] {
            let mut fallback = negotiated.clone();
            fallback.airframexr_picture_kind = reply;
            response.negotiated = serde_json::to_string(&fallback).unwrap();
            assert_eq!(
                decode_stream_config(&response)
                    .unwrap()
                    .negotiated_config
                    .airframexr_picture_kind,
                None
            );
        }
    }
}
