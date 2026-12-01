#define NOMINMAX
#include "nvh.h"
#include "VideoEncoderNVENC.h"
#include "alvr_server/Settings.h"
#include "ALVR-common/exception.h"
#include "shim.h"
#include "ipc_win.h"
#include "FFR.h"
#include "framegen.h"
#include <d3d11_1.h>
#include <dxgi.h>
#include <dxgi1_4.h>
#define PSAPI_VERSION 2   // GetProcessMemoryInfo from kernel32 (K32...), no extra import library
#include <psapi.h>
#include <algorithm>
#include <cmath>
#include <functional>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <map>
#include <string>
#include <vector>
#include <atomic>
#include <mutex>
#include <thread>

static double nowMs() { using namespace std::chrono; return duration<double, std::milli>(steady_clock::now().time_since_epoch()).count(); }

// GPU keep-alive: a second D3D11 device clears/copies 4K textures about `duty` percent of the time
struct KeepAlive {
    std::atomic<bool> keep{false};
    std::thread th;
    void start(int duty) {
        if (keep) return;
        keep = true;
        duty = std::max(5, std::min(95, duty));
        th = std::thread([this, duty]() {
            IDXGIFactory1* fac; CreateDXGIFactory1(__uuidof(IDXGIFactory1), (void**)&fac);
            IDXGIAdapter1* ad = nullptr; IDXGIAdapter1* pick = nullptr;
            for (UINT i = 0; fac->EnumAdapters1(i, &ad) == S_OK; i++) { DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d); if (d.VendorId == 0x10DE && !pick) pick = ad; else ad->Release(); }
            fac->Release();
            if (!pick) return;
            ID3D11Device* dev = nullptr; ID3D11DeviceContext* ctx = nullptr;
            if (FAILED(D3D11CreateDevice(pick, D3D_DRIVER_TYPE_UNKNOWN, 0, 0, nullptr, 0, D3D11_SDK_VERSION, &dev, nullptr, &ctx))) { pick->Release(); return; }
            D3D11_TEXTURE2D_DESC td{}; td.Width = 4096; td.Height = 4096; td.MipLevels = 1; td.ArraySize = 1; td.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
            td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT; td.BindFlags = D3D11_BIND_RENDER_TARGET;
            ID3D11Texture2D *a = nullptr, *b = nullptr; ID3D11RenderTargetView* rtv = nullptr; ID3D11Query* q = nullptr;
            dev->CreateTexture2D(&td, nullptr, &a); dev->CreateTexture2D(&td, nullptr, &b);
            if (a) dev->CreateRenderTargetView(a, nullptr, &rtv);
            D3D11_QUERY_DESC qd{ D3D11_QUERY_EVENT, 0 }; dev->CreateQuery(&qd, &q);
            float c = 0;
            while (keep && rtv && q) {
                double t0 = nowMs();
                for (int i = 0; i < 48; i++) { c += 0.01f; float col[4] = { c - (int)c, 0.5f, 0.25f, 1 }; ctx->ClearRenderTargetView(rtv, col); ctx->CopyResource(b, a); }
                ctx->End(q); ctx->Flush();
                BOOL done = FALSE; while (!done && keep) { if (ctx->GetData(q, &done, sizeof(done), 0) != S_OK) Sleep(0); }
                double busy = nowMs() - t0;
                double idle = busy * (100 - duty) / duty;
                if (idle > 0.5) std::this_thread::sleep_for(std::chrono::microseconds((long long)(idle * 1000)));
            }
            if (rtv) rtv->Release(); if (a) a->Release(); if (b) b->Release(); if (q) q->Release();
            ctx->Release(); dev->Release(); pick->Release();
        });
    }
    void stop() { keep = false; if (th.joinable()) th.join(); }
    ~KeepAlive() { stop(); }
};

bool nvml_chosen_ids(unsigned* dev, unsigned* sub);   // defined with the NVML code below
// The NVIDIA adapter the encoder runs on: the one NVML chose (matched by PCI device and subsystem id), else AIRFRAMEXR_GPU, else the one with
// the most dedicated memory. (The first NVIDIA adapter DXGI lists is not necessarily the right one on a PC with two.)
static int pickNvidiaAdapter(IDXGIFactory1* fac, struct Nvh* n);
struct Nvh {
    std::shared_ptr<CD3DRender> render;
    std::unique_ptr<VideoEncoderNVENC> enc;
    ID3D11Texture2D* tex = nullptr;   // encoder source, WxH
    ID3D11Texture2D* base = nullptr;  // (W+PAD)xH scrolling pattern, uploaded once
    int w = 0, h = 0, bits = 8;
    static const int PAD = 512;
    std::vector<uint32_t> counter;    // 2048x128 stamped region
    LUID luid{};
    ID3D11Texture2D* green = nullptr;
    ID3D11Query* qDisjoint = nullptr; ID3D11Query* qT0 = nullptr; ID3D11Query* qT1 = nullptr;
    float lastFfrMs = 0;
    float lastFfrWaitMs = 0;          // CPU time from queuing the foveation pass to its GPU completion (queueing behind the game)
    ID3D11Query* qDone = nullptr;
    std::unique_ptr<FFR> ffr[airframexr_ipc::kSlots];   // foveated compression of the shim slot (output = encoder input)
    std::string gpuName;
    ID3D11Texture2D* shared[airframexr_ipc::kSlots] = {};   // opened shim slots (by slot index)
    uint64_t sharedHandle[airframexr_ipc::kSlots] = {};
    std::unique_ptr<KeepAlive> keepAlive;
    int gpuPriority = 0; long gpuPriorityHr = 0;   // IDXGIDevice::SetGPUThreadPriority on the encoder device (0 = not set)
    std::vector<ID3D11Texture2D*> noiseTex;          // noise == 2: independent random frames (nothing for motion search to reuse)
    // frame generation (framegen.h): the flow + synthesis module, a foveation pass bound to its output texture, and whether the last encode came from it
    std::unique_ptr<FrameGen> fg;
    std::unique_ptr<FFR> fgFfr;
    ID3D11Texture2D* fgFfrTex = nullptr;
    int fgMaskSerial = -1;   // the g_maskSerial the generator's mask was taken at
    bool fgLast = false;
    // the mask's flat fill (nvh_set_mask, "mask_fill"): render-target views of the encoder inputs it clears, by texture
    ID3D11DeviceContext1* ctx1 = nullptr;
    std::map<ID3D11Texture2D*, ID3D11RenderTargetView*> fillRtv;
    bool fillBroken = false;
};

