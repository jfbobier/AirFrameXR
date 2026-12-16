// Shared by the parts of the host's C++ library (nvh.cpp the encoder, nvh_ipc.cpp the shim's IPC block, nvh_fg.cpp frame generation,
// nvh_gpu.cpp NVML / adapter / memory): the encoder object and what the parts call in each other. Not part of the C ABI (nvh.h).
#pragma once
#define NOMINMAX
#include "nvh.h"
#include "VideoEncoderNVENC.h"
#include "CodecTraits.h"
#include "alvr_server/Settings.h"
#include "ALVR-common/exception.h"
#include "alvr_stubs.h"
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

inline double nowMs() { using namespace std::chrono; return duration<double, std::milli>(steady_clock::now().time_since_epoch()).count(); }
inline void seterr(char* err, int n, const char* s) { if (err && n > 0) { strncpy(err, s, n - 1); err[n - 1] = 0; } }
using airframexr_ipc::Ipc;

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

struct Nvh {
    std::shared_ptr<CD3DRender> render;
    std::unique_ptr<VideoEncoderNVENC> enc;
    ID3D11Texture2D* tex = nullptr;   // synthetic encoder source, WxH (made at the first nvh_encode: ensureTestPattern)
    ID3D11Texture2D* base = nullptr;  // (W+PAD)xH scrolling pattern, uploaded once
    bool patternReady = false;        // tex, base, counter (and noiseTex with noise 2) made
    int w = 0, h = 0, bits = 8, noise = 0;
    static const int PAD = 512;
    std::vector<uint32_t> counter;    // 2048x128 stamped region
    LUID luid{};
    ID3D11Texture2D* green = nullptr;
    ID3D11Query* qDisjoint = nullptr; ID3D11Query* qT0 = nullptr; ID3D11Query* qT1 = nullptr;
    float lastFfrMs = 0;              // GPU time of the last foveation pass (timestamp queries)
    float lastFgRenderMs = 0;         // lab trace (perf-lab-201): CPU time of the last generator Render (turn wait, network, synthesis)
    float lastTransmitMs = 0;         // lab trace (perf-lab-201): CPU time of the last foveation pass + NVENC transmit (submit to packets out)
    std::unique_ptr<FFR> ffr[airframexr_ipc::kSlots];   // foveated compression of the shim slot (output = encoder input)
    std::string gpuName;
    ID3D11Texture2D* shared[airframexr_ipc::kSlots] = {};   // opened shim slots (by slot index)
    // frame generation: the event query issued after a slot's history copy, and whether the host still holds the slot for that copy
    // (nvh_fg_ingest / nvh_fg_release_read_slots)
    ID3D11Query* slotRead[airframexr_ipc::kSlots] = {};
    bool slotReadPending[airframexr_ipc::kSlots] = {};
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

// nvh.cpp
extern std::vector<float> g_maskUv[2];   // the mask per eye (nvh_set_mask), under g_maskMu; g_maskSerial counts the changes
extern std::mutex g_maskMu;
extern std::atomic<int> g_maskSerial;
extern float g_maskBand;
// Opens (once) the shim's shared slot on the encoder device. Returns the texture, nullptr with err on failure.
ID3D11Texture2D* openSlot(Nvh* n, Ipc* ipc, uint32_t slot, char* err, int errlen);
// The foveation pass (bound to its source texture) + NVENC. Returns the encode time in ms (<0 on error).
double encodeWithFfr(Nvh* n, FFR* ffr, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen);
// nvh_gpu.cpp
bool nvml_chosen_ids(unsigned* dev, unsigned* sub);
// The NVIDIA adapter the encoder runs on: the one NVML chose (matched by PCI device and subsystem id), else AIRFRAMEXR_GPU, else the one with
// the most dedicated memory. (The first NVIDIA adapter DXGI lists is not necessarily the right one on a PC with two.)
int pickNvidiaAdapter(IDXGIFactory1* fac, Nvh* n);
