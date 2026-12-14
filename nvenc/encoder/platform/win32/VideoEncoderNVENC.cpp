#include "VideoEncoderNVENC.h"
extern bool g_afxUniKeepDelay;   // NvEncoder.cpp (lab)
#include <cstdio>
#include <string>
extern "C" { extern int8_t* g_nvh_qp_map; extern uint32_t g_nvh_qp_map_size; extern void* g_nvh_recon_ptr; extern int g_nvh_recon_enable; extern void* g_nvh_prepared_input; }
#include "NvCodecUtils.h"

#include "alvr_server/Logger.h"
#include "alvr_server/Settings.h"
#include "alvr_server/Utils.h"

VideoEncoderNVENC::VideoEncoderNVENC(std::shared_ptr<CD3DRender> pD3DRender, int width, int height)
    : m_pD3DRender(pD3DRender)
    , m_codec(Settings::Instance().m_codec)
    , m_refreshRate(Settings::Instance().m_refreshRate)
    , m_renderWidth(width)
    , m_renderHeight(height)
    , m_bitrateInMBits(30) { }

VideoEncoderNVENC::~VideoEncoderNVENC() { }

void VideoEncoderNVENC::Initialize() {
    //
    // Initialize Encoder
    //

    NV_ENC_BUFFER_FORMAT format
        = Settings::Instance().m_enableHdr ? NV_ENC_BUFFER_FORMAT_NV12 : NV_ENC_BUFFER_FORMAT_ABGR;

    if (Settings::Instance().m_use10bitEncoder) {
        format = Settings::Instance().m_enableHdr ? NV_ENC_BUFFER_FORMAT_YUV420_10BIT
                                                  : NV_ENC_BUFFER_FORMAT_ABGR10;
    }

    Debug(
        "Initializing CNvEncoder. Width=%d Height=%d Format=%d\n",
        m_renderWidth,
        m_renderHeight,
        format
    );

    try {
        m_NvNecoder = std::make_shared<NvEncoderD3D11>(
            m_pD3DRender->GetDevice(), m_renderWidth, m_renderHeight, format, 0
        );
    } catch (NVENCException e) {
        throw MakeException(
            "NvEnc NvEncoderD3D11 failed. Code=%d %hs\n", e.getErrorCode(), e.what()
        );
    }

    NV_ENC_INITIALIZE_PARAMS initializeParams = { NV_ENC_INITIALIZE_PARAMS_VER };
    NV_ENC_CONFIG encodeConfig = { NV_ENC_CONFIG_VER };
    initializeParams.encodeConfig = &encodeConfig;

    FillEncodeConfig(
        initializeParams,
        m_refreshRate,
        m_renderWidth,
        m_renderHeight,
        m_bitrateInMBits * 1'000'000L
    );
    try {
        m_NvNecoder->CreateEncoder(&initializeParams);
    } catch (NVENCException e) {
        if (e.getErrorCode() == NV_ENC_ERR_INVALID_PARAM) {
            throw MakeException(
                "NVENC rejected the encoder parameters (NV_ENC_ERR_INVALID_PARAM): %hs", e.what()
            );
        }
        throw MakeException("NvEnc CreateEncoder failed. Code=%d %hs", e.getErrorCode(), e.what());
    }

    Debug("CNvEncoder is successfully initialized.\n");
}

void VideoEncoderNVENC::Shutdown() {
    std::vector<std::vector<uint8_t>> vPacket;
    if (m_NvNecoder)
        m_NvNecoder->EndEncode(vPacket);

    for (std::vector<uint8_t>& packet : vPacket) {
        if (fpOut) {
            fpOut.write(reinterpret_cast<char*>(packet.data()), packet.size());
        }
    }
    if (m_NvNecoder) {
        m_NvNecoder->DestroyEncoder();
        m_NvNecoder.reset();
    }

    Debug("CNvEncoder::Shutdown\n");

    if (fpOut) {
        fpOut.close();
    }
}

