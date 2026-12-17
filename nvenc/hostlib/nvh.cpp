// The encoder: ALVR's settings, the QP map and the mask, the test pattern, the shim's shared slots through the foveation pass into NVENC.
#include "nvh_internal.h"

// host options that are not ALVR settings
static uint32_t g_idleRgb = 0x00FF00;   // solid frame sent while no OpenXR app runs (8-bit coded values); the host sets it (nvh_set "idle_rgb")
static int g_gpuThreadPriority = 0;     // -7..7, 0 = leave the default
static int g_noiseBlock = 16;           // noise == 2: side of the random blocks (the floor: what is left at the coarsest quantizer)
static int g_noiseAmp = 48;             // noise == 2: per-pixel noise on top, in 10-bit levels (the ceiling: kept at fine quantizers)
// the mask (docs/PLAN_1_4_FOUNDATION.md F1/F2): per eye the visible outline, a convex polygon in the eye's own unfoveated uv (u = 0 at the
// eye's outer edge, 1 at its inner edge; v = 0 at the top), set by the host before the encoder is created; empty = no mask
std::vector<float> g_maskUv[2];
std::mutex g_maskMu;                 // nvh_set_mask against the generator's copy (nvh_fg_encode, the encoder thread)
std::atomic<int> g_maskSerial{0};    // bumped by every nvh_set_mask: the generator takes the mask again
static std::atomic<bool> g_maskFill{false};   // F2 lab switch: the blocks at the highest QP cleared to black before NVENC (live: host stdin mask_fill)
// the band past the outline over which a hidden block's QP climbs from its own ramp value to the highest (fraction of the eye's source
// width; 0 = every hidden block at the highest, 1.4.1's cliff). Frame generation draws the same band (FrameGen::SetMask margin). Set by the host.
float g_maskBand = 0.f;

int nvh_set(const char* key, int64_t v) {
    auto& S = Settings::Instance();
    static const std::map<std::string, std::function<void(int64_t)>> m = {
        {"refresh_rate", [&](int64_t x) { S.m_refreshRate = (int)x; }},
        {"eye_resolution_width", [&](int64_t x) { S.m_renderWidth = (uint32_t)x * 2; }},
        {"eye_resolution_height", [&](int64_t x) { S.m_renderHeight = (uint32_t)x; }},
        {"enable_foveated_encoding", [&](int64_t x) { S.m_enableFoveatedEncoding = x != 0; }},
        {"codec", [&](int64_t x) { S.m_codec = (int)x; }},
        {"use_10bit_encoder", [&](int64_t x) { S.m_use10bitEncoder = x != 0; }},
        {"use_full_range_encoding", [&](int64_t x) { S.m_useFullRangeEncoding = x != 0; }},
        {"enable_hdr", [&](int64_t x) { S.m_enableHdr = x != 0; }},
        {"nvenc_quality_preset", [&](int64_t x) { S.m_nvencQualityPreset = (uint32_t)x; }},
        {"rate_control_mode", [&](int64_t x) { S.m_rateControlMode = (uint32_t)x; }},
        {"filler_data", [&](int64_t x) { S.m_fillerData = x != 0; }},
        {"entropy_coding", [&](int64_t x) { S.m_entropyCoding = (uint32_t)x; }},
        {"nvenc_tuning_preset", [&](int64_t x) { S.m_nvencTuningPreset = (uint32_t)x; }},
        {"nvenc_multi_pass", [&](int64_t x) { S.m_nvencMultiPass = (uint32_t)x; }},
        {"nvenc_adaptive_quantization_mode", [&](int64_t x) { S.m_nvencAdaptiveQuantizationMode = (uint32_t)x; }},
        {"nvenc_low_delay_key_frame_scale", [&](int64_t x) { S.m_nvencLowDelayKeyFrameScale = x; }},
        {"nvenc_refresh_rate", [&](int64_t x) { S.m_nvencRefreshRate = x; }},
        {"enable_intra_refresh", [&](int64_t x) { S.m_nvencEnableIntraRefresh = x != 0; }},
        {"intra_refresh_period", [&](int64_t x) { S.m_nvencIntraRefreshPeriod = x; }},
        {"intra_refresh_count", [&](int64_t x) { S.m_nvencIntraRefreshCount = x; }},
        {"max_num_ref_frames", [&](int64_t x) { S.m_nvencMaxNumRefFrames = x; }},
        {"gop_length", [&](int64_t x) { S.m_nvencGopLength = x; }},
        {"p_frame_strategy", [&](int64_t x) { S.m_nvencPFrameStrategy = x; }},
        {"nvenc_rate_control_mode", [&](int64_t x) { S.m_nvencRateControlMode = x; }},
        {"rc_buffer_size", [&](int64_t x) { S.m_nvencRcBufferSize = x; }},
        {"rc_initial_delay", [&](int64_t x) { S.m_nvencRcInitialDelay = x; }},
        {"rc_max_bitrate", [&](int64_t x) { S.m_nvencRcMaxBitrate = x; }},
        {"rc_average_bitrate", [&](int64_t x) { S.m_nvencRcAverageBitrate = x; }},
        {"nvenc_enable_weighted_prediction", [&](int64_t x) { S.m_nvencEnableWeightedPrediction = x != 0; }},
        {"nvenc_unidirectional_b", [&](int64_t x) { S.m_nvencUniDirectionalB = x; }},   // lab
        {"nvenc_split_encode_mode", [&](int64_t x) { S.m_nvencSplitEncodeMode = (uint32_t)x; }},
        {"nvenc_qp_map", [&](int64_t x) { S.m_qpMapEnabled = x != 0; }},
        {"qp_map_center_delta", [&](int64_t x) { S.m_qpMapCenterDelta = (int)x; }},
        {"qp_map_edge_delta", [&](int64_t x) { S.m_qpMapEdgeDelta = (int)x; }},
        {"idle_rgb", [&](int64_t x) { g_idleRgb = (uint32_t)x & 0xFFFFFF; }},
        {"gpu_thread_priority", [&](int64_t x) { g_gpuThreadPriority = (int)std::max<int64_t>(-7, std::min<int64_t>(7, x)); }},
        {"noise_block", [&](int64_t x) { g_noiseBlock = (int)std::max<int64_t>(1, std::min<int64_t>(64, x)); }},
        {"noise_amp", [&](int64_t x) { g_noiseAmp = (int)std::max<int64_t>(0, std::min<int64_t>(512, x)); }},
        {"mask_fill", [&](int64_t x) { g_maskFill = x != 0; }},
    };
    auto it = m.find(key);
    if (it == m.end()) return 0;
    it->second(v);
    return 1;
}

