// micdemo.exe: a diagnostic OpenXR application that shows the headset's microphone arriving on the PC. It is a client like any game (the engine knows nothing
// about it, docs/MIC_DEMO.md). It reads the Windows default recording device, which is where AirFrameXR's microphone path ends (VB-CABLE's "CABLE Output", the
// streamer sets it as the default while it runs), and shows in the headset: the device's name, a live level meter, the last seconds as a waveform, and a "voice detected"
// light. A button records what arrives, another plays the recording back on the PC's default output (which the streamer carries to the headset: the whole round trip
// headset microphone -> PC -> headset speakers). Every recording is also saved as a WAV next to the logs.
//
//   micdemo.exe [--device <part of a recording device's name>] [--auto N] [--seconds N] [--log <file>]
//   Live subtitles (Windows dictation, same input; yellow while you speak, white when final) and voice commands: "start recording", "stop recording", "play back", "turn red / green / blue"
//   A / X or R: record / stop   B / Y or P: play back   Esc: quit   (--auto N: record N seconds, play them back, repeat: hands free)
//
// The panel is a head-locked quad layer drawn with GDI, over a plain dark projection layer. No shader, no third-party code.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <sapi.h>
#include <initguid.h>
#include <functiondiscoverykeys_devpkey.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <atomic>
#include <thread>
#include <mutex>
#include <vector>
#include <string>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <algorithm>
#include "../common/aflog.h"
#define XR_USE_GRAPHICS_API_D3D11
#define XR_USE_PLATFORM_WIN32
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>

static aflog::Writer g_w;
#define L(...) g_w.log(aflog::Info, __VA_ARGS__)
#define CK(x) do { XrResult r_ = (x); if (XR_FAILED(r_)) { L("FAIL %s -> %d", #x, (int)r_); return 1; } } while (0)

// ------------------------------------------------------------------------------------------------------------------ audio (WASAPI shared, 48 kHz 16-bit mono, converted by Windows)
static const int RATE = 48000, MAXSEC = 30, HIST = 150;   // HIST: waveform columns of 20 ms = 3 s
static WAVEFORMATEX monoFormat() { WAVEFORMATEX w{}; w.wFormatTag = WAVE_FORMAT_PCM; w.nChannels = 1; w.nSamplesPerSec = RATE; w.wBitsPerSample = 16; w.nBlockAlign = 2; w.nAvgBytesPerSec = RATE * 2; return w; }
static const DWORD kFlags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

static std::wstring friendly(IMMDevice* d) {
    std::wstring r = L"?"; IPropertyStore* ps = nullptr;
    if (SUCCEEDED(d->OpenPropertyStore(STGM_READ, &ps))) { PROPVARIANT v; PropVariantInit(&v); if (SUCCEEDED(ps->GetValue(PKEY_Device_FriendlyName, &v)) && v.vt == VT_LPWSTR) r = v.pwszVal; PropVariantClear(&v); ps->Release(); }
    return r;
}

struct Mic {
    std::mutex m; std::vector<int16_t> rec; bool recording = false;
    std::atomic<float> db{ -90.f }; std::atomic<bool> up{ false }; std::atomic<uint64_t> samples{ 0 };
    float hist[HIST] = {}; int histPos = 0;   // peak per 20 ms, 0..1 (under m)
    std::wstring name; std::atomic<bool> stop{ false }; std::thread th;
    bool start(const std::wstring& part, std::string& why) {
        IMMDeviceEnumerator* en = nullptr; if (FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, __uuidof(IMMDeviceEnumerator), (void**)&en))) { why = "no MMDeviceEnumerator"; return false; }
        IMMDevice* dev = nullptr;
        if (!part.empty()) {
            IMMDeviceCollection* col = nullptr;
            if (SUCCEEDED(en->EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE, &col))) {
                UINT n = 0; col->GetCount(&n);
                for (UINT i = 0; i < n && !dev; i++) { IMMDevice* d = nullptr; col->Item(i, &d); std::wstring f = friendly(d); if (f.find(part) != std::wstring::npos) dev = d; else d->Release(); }
                col->Release();
            }
            if (!dev) { why = "no active recording device matches the --device text"; en->Release(); return false; }
        } else if (FAILED(en->GetDefaultAudioEndpoint(eCapture, eConsole, &dev))) { why = "no default recording device"; en->Release(); return false; }
        en->Release(); name = friendly(dev);
        th = std::thread([this, dev] { run(dev); });
        return true;
    }
    void run(IMMDevice* dev) {
        CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        IAudioClient* ac = nullptr; IAudioCaptureClient* cc = nullptr; WAVEFORMATEX wf = monoFormat();
        if (FAILED(dev->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, (void**)&ac)) || FAILED(ac->Initialize(AUDCLNT_SHAREMODE_SHARED, kFlags, 10000000, 0, &wf, nullptr)) ||
            FAILED(ac->GetService(__uuidof(IAudioCaptureClient), (void**)&cc)) || FAILED(ac->Start())) { L("FAIL: the recording device could not be opened"); dev->Release(); return; }
        up = true; L("capturing from \"%ls\"", name.c_str());
        std::vector<int16_t> chunk; float peak = 0, sq = 0; int cnt = 0; const int per = RATE / 50;
        while (!stop) {
            Sleep(10); UINT32 n = 0;
            while (!stop && SUCCEEDED(cc->GetNextPacketSize(&n)) && n) {
                BYTE* p; DWORD fl; if (FAILED(cc->GetBuffer(&p, &n, &fl, nullptr, nullptr))) break;
                chunk.assign(n, 0); if (!(fl & AUDCLNT_BUFFERFLAGS_SILENT)) memcpy(chunk.data(), p, n * 2);
                cc->ReleaseBuffer(n);
                std::lock_guard<std::mutex> g(m);
                for (int16_t s : chunk) {
                    const float f = s / 32768.f; peak = std::max(peak, std::fabs(f)); sq += f * f; cnt++;
                    if (cnt == per) { hist[histPos] = peak; histPos = (histPos + 1) % HIST; db = 10.f * std::log10(std::max(1e-9f, sq / cnt)); peak = 0; sq = 0; cnt = 0; }
                }
                samples += n;
                if (recording && rec.size() < (size_t)RATE * MAXSEC) rec.insert(rec.end(), chunk.begin(), chunk.end());
            }
        }
        ac->Stop(); cc->Release(); ac->Release(); dev->Release();
    }
    ~Mic() { stop = true; if (th.joinable()) th.join(); }
};

