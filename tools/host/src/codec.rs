//! The codec the encoder runs (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.1): the facts that differ between HEVC and AV1 in one place, and the bitstream
//! functions behind them. The codec is fixed when the encoder is built (once per streamer session, 4.2): per frame, `split_config` and `PartCounter::count`
//! are one match on a value that never changes, the same cost as the HEVC calls they replace.
use crate::bitstream::{self, AccessUnit};
use alvr_session::CodecType;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Codec {
    Hevc,
    Av1,
}

impl Codec {
    /// ALVR's codec (session `preferred_codec`, the negotiated `CodecType`). H.264 is not supported (owner, 2026-11-27): None.
    pub(crate) fn from_alvr(c: CodecType) -> Option<Codec> {
        match c {
            CodecType::Hevc => Some(Codec::Hevc),
            CodecType::AV1 => Some(Codec::Av1),
            _ => None,
        }
    }

    /// The session's `preferred_codec.variant` ("Hevc", "AV1"); anything else is HEVC.
    pub(crate) fn from_session_variant(v: Option<&str>) -> Codec {
        match v {
            Some("AV1") => Codec::Av1,
            _ => Codec::Hevc,
        }
    }

    /// As ALVR names it (the decoder config sent to the headset, the session's `preferred_codec`).
    pub(crate) fn alvr(self) -> CodecType {
        match self {
            Codec::Hevc => CodecType::Hevc,
            Codec::Av1 => CodecType::AV1,
        }
    }

    /// The session's `preferred_codec.variant`: the streamer's choice, written there at its start (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.2).
    pub(crate) fn session_variant(self) -> &'static str {
        match self {
            Codec::Hevc => "Hevc",
            Codec::Av1 => "AV1",
        }
    }

    /// The setting (`video.codec` in airframexr.json, `--codec`): "hevc" or "av1", any case.
    pub(crate) fn parse(s: &str) -> Option<Codec> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hevc" => Some(Codec::Hevc),
            "av1" => Some(Codec::Av1),
            _ => None,
        }
    }

    /// The setting's value ("hevc", "av1").
    pub(crate) fn key(self) -> &'static str {
        match self {
            Codec::Hevc => "hevc",
            Codec::Av1 => "av1",
        }
    }

    /// The encoder's `codec` key (ALVR's ALVR_CODEC_* values, nvenc/encoder/alvr_server/bindings.h).
    pub(crate) fn nvh_value(self) -> i64 {
        match self {
            Codec::Hevc => 1,
            Codec::Av1 => 2,
        }
    }

    /// For people: the log, the statistics.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Codec::Hevc => "HEVC",
            Codec::Av1 => "AV1",
        }
    }

    /// The decoder config at the head of an encoded packet, and the frame after it. HEVC: the VPS / SPS / PPS of a key frame (ALVR's NalParsing.cpp).
    /// AV1: nothing is split off; the config sent to the headset is empty (`empty_config`), the key frame carries its sequence header.
    pub(crate) fn split_config(self, au: &[u8]) -> (Option<&[u8]>, &[u8]) {
        match self {
            Codec::Hevc => bitstream::hevc::split_config(au),
            Codec::Av1 => (None, au),
        }
    }

    /// AV1's decoder config: empty, set once when the encoder is built (the same bytes on every resend: the Quest rebuilds its decoder when they
    /// change). HEVC's comes from the key frames (`split_config`): None.
    pub(crate) fn empty_config(self) -> Option<Vec<u8>> {
        match self {
            Codec::Hevc => None,
            Codec::Av1 => Some(vec![]),
        }
    }


    /// A pre-encoded file's codec, from its content: IVF ("DKIF" + "AV01") or a stream of OBUs is AV1, anything else Annex-B HEVC.
    pub(crate) fn of_file(buf: &[u8]) -> Codec {
        if (buf.len() >= 12 && &buf[0..4] == b"DKIF" && &buf[8..12] == b"AV01") || bitstream::av1::starts_with_temporal_delimiter(buf) {
            Codec::Av1
        } else {
            Codec::Hevc
        }
    }

    /// A pre-encoded file cut into coded pictures (`--file` replay). AV1 from IVF only (its frame headers give the temporal units).
    pub(crate) fn split_file(self, buf: &[u8]) -> Vec<AccessUnit> {
        match self {
            Codec::Hevc => bitstream::hevc::split_access_units(buf),
            Codec::Av1 => bitstream::av1::split_ivf(buf),
        }
    }
}

/// Independently coded parts of a frame, the split check's count (more than one: NVENC split the frame across its engines): HEVC's VCL NAL
/// units (slices), AV1's tile rows (bitstream::av1::TileReader). AV1 needs the last key frame's sequence header to read an inter frame's
/// header, hence the state: feed it every key frame.
#[derive(Default)]
pub(crate) struct PartCounter {
    av1: bitstream::av1::TileReader,
}

impl PartCounter {
    pub(crate) fn count(&mut self, codec: Codec, au: &[u8]) -> usize {
        match codec {
            Codec::Hevc => bitstream::hevc::count_vcl(au),
            Codec::Av1 => self.av1.count_parts(au),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codec_round_trips_through_alvr_and_the_session() {
        for c in [Codec::Hevc, Codec::Av1] {
            assert_eq!(Codec::from_alvr(c.alvr()), Some(c));
            assert_eq!(Codec::from_session_variant(Some(c.session_variant())), c);
        }
        assert_eq!(Codec::from_alvr(CodecType::H264), None);
        assert_eq!(Codec::from_session_variant(None), Codec::Hevc);
        assert_eq!((Codec::Hevc.nvh_value(), Codec::Av1.nvh_value()), (1, 2));
    }

    #[test]
    fn a_file_says_its_codec() {
        let mut ivf = b"DKIF\0\0\x20\0AV01".to_vec();
        ivf.resize(32, 0);
        assert_eq!(Codec::of_file(&ivf), Codec::Av1);
        assert_eq!(Codec::of_file(&[0x12, 0x00, 0x0a]), Codec::Av1);
        assert_eq!(Codec::of_file(&[0, 0, 0, 1, 0x40, 0x01]), Codec::Hevc);
    }
}