int nvh_set_f(const char* key, double v) {
    auto& S = Settings::Instance();
    std::string k = key;
    if (k == "foveation_center_size_x") S.m_foveationCenterSizeX = (float)v;
    else if (k == "foveation_center_size_y") S.m_foveationCenterSizeY = (float)v;
    else if (k == "foveation_center_shift_x") S.m_foveationCenterShiftX = (float)v;
    else if (k == "foveation_center_shift_y") S.m_foveationCenterShiftY = (float)v;
    else if (k == "foveation_edge_ratio_x") S.m_foveationEdgeRatioX = (float)v;
    else if (k == "foveation_edge_ratio_y") S.m_foveationEdgeRatioY = (float)v;
    else if (k == "qp_map_transition") S.m_qpMapTransition = (float)v;
    else if (k == "mask_band") g_maskBand = std::isfinite(v) ? (float)std::max(0.0, std::min(1.0, v)) : 0.f;
    else return 0;
    return 1;
}

void nvh_encoded_size(int* w, int* h) {
    auto& S = Settings::Instance();
    if (S.m_enableFoveatedEncoding) {
        uint32_t ow, oh;
        FFR(nullptr).GetOptimizedResolution(&ow, &oh);
        *w = (int)ow; *h = (int)oh;
    } else {
        *w = (int)S.m_renderWidth; *h = (int)S.m_renderHeight;
    }
}

// ---- QP delta map ------------------------------------------------------------------------------------------------------------
// One int8 per 32x32 CTB (HEVC), raster order. The delta follows the distance from the foveal region measured in SOURCE space (i.e.
// through ALVR's foveation warp when it is on), so the periphery gets a higher QP and the center a lower one.
std::vector<int8_t> g_qpMap;
static int g_qpCols = 0, g_qpRows = 0, g_qpW = 0, g_qpH = 0; static bool g_qpFoveated = false;
extern "C" { int8_t* g_nvh_qp_map = nullptr; uint32_t g_nvh_qp_map_size = 0; void* g_nvh_prepared_input = nullptr; }

// the compress shader's output->source mapping for one axis (same as harness/lib.py _fov_f)
static float foveF(float e, float cs, float sh, float er) {
    float c0 = (1.f - cs) / 2.f, c1 = (er - 1.f) * c0 * (sh + 1.f) / er, c2 = (er - 1.f) * cs + 1.f;
    float lo = c0 * (sh + 1.f) / c2, hi = c0 * (sh - 1.f) / c2 + 1.f;
    float center = e * c2 / er + c1, d2 = e * c2, d3 = (e - 1.f) * c2 + 1.f;
    if (e < lo) { float g1 = e / lo; return g1 * center + (1.f - g1) * d2; }
    if (e > hi) { float g2 = (1.f - e) / (1.f - hi); return g2 * center + (1.f - g2) * d3; }
    return center;
}

struct QpAxis { float cs, sh, er, ratio, lo, hi, scMid, scHalf; };
static QpAxis qpAxis(float cs, float sh, float er, float ratio) {
    QpAxis a{ cs, sh, er, ratio, 0, 0, 0, 0 };
    float c0 = (1.f - cs) / 2.f, c2 = (er - 1.f) * cs + 1.f;
    a.lo = c0 * (sh + 1.f) / c2; a.hi = c0 * (sh - 1.f) / c2 + 1.f;
    float s0 = foveF(a.lo, cs, sh, er), s1 = foveF(a.hi, cs, sh, er);
    a.scMid = (s0 + s1) / 2.f; a.scHalf = std::max(1e-4f, (s1 - s0) / 2.f);
    return a;
}

int nvh_set_mask(int eye, const float* uv, int n) {
    if (eye < 0 || eye > 1) return 0;
    std::lock_guard<std::mutex> lk(g_maskMu);
    g_maskSerial++;
    g_maskUv[eye].clear();
    if (!uv || n < 3) return 1;   // fewer than 3 points: no mask for this eye
    if (n > 64) return 0;
    for (int k = 0; k < 2 * n; k++) if (!std::isfinite(uv[k])) { g_maskUv[eye].clear(); return 0; }
    g_maskUv[eye].assign(uv, uv + 2 * n);
    return 1;
}

// A block's footprint [u0, u1] x [v0, v1] (eye uv, through the foveation) lies entirely outside the convex polygon P (x, y pairs): the
// separating-axis test with the footprint's own axes and the polygon's edge normals. A block that touches the outline is visible.
static bool footprintHidden(const std::vector<float>& P, float u0, float u1, float v0, float v1) {
    const int n = (int)P.size() / 2;
    if (n < 3) return false;
    float minx = P[0], maxx = P[0], miny = P[1], maxy = P[1];
    double area = 0;
    for (int k = 0; k < n; k++) {
        const float ax = P[2 * k], ay = P[2 * k + 1], bx = P[2 * ((k + 1) % n)], by = P[2 * ((k + 1) % n) + 1];
        minx = std::min(minx, ax); maxx = std::max(maxx, ax); miny = std::min(miny, ay); maxy = std::max(maxy, ay);
        area += (double)ax * by - (double)bx * ay;
    }
    if (u1 < minx || u0 > maxx || v1 < miny || v0 > maxy) return true;
    if (std::fabs(area) < 1e-12) return false;
    const float sgn = area > 0 ? 1.f : -1.f;
    const float qx[4] = { u0, u1, u1, u0 }, qy[4] = { v0, v0, v1, v1 };
    for (int k = 0; k < n; k++) {
        const float ax = P[2 * k], ay = P[2 * k + 1], ex = P[2 * ((k + 1) % n)] - ax, ey = P[2 * ((k + 1) % n) + 1] - ay;
        if (ex * ex + ey * ey < 1e-12f) continue;   // a corner the mask does not cut gives two equal points
        const float nx = sgn * ey, ny = -sgn * ex;   // outward normal
        float m = 1e30f;
        for (int c = 0; c < 4; c++) m = std::min(m, nx * (qx[c] - ax) + ny * (qy[c] - ay));
        if (m > 1e-6f) return true;
    }
    return false;
}

