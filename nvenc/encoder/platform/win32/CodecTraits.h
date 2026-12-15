#pragma once
// The codec's facts, in one place (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.1). The Rust side is tools/host/src/codec.rs; the GUI's split rule
// (rows for the driver's automatic split) is in tools/gui/PipelineModel.cs. NVENC only, HEVC and AV1 only (H.264 declined, 2026-11-27).
#include "alvr_server/Settings.h"
#include "alvr_server/nvEncodeAPI.h"

struct CodecTraits {
    int alvr;             // ALVR_CODEC value (openvr_config.codec, CodecType on the Rust side)
    const char* name;     // "hevc" / "av1": DescribeConfig, logs, dumps
    GUID guid;            // NVENC's encode GUID: initialisation, capabilities, the description
    int qpBlock;          // the QP delta map's block in pixels: HEVC's CTB, AV1's superblock (nvEncodeAPI.h, qpDeltaMap)
    int qpMax;            // the map's highest value (the mask's hidden blocks): HEVC's QP range; AV1's q index delta, capped to the map's int8
};

inline const CodecTraits& CodecTraitsOf(int alvrCodec) {
    static const CodecTraits hevc = { ALVR_CODEC_HEVC, "hevc", NV_ENC_CODEC_HEVC_GUID, 32, 51 };
    static const CodecTraits av1 = { ALVR_CODEC_AV1, "av1", NV_ENC_CODEC_AV1_GUID, 64, 127 };
    return alvrCodec == ALVR_CODEC_AV1 ? av1 : hevc;   // the host sends 1 or 2 (codec.rs); anything else is HEVC, as before
}
