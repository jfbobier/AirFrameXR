//! Optional AirFrameXR v1 metadata. The connection negotiates it in JSON.
//! Only the socket uses the raw byte. Legacy ALVR sees its original boolean.
use super::{Duration, VideoPacketHeader};
use serde::{Deserialize, Serialize};

pub const VERSION: u8 = 1;

pub(crate) fn version(v: &serde_json::Value) -> Option<u8> {
    (v["airframexr_picture_kind"].as_u64() == Some(u64::from(VERSION))).then_some(VERSION)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PictureKind {
    #[default]
    Unknown = 0,
    Real = 1,
    Generated = 2,
    Resend = 3,
}

#[derive(Serialize, Deserialize)]
pub struct WireHeader {
    timestamp: Duration,
    flags: u8,
}

impl WireHeader {
    pub fn encode(header: VideoPacketHeader, kind: PictureKind, enabled: bool) -> Self {
        Self {
            timestamp: header.timestamp,
            flags: u8::from(header.is_idr) | if enabled { (kind as u8) << 1 } else { 0 },
        }
    }

    pub fn decode(self, enabled: bool) -> Option<(VideoPacketHeader, PictureKind)> {
        if self.flags > if enabled { 7 } else { 1 } {
            return None;
        }
        let kind = match self.flags >> 1 {
            1 => PictureKind::Real,
            2 => PictureKind::Generated,
            3 => PictureKind::Resend,
            _ => PictureKind::Unknown,
        };
        Some((
            VideoPacketHeader {
                timestamp: self.timestamp,
                is_idr: self.flags & 1 != 0,
            },
            kind,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_v1_is_supported() {
        for v in ["null", "0", "2", "true", "257", "1.5", "\"1\""] {
            let value = serde_json::from_str::<serde_json::Value>(v).unwrap();
            assert_eq!(
                version(&serde_json::json!({"airframexr_picture_kind":value})),
                None
            );
        }
        assert_eq!(version(&serde_json::json!({})), None);
        assert_eq!(
            version(&serde_json::json!({"airframexr_picture_kind":1})),
            Some(VERSION)
        );
    }

    #[test]
    fn same_payload_boundary_and_legacy_bytes() {
        use PictureKind::*;
        for kind in [Unknown, Real, Generated, Resend] {
            for is_idr in [false, true] {
                let timestamp = Duration::new(731, 999_999_999);
                let old = || VideoPacketHeader { timestamp, is_idr };
                for enabled in [true, false] {
                    let bytes =
                        bincode::serialize(&WireHeader::encode(old(), kind, enabled)).unwrap();
                    assert_eq!(bytes.len(), 13);
                    if !enabled {
                        assert_eq!(bytes, bincode::serialize(&old()).unwrap());
                        assert_eq!(
                            bincode::deserialize::<VideoPacketHeader>(&bytes)
                                .unwrap()
                                .is_idr,
                            is_idr
                        );
                    }
                    let wire = || bincode::deserialize::<WireHeader>(&bytes).unwrap();
                    let (h, got) = wire().decode(enabled).unwrap();
                    assert_eq!((h.timestamp, h.is_idr), (timestamp, is_idr));
                    assert_eq!(got, if enabled { kind } else { Unknown });
                    assert_eq!(wire().decode(false).is_some(), !enabled || kind == Unknown);
                }
            }
        }
        for flags in 8..=255 {
            assert!(WireHeader {
                timestamp: Duration::ZERO,
                flags
            }
            .decode(true)
            .is_none());
        }
    }
}