// How far (source pixels, sx x sy = the eye's source size) a footprint that footprintHidden judged hidden lies outside the polygon: the largest
// gap along the box's axes and the polygon's edge normals. Exact when an edge is nearest, short of the distance near a vertex (a lower QP there).
static float footprintSeparation(const std::vector<float>& P, float u0, float u1, float v0, float v1, float sx, float sy) {
    const int n = (int)P.size() / 2;
    if (n < 3) return 0.f;
    float minx = P[0], maxx = P[0], miny = P[1], maxy = P[1];
    double area = 0;
    for (int k = 0; k < n; k++) {
        const float ax = P[2 * k], ay = P[2 * k + 1], bx = P[2 * ((k + 1) % n)], by = P[2 * ((k + 1) % n) + 1];
        minx = std::min(minx, ax); maxx = std::max(maxx, ax); miny = std::min(miny, ay); maxy = std::max(maxy, ay);
        area += (double)ax * by - (double)bx * ay;
    }
    float best = std::max({ (minx - u1) * sx, (u0 - maxx) * sx, (miny - v1) * sy, (v0 - maxy) * sy, 0.f });
    if (std::fabs(area) < 1e-12) return best;
    const float sgn = area > 0 ? 1.f : -1.f;
    const float qx[4] = { u0 * sx, u1 * sx, u1 * sx, u0 * sx }, qy[4] = { v0 * sy, v0 * sy, v1 * sy, v1 * sy };
    for (int k = 0; k < n; k++) {
        const float ax = P[2 * k] * sx, ay = P[2 * k + 1] * sy;
        const float ex = P[2 * ((k + 1) % n)] * sx - ax, ey = P[2 * ((k + 1) % n) + 1] * sy - ay, len = sqrtf(ex * ex + ey * ey);
        if (len < 1e-6f) continue;
        const float nx = sgn * ey / len, ny = -sgn * ex / len;   // outward unit normal
        float m = 1e30f;
        for (int c = 0; c < 4; c++) m = std::min(m, nx * (qx[c] - ax) + ny * (qy[c] - ay));
        best = std::max(best, m);
    }
    return best;
}

static std::vector<D3D11_RECT> g_maskRects;   // the blocks at the highest QP (hidden, beyond the band), merged into runs per block row (the F2 fill)
static int g_maskHidden = 0, g_maskBlocks = 0, g_maskTop = 0;
int nvh_mask_stats(int* hidden, int* blocks, int* rects) {
    if (hidden) *hidden = g_maskHidden;
    if (blocks) *blocks = g_maskBlocks;
    if (rects) *rects = (int)g_maskRects.size();
    return (g_maskUv[0].size() >= 6 || g_maskUv[1].size() >= 6) ? 1 : 0;
}
int nvh_mask_band_stats(int* top, double* band) {
    if (top) *top = g_maskTop;
    if (band) *band = g_maskBand;
    return (g_maskUv[0].size() >= 6 || g_maskUv[1].size() >= 6) ? 1 : 0;
}