// host options that are not ALVR settings
static uint32_t g_idleRgb = 0x107C10;   // solid frame sent while no OpenXR app runs (8-bit coded values)
static int g_gpuThreadPriority = 0;     // -7..7, 0 = leave the default
static int g_noiseBlock = 16;           // noise == 2: side of the random blocks (the floor: what is left at the coarsest quantizer)
static int g_noiseAmp = 48;             // noise == 2: per-pixel noise on top, in 10-bit levels (the ceiling: kept at fine quantizers)
// the mask (docs/PLAN_1_4_FOUNDATION.md F1/F2): per eye the visible outline, a convex polygon in the eye's own unfoveated uv (u = 0 at the
// eye's outer edge, 1 at its inner edge; v = 0 at the top), set by the host before the encoder is created; empty = no mask
static std::vector<float> g_maskUv[2];
static std::mutex g_maskMu;                 // nvh_set_mask against the generator's copy (nvh_fg_encode, the encoder thread)
static std::atomic<int> g_maskSerial{0};    // bumped by every nvh_set_mask: the generator takes the mask again
static std::atomic<bool> g_maskFill{false};   // F2 lab switch: the blocks at the highest QP cleared to black before NVENC (live: host stdin mask_fill)
// the band past the outline over which a hidden block's QP climbs from its own ramp value to the highest (fraction of the eye's source
// width; 0 = every hidden block at the highest, 1.4.1's cliff). Frame generation draws the same band (FrameGen::SetMask margin). Set by the host.
static float g_maskBand = 0.f;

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

static void seterr(char* err, int n, const char* s) { if (err && n > 0) { strncpy(err, s, n - 1); err[n - 1] = 0; } }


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
    g_qpW = W; g_qpH = H; g_qpCols = (W + 31) / 32; g_qpRows = (H + 31) / 32;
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
                float px = std::min((i + 0.5f) * 32.f, (float)W - 0.5f), py = std::min((j + 0.5f) * 32.f, (float)H - 0.5f);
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
                    float x0 = i * 32.f, x1 = std::min((i + 1) * 32.f, (float)W), y0 = j * 32.f, y1 = std::min((j + 1) * 32.f, (float)H);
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
                        if (bandPx > 0 && sep < bandPx) v = (int)lroundf((float)v + (51.f - (float)v) * sep / bandPx);
                        else v = 51;
                        top = v >= 51;
                        if (top) g_maskTop++;
                    }
                }
                g_qpMap[(size_t)j * g_qpCols + i] = (int8_t)std::max(-51, std::min(51, v));
            }
            if (top && runStart < 0) runStart = i;
            if (!top && runStart >= 0) {
                g_maskRects.push_back(D3D11_RECT{ runStart * 32, j * 32, std::min(i * 32, W), std::min((j + 1) * 32, H) });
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

void* nvh_create(int W, int H, int noise, nvh_packet_cb pcb, nvh_params_cb qcb, void* user, char* err, int errlen) {
    g_shim.packet_cb = (decltype(g_shim.packet_cb))nullptr;
    g_shim.user = user;
    static nvh_packet_cb s_pcb; static nvh_params_cb s_qcb;
    s_pcb = pcb; s_qcb = qcb;
    g_shim.packet_cb = [](void* u, const unsigned char* d, int l, unsigned long long ts, bool idr) { s_pcb(u, d, l, ts, idr ? 1 : 0); };
    g_shim.params_cb = [](void* u, unsigned long long* br, float* fr) -> bool { uint64_t b = 0; float f = 0; int r = s_qcb ? s_qcb(u, &b, &f) : 0; *br = b; *fr = f; return r != 0; };

    auto* n = new Nvh();
    n->w = W; n->h = H; n->bits = Settings::Instance().m_use10bitEncoder ? 10 : 8;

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

    DXGI_FORMAT fmt = n->bits == 10 ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM;
    auto dev = n->render->GetDevice();
    D3D11_TEXTURE2D_DESC td{}; td.Width = W; td.Height = H; td.MipLevels = 1; td.ArraySize = 1; td.Format = fmt; td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET;
    if (FAILED(dev->CreateTexture2D(&td, nullptr, &n->tex))) { seterr(err, errlen, "CreateTexture2D(tex) failed"); delete n; return nullptr; }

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
    if (FAILED(dev->CreateTexture2D(&td, &sd, &n->base))) { seterr(err, errlen, "CreateTexture2D(base) failed"); delete n; return nullptr; }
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
            if (FAILED(dev->CreateTexture2D(&td, &nd, &t))) { seterr(err, errlen, "CreateTexture2D(noise) failed"); delete n; return nullptr; }
            n->noiseTex.push_back(t);
        }
    }

    nvh_build_qp_map(W, H);
    n->enc = std::make_unique<VideoEncoderNVENC>(n->render, W, H);
    try { n->enc->Initialize(); } catch (Exception& e) { seterr(err, errlen, e.what()); delete n; return nullptr; }
    catch (std::exception& e) { seterr(err, errlen, e.what()); delete n; return nullptr; }
    return n;
}