void VideoEncoderNVENC::Transmit(
    ID3D11Texture2D* pTexture, uint64_t presentationTime, uint64_t targetTimestampNs, bool insertIDR
) {
    auto params = GetDynamicEncoderParams();
    if (params.updated) {
        m_bitrateInMBits = params.bitrate_bps / 1'000'000;
        NV_ENC_INITIALIZE_PARAMS initializeParams = { NV_ENC_INITIALIZE_PARAMS_VER };
        NV_ENC_CONFIG encodeConfig = { NV_ENC_CONFIG_VER };
        initializeParams.encodeConfig = &encodeConfig;
        FillEncodeConfig(
            initializeParams,
            params.framerate,
            m_renderWidth,
            m_renderHeight,
            m_bitrateInMBits * 1'000'000L
        );
        NV_ENC_RECONFIGURE_PARAMS reconfigureParams = { NV_ENC_RECONFIGURE_PARAMS_VER };
        reconfigureParams.reInitEncodeParams = initializeParams;
        m_NvNecoder->Reconfigure(&reconfigureParams);
    }

    std::vector<std::vector<uint8_t>> vPacket;

    const NvEncInputFrame* encoderInputFrame = g_nvh_prepared_input ? (const NvEncInputFrame*)g_nvh_prepared_input : m_NvNecoder->GetNextInputFrame();

    ID3D11Texture2D* pInputTexture
        = reinterpret_cast<ID3D11Texture2D*>(encoderInputFrame->inputPtr);
    if (!g_nvh_prepared_input) {
        m_pD3DRender->GetContext()->CopyResource(pInputTexture, pTexture);
    }

    NV_ENC_PIC_PARAMS picParams = {};
    if (insertIDR) {
        Debug("Inserting IDR frame.\n");
        picParams.encodePicFlags = NV_ENC_PIC_FLAG_FORCEIDR;
    }
    if (g_nvh_qp_map && Settings::Instance().m_qpMapEnabled) {
        picParams.qpDeltaMap = g_nvh_qp_map;
        picParams.qpDeltaMapSize = g_nvh_qp_map_size;
    }
    if (g_nvh_recon_ptr) {
        picParams.outputReconBuffer = g_nvh_recon_ptr;
        picParams.encodePicFlags |= NV_ENC_PIC_FLAG_OUTPUT_RECON_FRAME;
    }
    m_NvNecoder->EncodeFrame(vPacket, &picParams);

    for (std::vector<uint8_t>& packet : vPacket) {
        uint8_t* buf = packet.data();
        int len = (int)packet.size();

        // NVENC's AV1 encoding includes a bunch of IVF wrapping,
        // so we need to strip it down to just the OBUs
        if (m_codec == ALVR_CODEC_AV1) {
            const uint8_t ivf_magic[4] = { 0x44, 0x4B, 0x49, 0x46 };
            if (len >= 4 && !memcmp(buf, ivf_magic, 4)) {
                buf += 32;
                len -= 32;
            }
            if (len <= 12) {
                continue;
            }
            buf += 12; // skip past the IVF packet size header thing
            len -= 12;
        }

        if (len <= 0) {
            continue;
        }

        if (fpOut) {
            fpOut.write(reinterpret_cast<char*>(buf), len);
        }

        ParseFrameNals(m_codec, buf, len, targetTimestampNs, insertIDR);
    }
}