void nvh_build_qp_map(int W, int H) {
    auto& S = Settings::Instance();
    g_qpMap.clear(); g_nvh_qp_map = nullptr; g_nvh_qp_map_size = 0;
    g_maskRects.clear(); g_maskHidden = 0; g_maskBlocks = 0; g_maskTop = 0;
    const bool masked = g_maskUv[0].size() >= 6 || g_maskUv[1].size() >= 6;
    if ((!S.m_qpMapEnabled && !masked) || W <= 0 || H <= 0) return;
    // the map's block and top value are the codec's (CodecTraits.h: HEVC CTB 32 px and QP 51, AV1 superblock 64 px and the int8's 127)
    const CodecTraits& tr = CodecTraitsOf(S.m_codec);
    const int B = tr.qpBlock, QMAX = tr.qpMax;
    g_qpW = W; g_qpH = H; g_qpCols = (W + B - 1) / B; g_qpRows = (H + B - 1) / B;
    g_qpFoveated = S.m_enableFoveatedEncoding;
    float cx = S.m_foveationCenterSizeX, cy = S.m_foveationCenterSizeY, sx = S.m_foveationCenterShiftX, sy = S.m_foveationCenterShiftY;
    float rx = 1.f, ry = 1.f, ratioX = 1.f, ratioY = 1.f;
    if (g_qpFoveated) {   // ALVR's FFR.cpp CalculateFoveationVars, copied verbatim (its float/double mix decides the frame size)
        float targetEyeWidth = (float)S.m_renderWidth / 2;
        float targetEyeHeight = (float)S.m_renderHeight;
        float centerSizeX = (float)S.m_foveationCenterSizeX, centerSizeY = (float)S.m_foveationCenterSizeY;
        float centerShiftX = (float)S.m_foveationCenterShiftX, centerShiftY = (float)S.m_foveationCenterShiftY;
        float edgeRatioX = (float)S.m_foveationEdgeRatioX, edgeRatioY = (float)S.m_foveationEdgeRatioY;
        float edgeSizeX = targetEyeWidth - centerSizeX * targetEyeWidth;
        float edgeSizeY = targetEyeHeight - centerSizeY * targetEyeHeight;
        float centerSizeXAligned = 1. - ceil(edgeSizeX / (edgeRatioX * 2.)) * (edgeRatioX * 2.) / targetEyeWidth;
        float centerSizeYAligned = 1. - ceil(edgeSizeY / (edgeRatioY * 2.)) * (edgeRatioY * 2.) / targetEyeHeight;
        float edgeSizeXAligned = targetEyeWidth - centerSizeXAligned * targetEyeWidth;
        float edgeSizeYAligned = targetEyeHeight - centerSizeYAligned * targetEyeHeight;
        float centerShiftXAligned = ceil(centerShiftX * edgeSizeXAligned / (edgeRatioX * 2.)) * (edgeRatioX * 2.) / edgeSizeXAligned;
        float centerShiftYAligned = ceil(centerShiftY * edgeSizeYAligned / (edgeRatioY * 2.)) * (edgeRatioY * 2.) / edgeSizeYAligned;
        float foveationScaleX = (centerSizeXAligned + (1. - centerSizeXAligned) / edgeRatioX);
        float foveationScaleY = (centerSizeYAligned + (1. - centerSizeYAligned) / edgeRatioY);
        float optimizedEyeWidth = foveationScaleX * targetEyeWidth;
        float optimizedEyeHeight = foveationScaleY * targetEyeHeight;
        auto optimizedEyeWidthAligned = (uint32_t)ceil(optimizedEyeWidth / 32.f) * 32;
        auto optimizedEyeHeightAligned = (uint32_t)ceil(optimizedEyeHeight / 32.f) * 32;
        float eyeWidthRatioAligned = optimizedEyeWidth / optimizedEyeWidthAligned;
        float eyeHeightRatioAligned = optimizedEyeHeight / optimizedEyeHeightAligned;
        rx = edgeRatioX; ry = edgeRatioY; cx = centerSizeXAligned; cy = centerSizeYAligned; sx = centerShiftXAligned; sy = centerShiftYAligned;
        ratioX = eyeWidthRatioAligned; ratioY = eyeHeightRatioAligned;
    }
    QpAxis ax = qpAxis(cx, sx, rx, ratioX), ay = qpAxis(cy, sy, ry, ratioY);
    const float eyeW = W / 2.f;
    const int C = S.m_qpMapCenterDelta, E = S.m_qpMapEdgeDelta; const float T = std::max(1e-3f, S.m_qpMapTransition);
    // the band past the outline in source pixels (the eye before the foveation: what the mask's uv covers)
    const float srcEyeW = (float)S.m_renderWidth / 2, srcEyeH = (float)S.m_renderHeight, bandPx = g_maskBand * srcEyeW;
    g_qpMap.assign((size_t)g_qpCols * g_qpRows, 0);
    // the source position of an output coordinate on one axis (eye-local, 0 = the outer edge / the top); a non-finite answer stays visible
    auto srcX = [&](float pe) { float s = foveF(pe / ratioX, ax.cs, ax.sh, ax.er); return std::isfinite(s) ? s : 0.5f; };
    auto srcY = [&](float py) { float s = foveF((py / H) / ratioY, ay.cs, ay.sh, ay.er); return std::isfinite(s) ? s : 0.5f; };
    for (int j = 0; j < g_qpRows; j++) {
        int runStart = -1;
        for (int i = 0; i <= g_qpCols; i++) {
            bool hidden = false, top = false;
            if (i < g_qpCols) {
                float px = std::min((i + 0.5f) * B, (float)W - 0.5f), py = std::min((j + 0.5f) * B, (float)H - 0.5f);
                const bool left = px < eyeW;
                float pe = left ? px / eyeW : (W - px) / eyeW;     // eye-local x (the right eye is mirrored in the frame)
                float ex = pe / ratioX, ey = (py / H) / ratioY;
                float sxs = foveF(ex, ax.cs, ax.sh, ax.er), sys = foveF(ey, ay.cs, ay.sh, ay.er);
                float dx = (sxs - ax.scMid) / ax.scHalf, dy = (sys - ay.scMid) / ay.scHalf;
                float d = sqrtf(dx * dx + dy * dy);
                float t = std::min(1.f, std::max(0.f, (d - 1.f) / T)); t = t * t * (3.f - 2.f * t);
                int v = S.m_qpMapEnabled ? (int)lroundf((float)C + (float)(E - C) * t) : 0;
                const auto& poly = g_maskUv[left ? 0 : 1];
                if (poly.size() >= 6) {
                    // the whole block's footprint: its four edges through the inverted foveation (monotonic per axis)
                    float x0 = (float)(i * B), x1 = std::min((float)((i + 1) * B), (float)W), y0 = (float)(j * B), y1 = std::min((float)((j + 1) * B), (float)H);
                    float pa = left ? x0 / eyeW : (W - x1) / eyeW, pb = left ? x1 / eyeW : (W - x0) / eyeW;
                    float u0 = srcX(pa), u1 = srcX(pb), v0 = srcY(y0), v1 = srcY(y1);
                    if (u0 > u1) std::swap(u0, u1);
                    if (v0 > v1) std::swap(v0, v1);
                    hidden = footprintHidden(poly, u0, u1, v0, v1);
                    g_maskBlocks++;
                    if (hidden) {
                        // past the outline the QP climbs from the block's own ramp value to the highest across the band (gradual), then stays there
                        g_maskHidden++;
                        const float sep = bandPx > 0 ? footprintSeparation(poly, u0, u1, v0, v1, srcEyeW, srcEyeH) : 0.f;
                        if (bandPx > 0 && sep < bandPx) v = (int)lroundf((float)v + ((float)QMAX - (float)v) * sep / bandPx);
                        else v = QMAX;
                        top = v >= QMAX;
                        if (top) g_maskTop++;
                    }
                }
                g_qpMap[(size_t)j * g_qpCols + i] = (int8_t)std::max(-QMAX, std::min(QMAX, v));
            }
            if (top && runStart < 0) runStart = i;
            if (!top && runStart >= 0) {
                g_maskRects.push_back(D3D11_RECT{ runStart * B, j * B, std::min(i * B, W), std::min((j + 1) * B, H) });
                runStart = -1;
            }
        }
    }
    // the map goes to NVENC only with the delta mode on (the host turns it on with a mask, the ramp at 0 when the user's QP map is off)
    if (S.m_qpMapEnabled) { g_nvh_qp_map = g_qpMap.data(); g_nvh_qp_map_size = (uint32_t)g_qpMap.size(); }
}