struct Player {   // the default playback device, a recording at a time
    std::atomic<bool> playing{ false }, stop{ false }; std::thread th;
    void start(std::vector<int16_t> pcm) {
        end(); stop = false; playing = true;
        th = std::thread([this, pcm = std::move(pcm)] {
            CoInitializeEx(nullptr, COINIT_MULTITHREADED);
            IMMDeviceEnumerator* en = nullptr; IMMDevice* dev = nullptr; IAudioClient* ac = nullptr; IAudioRenderClient* rc = nullptr; WAVEFORMATEX wf = monoFormat();
            bool ok = SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, __uuidof(IMMDeviceEnumerator), (void**)&en)) && SUCCEEDED(en->GetDefaultAudioEndpoint(eRender, eConsole, &dev)) &&
                      SUCCEEDED(dev->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, (void**)&ac)) && SUCCEEDED(ac->Initialize(AUDCLNT_SHAREMODE_SHARED, kFlags, 10000000, 0, &wf, nullptr)) &&
                      SUCCEEDED(ac->GetService(__uuidof(IAudioRenderClient), (void**)&rc));
            UINT32 total = 0; if (ok) ac->GetBufferSize(&total);
            if (!ok || FAILED(ac->Start())) L("FAIL: the playback device could not be opened");
            else {
                size_t pos = 0;
                while (!stop && pos < pcm.size()) {
                    UINT32 pad = 0; ac->GetCurrentPadding(&pad); UINT32 room = total - pad; if (!room) { Sleep(5); continue; }
                    UINT32 k = (UINT32)std::min<size_t>(room, pcm.size() - pos); BYTE* p; if (FAILED(rc->GetBuffer(k, &p))) break;
                    memcpy(p, pcm.data() + pos, k * 2); rc->ReleaseBuffer(k, 0); pos += k; Sleep(5);
                }
                for (int i = 0; i < 400 && !stop; i++) { UINT32 pad = 0; ac->GetCurrentPadding(&pad); if (!pad) break; Sleep(5); }
                ac->Stop();
            }
            if (rc) rc->Release(); if (ac) ac->Release(); if (dev) dev->Release(); if (en) en->Release();
            playing = false;
        });
    }
    void end() { stop = true; if (th.joinable()) th.join(); }
    ~Player() { end(); }
};

static void saveWav(const std::string& path, const std::vector<int16_t>& pcm) {
    FILE* f = fopen(path.c_str(), "wb"); if (!f) return;
    const uint32_t data = (uint32_t)pcm.size() * 2, riff = 36 + data, fmtLen = 16, rate = RATE, bps = RATE * 2; const uint16_t tag = 1, ch = 1, al = 2, bits = 16;
    fwrite("RIFF", 1, 4, f); fwrite(&riff, 4, 1, f); fwrite("WAVEfmt ", 1, 8, f); fwrite(&fmtLen, 4, 1, f); fwrite(&tag, 2, 1, f); fwrite(&ch, 2, 1, f); fwrite(&rate, 4, 1, f);
    fwrite(&bps, 4, 1, f); fwrite(&al, 2, 1, f); fwrite(&bits, 2, 1, f); fwrite("data", 1, 4, f); fwrite(&data, 4, 1, f); fwrite(pcm.data(), 2, pcm.size(), f); fclose(f);
}