double nvh_encode(void* hh, uint32_t idx, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto* n = (Nvh*)hh;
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

// ---------------------------------------------------------------------------------------------------------
using airframexr_ipc::Ipc;

void* nvh_ipc_open(void) {
    auto* ipc = new Ipc();
    if (!airframexr_ipc::OpenIpc(*ipc)) { delete ipc; return nullptr; }
    return ipc;
}

void nvh_ipc_config(void* i, void* hh, double rate, int ew, int eh, const float* fov8, const float* off6, int bits, float encoding_gamma, const float* fov_scale4, float render_quality) {
    auto* ipc = (Ipc*)i; auto* n = (Nvh*)hh;
    auto& h = ipc->state->host;
    h.displayRateHz = rate; h.eyeWidth = ew; h.eyeHeight = eh; h.encodeBits = bits; h.encodingGamma = encoding_gamma;
    for (int e = 0; e < 2; e++) {
        for (int k = 0; k < 4; k++) h.eyeFovTan[e][k] = fov8[e * 4 + k];
        for (int k = 0; k < 3; k++) h.eyeOffset[e][k] = off6[e * 3 + k];
    }
    for (int k = 0; k < 4; k++) h.fovScale[k] = fov_scale4 && fov_scale4[k] > 0.f ? fov_scale4[k] : 1.f;   // the game's field of view (outer, inner, upper, lower)
    h.renderQuality = render_quality >= 0.f && render_quality <= 1.f ? render_quality : 0.f;   // where the game's render size sits between the floor and the stream's eye size
    if (n) { h.adapterLuidLow = n->luid.LowPart; h.adapterLuidHigh = n->luid.HighPart; }
    MemoryBarrier();
    h.configSeq++;
}

void nvh_ipc_set_connected(void* i, int c) { ((Ipc*)i)->state->host.clientConnected = c ? 1 : 0; }

void nvh_ipc_publish_head(void* i, uint64_t ts, const float* q, const float* p, const float* lv, const float* av) {
    auto& h = ((Ipc*)i)->state->host;
    h.headSeq++; MemoryBarrier();                      // odd: writing
    if (h.headClientTsNs != 0) {                       // push the previous latest into the history
        for (int k = airframexr_ipc::kHeadHist - 1; k > 0; k--) h.headHist[k] = h.headHist[k - 1];
        auto& o = h.headHist[0];
        o.clientTsNs = h.headClientTsNs; o.hostTimeS = h.headHostTimeS; o.head = h.head;
        memcpy(o.linVel, h.headLinVel, 12); memcpy(o.angVel, h.headAngVel, 12);
    }
    h.headClientTsNs = ts; h.headHostTimeS = airframexr_ipc::QpcSeconds();
    memcpy(h.head.orientation, q, 16); memcpy(h.head.position, p, 12); memcpy(h.headLinVel, lv, 12); memcpy(h.headAngVel, av, 12);
    MemoryBarrier(); h.headSeq++;                      // even: stable
}

void nvh_ipc_publish_hand(void* i, int side, int valid, const float* q, const float* p, const float* lv, const float* av) {
    auto& h = ((Ipc*)i)->state->host;
    h.headSeq++; MemoryBarrier();                      // same seqlock as the head: the shim never sees a torn hand pose
    if (valid) { memcpy(h.hand[side].orientation, q, 16); memcpy(h.hand[side].position, p, 12); memcpy(h.handLinVel[side], lv, 12); memcpy(h.handAngVel[side], av, 12); }
    h.handValid[side] = valid ? 1 : 0;
    MemoryBarrier(); h.headSeq++;
}

void nvh_ipc_vsync(void* i, double interval_s) {
    auto* ipc = (Ipc*)i;
    ipc->state->host.vsyncIntervalS = interval_s;
    ipc->state->host.nextVsyncTimeS = airframexr_ipc::QpcSeconds();
    ipc->state->host.hostAlive++;
    SetEvent(ipc->vsync);
}

void nvh_ipc_publish_input(void* i, int side, uint32_t clicks, uint32_t touches, float trig, float sq, float sx, float sy) {
    auto& in = ((Ipc*)i)->state->host.handInput[side];
    in.clicks = clicks; in.touches = touches; in.trigger = trig; in.squeeze = sq; in.stickX = sx; in.stickY = sy;
}

void nvh_ipc_poll_haptic(void* i, int side, uint32_t* seq, float* freq, float* amp) {
    const auto& h = ((Ipc*)i)->state->shim.haptic[side];
    *seq = h.seq; MemoryBarrier(); *freq = h.frequency; *amp = h.amplitude;
}

double nvh_qpc_seconds(void) { return airframexr_ipc::QpcSeconds(); }
float nvh_ipc_last_compose_ms(void* i) { return ((Ipc*)i)->state->shim.lastComposeMs; }
float nvh_last_ffr_gpu_ms(void* hh) { return ((Nvh*)hh)->lastFfrMs; }
float nvh_last_ffr_wait_ms(void* hh) { return ((Nvh*)hh)->lastFfrWaitMs; }

int nvh_ipc_wait_frame(void* i, int timeout_ms, uint64_t* counter, uint32_t* slot, uint64_t* ts, double* submit, float* render_q8, int* has_projection, double* display_s, double* release_s) {
    auto* ipc = (Ipc*)i;
    static uint64_t last = 0;
    auto& s = ipc->state->shim;
    auto now = [&] { return *(volatile uint64_t*)&s.frameCounter; };
    // A new app's shim resets the counter to 0 when it creates its ring; until its first frame the other fields still describe
    // the previous app's last frame (slot, timestamp), so 0 means "nothing yet", and the next app's frames count from 1 again.
    if (now() == 0) last = 0;
    if (now() == last || now() == 0) {
        if (WaitForSingleObject(ipc->frame, timeout_ms < 0 ? 0 : timeout_ms) != WAIT_OBJECT_0 && (now() == last || now() == 0)) return 0;
    }
    MemoryBarrier();
    if (now() == last || now() == 0) return 0;
    // seqlock: the shim may start publishing the next frame while we read; all fields must belong to one frame
    for (;;) {
        uint32_t q1 = *(volatile uint32_t*)&s.frameSeq;
        if (q1 & 1) { YieldProcessor(); continue; }
        MemoryBarrier();
        *counter = s.frameCounter; *slot = s.frameSlot; *ts = s.frameClientTsNs; *submit = s.frameSubmitTimeS;
        if (display_s) *display_s = s.frameDisplayTimeS;
        if (release_s) *release_s = s.frameReleaseTimeS;
        if (render_q8) memcpy(render_q8, s.frameRenderQuat, sizeof(float) * 8);
        if (has_projection) *has_projection = (int)s.frameHasProjection;
        MemoryBarrier();
        if (*(volatile uint32_t*)&s.frameSeq == q1) break;
    }
    if (*counter == 0) return 0;
    last = *counter;
    return 1;
}

uint32_t nvh_ipc_vr_guard(void* i) { return ((Ipc*)i)->state->shim.vrGuard; }

int nvh_ipc_shim_alive(void* i) {
    auto& s = ((Ipc*)i)->state->shim;
    static uint32_t lastBeat = 0; static double lastChange = 0;
    const double now = airframexr_ipc::QpcSeconds();
    if (s.shimHeartbeat != lastBeat) { lastBeat = s.shimHeartbeat; lastChange = now; }
    return (s.shimAlive && now - lastChange < 0.5) ? 1 : 0;
}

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

static double encodeWithFfr(Nvh* n, FFR* ffr, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen);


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

// Opens (once) the shim's shared slot on the encoder device. Returns the texture, nullptr with err on failure.
static ID3D11Texture2D* openSlot(Nvh* n, Ipc* ipc, uint32_t slot, char* err, int errlen) {
    if (slot >= (uint32_t)airframexr_ipc::kSlots) { seterr(err, errlen, "bad slot"); return nullptr; }
    uint64_t handle = ipc->state->shim.slotHandle[slot];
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

// The foveation pass (bound to its source texture) + NVENC. Returns the encode time in ms (<0 on error).
static double encodeWithFfr(Nvh* n, FFR* ffr, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto ctx = n->render->GetContext();
    if (!n->qDisjoint) {
        D3D11_QUERY_DESC qd{ D3D11_QUERY_TIMESTAMP_DISJOINT, 0 }, qt{ D3D11_QUERY_TIMESTAMP, 0 }, qe{ D3D11_QUERY_EVENT, 0 };
        n->render->GetDevice()->CreateQuery(&qd, &n->qDisjoint); n->render->GetDevice()->CreateQuery(&qt, &n->qT0); n->render->GetDevice()->CreateQuery(&qt, &n->qT1);
        n->render->GetDevice()->CreateQuery(&qe, &n->qDone);
    }
    double a = nowMs();
    try {
        ctx->Begin(n->qDisjoint); ctx->End(n->qT0);
        static const bool zeroCopy = !(getenv("AIRFRAMEXR_ZEROCOPY") && strcmp(getenv("AIRFRAMEXR_ZEROCOPY"), "0") == 0);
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

// ---- frame generation (framegen.cpp) -------------------------------------------------------------------------------------------
int nvh_fg_enable(void* hh, int on, double flow_scale, int perf_level, int grid, int synth, double neural_scale, char* err, int errlen) {
    auto* n = (Nvh*)hh; if (!n) return 0;
    n->fgFfr.reset(); n->fgFfrTex = nullptr; n->fg.reset(); n->fgLast = false; n->fgMaskSerial = -1;
    if (!on) return 1;
    auto fg = std::make_unique<FrameGen>(n->render->GetDevice(), n->render->GetContext());
    FrameGenConfig c;
    c.flowScale = (float)flow_scale; c.perfLevel = perf_level; c.grid = grid;
    if (synth == 4) c.neural = 1;   // neural (the default): the edge synthesis's output pass composing from RIFE 4.4's fields
    // the network's input scale computed by the launcher's session compile (video.frame_gen_neural_scale, docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8); <= 0 = framegen.h's
    // 0.5. The lab's env AIRFRAMEXR_FG_NEURAL_SCALE still overrides it (FrameGen::Init)
    if (neural_scale > 0) c.neuralScale = (float)neural_scale;
    // edge synthesis tuning (lab knobs, env only)
    if (const char* v = getenv("AIRFRAMEXR_FG_MOTION_LIMIT")) c.motionLimit = (float)atof(v);
    if (const char* v = getenv("AIRFRAMEXR_FG_COST_SCALE")) c.costScale = (float)atof(v);
    if (const char* v = getenv("AIRFRAMEXR_FG_PHOTO_SCALE")) c.photoScale = (float)atof(v);
    if (const char* v = getenv("AIRFRAMEXR_FG_CAM_TURN")) c.camTurn = atoi(v) != 0;   // on by default (framegen.h camTurn); 0 = the generation of 1.4.0 and earlier
    // the frame the shim composes: 2 x eye width by eye height (the encoder's own size may be the foveated one)
    const auto& S = Settings::Instance();
    if (!fg->Init((int)S.m_renderWidth, (int)S.m_renderHeight, c, err, errlen)) return 0;
    n->fg = std::move(fg);
    return 1;
}

int nvh_fg_ingest(void* hh, void* i, uint32_t slot, const float* q_render8, double frame_s, char* err, int errlen) {
    auto* n = (Nvh*)hh; auto* ipc = (Ipc*)i;
    if (!n || !n->fg) { seterr(err, errlen, "frame generation off"); return -1; }
    ID3D11Texture2D* src = openSlot(n, ipc, slot, err, errlen);
    if (!src) return -1;
    return n->fg->Ingest(src, q_render8, &ipc->state->host.eyeFovTan[0][0], err, errlen, frame_s);
}

double nvh_fg_encode(void* hh, void* i, int mode, double t, int age, const float* q_out4, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen) {
    auto* n = (Nvh*)hh; auto* ipc = (Ipc*)i;
    if (!n || !n->fg) { seterr(err, errlen, "frame generation off"); return -1; }
    const double a = nowMs();
    if (n->fgMaskSerial != g_maskSerial.load()) {
        // the mask of the profile in force: the output pass generates only what the lens shows. AIRFRAMEXR_FG_MASK=0: the whole eye (lab A/B)
        std::lock_guard<std::mutex> lk(g_maskMu);
        n->fgMaskSerial = g_maskSerial.load();
        const char* sw = getenv("AIRFRAMEXR_FG_MASK");
        const bool off = sw && atoi(sw) == 0;
        // the band past the outline is generated too: its blocks carry the picture at a QP below the highest (nvh_build_qp_map)
        for (int e = 0; e < 2; e++) n->fg->SetMask(e, off ? nullptr : g_maskUv[e].data(), off ? 0 : (int)g_maskUv[e].size() / 2, g_maskBand);
    }
    ID3D11Texture2D* tex = n->fg->Render(mode, (float)t, age, q_out4, &ipc->state->host.eyeFovTan[0][0], err, errlen);
    if (!tex) { n->fg->stats.renderErrors++; return -1; }
    if (!n->fgFfr || n->fgFfrTex != tex) {
        try { n->fgFfr = std::make_unique<FFR>(n->render->GetDevice()); n->fgFfr->Initialize(tex); n->fgFfrTex = tex; }
        catch (Exception& e) { n->fgFfr.reset(); n->fgFfrTex = nullptr; seterr(err, errlen, e.what()); return -1; }
        catch (std::exception& e) { n->fgFfr.reset(); n->fgFfrTex = nullptr; seterr(err, errlen, e.what()); return -1; }
    }
    n->fgLast = true;
    const double ms = encodeWithFfr(n, n->fgFfr.get(), frame_no, ts_ns, force_idr, err, errlen);
    n->fg->CollectTimings();
    return ms < 0 ? ms : nowMs() - a;
}

int nvh_fg_has_pair(void* hh) { auto* n = (Nvh*)hh; return n && n->fg && n->fg->HasPair() ? 1 : 0; }
int nvh_fg_has_frame(void* hh) { auto* n = (Nvh*)hh; return n && n->fg && n->fg->HasFrame() ? 1 : 0; }
void nvh_fg_reset(void* hh) { auto* n = (Nvh*)hh; if (n && n->fg) n->fg->ResetHistory(); if (n) n->fgLast = false; }

int nvh_fg_stats(void* hh, char* buf, int len) {
    auto* n = (Nvh*)hh;
    if (!n || !n->fg) { snprintf(buf, len, "{\"on\":0}"); return 0; }
    const auto& s = n->fg->stats;
    char info[200]; int k = 0;
    for (const char* c = s.nvofInfo; *c && k < 190; c++) { if (*c == '"' || *c == '\\') info[k++] = ' '; else info[k++] = *c; }
    info[k] = 0;
    char ninfo[200]; k = 0;
    for (const char* c = s.neuralInfo; *c && k < 190; c++) { if (*c == '"' || *c == '\\' || (unsigned char)*c < 32) ninfo[k++] = ' '; else ninfo[k++] = *c; }
    ninfo[k] = 0;
    return snprintf(buf, len, "{\"on\":1,\"ready\":%d,\"info\":\"%s\",\"ingests\":%llu,\"pairs\":%llu,\"synths\":%llu,\"reals\":%llu,\"copies\":%llu,\"flow_errors\":%llu,\"render_errors\":%llu,"
                    "\"flow_ms\":%.2f,\"flow_ms_avg\":%.2f,\"synth_ms\":%.2f,\"synth_ms_avg\":%.2f,\"flow_size\":[%d,%d],\"blocks\":[%d,%d],\"mask_pts\":[%d,%d],\"mask_visible\":[%.3f,%.3f],"
                    "\"cam_turn\":{\"on\":%d,\"last_deg\":%.3f,\"pred_deg\":%.3f,\"agree\":%.2f,\"blocks\":%d,\"cpu_ms\":%.2f,\"measured\":%llu,\"doubtful\":%llu,\"not_ready\":%llu,\"late\":%llu,\"corrections\":%llu,\"waits\":%llu,\"wait_ms_avg\":%.2f,\"wait_ms_max\":%.2f},"
                    "\"neural\":{\"on\":%d,\"size\":[%d,%d],\"runs\":%llu,\"outputs\":%llu,\"failures\":%llu,\"ms\":%.2f,\"ms_avg\":%.2f,\"cpu_ms\":%.2f,\"info\":\"%s\"}}",
                    s.nvofReady ? 1 : 0, info, (unsigned long long)s.ingests, (unsigned long long)s.pairs, (unsigned long long)s.synths, (unsigned long long)s.reals, (unsigned long long)s.copies,
                    (unsigned long long)s.flowErrors, (unsigned long long)s.renderErrors, s.lastFlowMs, s.flowN ? s.flowMsSum / s.flowN : 0.0, s.lastSynthMs,
                    s.synthN ? s.synthMsSum / s.synthN : 0.0, s.flowW, s.flowH, s.blocksW, s.blocksH, s.maskPts[0], s.maskPts[1], s.maskVisible[0], s.maskVisible[1],
                    strstr(s.nvofInfo, "camera turn") ? 1 : 0, s.camTurnDeg, s.camTurnPredDeg, s.camTurnAgree, s.camTurnBlocks, s.camTurnCpuMs,
                    (unsigned long long)s.camTurnMeasured, (unsigned long long)s.camTurnDoubtful, (unsigned long long)s.camTurnNotReady, (unsigned long long)s.camTurnLate,
                    (unsigned long long)s.camTurnCorrections, (unsigned long long)s.camTurnWaits, s.camTurnWaits ? s.camTurnWaitMsSum / s.camTurnWaits : 0.0, s.camTurnWaitMsMax,
                    s.neuralOn ? 1 : 0, s.neuralW, s.neuralH, (unsigned long long)s.neuralRuns, (unsigned long long)s.neuralOutputs, (unsigned long long)s.neuralFailures,
                    s.neuralMs, s.neuralMsAvg, s.neuralCpuMs, ninfo);
}

void nvh_ipc_set_app_min_period(void* i, uint32_t us) { ((Ipc*)i)->state->host.appMinPeriodUs = us; }
void nvh_ipc_set_drop_duplicates(void* i, uint32_t on) { ((Ipc*)i)->state->host.dropDuplicateFrames = on; }
void nvh_ipc_set_lab_identity(void* i, uint32_t arm) { ((Ipc*)i)->state->host.labIdentity = arm; }   // the frame-identity lab arm (ipc.h)

void nvh_ipc_set_user(void* i, float user_gamma, int debug_on, const wchar_t* debug_dir) {
    auto& h = ((Ipc*)i)->state->host;
    h.userGamma = user_gamma;
    wcsncpy_s(h.debugDir, debug_dir ? debug_dir : L"", _TRUNCATE);
    MemoryBarrier();
    h.debugOn = debug_on ? 1 : 0;
}

void nvh_ipc_set_color(void* i, float brightness, float contrast, float saturation, float sharpening) {
    auto& h = ((Ipc*)i)->state->host;
    h.colorBrightness = brightness; h.colorContrast = contrast; h.colorSaturation = saturation; h.colorSharpening = sharpening;
}

void nvh_ipc_set_log_level(void* i, uint32_t level) { ((Ipc*)i)->state->host.logLevel = level; }

int nvh_ipc_log_pop(void* i, uint32_t* level, uint32_t* pid, char* stamp, char* comp, char* text) {
    auto& r = ((Ipc*)i)->state->log;
    const uint32_t d = r.deq.load(std::memory_order_relaxed), e = r.enq.load(std::memory_order_acquire);
    if (d == e) return 0;
    const auto& s = r.slot[d % airframexr_ipc::kLogSlots];
    *level = s.level; *pid = s.pid;
    memcpy(stamp, s.stamp, sizeof s.stamp); stamp[sizeof s.stamp - 1] = 0;
    memcpy(comp, s.comp, sizeof s.comp); comp[sizeof s.comp - 1] = 0;
    memcpy(text, s.text, sizeof s.text); text[sizeof s.text - 1] = 0;
    r.deq.store(d + 1, std::memory_order_release);
    return 1;
}

uint32_t nvh_ipc_log_dropped(void* i) { return ((Ipc*)i)->state->log.dropped.load(); }

int nvh_ipc_app_exe(void* i, char* buf, int len) {
    wchar_t w[128];
    memcpy(w, ((Ipc*)i)->state->shim.appExe, sizeof w);
    w[127] = 0;
    return WideCharToMultiByte(CP_UTF8, 0, w, -1, buf, len, nullptr, nullptr);
}

void nvh_release_shared(void* hh) {
    auto* n = (Nvh*)hh; if (!n) return;
    if (n->fg) n->fg->ResetHistory();
    n->fgLast = false;
    for (auto& f : n->ffr) f.reset();
    for (int k = 0; k < airframexr_ipc::kSlots; k++) { if (n->shared[k]) { n->shared[k]->Release(); n->shared[k] = nullptr; } n->sharedHandle[k] = 0; }
}

void nvh_ipc_shim_recommended(void* i, int* w, int* h) {
    const auto& s = ((Ipc*)i)->state->shim;
    *w = s.recommendedW; *h = s.recommendedH;
}

void nvh_ipc_shim_stats(void* i, uint32_t* submit_mode, uint32_t* ts_matched, uint32_t* ts_fallback) {
    const auto& s = ((Ipc*)i)->state->shim;
    *submit_mode = s.submitMode; *ts_matched = s.tsMatched; *ts_fallback = s.tsFallback;
}

void nvh_ipc_slot_busy(void* i, uint32_t slot, int busy) {
    if (slot >= (uint32_t)airframexr_ipc::kSlots) return;
    auto* mask = (volatile LONG*)&((Ipc*)i)->state->host.slotBusyMask;
    if (busy) InterlockedOr(mask, (LONG)(1u << slot)); else InterlockedAnd(mask, (LONG)~(1u << slot));
}

void nvh_ipc_set_pacing(void* i, float boundary_offset_ms, float running_start_ms) {
    auto& h = ((Ipc*)i)->state->host;
    h.boundaryOffsetMs = boundary_offset_ms; MemoryBarrier(); h.runningStartMs = running_start_ms;
}

void nvh_ipc_set_head_policy(void* i, float wait_ms, float predict) {
    auto& h = ((Ipc*)i)->state->host;
    h.headWaitMs = wait_ms; MemoryBarrier(); h.predictMissingHead = predict;
}
void nvh_ipc_set_eye_height(void* i, float eye_height_m) {
    ((Ipc*)i)->state->host.eyeHeightM = eye_height_m;
}

void nvh_ipc_set_hand_offset(void* i, int side, const float* q, const float* p) {
    if (side < 0 || side > 1) return;
    auto& h = ((Ipc*)i)->state->host;
    memcpy(h.handOffsetPos[side], p, 12); MemoryBarrier(); memcpy(h.handOffsetQuat[side], q, 16);
}

void nvh_ipc_shim_pacing(void* i, uint32_t* slot_busy_waits, float* app_frame_ms, uint64_t* releases, uint64_t* releases_late,
                         uint64_t* gate_holds, uint64_t* gate_suppressed) {
    const auto& s = ((Ipc*)i)->state->shim;
    *slot_busy_waits = s.slotBusyWaits; *app_frame_ms = s.appFrameMs; *releases = s.releases; *releases_late = s.releasesLate;
    *gate_holds = s.gateHolds; *gate_suppressed = s.gateSuppressed;
}

void nvh_ipc_set_intake(void* i, uint32_t waiting) {
    InterlockedExchange((volatile LONG*)&((Ipc*)i)->state->host.intakeWaiting, (LONG)waiting);
}

void nvh_ipc_set_intake_gate(void* i, uint32_t on) {
    ((Ipc*)i)->state->host.intakeGate = on;
}

void nvh_ipc_set_app_period_mul(void* i, uint32_t mul) {
    ((Ipc*)i)->state->host.appPeriodMul = mul;
}

long nvh_set_gpu_scheduling(int cls) {
    typedef long(APIENTRY * PFN)(HANDLE, int);
    HMODULE gdi = LoadLibraryW(L"gdi32.dll");
    if (!gdi) return -1;
    PFN fn = (PFN)GetProcAddress(gdi, "D3DKMTSetProcessSchedulingPriorityClass");
    if (!fn) return -2;
    return fn(GetCurrentProcess(), std::max(0, std::min(5, cls)));
}

void nvh_ipc_close(void* i) { if (i) { airframexr_ipc::CloseIpc(*(Ipc*)i); delete (Ipc*)i; } }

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
    if (n->green) n->green->Release();
    if (n->qDone) n->qDone->Release();
    nvh_keepalive(hh, 0, 0);
    if (n->enc) n->enc->Shutdown();
    if (n->tex) n->tex->Release();
    if (n->base) n->base->Release();
    for (auto* t : n->noiseTex) t->Release();
    delete n;
}

// ---- NVML (nvml.dll ships with the NVIDIA driver): GPU identity for the system check, 1 Hz samples for the debug log ------------
namespace {
typedef int (*FnVoid)();
typedef int (*FnHandle)(unsigned, void**);
typedef int (*FnCount)(unsigned*);
struct NvmlPci { char busIdLegacy[16]; unsigned domain, bus, device, pciDeviceId, pciSubSystemId; char busId[32]; };
typedef int (*FnPci)(void*, NvmlPci*);
typedef int (*FnStr)(void*, char*, unsigned);
typedef int (*FnSysStr)(char*, unsigned);
typedef int (*FnU)(void*, unsigned*);
typedef int (*FnU2)(void*, unsigned*, unsigned*);
typedef int (*FnIU)(void*, int, unsigned*);
typedef int (*FnI)(void*, int*);
typedef int (*FnULL)(void*, unsigned long long*);
struct NvmlUtil { unsigned gpu, memory; };
struct NvmlMem { unsigned long long total, free, used; };
typedef int (*FnUtil)(void*, NvmlUtil*);
typedef int (*FnMem)(void*, NvmlMem*);
struct Nvml {
    bool tried = false, ok = false; void* dev = nullptr;
    unsigned pciDeviceId = 0, pciSubSystemId = 0;   // of the chosen device (matches the DXGI adapter's DeviceId / SubSysId)
    std::string gpus;                               // JSON list of every NVIDIA GPU found, for the logs and the system check
    int chosen = 0, count = 0;
    FnStr name = nullptr; FnSysStr driver = nullptr; FnU arch = nullptr; FnUtil util = nullptr; FnU2 enc = nullptr, dec = nullptr;
    FnIU clock = nullptr; FnU power = nullptr; FnIU temp = nullptr; FnI pstate = nullptr; FnMem mem = nullptr; FnULL reasons = nullptr;
} g_nvml;
bool nvml() {
    if (g_nvml.tried) return g_nvml.ok;
    g_nvml.tried = true;
    HMODULE h = LoadLibraryA("nvml.dll");
    if (!h) { char p[MAX_PATH]; if (GetEnvironmentVariableA("ProgramW6432", p, MAX_PATH)) { strcat_s(p, "\\NVIDIA Corporation\\NVSMI\\nvml.dll"); h = LoadLibraryA(p); } }
    if (!h) return false;
    auto init = (FnVoid)GetProcAddress(h, "nvmlInit_v2"); auto get = (FnHandle)GetProcAddress(h, "nvmlDeviceGetHandleByIndex_v2");
    auto count = (FnCount)GetProcAddress(h, "nvmlDeviceGetCount_v2");
    if (!init || !get || init() != 0) return false;
    g_nvml.name = (FnStr)GetProcAddress(h, "nvmlDeviceGetName"); g_nvml.driver = (FnSysStr)GetProcAddress(h, "nvmlSystemGetDriverVersion");
    g_nvml.arch = (FnU)GetProcAddress(h, "nvmlDeviceGetArchitecture"); g_nvml.util = (FnUtil)GetProcAddress(h, "nvmlDeviceGetUtilizationRates");
    g_nvml.enc = (FnU2)GetProcAddress(h, "nvmlDeviceGetEncoderUtilization"); g_nvml.dec = (FnU2)GetProcAddress(h, "nvmlDeviceGetDecoderUtilization");
    g_nvml.clock = (FnIU)GetProcAddress(h, "nvmlDeviceGetClockInfo"); g_nvml.power = (FnU)GetProcAddress(h, "nvmlDeviceGetPowerUsage");
    g_nvml.temp = (FnIU)GetProcAddress(h, "nvmlDeviceGetTemperature"); g_nvml.pstate = (FnI)GetProcAddress(h, "nvmlDeviceGetPerformanceState");
    g_nvml.mem = (FnMem)GetProcAddress(h, "nvmlDeviceGetMemoryInfo");
    g_nvml.reasons = (FnULL)GetProcAddress(h, "nvmlDeviceGetCurrentClocksEventReasons");
    if (!g_nvml.reasons) g_nvml.reasons = (FnULL)GetProcAddress(h, "nvmlDeviceGetCurrentClocksThrottleReasons");
    // Every NVIDIA GPU, not device 0: a PC with two (an older card next to the new one, a laptop with an eGPU) must use the right one.
    // AIRFRAMEXR_GPU (an index or a part of the name) forces a choice; otherwise the newest architecture, then the most memory.
    auto pci = (FnPci)GetProcAddress(h, "nvmlDeviceGetPciInfo_v3"); if (!pci) pci = (FnPci)GetProcAddress(h, "nvmlDeviceGetPciInfo_v2");
    unsigned n = 0;
    if (count) count(&n); else n = 1;
    char want[96] = ""; GetEnvironmentVariableA("AIRFRAMEXR_GPU", want, sizeof want);
    int best = -1; unsigned bestArch = 0; unsigned long long bestMem = 0; bool forced = false;
    g_nvml.gpus = "[";
    for (unsigned i = 0; i < n; i++) {
        void* d = nullptr;
        if (get(i, &d) != 0) continue;
        char nm[96] = "?"; unsigned arch = 0xFFFFFFFF; NvmlMem m{}; NvmlPci pi{};
        if (g_nvml.name) g_nvml.name(d, nm, sizeof nm);
        if (g_nvml.arch) g_nvml.arch(d, &arch);
        if (g_nvml.mem) g_nvml.mem(d, &m);
        if (pci) pci(d, &pi);
        std::string lower = nm; for (auto& c : lower) c = (char)tolower(c);
        std::string w = want; for (auto& c : w) c = (char)tolower(c);
        if (!w.empty()) {
            bool isIdx = std::all_of(w.begin(), w.end(), ::isdigit);
            if ((isIdx && (unsigned)atoi(w.c_str()) == i) || (!isIdx && lower.find(w) != std::string::npos)) { best = (int)i; forced = true; g_nvml.dev = d; g_nvml.pciDeviceId = pi.pciDeviceId; g_nvml.pciSubSystemId = pi.pciSubSystemId; }
        }
        if (!forced && (best < 0 || (arch != 0xFFFFFFFF ? arch : 0) > bestArch || ((arch != 0xFFFFFFFF ? arch : 0) == bestArch && m.total > bestMem))) {
            best = (int)i; bestArch = arch != 0xFFFFFFFF ? arch : 0; bestMem = m.total; g_nvml.dev = d; g_nvml.pciDeviceId = pi.pciDeviceId; g_nvml.pciSubSystemId = pi.pciSubSystemId;
        }
        for (char* c = nm; *c; c++) if (*c == '"' || *c == '\\') *c = ' ';
        char row[200]; snprintf(row, sizeof row, "%s{\"i\":%u,\"name\":\"%s\",\"arch\":%d,\"vram_mb\":%llu}", i ? "," : "", i, nm, arch == 0xFFFFFFFF ? -1 : (int)arch, m.total >> 20);
        g_nvml.gpus += row;
    }
    g_nvml.gpus += "]";
    g_nvml.count = (int)n;
    if (best < 0 || !g_nvml.dev) return false;
    g_nvml.chosen = best;
    g_nvml.ok = true;
    return true;
}
const char* arch_name(unsigned a) {
    switch (a) { case 2: return "Kepler"; case 3: return "Maxwell"; case 4: return "Pascal"; case 5: return "Volta"; case 6: return "Turing";
                 case 7: return "Ampere"; case 8: return "Ada"; case 9: return "Hopper"; case 10: return "Blackwell"; default: return "unknown"; }
}
} // namespace

// The highest NVENC API version the installed driver supports, major << 4 | minor (12.2 = 0xC2), 0 when there is no NVENC library.
static unsigned nvencMaxApiVersion() {
    HMODULE h = LoadLibraryA("nvEncodeAPI64.dll");
    if (!h) return 0;
    typedef int (__stdcall *GetMax)(uint32_t*);
    auto f = (GetMax)GetProcAddress(h, "NvEncodeAPIGetMaxSupportedVersion");
    uint32_t v = 0;
    if (!f || f(&v) != 0) v = 0;
    FreeLibrary(h);
    return v;
}

// {"nvml":1,"name":..,"driver":..,"arch":8,"arch_name":"Ada","vram_mb":..,"nvenc_api":"12.2"} (arch: NVML architecture number, Ada = 8, Blackwell = 10;
// nvenc_api: highest NVENC API version of the driver, "" when none; the host is built against 12.2)
int nvh_gpu_info(char* buf, int len) {
    const unsigned nv = nvencMaxApiVersion();
    char nvs[16] = ""; if (nv) snprintf(nvs, sizeof nvs, "%u.%u", nv >> 4, nv & 15);
    if (!nvml()) { snprintf(buf, len, "{\"nvml\":0,\"nvenc_api\":\"%s\"}", nvs); return 0; }
    char name[96] = "?", drv[64] = "?"; unsigned arch = 0xFFFFFFFF; NvmlMem m{};
    if (g_nvml.name) g_nvml.name(g_nvml.dev, name, sizeof name);
    if (g_nvml.driver) g_nvml.driver(drv, sizeof drv);
    if (g_nvml.arch) g_nvml.arch(g_nvml.dev, &arch);
    if (g_nvml.mem) g_nvml.mem(g_nvml.dev, &m);
    for (char* c = name; *c; c++) if (*c == '"' || *c == '\\') *c = ' ';
    return snprintf(buf, len, "{\"nvml\":1,\"name\":\"%s\",\"driver\":\"%s\",\"arch\":%d,\"arch_name\":\"%s\",\"vram_mb\":%llu,\"chosen\":%d,\"nvenc_api\":\"%s\",\"gpus\":%s}",
                    name, drv, arch == 0xFFFFFFFF ? -1 : (int)arch, arch_name(arch), m.total >> 20, g_nvml.chosen, nvs, g_nvml.gpus.c_str());
}

// One CSV row: gpu%,mem%,enc%,dec%,graphics MHz,memory MHz,video MHz,power W,temp C,pstate,vram used MB,clock event reasons
int nvh_gpu_sample(char* buf, int len) {
    if (!nvml()) return 0;
    NvmlUtil u{}; unsigned enc = 0, dec = 0, sp = 0, cg = 0, cm = 0, cv = 0, pw = 0, t = 0; int ps = -1; NvmlMem m{}; unsigned long long r = 0;
    if (g_nvml.util) g_nvml.util(g_nvml.dev, &u);
    if (g_nvml.enc) g_nvml.enc(g_nvml.dev, &enc, &sp);
    if (g_nvml.dec) g_nvml.dec(g_nvml.dev, &dec, &sp);
    if (g_nvml.clock) { g_nvml.clock(g_nvml.dev, 0, &cg); g_nvml.clock(g_nvml.dev, 2, &cm); g_nvml.clock(g_nvml.dev, 3, &cv); }
    if (g_nvml.power) g_nvml.power(g_nvml.dev, &pw);
    if (g_nvml.temp) g_nvml.temp(g_nvml.dev, 0, &t);
    if (g_nvml.pstate) g_nvml.pstate(g_nvml.dev, &ps);
    if (g_nvml.mem) g_nvml.mem(g_nvml.dev, &m);
    if (g_nvml.reasons) g_nvml.reasons(g_nvml.dev, &r);
    return snprintf(buf, len, "%u,%u,%u,%u,%u,%u,%u,%.1f,%u,P%d,%llu,0x%llx", u.gpu, u.memory, enc, dec, cg, cm, cv, pw / 1000.0, t, ps, m.used >> 20, r);
}

// ---- the NVIDIA adapter the encoder runs on ---------------------------------------------------------------------------------
bool nvml_chosen_ids(unsigned* dev, unsigned* sub) {
    if (!nvml() || g_nvml.pciDeviceId == 0) return false;
    *dev = g_nvml.pciDeviceId >> 16; *sub = g_nvml.pciSubSystemId;
    return true;
}

static LUID g_adapterLuid{}; static bool g_haveAdapterLuid = false;   // the adapter the encoder runs on (for nvh_mem_sample)

// One CSV row for the periodic memory line (release builds: a handful of cheap calls every 30 s): this process' private MB, working set MB, handles,
// free RAM MB, total RAM MB, the GPU's used MB and total MB (NVML, every process), this process' VRAM MB and its budget MB (DXGI: the budget shrinks when
// other applications want memory, the usage is what the host and its shared textures hold).
int nvh_mem_sample(char* buf, int len) {
    PROCESS_MEMORY_COUNTERS_EX pc{}; pc.cb = sizeof pc;
    K32GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS*)&pc, sizeof pc);
    DWORD handles = 0; GetProcessHandleCount(GetCurrentProcess(), &handles);
    MEMORYSTATUSEX ms{}; ms.dwLength = sizeof ms; GlobalMemoryStatusEx(&ms);
    unsigned long long gpuUsed = 0, gpuTotal = 0, vcur = 0, vbud = 0;
    if (nvml() && g_nvml.mem) { NvmlMem m{}; g_nvml.mem(g_nvml.dev, &m); gpuUsed = m.used >> 20; gpuTotal = m.total >> 20; }
    static IDXGIAdapter3* ad3 = nullptr; static bool tried = false;
    if (!tried && g_haveAdapterLuid) {
        tried = true;
        IDXGIFactory4* f = nullptr;
        if (SUCCEEDED(CreateDXGIFactory1(__uuidof(IDXGIFactory4), (void**)&f)) && f) { f->EnumAdapterByLuid(g_adapterLuid, __uuidof(IDXGIAdapter3), (void**)&ad3); f->Release(); }
    }
    if (ad3) { DXGI_QUERY_VIDEO_MEMORY_INFO vi{}; if (SUCCEEDED(ad3->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &vi))) { vcur = vi.CurrentUsage >> 20; vbud = vi.Budget >> 20; } }
    return snprintf(buf, len, "%llu,%llu,%lu,%llu,%llu,%llu,%llu,%llu,%llu", (unsigned long long)(pc.PrivateUsage >> 20), (unsigned long long)(pc.WorkingSetSize >> 20), (unsigned long)handles,
                    (unsigned long long)(ms.ullAvailPhys >> 20), (unsigned long long)(ms.ullTotalPhys >> 20), gpuUsed, gpuTotal, vcur, vbud);
}