// F2: the hidden blocks cleared to black in the encoder's input, after the foveation pass, in order on the encoder's context
static void maskFill(Nvh* n, ID3D11Texture2D* target) {
    if (!g_maskFill || g_maskRects.empty() || !target || n->fillBroken) return;
    if (!n->ctx1 && FAILED(n->render->GetContext()->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&n->ctx1))) { n->fillBroken = true; return; }
    auto it = n->fillRtv.find(target);
    ID3D11RenderTargetView* rtv = it != n->fillRtv.end() ? it->second : nullptr;
    if (!rtv) {
        D3D11_TEXTURE2D_DESC td{}; target->GetDesc(&td);
        if (!(td.BindFlags & D3D11_BIND_RENDER_TARGET) || FAILED(n->render->GetDevice()->CreateRenderTargetView(target, nullptr, &rtv)) || !rtv) { n->fillBroken = true; return; }
        if (n->fillRtv.size() >= 16) { for (auto& kv : n->fillRtv) kv.second->Release(); n->fillRtv.clear(); }
        n->fillRtv[target] = rtv;
    }
    static const float black[4] = { 0.f, 0.f, 0.f, 1.f };
    n->ctx1->ClearView(rtv, black, g_maskRects.data(), (UINT)g_maskRects.size());
}

int nvh_qpmap_dump(const char* path) {
    if (g_qpMap.empty()) return 0;
    FILE* f = nullptr; if (fopen_s(&f, path, "wb") || !f) return 0;
    fprintf(f, "{\"w\":%d,\"h\":%d,\"cols\":%d,\"rows\":%d,\"foveated\":%d,\"qp_map\":%d,\"mask_hidden\":%d,\"mask_blocks\":%d,\"mask_rects\":%d,\"mask_band\":%.3f,\"mask_top\":%d,\"data\":[",
            g_qpW, g_qpH, g_qpCols, g_qpRows, g_qpFoveated ? 1 : 0, Settings::Instance().m_qpMapEnabled ? 1 : 0, g_maskHidden, g_maskBlocks, (int)g_maskRects.size(), g_maskBand, g_maskTop);
    for (size_t k = 0; k < g_qpMap.size(); k++) fprintf(f, "%s%d", k ? "," : "", (int)g_qpMap[k]);
    fprintf(f, "]}\n"); fclose(f); return 1;
}

// The synthetic test pattern (nvh_encode: the lab's synthetic source and --bench), made at the first synthetic encode. Until 2.0.1 every encoder
// made it at its creation, game sessions included, which never draw it: 2 x 4 bytes x W x H of VRAM (74 MiB at 3840 x 2368, six more frames
// with noise 2) and the CPU image while it is made (code review 2026-12-09). A failure releases what was made; the next encode tries again.
static bool ensureTestPattern(Nvh* n, char* err, int errlen) {
    if (n->patternReady) return true;
    auto undo = [&](const char* why) {
        seterr(err, errlen, why);
        if (n->tex) { n->tex->Release(); n->tex = nullptr; }
        if (n->base) { n->base->Release(); n->base = nullptr; }
        for (auto* t : n->noiseTex) t->Release();
        n->noiseTex.clear();
        return false;
    };
    const int W = n->w, H = n->h, noise = n->noise;
    DXGI_FORMAT fmt = n->bits == 10 ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM;
    auto dev = n->render->GetDevice();
    D3D11_TEXTURE2D_DESC td{}; td.Width = W; td.Height = H; td.MipLevels = 1; td.ArraySize = 1; td.Format = fmt; td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET;
    if (FAILED(dev->CreateTexture2D(&td, nullptr, &n->tex))) return undo("CreateTexture2D(tex) failed");

    // scrolling base image: gradient + checker (+ optional hash noise)
    const int BW = W + Nvh::PAD;
    std::vector<uint32_t> img((size_t)BW * H);
    for (int y = 0; y < H; y++) for (int x = 0; x < BW; x++) {
        int nz = 0;
        if (noise) { uint32_t hh = (uint32_t)x * 374761393u + (uint32_t)y * 668265263u; hh = (hh ^ (hh >> 13)) * 1274126177u; hh ^= hh >> 16; nz = (hh & 0xff) >> 3; }
        int r = std::min(255, x * 255 / BW + nz), g = std::min(255, y * 255 / H + nz), b = std::min(255, (((x / 64 + y / 64) & 1) ? 200 : 60) + nz);
        img[(size_t)y * BW + x] = n->bits == 10 ? ((r * 4) | ((g * 4) << 10) | ((b * 4) << 20) | (3u << 30)) : (r | (g << 8) | (b << 16) | (255u << 24));
    }
    td.Width = BW;
    D3D11_SUBRESOURCE_DATA sd{ img.data(), (UINT)(BW * 4), 0 };
    if (FAILED(dev->CreateTexture2D(&td, &sd, &n->base))) return undo("CreateTexture2D(base) failed");
    n->counter.assign(2048 * 128, 0);
    if (noise == 2) {
        // Benchmarks: frames of independent random noise, cycled. Inter prediction finds nothing to reuse, so every frame costs
        // the full bitrate (a scrolling pattern compresses to almost nothing with motion compensation, even if it is noisy).
        td.Width = W;
        std::vector<uint32_t> px((size_t)W * H);
        uint32_t st = 0x9E3779B9u;
        const int B = g_noiseBlock;
        const int bw = (W + B - 1) / B, bh = (H + B - 1) / B;
        std::vector<uint32_t> blocks((size_t)bw * bh);
        for (int k = 0; k < 6; k++) {
            for (auto& p : blocks) {
                st ^= st << 13; st ^= st >> 17; st ^= st << 5;
                p = n->bits == 10 ? ((st & 0x3FF) | (((st >> 10) & 0x3FF) << 10) | (((st >> 20) & 0x3FF) << 20) | (3u << 30)) : (st | 0xFF000000u);
            }
            // coarse random blocks + fine per-pixel noise: a frame the encoder cannot predict from the previous one, whose cost spans
            // a wide bitrate range (rate control can hit any target from ~tens to hundreds of Mbps)
            const int A = n->bits == 10 ? g_noiseAmp : std::max(1, g_noiseAmp / 4), M = n->bits == 10 ? 1023 : 255, S = n->bits == 10 ? 10 : 8;
            for (int y = 0; y < H; y++) for (int x = 0; x < W; x++) {
                const uint32_t b = blocks[(size_t)(y / B) * bw + x / B];
                uint32_t out = 0;
                for (int c = 0; c < 3; c++) {
                    st ^= st << 13; st ^= st >> 17; st ^= st << 5;
                    int v = (int)((b >> (c * S)) & (uint32_t)M) + (A ? (int)(st % (2 * A + 1)) - A : 0);
                    out |= (uint32_t)std::max(0, std::min(M, v)) << (c * S);
                }
                px[(size_t)y * W + x] = out | (n->bits == 10 ? (3u << 30) : 0xFF000000u);
            }
            D3D11_SUBRESOURCE_DATA nd{ px.data(), (UINT)(W * 4), 0 };
            ID3D11Texture2D* t = nullptr;
            if (FAILED(dev->CreateTexture2D(&td, &nd, &t))) return undo("CreateTexture2D(noise) failed");
            n->noiseTex.push_back(t);
        }
    }
    n->patternReady = true;
    return true;
}