// ------------------------------------------------------------------------------------------------------------------ voice commands (Windows speech recognition, SAPI, in-process)
// Listens to the Windows default recording device (where the headset's voice arrives, the cable's output) or to the audio input whose name contains --device.
struct Speech {
    std::atomic<int> cmd{ 0 }; std::mutex m; std::wstring heard; bool isFinal = true; ULONGLONG heardAt = 0; std::atomic<bool> up{ false }, stop{ false }; std::thread th; std::wstring devPart;
    struct P { const wchar_t* text; int id; };
    static const P* phrases(int& n) { static const P p[] = { { L"start recording", 1 }, { L"stop recording", 2 }, { L"play back", 3 }, { L"turn red", 4 }, { L"turn green", 5 }, { L"turn blue", 6 } }; n = 6; return p; }
    void start(const std::wstring& part) { devPart = part; th = std::thread([this] { run(); }); }
    void run() {
        CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        ISpRecognizer* rec = nullptr; ISpRecoContext* rc = nullptr; ISpRecoGrammar* gr = nullptr;
        if (FAILED(CoCreateInstance(CLSID_SpInprocRecognizer, nullptr, CLSCTX_ALL, IID_ISpRecognizer, (void**)&rec))) { L("speech: no Windows speech recognizer"); return; }
        if (!devPart.empty()) {   // a named audio input instead of the default
            ISpObjectTokenCategory* cat = nullptr; IEnumSpObjectTokens* en = nullptr; bool found = false;
            if (SUCCEEDED(CoCreateInstance(CLSID_SpObjectTokenCategory, nullptr, CLSCTX_ALL, IID_ISpObjectTokenCategory, (void**)&cat)) && SUCCEEDED(cat->SetId(SPCAT_AUDIOIN, FALSE)) && SUCCEEDED(cat->EnumTokens(nullptr, nullptr, &en))) {
                ISpObjectToken* t; ULONG got;
                while (!found && en->Next(1, &t, &got) == S_OK && got) { LPWSTR nm = nullptr; if (SUCCEEDED(t->GetStringValue(nullptr, &nm)) && nm) { if (std::wstring(nm).find(devPart) != std::wstring::npos) { found = SUCCEEDED(rec->SetInput(t, TRUE)); L("speech: audio input \"%ls\"", nm); } CoTaskMemFree(nm); } t->Release(); }
            }
            if (!found) L("speech: no audio input matches --device, using the default");
        }
        if (FAILED(rec->CreateRecoContext(&rc)) || FAILED(rc->SetNotifyWin32Event()) || FAILED(rc->SetInterest(SPFEI(SPEI_RECOGNITION) | SPFEI(SPEI_HYPOTHESIS), SPFEI(SPEI_RECOGNITION) | SPFEI(SPEI_HYPOTHESIS))) || FAILED(rc->CreateGrammar(1, &gr))) { L("speech: could not create the recognition context"); return; }
        int np; const P* ph = phrases(np); bool dictation = false;
        // live transcription: the Windows dictation grammar (partial results while you speak, a final one at the end of the phrase); the commands are looked for inside the transcript.
        // If dictation cannot load (no speech language installed), a fixed list of the commands is the fallback.
        if (SUCCEEDED(gr->LoadDictation(nullptr, SPLO_STATIC)) && SUCCEEDED(gr->SetDictationState(SPRS_ACTIVE))) dictation = true;
        else {
            SPSTATEHANDLE top; HRESULT hr = gr->GetRule(L"cmd", 0, SPRAF_TopLevel | SPRAF_Active, TRUE, &top);
            for (int i = 0; SUCCEEDED(hr) && i < np; i++) hr = gr->AddWordTransition(top, nullptr, ph[i].text, L" ", SPWT_LEXICAL, 1.f, nullptr);
            if (SUCCEEDED(hr)) hr = gr->Commit(0);
            if (SUCCEEDED(hr)) hr = gr->SetRuleState(nullptr, nullptr, SPRS_ACTIVE);
            if (FAILED(hr)) { L("speech: grammar failed (0x%08lx)", (unsigned long)hr); return; }
        }
        up = true; L("speech: listening, %s (commands: start recording, stop recording, play back, turn red / green / blue)", dictation ? "live transcription" : "commands only (dictation did not load)");
        HANDLE h = rc->GetNotifyEventHandle();
        while (!stop) {
            if (WaitForSingleObject(h, 200) != WAIT_OBJECT_0) continue;
            SPEVENT ev; ULONG got = 0;
            while (rc->GetEvents(1, &ev, &got) == S_OK && got) {
                if ((ev.eEventId == SPEI_RECOGNITION || ev.eEventId == SPEI_HYPOTHESIS) && ev.elParamType == SPET_LPARAM_IS_OBJECT) {
                    const bool fin = ev.eEventId == SPEI_RECOGNITION; ISpPhrase* p = (ISpPhrase*)ev.lParam; LPWSTR txt = nullptr;
                    if (SUCCEEDED(p->GetText(SP_GETWHOLEPHRASE, SP_GETWHOLEPHRASE, TRUE, &txt, nullptr)) && txt) {
                        { std::lock_guard<std::mutex> g(m); heard = txt; isFinal = fin; heardAt = GetTickCount64(); }
                        if (fin) {
                            std::wstring low = txt; for (auto& c : low) c = towlower(c);
                            for (int i = 0; i < np; i++) if (low.find(ph[i].text) != std::wstring::npos) cmd = ph[i].id;
                            L("speech: heard \"%ls\"", txt);
                        }
                        CoTaskMemFree(txt);
                    }
                    p->Release();
                }
            }
        }
        gr->Release(); rc->Release(); rec->Release();
    }
    ~Speech() { stop = true; if (th.joinable()) th.join(); }
};