static int pickNvidiaAdapter(IDXGIFactory1* fac, Nvh* n) {
    unsigned wantDev = 0, wantSub = 0;
    const bool have = nvml_chosen_ids(&wantDev, &wantSub);   // NVML chose the best GPU (AIRFRAMEXR_GPU can force one): find its DXGI adapter
    int matched = -1, biggest = -1; SIZE_T bigMem = 0;
    for (UINT i = 0;; i++) {
        IDXGIAdapter1* ad = nullptr;
        if (fac->EnumAdapters1(i, &ad) != S_OK) break;
        DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d); ad->Release();
        if (d.VendorId != 0x10DE || (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE)) continue;
        if (have && matched < 0 && d.DeviceId == wantDev && (wantSub == 0 || d.SubSysId == wantSub)) matched = (int)i;
        if (d.DedicatedVideoMemory > bigMem) { bigMem = d.DedicatedVideoMemory; biggest = (int)i; }
    }
    const int pick = matched >= 0 ? matched : biggest;
    if (pick < 0) return -1;
    IDXGIAdapter1* ad = nullptr;
    if (fac->EnumAdapters1((UINT)pick, &ad) == S_OK) {
        DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d); ad->Release();
        n->luid = d.AdapterLuid;
        g_adapterLuid = d.AdapterLuid; g_haveAdapterLuid = true;
        char nm[128]; WideCharToMultiByte(CP_UTF8, 0, d.Description, -1, nm, sizeof nm, nullptr, nullptr);
        n->gpuName = nm;
    }
    return pick;
}