void* nvh_create(int W, int H, int noise, nvh_packet_cb pcb, nvh_params_cb qcb, void* user, char* err, int errlen) {
    g_stubs.packet_cb = (decltype(g_stubs.packet_cb))nullptr;
    g_stubs.user = user;
    static nvh_packet_cb s_pcb; static nvh_params_cb s_qcb;
    s_pcb = pcb; s_qcb = qcb;
    g_stubs.packet_cb = [](void* u, const unsigned char* d, int l, unsigned long long ts, bool idr) { s_pcb(u, d, l, ts, idr ? 1 : 0); };
    g_stubs.params_cb = [](void* u, unsigned long long* br, float* fr) -> bool { uint64_t b = 0; float f = 0; int r = s_qcb ? s_qcb(u, &b, &f) : 0; *br = b; *fr = f; return r != 0; };

    auto* n = new Nvh();
    n->w = W; n->h = H; n->noise = noise; n->bits = Settings::Instance().m_use10bitEncoder ? 10 : 8;

    IDXGIFactory1* fac; CreateDXGIFactory1(__uuidof(IDXGIFactory1), (void**)&fac);
    int adapter = pickNvidiaAdapter(fac, n);
    fac->Release();
    if (adapter < 0) { seterr(err, errlen, "no NVIDIA adapter"); delete n; return nullptr; }
    n->render = std::make_shared<CD3DRender>();
    if (!n->render->Initialize((uint32_t)adapter)) { seterr(err, errlen, "CD3DRender init failed"); delete n; return nullptr; }
    if (g_gpuThreadPriority != 0) {
        // GPU scheduling priority of the encoder device (FFR pass + NVENC input copy), so a GPU-bound game does not queue ahead of it
        IDXGIDevice* dx = nullptr;
        if (SUCCEEDED(n->render->GetDevice()->QueryInterface(__uuidof(IDXGIDevice), (void**)&dx))) {
            n->gpuPriorityHr = (long)dx->SetGPUThreadPriority(g_gpuThreadPriority);
            dx->Release();
        }
        n->gpuPriority = g_gpuThreadPriority;
    }

    nvh_build_qp_map(W, H);
    n->enc = std::make_unique<VideoEncoderNVENC>(n->render, W, H);
    try { n->enc->Initialize(); } catch (Exception& e) { seterr(err, errlen, e.what()); delete n; return nullptr; }
    catch (std::exception& e) { seterr(err, errlen, e.what()); delete n; return nullptr; }
    return n;
}

double nvh_encode(void* hh, uint32_t idx, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto* n = (Nvh*)hh;
    if (!ensureTestPattern(n, err, errlen)) return -1;
    auto ctx = n->render->GetContext();
    if (!n->noiseTex.empty()) {
        ctx->CopyResource(n->tex, n->noiseTex[idx % n->noiseTex.size()]);
    } else {
        int off = (int)((idx * 7u) % Nvh::PAD);
        D3D11_BOX box{ (UINT)off, 0, 0, (UINT)(off + n->w), (UINT)n->h, 1 };
        ctx->CopySubresourceRegion(n->tex, 0, 0, 0, 0, n->base, 0, &box);
    }
    const uint32_t white = n->bits == 10 ? (1023u | (1023u << 10) | (1023u << 20) | (3u << 30)) : 0xffffffffu;
    const uint32_t black = n->bits == 10 ? (3u << 30) : 0xff000000u;
    for (int b = 0; b < 16; b++) {
        uint32_t c = ((idx >> b) & 1) ? white : black;
        for (int y = 0; y < 128; y++) for (int x = b * 128; x < (b + 1) * 128; x++) n->counter[(size_t)y * 2048 + x] = c;
    }
    D3D11_BOX cb{ 0, 0, 0, 2048, 128, 1 };
    ctx->UpdateSubresource(n->tex, 0, &cb, n->counter.data(), 2048 * 4, 0);
    double a = nowMs();
    try { n->enc->Transmit(n->tex, idx, ts_ns, force_idr != 0); }
    catch (Exception& e) { seterr(err, errlen, e.what()); return -1; }
    catch (std::exception& e) { seterr(err, errlen, e.what()); return -1; }
    return nowMs() - a;
}

int nvh_keepalive(void* hh, int on, int duty) {
    auto* n = (Nvh*)hh;
    if (!n->keepAlive) n->keepAlive = std::make_unique<KeepAlive>();
    if (on) n->keepAlive->start(duty); else n->keepAlive->stop();
    return 1;
}

void* nvh_keepalive_start(int duty) { auto* k = new KeepAlive(); k->start(duty); return k; }
void nvh_keepalive_stop(void* k) { delete (KeepAlive*)k; }

float nvh_last_ffr_gpu_ms(void* hh) { return ((Nvh*)hh)->lastFfrMs; }
// lab trace (perf-lab-201): 0 = the last generator Render's CPU ms, 1 = the last foveation + transmit's CPU ms
float nvh_last_split_ms(void* hh, int which) { auto* n = (Nvh*)hh; return !n ? 0.0f : which == 0 ? n->lastFgRenderMs : n->lastTransmitMs; }