// ------------------------------------------------------------------------------------------------------------------ the panel (GDI into a DIB, uploaded to the quad's swapchain)
static const int PW = 1024, PH = 640;
struct Panel {
    HDC dc; HBITMAP bmp; uint32_t* px; HFONT fBig, fMid, fSmall;
    Panel() {
        BITMAPINFO bi{}; bi.bmiHeader = { sizeof(BITMAPINFOHEADER), PW, -PH, 1, 32, BI_RGB };
        dc = CreateCompatibleDC(nullptr); bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void**)&px, nullptr, 0); SelectObject(dc, bmp);
        auto font = [](int h, int w) { return CreateFontW(-h, 0, 0, 0, w, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, L"Segoe UI"); };
        fBig = font(44, FW_BOLD); fMid = font(28, FW_NORMAL); fSmall = font(21, FW_NORMAL);
        SetBkMode(dc, TRANSPARENT);
    }
    void rect(int x, int y, int w, int h, COLORREF c) { HBRUSH b = CreateSolidBrush(c); RECT r{ x, y, x + w, y + h }; FillRect(dc, &r, b); DeleteObject(b); }
    void text(const wchar_t* s, int x, int y, HFONT f, COLORREF c, UINT fmt = DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOCLIP) { SelectObject(dc, f); SetTextColor(dc, c); RECT r{ x, y, x + PW, y + 80 }; DrawTextW(dc, s, -1, &r, fmt); }
    void textRight(const wchar_t* s, int xr, int y, HFONT f, COLORREF c) { SelectObject(dc, f); SetTextColor(dc, c); RECT r{ xr - 600, y, xr, y + 80 }; DrawTextW(dc, s, -1, &r, DT_RIGHT | DT_TOP | DT_SINGLELINE); }
    // GDI wrote B G R x; the texture wants R G B A
    void toRgba(std::vector<uint32_t>& out) { out.resize((size_t)PW * PH); for (size_t i = 0; i < out.size(); i++) { const uint32_t c = px[i]; out[i] = 0xFF000000u | ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF); } }
};

enum class Mode { Idle, Recording, Playing };

