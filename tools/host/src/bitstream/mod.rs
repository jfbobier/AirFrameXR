//! The encoded bitstream, one module per codec (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.1, 4.4). `codec::Codec` picks the functions once, when the
//! encoder is built; nothing on the frame path branches on the codec beyond that call.
pub(crate) mod av1;
pub(crate) mod hevc;

/// One coded picture of a pre-encoded file (`--file` replay): its bytes as the encoder would have handed them over, and whether it is a key frame.
pub(crate) struct AccessUnit {
    pub(crate) data: Vec<u8>,
    pub(crate) is_idr: bool,
}