double nvh_encode_green(void* hh, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto* n = (Nvh*)hh;
    if (!n->green) {
        D3D11_TEXTURE2D_DESC td{}; td.Width = n->w; td.Height = n->h; td.MipLevels = 1; td.ArraySize = 1;
        td.Format = n->bits == 10 ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM;
        td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT; td.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        auto dev = n->render->GetDevice();
        ID3D11RenderTargetView* rtv = nullptr;
        if (FAILED(dev->CreateTexture2D(&td, nullptr, &n->green)) || FAILED(dev->CreateRenderTargetView(n->green, nullptr, &rtv))) { seterr(err, errlen, "green texture"); return -1; }
        const float g[4] = { ((g_idleRgb >> 16) & 0xFF) / 255.f, ((g_idleRgb >> 8) & 0xFF) / 255.f, (g_idleRgb & 0xFF) / 255.f, 1.f };
        n->render->GetContext()->ClearRenderTargetView(rtv, g);
        rtv->Release();
    }
    double a = nowMs();
    try { n->enc->Transmit(n->green, frame_no, ts_ns, force_idr != 0); }
    catch (Exception& e) { seterr(err, errlen, e.what()); return -1; }
    catch (std::exception& e) { seterr(err, errlen, e.what()); return -1; }
    return nowMs() - a;
}

#ifdef AIRFRAMEXR_SIMRIG
// simrig (see simviewer.cpp): the viewer shares the encoder's D3D11 device and reads the shim's slots through it.
extern "C" void* nvh_sim_device(void* hh) { return ((Nvh*)hh)->render->GetDevice(); }
extern "C" void* nvh_sim_context(void* hh) { return ((Nvh*)hh)->render->GetContext(); }
extern "C" void* nvh_sim_slot(void* hh, void* i, uint32_t slot) {
    auto* n = (Nvh*)hh;
    if (!n || slot >= (uint32_t)airframexr_ipc::kSlots) return nullptr;
    (void)i;
    // the picture the encoder saw: the frame generation output when the last encode came from it (rotated or interpolated frame)
    if (n->fgLast && n->fg && n->fg->Output()) return n->fg->Output();
    return n->shared[slot];
}

#endif

ID3D11Texture2D* openSlot(Nvh* n, Ipc* ipc, uint32_t slot, char* err, int errlen) {
    if (slot >= (uint32_t)airframexr_ipc::kSlots) { seterr(err, errlen, "bad slot"); return nullptr; }
    // the handle the slot had when its frame was read (2.0.5: a new app's table must not give a frame of the app before it the new app's texture);
    // the table as it stands for a slot read before (the frame generator's history)
    uint64_t handle = ipc->takenHandle[slot] ? ipc->takenHandle[slot] : ipc->state->shim.slotHandle[slot];
    if (!handle) { seterr(err, errlen, "no shared handle"); return nullptr; }
    if (n->sharedHandle[slot] != handle || !n->shared[slot]) {
        if (n->shared[slot]) { n->shared[slot]->Release(); n->shared[slot] = nullptr; }
        HRESULT hr = n->render->GetDevice()->OpenSharedResource((HANDLE)(uintptr_t)handle, __uuidof(ID3D11Texture2D), (void**)&n->shared[slot]);
        if (FAILED(hr)) { char b[96]; snprintf(b, sizeof b, "OpenSharedResource failed 0x%08x", (unsigned)hr); seterr(err, errlen, b); return nullptr; }
        n->sharedHandle[slot] = handle;
        n->ffr[slot].reset();
    }
    return n->shared[slot];
}

// AIRFRAMEXR_ZEROCOPY (read once): the foveation pass draws straight into the encoder's input frame
static bool zeroCopyOn() {
    static const bool on = !(getenv("AIRFRAMEXR_ZEROCOPY") && strcmp(getenv("AIRFRAMEXR_ZEROCOPY"), "0") == 0);
    return on;
}

// the timestamp queries around what stands between a picture and NVENC (the foveation pass, the mask's fill): lastFfrMs
static void ensureFfrQueries(Nvh* n) {
    if (n->qDisjoint) return;
    D3D11_QUERY_DESC qd{ D3D11_QUERY_TIMESTAMP_DISJOINT, 0 }, qt{ D3D11_QUERY_TIMESTAMP, 0 };
    n->render->GetDevice()->CreateQuery(&qd, &n->qDisjoint); n->render->GetDevice()->CreateQuery(&qt, &n->qT0); n->render->GetDevice()->CreateQuery(&qt, &n->qT1);
}

double encodeWithFfr(Nvh* n, FFR* ffr, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto ctx = n->render->GetContext();
    ensureFfrQueries(n);
    double a = nowMs();
    try {
        ctx->Begin(n->qDisjoint); ctx->End(n->qT0);
        const bool zeroCopy = zeroCopyOn();
        if (zeroCopy && ffr->CanRenderDirect()) {
            // zero copy: the foveation pass renders straight into the encoder's next input frame; Transmit skips its copy
            const NvEncInputFrame* in = n->enc->GetNvEncoder()->GetNextInputFrame();
            ffr->RenderTo(reinterpret_cast<ID3D11Texture2D*>(in->inputPtr));
            maskFill(n, reinterpret_cast<ID3D11Texture2D*>(in->inputPtr));
            ctx->End(n->qT1); ctx->End(n->qDisjoint);
            g_nvh_prepared_input = (void*)in;
            struct Reset { ~Reset() { g_nvh_prepared_input = nullptr; } } reset;
            n->enc->Transmit(nullptr, frame_no, ts_ns, force_idr != 0);
        } else {
            ffr->Render();
            maskFill(n, ffr->GetOutputTexture());
            ctx->End(n->qT1); ctx->End(n->qDisjoint);
            // (No CPU wait here to measure queueing: waiting for this pass before Transmit makes its input copy queue behind other
            // GPU work a second time; measured +5.7 ms per frame under the harness's GPU keep-alive load.)
            n->enc->Transmit(ffr->GetOutputTexture(), frame_no, ts_ns, force_idr != 0);
        }
        // Transmit returns after the packet is out, so the queries are resolved
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT dj{}; UINT64 t0 = 0, t1 = 0;
        if (ctx->GetData(n->qDisjoint, &dj, sizeof(dj), 0) == S_OK && !dj.Disjoint && ctx->GetData(n->qT0, &t0, 8, 0) == S_OK && ctx->GetData(n->qT1, &t1, 8, 0) == S_OK)
            n->lastFfrMs = (float)((double)(t1 - t0) * 1000.0 / (double)dj.Frequency);
    }
    catch (Exception& e) { seterr(err, errlen, e.what()); return -1; }
    catch (std::exception& e) { seterr(err, errlen, e.what()); return -1; }
    n->lastTransmitMs = (float)(nowMs() - a);
    return nowMs() - a;
}