int main(int argc, char** argv) {
    std::string logPath; std::wstring devPart; int seconds = 0, autoSec = 0;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--log") && i + 1 < argc) logPath = argv[++i];
        else if (!strcmp(argv[i], "--device") && i + 1 < argc) { int n = MultiByteToWideChar(CP_UTF8, 0, argv[i + 1], -1, nullptr, 0); devPart.resize(n); MultiByteToWideChar(CP_UTF8, 0, argv[i + 1], -1, devPart.data(), n); devPart.resize(wcslen(devPart.c_str())); i++; }
        else if (!strcmp(argv[i], "--seconds") && i + 1 < argc) seconds = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--auto") && i + 1 < argc) autoSec = std::max(1, std::min(MAXSEC, atoi(argv[++i])));
    }
    std::string pkgDir; { char exe[MAX_PATH]; GetModuleFileNameA(nullptr, exe, MAX_PATH); pkgDir = exe; pkgDir = pkgDir.substr(0, pkgDir.find_last_of("\\/")); pkgDir = pkgDir.substr(0, pkgDir.find_last_of("\\/")); }
    CreateDirectoryA((pkgDir + "\\logs").c_str(), nullptr);
    const std::string wavDir = pkgDir + "\\logs\\micdemo"; CreateDirectoryA(wavDir.c_str(), nullptr);
    if (logPath.empty()) logPath = aflog::runFile(wavDir);
    g_w.start(logPath, "micdemo", aflog::Info);
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    L("start (%s)", autoSec ? "auto: record, play back, repeat" : "buttons");

    Mic mic; { std::string why; if (!mic.start(devPart, why)) L("no microphone: %s (the panel says so)", why.c_str()); }
    Player player; Speech speech; speech.start(devPart);
    int tint = 0;   // 0 neutral, 1 red, 2 green, 3 blue: a visible reaction to "turn red / green / blue"

    XrInstanceCreateInfo ici{ XR_TYPE_INSTANCE_CREATE_INFO }; strcpy(ici.applicationInfo.applicationName, "micdemo"); ici.applicationInfo.apiVersion = XR_MAKE_VERSION(1, 0, 0);
    const char* ext[] = { XR_KHR_D3D11_ENABLE_EXTENSION_NAME }; ici.enabledExtensionCount = 1; ici.enabledExtensionNames = ext;
    XrInstance inst; CK(xrCreateInstance(&ici, &inst));
    XrSystemGetInfo sgi{ XR_TYPE_SYSTEM_GET_INFO }; sgi.formFactor = XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY; XrSystemId sys; CK(xrGetSystem(inst, &sgi, &sys));
    XrGraphicsRequirementsD3D11KHR req{ XR_TYPE_GRAPHICS_REQUIREMENTS_D3D11_KHR }; PFN_xrGetD3D11GraphicsRequirementsKHR getReq;
    CK(xrGetInstanceProcAddr(inst, "xrGetD3D11GraphicsRequirementsKHR", (PFN_xrVoidFunction*)&getReq)); CK(getReq(inst, sys, &req));
    ID3D11Device* dev = nullptr; ID3D11DeviceContext* ctx = nullptr; IDXGIFactory1* fac; CreateDXGIFactory1(__uuidof(IDXGIFactory1), (void**)&fac); IDXGIAdapter1* ad = nullptr;
    for (UINT i = 0; fac->EnumAdapters1(i, &ad) == S_OK; i++) { DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d); if (!memcmp(&d.AdapterLuid, &req.adapterLuid, sizeof(LUID))) break; ad->Release(); ad = nullptr; }
    D3D_FEATURE_LEVEL fl = req.minFeatureLevel;
    if (FAILED(D3D11CreateDevice(ad, ad ? D3D_DRIVER_TYPE_UNKNOWN : D3D_DRIVER_TYPE_HARDWARE, 0, 0, &fl, 1, D3D11_SDK_VERSION, &dev, nullptr, &ctx))) { L("FAIL D3D11CreateDevice"); return 1; }

    uint32_t n; CK(xrEnumerateViewConfigurationViews(inst, sys, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, 0, &n, nullptr));
    std::vector<XrViewConfigurationView> vcv(n, { XR_TYPE_VIEW_CONFIGURATION_VIEW }); CK(xrEnumerateViewConfigurationViews(inst, sys, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, n, &n, vcv.data()));
    const int EW = (int)vcv[0].recommendedImageRectWidth, EH = (int)vcv[0].recommendedImageRectHeight;
    XrGraphicsBindingD3D11KHR gb{ XR_TYPE_GRAPHICS_BINDING_D3D11_KHR }; gb.device = dev;
    XrSessionCreateInfo sci{ XR_TYPE_SESSION_CREATE_INFO }; sci.next = &gb; sci.systemId = sys; XrSession sess; CK(xrCreateSession(inst, &sci, &sess));
    XrSpace space, viewSpace;
    { XrReferenceSpaceCreateInfo rs{ XR_TYPE_REFERENCE_SPACE_CREATE_INFO }; rs.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_LOCAL; rs.poseInReferenceSpace.orientation.w = 1; CK(xrCreateReferenceSpace(sess, &rs, &space));
      rs.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_VIEW; CK(xrCreateReferenceSpace(sess, &rs, &viewSpace)); }

    // two buttons per hand: A / X records, B / Y plays back
    XrPath hands[2]; xrStringToPath(inst, "/user/hand/left", &hands[0]); xrStringToPath(inst, "/user/hand/right", &hands[1]);
    XrActionSet aset; XrAction aRec{}, aPlay{};
    { XrActionSetCreateInfo a{ XR_TYPE_ACTION_SET_CREATE_INFO }; strcpy(a.actionSetName, "micdemo"); strcpy(a.localizedActionSetName, "Microphone test"); CK(xrCreateActionSet(inst, &a, &aset)); }
    auto mk = [&](const char* name, XrAction* out) { XrActionCreateInfo ai{ XR_TYPE_ACTION_CREATE_INFO }; strcpy(ai.actionName, name); strcpy(ai.localizedActionName, name); ai.actionType = XR_ACTION_TYPE_BOOLEAN_INPUT; return xrCreateAction(aset, &ai, out); };
    CK(mk("record", &aRec)); CK(mk("play", &aPlay));
    { std::vector<XrActionSuggestedBinding> b; auto bind = [&](XrAction a, const char* p) { XrPath x; xrStringToPath(inst, p, &x); b.push_back({ a, x }); };
      bind(aRec, "/user/hand/left/input/x/click"); bind(aRec, "/user/hand/right/input/a/click"); bind(aPlay, "/user/hand/left/input/y/click"); bind(aPlay, "/user/hand/right/input/b/click");
      XrPath prof; xrStringToPath(inst, "/interaction_profiles/oculus/touch_controller", &prof);
      XrInteractionProfileSuggestedBinding sb{ XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING }; sb.interactionProfile = prof; sb.countSuggestedBindings = (uint32_t)b.size(); sb.suggestedBindings = b.data(); CK(xrSuggestInteractionProfileBindings(inst, &sb)); }
    { XrSessionActionSetsAttachInfo at{ XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO }; at.countActionSets = 1; at.actionSets = &aset; CK(xrAttachSessionActionSets(sess, &at)); }

    CK(xrEnumerateSwapchainFormats(sess, 0, &n, nullptr)); std::vector<int64_t> fmts(n); CK(xrEnumerateSwapchainFormats(sess, n, &n, fmts.data()));
    int64_t fmt = 0; for (int64_t f : fmts) if (f == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB) fmt = f;
    if (!fmt) { L("FAIL no R8G8B8A8_UNORM_SRGB swapchain format"); return 1; }
    auto makeChain = [&](int w, int h, XrSwapchain* sc, std::vector<XrSwapchainImageD3D11KHR>* imgs) {
        XrSwapchainCreateInfo si{ XR_TYPE_SWAPCHAIN_CREATE_INFO }; si.usageFlags = XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT | XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        si.format = fmt; si.sampleCount = 1; si.faceCount = 1; si.arraySize = 1; si.mipCount = 1; si.width = w; si.height = h;
        if (XR_FAILED(xrCreateSwapchain(sess, &si, sc))) return false;
        uint32_t c; xrEnumerateSwapchainImages(*sc, 0, &c, nullptr); imgs->assign(c, { XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR });
        return XR_SUCCEEDED(xrEnumerateSwapchainImages(*sc, c, &c, (XrSwapchainImageBaseHeader*)imgs->data())); };
    XrSwapchain eyeSc[2], panelSc; std::vector<XrSwapchainImageD3D11KHR> eyeImg[2], panelImg;
    for (int e = 0; e < 2; e++) if (!makeChain(EW, EH, &eyeSc[e], &eyeImg[e])) { L("FAIL eye swapchain"); return 1; }
    if (!makeChain(PW, PH, &panelSc, &panelImg)) { L("FAIL panel swapchain"); return 1; }
    std::vector<ID3D11RenderTargetView*> rtv[2]; for (int e = 0; e < 2; e++) { rtv[e].assign(eyeImg[e].size(), nullptr);
        for (size_t i = 0; i < eyeImg[e].size(); i++) { D3D11_RENDER_TARGET_VIEW_DESC d{}; d.Format = (DXGI_FORMAT)fmt; d.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D; dev->CreateRenderTargetView(eyeImg[e][i].texture, &d, &rtv[e][i]); } }

    Panel panel; std::vector<uint32_t> rgba;
    Mode mode = Mode::Idle; ULONGLONG modeT0 = 0; std::vector<int16_t> last; bool recWas = false, playWas = false, rKey = false, pKey = false;
    int takes = 0;
    auto startRec = [&] { { std::lock_guard<std::mutex> g(mic.m); mic.rec.clear(); mic.recording = true; } mode = Mode::Recording; modeT0 = GetTickCount64(); L("recording"); };
    auto stopRec = [&] {
        { std::lock_guard<std::mutex> g(mic.m); mic.recording = false; last = mic.rec; }
        mode = Mode::Idle; takes++;
        float peak = 0; double sq = 0; for (int16_t s : last) { peak = std::max(peak, std::fabs(s / 32768.f)); sq += (double)s * s; }
        const double rmsDb = last.empty() ? -99 : 10 * std::log10(std::max(1e-12, sq / last.size() / 1073741824.0));
        char name[MAX_PATH]; SYSTEMTIME t; GetLocalTime(&t); snprintf(name, sizeof name, "%s\\micdemo_%04d%02d%02d-%02d%02d%02d.wav", wavDir.c_str(), t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
        saveWav(name, last); L("recorded %.1f s, peak %.1f dBFS, rms %.1f dBFS, saved %s", last.size() / (double)RATE, 20 * std::log10(std::max(1e-6f, peak)), rmsDb, name); };
    auto startPlay = [&] { if (last.empty()) { L("nothing recorded yet"); return; } player.start(last); mode = Mode::Playing; modeT0 = GetTickCount64(); L("playing back %.1f s", last.size() / (double)RATE); };
    if (autoSec) startRec();

    bool running = false, exiting = false; const ULONGLONG t0 = GetTickCount64(); uint64_t frames = 0;
    while (!exiting) {
        if (seconds > 0 && GetTickCount64() - t0 > (ULONGLONG)seconds * 1000) { L("done after %d s", seconds); if (running) { xrRequestExitSession(sess); seconds = 0; } else break; }
        for (;;) {
            XrEventDataBuffer ev{ XR_TYPE_EVENT_DATA_BUFFER }; if (xrPollEvent(inst, &ev) != XR_SUCCESS) break;
            if (ev.type != XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) continue;
            auto* e = (XrEventDataSessionStateChanged*)&ev;
            if (e->state == XR_SESSION_STATE_READY) { XrSessionBeginInfo bi{ XR_TYPE_SESSION_BEGIN_INFO }; bi.primaryViewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO; CK(xrBeginSession(sess, &bi)); running = true; L("session running"); }
            else if (e->state == XR_SESSION_STATE_STOPPING) { xrEndSession(sess); running = false; }
            else if (e->state == XR_SESSION_STATE_EXITING || e->state == XR_SESSION_STATE_LOSS_PENDING) exiting = true;
        }
        if (exiting) break;
        if (!running) { Sleep(10); continue; }

        XrFrameState fs{ XR_TYPE_FRAME_STATE }; XrFrameWaitInfo wi{ XR_TYPE_FRAME_WAIT_INFO }; CK(xrWaitFrame(sess, &wi, &fs));
        XrFrameBeginInfo bi{ XR_TYPE_FRAME_BEGIN_INFO }; CK(xrBeginFrame(sess, &bi));

        // input: the buttons, or the keyboard
        bool rec = false, play = false;
        { XrActiveActionSet as{ aset, XR_NULL_PATH }; XrActionsSyncInfo si{ XR_TYPE_ACTIONS_SYNC_INFO }; si.countActiveActionSets = 1; si.activeActionSets = &as;
          if (XR_SUCCEEDED(xrSyncActions(sess, &si))) for (int h = 0; h < 2; h++) {
              XrActionStateGetInfo gi{ XR_TYPE_ACTION_STATE_GET_INFO }; gi.subactionPath = hands[h]; XrActionStateBoolean st{ XR_TYPE_ACTION_STATE_BOOLEAN };
              gi.action = aRec; if (XR_SUCCEEDED(xrGetActionStateBoolean(sess, &gi, &st)) && st.isActive && st.currentState) rec = true;
              gi.action = aPlay; if (XR_SUCCEEDED(xrGetActionStateBoolean(sess, &gi, &st)) && st.isActive && st.currentState) play = true; } }
        const bool kr = (GetAsyncKeyState('R') & 0x8000) != 0, kp = (GetAsyncKeyState('P') & 0x8000) != 0;
        rec = rec || kr; play = play || kp;
        if (GetAsyncKeyState(VK_ESCAPE) & 0x8000) xrRequestExitSession(sess);
        if (!player.playing && mode == Mode::Playing) { mode = Mode::Idle; L("playback finished"); if (autoSec) startRec(); }
        const double elapsed = (GetTickCount64() - modeT0) / 1000.0;
        if (autoSec) { if (mode == Mode::Recording && elapsed >= autoSec) { stopRec(); startPlay(); } }
        else {
            if (rec && !recWas) { if (mode == Mode::Recording) stopRec(); else if (mode == Mode::Idle) startRec(); }
            if (play && !playWas) { if (mode == Mode::Playing) { player.end(); mode = Mode::Idle; } else if (mode == Mode::Idle) startPlay(); }
            if (mode == Mode::Recording && elapsed >= MAXSEC) stopRec();
        }
        recWas = rec; playWas = play;
        if (const int c = speech.cmd.exchange(0)) {
            if (c == 1 && mode == Mode::Idle) startRec(); else if (c == 2 && mode == Mode::Recording) stopRec(); else if (c == 3 && mode == Mode::Idle) startPlay();
            else if (c >= 4) tint = c - 3;
        }

        std::vector<XrCompositionLayerBaseHeader*> lay; XrCompositionLayerProjection proj{ XR_TYPE_COMPOSITION_LAYER_PROJECTION }; XrCompositionLayerProjectionView pv[2]; XrCompositionLayerQuad quad{ XR_TYPE_COMPOSITION_LAYER_QUAD };
        if (fs.shouldRender) {
            XrView views[2] = { { XR_TYPE_VIEW }, { XR_TYPE_VIEW } }; XrViewState vs{ XR_TYPE_VIEW_STATE }; XrViewLocateInfo li{ XR_TYPE_VIEW_LOCATE_INFO };
            li.viewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO; li.displayTime = fs.predictedDisplayTime; li.space = space; uint32_t vc;
            if (XR_SUCCEEDED(xrLocateViews(sess, &li, &vs, 2, &vc, views)) && vc == 2) {
                // the panel
                const float db = mic.db; const bool voice = mic.up && db > -45.f; float h[HIST]; int hp; { std::lock_guard<std::mutex> g(mic.m); memcpy(h, mic.hist, sizeof h); hp = mic.histPos; }
                static const COLORREF bgs[4] = { RGB(22, 25, 32), RGB(96, 24, 28), RGB(22, 80, 40), RGB(24, 44, 110) };
                panel.rect(0, 0, PW, PH, bgs[tint]); panel.rect(0, 0, PW, 8, RGB(60, 130, 230));
                panel.text(L"AirFrameXR microphone test", 40, 28, panel.fBig, RGB(240, 242, 248));
                panel.text(L"Diagnostic test application: what the headset's microphone delivers to this PC", 40, 84, panel.fSmall, RGB(150, 160, 178));
                { std::wstring s = L"Input: " + (mic.up ? mic.name : std::wstring(L"NO MICROPHONE (see the log)")); panel.text(s.c_str(), 40, 130, panel.fMid, mic.up ? RGB(200, 210, 225) : RGB(240, 90, 90)); }
                // level meter, -60 .. 0 dBFS
                const int bx = 40, by = 190, bw = PW - 80, bh = 46; panel.rect(bx, by, bw, bh, RGB(44, 49, 60));
                const float lv = std::max(0.f, std::min(1.f, (db + 60.f) / 60.f)); panel.rect(bx, by, (int)(bw * lv), bh, voice ? RGB(70, 200, 110) : RGB(95, 105, 125));
                { wchar_t s[64]; swprintf(s, 64, L"%.1f dBFS", mic.up ? db : -99.f); panel.text(s, bx + 12, by + 7, panel.fMid, RGB(255, 255, 255)); }
                panel.textRight(voice ? L"VOICE RECEIVED" : L"silence", bx + bw - 12, by + 7, panel.fMid, voice ? RGB(255, 255, 255) : RGB(190, 198, 212));
                // the last 3 seconds
                const int wy = 260, wh = 150; panel.rect(bx, wy, bw, wh, RGB(30, 34, 43));
                for (int i = 0; i < HIST; i++) {
                    const float v = std::min(1.f, std::sqrt(h[(hp + i) % HIST]) * 1.0f); const int bh2 = std::max(2, (int)(v * (wh - 8))); const int x = bx + i * bw / HIST;
                    panel.rect(x, wy + (wh - bh2) / 2, std::max(2, bw / HIST - 2), bh2, v > 0.12f ? RGB(90, 170, 255) : RGB(70, 80, 100)); }
                // state
                wchar_t st[128]; COLORREF sc = RGB(200, 210, 225);
                if (mode == Mode::Recording) { swprintf(st, 128, L"●  RECORDING   %.1f s", elapsed); sc = RGB(255, 90, 90); }
                else if (mode == Mode::Playing) { swprintf(st, 128, L"▶  PLAYING BACK   %.1f / %.1f s", std::min(elapsed, last.size() / (double)RATE), last.size() / (double)RATE); sc = RGB(110, 190, 255); }
                else if (!last.empty()) { swprintf(st, 128, L"Idle   last recording %.1f s (take %d)", last.size() / (double)RATE, takes); }
                else wcscpy(st, L"Idle   nothing recorded yet");
                panel.text(st, 40, 430, panel.fBig, sc);
                if (autoSec) { wchar_t s[128]; swprintf(s, 128, L"Automatic: record %d s, play it back, repeat. Speak while it records.", autoSec); panel.text(s, 40, 500, panel.fMid, RGB(200, 210, 225)); }
                else panel.text(L"A / X : record, press again to stop        B / Y : play back", 40, 500, panel.fMid, RGB(200, 210, 225));
                { std::wstring hd; ULONGLONG at; bool fin; { std::lock_guard<std::mutex> g(speech.m); hd = speech.heard; at = speech.heardAt; fin = speech.isFinal; }
                  const bool fresh = !hd.empty() && GetTickCount64() - at <= 10000;
                  panel.rect(0, 528, PW, 54, RGB(0, 0, 0));   // the subtitle bar
                  std::wstring line = !speech.up ? L"Live transcription: recognizer not running (see the log)" : !fresh ? L"Say: start recording / stop recording / play back / turn red / green / blue" : L"\u201C" + hd + (fin ? L"\u201D" : L"\u2026");
                  panel.text(line.c_str(), 40, 538, panel.fMid, fresh ? (fin ? RGB(255, 255, 255) : RGB(255, 235, 120)) : RGB(150, 160, 178)); }
                panel.text(L"Playback goes through the PC's normal audio output to the headset. Each recording is saved as a WAV in logs\\micdemo.", 40, 590, panel.fSmall, RGB(150, 160, 178));
                panel.toRgba(rgba);

                XrSwapchainImageAcquireInfo ai{ XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO }; XrSwapchainImageWaitInfo wt{ XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO }; wt.timeout = XR_INFINITE_DURATION; XrSwapchainImageReleaseInfo rl{ XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO }; uint32_t idx;
                CK(xrAcquireSwapchainImage(panelSc, &ai, &idx)); CK(xrWaitSwapchainImage(panelSc, &wt));
                ctx->UpdateSubresource(panelImg[idx].texture, 0, nullptr, rgba.data(), PW * 4, 0); ctx->Flush(); CK(xrReleaseSwapchainImage(panelSc, &rl));
                for (int e = 0; e < 2; e++) {
                    CK(xrAcquireSwapchainImage(eyeSc[e], &ai, &idx)); CK(xrWaitSwapchainImage(eyeSc[e], &wt));
                    static const float bgc[4][4] = { { 0.012f, 0.014f, 0.02f, 1.f }, { 0.12f, 0.01f, 0.01f, 1.f }, { 0.01f, 0.1f, 0.02f, 1.f }, { 0.01f, 0.03f, 0.14f, 1.f } }; const float* bg = bgc[tint]; if (rtv[e][idx]) ctx->ClearRenderTargetView(rtv[e][idx], bg); ctx->Flush(); CK(xrReleaseSwapchainImage(eyeSc[e], &rl));
                    pv[e].type = XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW; pv[e].pose = views[e].pose; pv[e].fov = views[e].fov; pv[e].subImage.swapchain = eyeSc[e]; pv[e].subImage.imageRect = { { 0, 0 }, { EW, EH } };
                }
                proj.space = space; proj.viewCount = 2; proj.views = pv; lay.push_back((XrCompositionLayerBaseHeader*)&proj);
                quad.space = viewSpace; quad.eyeVisibility = XR_EYE_VISIBILITY_BOTH; quad.subImage.swapchain = panelSc; quad.subImage.imageRect = { { 0, 0 }, { PW, PH } };
                quad.pose.orientation.w = 1; quad.pose.position = { 0.f, 0.f, -1.4f }; quad.size = { 1.4f, 1.4f * PH / PW }; lay.push_back((XrCompositionLayerBaseHeader*)&quad);
            }
        }
        XrFrameEndInfo fe{ XR_TYPE_FRAME_END_INFO }; fe.displayTime = fs.predictedDisplayTime; fe.environmentBlendMode = XR_ENVIRONMENT_BLEND_MODE_OPAQUE; fe.layerCount = (uint32_t)lay.size(); fe.layers = lay.data();
        CK(xrEndFrame(sess, &fe)); frames++;
    }
    if (mode == Mode::Recording) stopRec();
    L("ending after %llu frames", (unsigned long long)frames);
    player.end(); xrDestroySession(sess); xrDestroyInstance(inst);
    return 0;
}