void VideoEncoderNVENC::FillEncodeConfig(
    NV_ENC_INITIALIZE_PARAMS& initializeParams,
    int refreshRate,
    int renderWidth,
    int renderHeight,
    uint64_t bitrate_bps
) {
    auto& encodeConfig = *initializeParams.encodeConfig;

    GUID encoderGUID;
    switch (m_codec) {
    case ALVR_CODEC_H264:
        encoderGUID = NV_ENC_CODEC_H264_GUID;
        break;
    case ALVR_CODEC_HEVC:
        encoderGUID = NV_ENC_CODEC_HEVC_GUID;
        break;
    case ALVR_CODEC_AV1:
        encoderGUID = NV_ENC_CODEC_AV1_GUID;
        break;
    }

    GUID qualityPreset;
    // See recommended NVENC settings for low-latency encoding.
    // https://docs.nvidia.com/video-technologies/video-codec-sdk/nvenc-video-encoder-api-prog-guide/#recommended-nvenc-settings
    switch (Settings::Instance().m_nvencQualityPreset) {
    case 7:
        qualityPreset = NV_ENC_PRESET_P7_GUID;
        break;
    case 6:
        qualityPreset = NV_ENC_PRESET_P6_GUID;
        break;
    case 5:
        qualityPreset = NV_ENC_PRESET_P5_GUID;
        break;
    case 4:
        qualityPreset = NV_ENC_PRESET_P4_GUID;
        break;
    case 3:
        qualityPreset = NV_ENC_PRESET_P3_GUID;
        break;
    case 2:
        qualityPreset = NV_ENC_PRESET_P2_GUID;
        break;
    case 1:
    default:
        qualityPreset = NV_ENC_PRESET_P1_GUID;
        break;
    }

    NV_ENC_TUNING_INFO tuningPreset
        = static_cast<NV_ENC_TUNING_INFO>(Settings::Instance().m_nvencTuningPreset);

    m_NvNecoder->CreateDefaultEncoderParams(
        &initializeParams, encoderGUID, qualityPreset, tuningPreset
    );

    initializeParams.splitEncodeMode = (NV_ENC_SPLIT_ENCODE_MODE)Settings::Instance().m_nvencSplitEncodeMode;
    initializeParams.enableReconFrameOutput = g_nvh_recon_enable ? 1 : 0;
    initializeParams.encodeWidth = initializeParams.darWidth = renderWidth;
    initializeParams.encodeHeight = initializeParams.darHeight = renderHeight;
    initializeParams.frameRateNum = refreshRate;
    initializeParams.frameRateDen = 1;

    if (Settings::Instance().m_nvencRefreshRate != -1) {
        initializeParams.frameRateNum = Settings::Instance().m_nvencRefreshRate;
    }

    initializeParams.enableWeightedPrediction
        = Settings::Instance().m_nvencEnableWeightedPrediction;
    // lab: HEVC unidirectional B-frames (both references in the past: no reordering, made for low latency)
    if (Settings::Instance().m_nvencUniDirectionalB > 0 && Settings::Instance().m_codec == ALVR_CODEC_HEVC) {
        initializeParams.enableUniDirectionalB = 1;
    }

    // 16 is recommended when using reference frame invalidation. But it has caused bad visual
    // quality. Now, use 0 (use default).
    uint32_t maxNumRefFrames = 0;
    uint32_t gopLength = NVENC_INFINITE_GOPLENGTH;

    if (Settings::Instance().m_nvencMaxNumRefFrames != -1) {
        maxNumRefFrames = Settings::Instance().m_nvencMaxNumRefFrames;
    }
    if (Settings::Instance().m_nvencGopLength != -1) {
        gopLength = Settings::Instance().m_nvencGopLength;
    }

    switch (m_codec) {
    case ALVR_CODEC_H264: {
        auto& config = encodeConfig.encodeCodecConfig.h264Config;
        config.repeatSPSPPS = 1;
        config.enableIntraRefresh = Settings::Instance().m_nvencEnableIntraRefresh;

        if (Settings::Instance().m_nvencIntraRefreshPeriod != -1) {
            config.intraRefreshPeriod = Settings::Instance().m_nvencIntraRefreshPeriod;
        }
        if (Settings::Instance().m_nvencIntraRefreshCount != -1) {
            config.intraRefreshCnt = Settings::Instance().m_nvencIntraRefreshCount;
        }

        switch (Settings::Instance().m_entropyCoding) {
        case ALVR_CABAC:
            config.entropyCodingMode = NV_ENC_H264_ENTROPY_CODING_MODE_CABAC;
            break;
        case ALVR_CAVLC:
            config.entropyCodingMode = NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC;
            break;
        }

        config.maxNumRefFrames = maxNumRefFrames;
        config.idrPeriod = gopLength;

        if (Settings::Instance().m_fillerData) {
            config.enableFillerDataInsertion = Settings::Instance().m_rateControlMode == ALVR_CBR;
        }

        config.h264VUIParameters.videoSignalTypePresentFlag = 1;
        config.h264VUIParameters.videoFormat = NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
        config.h264VUIParameters.videoFullRangeFlag
            = Settings::Instance().m_useFullRangeEncoding ? 1 : 0;
        config.h264VUIParameters.colourDescriptionPresentFlag = 1;
        if (Settings::Instance().m_enableHdr) {
            config.h264VUIParameters.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT2020;
            config.h264VUIParameters.transferCharacteristics
                = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;
            config.h264VUIParameters.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL;
        } else {
            config.h264VUIParameters.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
            config.h264VUIParameters.transferCharacteristics
                = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;
            config.h264VUIParameters.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;
        }
    } break;
    case ALVR_CODEC_HEVC: {
        auto& config = encodeConfig.encodeCodecConfig.hevcConfig;
        config.repeatSPSPPS = 1;
        config.enableIntraRefresh = Settings::Instance().m_nvencEnableIntraRefresh;

        if (Settings::Instance().m_nvencIntraRefreshPeriod != -1) {
            config.intraRefreshPeriod = Settings::Instance().m_nvencIntraRefreshPeriod;
        }
        if (Settings::Instance().m_nvencIntraRefreshCount != -1) {
            config.intraRefreshCnt = Settings::Instance().m_nvencIntraRefreshCount;
        }

        config.maxNumRefFramesInDPB = maxNumRefFrames;
        config.idrPeriod = gopLength;

        if (Settings::Instance().m_use10bitEncoder) {
            encodeConfig.encodeCodecConfig.hevcConfig.outputBitDepth = encodeConfig.encodeCodecConfig.hevcConfig.inputBitDepth = NV_ENC_BIT_DEPTH_10;
        }

        if (Settings::Instance().m_fillerData) {
            config.enableFillerDataInsertion = Settings::Instance().m_rateControlMode == ALVR_CBR;
        }

        config.hevcVUIParameters.videoSignalTypePresentFlag = 1;
        config.hevcVUIParameters.videoFormat = NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
        config.hevcVUIParameters.videoFullRangeFlag
            = Settings::Instance().m_useFullRangeEncoding ? 1 : 0;
        config.hevcVUIParameters.colourDescriptionPresentFlag = 1;
        if (Settings::Instance().m_enableHdr) {
            config.hevcVUIParameters.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT2020;
            config.hevcVUIParameters.transferCharacteristics
                = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;
            config.hevcVUIParameters.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL;
        } else {
            config.hevcVUIParameters.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
            config.hevcVUIParameters.transferCharacteristics
                = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;
            config.hevcVUIParameters.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;
        }
    } break;
    case ALVR_CODEC_AV1: {
        auto& config = encodeConfig.encodeCodecConfig.av1Config;
        config.repeatSeqHdr = 1;
        config.enableIntraRefresh = Settings::Instance().m_nvencEnableIntraRefresh;

        if (Settings::Instance().m_nvencIntraRefreshPeriod != -1) {
            config.intraRefreshPeriod = Settings::Instance().m_nvencIntraRefreshPeriod;
        }
        if (Settings::Instance().m_nvencIntraRefreshCount != -1) {
            config.intraRefreshCnt = Settings::Instance().m_nvencIntraRefreshCount;
        }

        config.maxNumRefFramesInDPB = maxNumRefFrames;
        config.idrPeriod = gopLength;

        if (Settings::Instance().m_use10bitEncoder) {
            config.outputBitDepth = config.inputBitDepth = NV_ENC_BIT_DEPTH_10;
        }

        if (Settings::Instance().m_fillerData) {
            config.enableBitstreamPadding = Settings::Instance().m_rateControlMode == ALVR_CBR;
        }

        config.chromaFormatIDC = 1; // 4:2:0, 4:4:4 currently not supported
        config.colorRange = Settings::Instance().m_useFullRangeEncoding ? 1 : 0;
        if (Settings::Instance().m_enableHdr) {
            config.colorPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT2020;
            config.transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;
            config.matrixCoefficients = NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL;
        } else {
            config.colorPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
            config.transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SRGB;
            config.matrixCoefficients = NV_ENC_VUI_MATRIX_COEFFS_BT709;
        }
    } break;
    }

    // Disable automatic IDR insertion by NVENC. We need to manually insert IDR when packet is
    // dropped if don't use reference frame invalidation.
    encodeConfig.gopLength = gopLength;
    encodeConfig.frameIntervalP = 1;

    if (Settings::Instance().m_nvencPFrameStrategy != -1) {
        encodeConfig.frameIntervalP = Settings::Instance().m_nvencPFrameStrategy;
    }
    if (initializeParams.enableUniDirectionalB) {
        // 2 / 3: frameIntervalP; 12 / 13: the same, with the wrapper's output delay kept (diagnostic: does the mode work at all, and what does the delay cost)
        const int v = (int)Settings::Instance().m_nvencUniDirectionalB;
        g_afxUniKeepDelay = v >= 10;
        encodeConfig.frameIntervalP = v >= 10 ? v - 10 : v;
    }

    switch (Settings::Instance().m_rateControlMode) {
    case ALVR_CBR:
        encodeConfig.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CBR;
        break;
    case ALVR_VBR:
        encodeConfig.rcParams.rateControlMode = NV_ENC_PARAMS_RC_VBR;
        break;
    }
    encodeConfig.rcParams.multiPass
        = static_cast<NV_ENC_MULTI_PASS>(Settings::Instance().m_nvencMultiPass);
    encodeConfig.rcParams.lowDelayKeyFrameScale = 1;
    if (Settings::Instance().m_qpMapEnabled) {
        encodeConfig.rcParams.qpMapMode = NV_ENC_QP_MAP_DELTA;
    }

    if (Settings::Instance().m_nvencLowDelayKeyFrameScale != -1) {
        encodeConfig.rcParams.lowDelayKeyFrameScale
            = Settings::Instance().m_nvencLowDelayKeyFrameScale;
    }

    uint32_t maxFrameSize = static_cast<uint32_t>(bitrate_bps / refreshRate);
    Debug("VideoEncoderNVENC: maxFrameSize=%d bits\n", maxFrameSize);
    encodeConfig.rcParams.vbvBufferSize = maxFrameSize * 1.1;
    encodeConfig.rcParams.vbvInitialDelay = maxFrameSize * 1.1;
    encodeConfig.rcParams.maxBitRate = static_cast<uint32_t>(bitrate_bps);
    encodeConfig.rcParams.averageBitRate = static_cast<uint32_t>(bitrate_bps);
    if (Settings::Instance().m_nvencAdaptiveQuantizationMode == SpatialAQ) {
        encodeConfig.rcParams.enableAQ = 1;
    } else if (Settings::Instance().m_nvencAdaptiveQuantizationMode == TemporalAQ) {
        encodeConfig.rcParams.enableTemporalAQ = 1;
    } else if (Settings::Instance().m_nvencAdaptiveQuantizationMode == SpatialTemporalAQ) {   // lab (perf-lab-201)
        encodeConfig.rcParams.enableAQ = 1;
        encodeConfig.rcParams.enableTemporalAQ = 1;
    }
    if (encodeConfig.rcParams.enableAQ && Settings::Instance().m_nvencAqStrength > 0) {   // lab: 0 (the product) leaves it to the driver
        const uint32_t st = Settings::Instance().m_nvencAqStrength;
        encodeConfig.rcParams.aqStrength = st > 15u ? 15u : st;
    }

    if (Settings::Instance().m_nvencRateControlMode != -1) {
        encodeConfig.rcParams.rateControlMode
            = (NV_ENC_PARAMS_RC_MODE)Settings::Instance().m_nvencRateControlMode;
    }
    if (Settings::Instance().m_nvencRcBufferSize != -1) {
        encodeConfig.rcParams.vbvBufferSize = Settings::Instance().m_nvencRcBufferSize;
    }
    if (Settings::Instance().m_nvencRcInitialDelay != -1) {
        encodeConfig.rcParams.vbvInitialDelay = Settings::Instance().m_nvencRcInitialDelay;
    }
    if (Settings::Instance().m_nvencRcMaxBitrate != -1) {
        encodeConfig.rcParams.maxBitRate = Settings::Instance().m_nvencRcMaxBitrate;
    }
    if (Settings::Instance().m_nvencRcAverageBitrate != -1) {
        encodeConfig.rcParams.averageBitRate = Settings::Instance().m_nvencRcAverageBitrate;
    }
}