double nvh_encode_shared(void* hh, void* i, uint32_t slot, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto* n = (Nvh*)hh; auto* ipc = (Ipc*)i;
    if (!openSlot(n, ipc, slot, err, errlen)) return -1;
    // ALVR's own foveation pass (CompressAxisAligned) when negotiated; otherwise the slot goes to the encoder as is.
    // The pass renders into its own texture on this device, in order with the encoder's input copy.
    if (!n->ffr[slot]) {
        try { n->ffr[slot] = std::make_unique<FFR>(n->render->GetDevice()); n->ffr[slot]->Initialize(n->shared[slot]); }
        catch (Exception& e) { n->ffr[slot].reset(); seterr(err, errlen, e.what()); return -1; }
        catch (std::exception& e) { n->ffr[slot].reset(); seterr(err, errlen, e.what()); return -1; }
    }
    n->fgLast = false;
    return encodeWithFfr(n, n->ffr[slot].get(), frame_no, ts_ns, force_idr, err, errlen);
}

void nvh_release_shared(void* hh) {
    auto* n = (Nvh*)hh; if (!n) return;
    if (n->fg) n->fg->ResetHistory();
    n->fgLast = false;
    for (auto& f : n->ffr) f.reset();
    // 2.0.4: the mask fill's views too. With foveation off the pass clears the shared slot (or the generator's output) itself, and a view
    // kept each of those textures alive after the game had gone, until 16 had gathered or the encoder was destroyed ("mask_fill" only).
    for (auto& kv : n->fillRtv) kv.second->Release();
    n->fillRtv.clear();
    for (int k = 0; k < airframexr_ipc::kSlots; k++) { if (n->shared[k]) { n->shared[k]->Release(); n->shared[k] = nullptr; } n->sharedHandle[k] = 0; }
}

// Whether NVENC on the encoder's NVIDIA adapter encodes the codec (1 HEVC, 2 AV1; CodecTraits.h), on a throwaway session opened on that adapter
// (no encoder is built): 1 yes, 0 no, -1 unknown (no NVIDIA adapter, no NVENC). The host asks before it writes the codec into the session.
int nvh_codec_supported(int codec) {
    try {
        IDXGIFactory1* fac = nullptr;
        if (FAILED(CreateDXGIFactory1(__uuidof(IDXGIFactory1), (void**)&fac)) || !fac) return -1;
        Nvh probe;
        const int adapter = pickNvidiaAdapter(fac, &probe);
        fac->Release();
        if (adapter < 0) return -1;
        auto render = std::make_shared<CD3DRender>();
        if (!render->Initialize((uint32_t)adapter)) return -1;
        NvEncoderD3D11 session(render->GetDevice(), 256, 256, NV_ENC_BUFFER_FORMAT_ABGR, 0);
        return session.SupportsEncodeGUID(CodecTraitsOf(codec).guid) ? 1 : 0;
    } catch (...) {
        return -1;
    }
}

int nvh_encoder_engines(void* hh) { auto* n = (Nvh*)hh; return n && n->enc ? n->enc->GetEncoderEngineCount() : 0; }


int nvh_describe(void* hh, char* buf, int buflen) {
    auto* n = (Nvh*)hh; if (!n || !buf || buflen < 2) return 0;
    auto& S = Settings::Instance();
    int mn = 0, mx = 0; double mean = 0;
    if (!g_qpMap.empty()) { mn = 127; mx = -128; for (int8_t v : g_qpMap) { mn = std::min<int>(mn, v); mx = std::max<int>(mx, v); mean += v; } mean /= g_qpMap.size(); }
    std::string enc = n->enc ? n->enc->DescribeConfig() : "{}";
    char b[768];
    snprintf(b, sizeof b, "{\"gpu\":\"%s\",\"gpu_thread_priority\":{\"requested\":%d,\"hr\":%ld},\"idle_rgb\":\"%06x\",\"frame\":[%d,%d],\"foveated\":%d,\"qp_map\":{\"enabled\":%d,\"center_delta\":%d,\"edge_delta\":%d,\"transition\":%.2f,\"ctbs\":%zu,\"min\":%d,\"max\":%d,\"mean\":%.2f,\"mask_band\":%.3f,\"mask_hidden\":%d,\"mask_top\":%d},\"nvenc\":",
             n->gpuName.c_str(), n->gpuPriority, n->gpuPriorityHr, (unsigned)g_idleRgb, n->w, n->h, S.m_enableFoveatedEncoding ? 1 : 0, S.m_qpMapEnabled ? 1 : 0, S.m_qpMapCenterDelta, S.m_qpMapEdgeDelta, S.m_qpMapTransition, g_qpMap.size(), mn, mx, mean, g_maskBand, g_maskHidden, g_maskTop);
    std::string out = std::string(b) + enc + "}";
    if ((int)out.size() >= buflen) return 0;
    memcpy(buf, out.c_str(), out.size() + 1); return (int)out.size();
}

void nvh_destroy(void* hh) {
    auto* n = (Nvh*)hh;
    if (!n) return;
    n->fgFfr.reset(); n->fg.reset();
    for (auto& kv : n->fillRtv) kv.second->Release();
    n->fillRtv.clear();
    if (n->ctx1) { n->ctx1->Release(); n->ctx1 = nullptr; }
    for (auto& f : n->ffr) f.reset();
    for (auto& t : n->shared) if (t) { t->Release(); t = nullptr; }
    for (auto* q : n->markers) if (q) q->Release();
    n->markers.clear(); n->markersFree.clear();
    if (n->green) n->green->Release();
    if (n->qDisjoint) n->qDisjoint->Release();
    if (n->qT0) n->qT0->Release();
    if (n->qT1) n->qT1->Release();
    nvh_keepalive(hh, 0, 0);
    if (n->enc) n->enc->Shutdown();
    if (n->tex) n->tex->Release();
    if (n->base) n->base->Release();
    for (auto* t : n->noiseTex) t->Release();
    delete n;
    // the callbacks and their context are the host's (tools/host/src/encoder.rs LiveBox, freed after this call): nothing may reach them past here
    // (2.0.5, audit 2026-12-17 T2; one encoder per process, the quality bench sets its own)
    g_stubs.packet_cb = nullptr; g_stubs.params_cb = nullptr; g_stubs.user = nullptr;
}