std::string VideoEncoderNVENC::DescribeConfig() {
    if (!m_NvNecoder) return "{}";
    NV_ENC_INITIALIZE_PARAMS ip = { NV_ENC_INITIALIZE_PARAMS_VER };
    NV_ENC_CONFIG cfg = { NV_ENC_CONFIG_VER };
    ip.encodeConfig = &cfg;
    m_NvNecoder->GetInitializeParams(&ip);
    const GUID hevc = NV_ENC_CODEC_HEVC_GUID;
    auto cap = [&](NV_ENC_CAPS c) { return m_NvNecoder->GetCapabilityValue(hevc, c); };
    const auto& hv = cfg.encodeCodecConfig.hevcConfig;
    const bool isHevc = memcmp(&ip.encodeGUID, &hevc, sizeof(GUID)) == 0;
    const int engines = cap(NV_ENC_CAPS_NUM_ENCODER_ENGINES);
    const bool conditions = isHevc && !ip.enableWeightedPrediction && !hv.enableAlphaLayerEncoding && !ip.enableSubFrameWrite && !ip.enableOutputInVidmem;
    const uint32_t mode = ip.splitEncodeMode;
    int strips = 1;
    if (!conditions || mode == 15) strips = 1;
    else if (mode == 2) strips = engines >= 2 ? 2 : 1;
    else if (mode == 3) strips = engines >= 3 ? 3 : (engines >= 1 ? engines : 1);
    else strips = -1;   // auto / auto-forced: chosen by the driver
    char b[3600];
    snprintf(b, sizeof b,
        "{\"hevc\":%d,\"size\":[%u,%u],\"fps\":%.1f,\"preset_tuning\":%d,\"rc_mode\":%d,\"avg_bps\":%u,\"max_bps\":%u,\"vbv\":%u,\"aq_spatial\":%d,\"aq_temporal\":%d,\"multi_pass\":%d,"
        "\"qp_map_mode\":%d,\"gop\":%u,\"frame_interval_p\":%d,\"idr_period\":%u,\"bit_depth_out\":%d,\"chroma_idc\":%u,\"cu_min\":%d,\"cu_max\":%d,"
        "\"split\":{\"requested_mode\":%u,\"engines\":%d,\"conditions_met\":%d,\"weighted_pred\":%d,\"alpha\":%d,\"subframe_write\":%d,\"vidmem_output\":%d,\"timing_sei\":%d,\"expected_strips\":%d},"
        "\"caps\":{\"width_max\":%d,\"height_max\":%d,\"width_min\":%d,\"height_min\":%d,\"10bit\":%d,\"dyn_bitrate_change\":%d,\"dyn_res_change\":%d,\"lookahead\":%d,\"temporal_aq\":%d,\"weighted_pred\":%d,\"mb_per_sec_max\":%d,\"multi_ref\":%d,\"recon_output\":%d,\"output_stats\":%d,\"unidir_b\":%d,\"unidir_b_on\":%d}}",
        isHevc ? 1 : 0, ip.encodeWidth, ip.encodeHeight, ip.frameRateDen ? (double)ip.frameRateNum / ip.frameRateDen : 0.0, (int)ip.tuningInfo,
        (int)cfg.rcParams.rateControlMode, cfg.rcParams.averageBitRate, cfg.rcParams.maxBitRate, cfg.rcParams.vbvBufferSize,
        (int)cfg.rcParams.enableAQ, (int)cfg.rcParams.enableTemporalAQ, (int)cfg.rcParams.multiPass,
        (int)cfg.rcParams.qpMapMode, cfg.gopLength, (int)cfg.frameIntervalP, hv.idrPeriod, (int)hv.outputBitDepth, hv.chromaFormatIDC, (int)hv.minCUSize, (int)hv.maxCUSize,
        mode, engines, conditions ? 1 : 0, (int)ip.enableWeightedPrediction, (int)hv.enableAlphaLayerEncoding, (int)ip.enableSubFrameWrite, (int)ip.enableOutputInVidmem,
        (int)hv.outputPictureTimingSEI, strips,
        cap(NV_ENC_CAPS_WIDTH_MAX), cap(NV_ENC_CAPS_HEIGHT_MAX), cap(NV_ENC_CAPS_WIDTH_MIN), cap(NV_ENC_CAPS_HEIGHT_MIN), cap(NV_ENC_CAPS_SUPPORT_10BIT_ENCODE),
        cap(NV_ENC_CAPS_SUPPORT_DYN_BITRATE_CHANGE), cap(NV_ENC_CAPS_SUPPORT_DYN_RES_CHANGE), cap(NV_ENC_CAPS_SUPPORT_LOOKAHEAD), cap(NV_ENC_CAPS_SUPPORT_TEMPORAL_AQ),
        cap(NV_ENC_CAPS_SUPPORT_WEIGHTED_PREDICTION), cap(NV_ENC_CAPS_MB_PER_SEC_MAX), cap(NV_ENC_CAPS_SUPPORT_MULTIPLE_REF_FRAMES),
        cap(NV_ENC_CAPS_OUTPUT_RECON_SURFACE), cap(NV_ENC_CAPS_OUTPUT_BLOCK_STATS), cap(NV_ENC_CAPS_SUPPORT_UNIDIRECTIONAL_B), (int)ip.enableUniDirectionalB);
    return b;
}

int VideoEncoderNVENC::GetEncoderEngineCount() {
    return m_NvNecoder ? m_NvNecoder->GetCapabilityValue(NV_ENC_CODEC_HEVC_GUID, NV_ENC_CAPS_NUM_ENCODER_ENGINES) : 0;
}
