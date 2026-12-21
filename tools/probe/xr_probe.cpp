// Minimal D3D11 OpenXR lifecycle probe. Logs every step (flushed) to a file; exit code 0 = PASS.
// Usage: xr_probe.exe <logfile> [frames=60] [timeout_s=30] [pose_csv] [input_csv] [layer_test=0]
// layer_test=1 cycles through composition-layer phases of 90 frames each (see the phase table below).
// Synthetic load (env): XR_PROBE_CPU_MS = busy CPU time per frame before rendering, XR_PROBE_GPU_COPIES = full copies of a
// 4096x4096 RGBA16F texture per frame (GPU time), to model a heavy game (CPU and GPU work that only fit a frame when they overlap).
// XR_PROBE_LOAD shapes both over time: steady (default) | jitter:<pct> (uniform +-pct per frame) | spikes:<every>:<factor> (every
// n-th frame costs factor x) | fps:<lo>:<hi> (each frame's CPU time is 1000/uniform(lo,hi) ms; use XR_PROBE_CPU_MS=1) | ramp:<s> (0 -> 2x over s seconds, then back) | burst:<on_s>:<off_s> (full load / none alternating).
// XR_PROBE_TIMING_CSV = per-frame timing (frame, t_wait_return_ms, t_end_ms, load_factor): the game side of the pacing analysis.
// XR_PROBE_WORKLOAD = optional, complete per-frame CPU, stall and GPU trace: copies (memory traffic) and compute (arithmetic) (harness/pacing_load.py).
// XR_PROBE_MOVING=<amp deg>:<Hz>: with XR_PROBE_SCENE=dots, a rectangle swinging below the horizon ring (in-scene motion for the simrig judge).
// With input_csv it also reads Touch-profile input actions every frame (trigger/squeeze/buttons/thumbstick/grip pose) and
// fires haptics on both hands periodically.
// Each rendered frame stamps (frame_index+1) as 16 white/black 64x64 blocks in the top-left 1024x64 of the left eye
// image plus a mid-gray (linear 0.5 -> sRGB 188) 64x64 patch at x=1024, so a harness can read them back from the
// decoded stream. frame,yaw,x,y,z,predicted_display_time_ns of the head pose go to pose_csv.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <d3d11_1.h>
#include <dxgi1_2.h>
#include <cmath>
#include <cstdarg>
#include <functional>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <algorithm>
#include <random>
#include "trace_load.h"
// Run as fovgrid.exe (this exe renamed) it starts in that scene by itself and runs until the session ends.
// XR_PROBE_SCENE=fovgrid: a head-locked grid of true angles for comparing what two headsets show (see docs/FOV_GRID.md): black, a line every
// 5 deg (colour by 10 deg step: 10 red, 20 orange, 30 yellow, 40 green, 50 cyan, 60 blue, 70 violet, 80 magenta; the 5s dim grey), 0 deg white
// and thick, and a white border at the edge of the FoV the runtime declared. Angles are from each eye's own view axis, so both eyes show the same.
// XR_PROBE_FOVGRID=sweep (with the fovgrid scene, docs/FOV_CALIBRATION.md phase 1): the visible-window measurement. Head-locked black, one eye at a time, a white
// cross at the centre (gaze "fixed") and a bright dot that moves outward along a ray at XR_PROBE_SWEEP_DEG_S (default 1) degrees per second from XR_PROBE_SWEEP_START_DEG
// (25) in random ray order; pinch (either trigger) when it disappears. One CSV row per ray in XR_PROBE_SWEEP_CSV (default fov_sweep.csv, appended): eye, fit, gaze, theta, ecc, x, y
// in tangent space with x outward from the nose. XR_PROBE_SWEEP_FIT labels the run, XR_PROBE_SWEEP_GAZE=fixed|following, XR_PROBE_SWEEP_EYES=01|0|1, XR_PROBE_SWEEP_RAYS=24,
// XR_PROBE_SWEEP_LATENCY_MS=50 is subtracted from the pinch time.
// XR_PROBE_FOVGRID=outline XR_PROBE_OUTLINE=<csv eye,theta_deg,tan_r>: draws that polygon as a thin white line (the measured edge) to confirm it by eye.
// XR_PROBE_RECT=outer,inner,upper,lower (tangents) with outline mode: the candidate rectangle as a white line, mirrored per eye (outer = away from the nose), with a
// white cross at the centre; the measured polygon (if XR_PROBE_OUTLINE is given) is drawn green.
// XR_PROBE_SCENE=<file.vab>: render the benchmark scene (Littlest Tokyo in its textured room, animated) instead of the flat stamp
// background, with the runtime's view poses: a full OpenXR scene for the pacing lab without a game.
#define STB_IMAGE_IMPLEMENTATION
#define STBI_ONLY_PNG
#define STBI_ONLY_JPEG
#include "bench_scene.h"
#include <vector>
#include <mmsystem.h>   // MCI: the scene's music (winmm.lib)
#define XR_USE_GRAPHICS_API_D3D11
#define XR_USE_PLATFORM_WIN32
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>
#include "xr_tool.h"   // XR_PROBE_TOOL=fit: the calibration scene (docs/PLAN_CALIBRATION_UI.md; the interaction in fit_model.h)

static FILE* g_log;
static void L(const char* fmt, ...) {
    va_list a; va_start(a, fmt);
    SYSTEMTIME t; GetLocalTime(&t);
    fprintf(g_log, "%02d:%02d:%02d.%03d ", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
    vfprintf(g_log, fmt, a); fputc('\n', g_log); fflush(g_log);
    va_end(a);
}
static int fail(const char* what, XrResult r) { L("FAIL %s -> %d", what, (int)r); return 1; }
#define CK(x) do { XrResult r_ = (x); if (XR_FAILED(r_)) return fail(#x, r_); L("ok   %s", #x); } while (0)

static const char* stateName(XrSessionState s) {
    switch (s) {
    case XR_SESSION_STATE_IDLE: return "IDLE"; case XR_SESSION_STATE_READY: return "READY";
    case XR_SESSION_STATE_SYNCHRONIZED: return "SYNCHRONIZED"; case XR_SESSION_STATE_VISIBLE: return "VISIBLE";
    case XR_SESSION_STATE_FOCUSED: return "FOCUSED"; case XR_SESSION_STATE_STOPPING: return "STOPPING";
    case XR_SESSION_STATE_LOSS_PENDING: return "LOSS_PENDING"; case XR_SESSION_STATE_EXITING: return "EXITING";
    default: return "?"; }
}

int main(int argc, char** argv) {
    // XR_PROBE_FAKE_NVPRESENT=1 (lab, e2e_vrg_smooth_motion): load a harmless copy of version.dll named NvPresent64.dll before the session, so the streamer's
    // VR guard (which looks for NVIDIA Smooth Motion's module in the game's process) can be checked on a GPU without Smooth Motion
    if (getenv("XR_PROBE_FAKE_NVPRESENT")) {
        char tmp[MAX_PATH] = {}, sys[MAX_PATH] = {};
        GetTempPathA(MAX_PATH, tmp);
        GetSystemDirectoryA(sys, MAX_PATH);
        const std::string dst = std::string(tmp) + "NvPresent64.dll", src = std::string(sys) + "\\version.dll";
        CopyFileA(src.c_str(), dst.c_str(), FALSE);
        const HMODULE h = LoadLibraryA(dst.c_str());
        printf("fake NvPresent64.dll: %s\n", h ? "loaded" : "FAILED");
        fflush(stdout);
    }
    // Started as fovgrid.exe (a copy of this exe, double-click): the FoV grid scene, until the session ends, like a game
    char exePath[MAX_PATH] = {};
    GetModuleFileNameA(nullptr, exePath, MAX_PATH);
    const bool fovgridExe = strstr(exePath, "fovgrid") != nullptr || strstr(exePath, "FovGrid") != nullptr;
    if (fovgridExe && !getenv("XR_PROBE_SCENE")) _putenv_s("XR_PROBE_SCENE", "fovgrid");
    const char* logPath = argc > 1 ? argv[1] : (fovgridExe ? "fovgrid.log" : "xr_probe.log");
    int frames = argc > 2 ? atoi(argv[2]) : (fovgridExe ? 100000000 : 60);
    int timeoutS = argc > 3 ? atoi(argv[3]) : (fovgridExe ? 86400 : 30);
    const char* poseCsv = argc > 4 ? argv[4] : nullptr;
    FILE* poseF = poseCsv ? fopen(poseCsv, "w") : nullptr;
    // follow-the-frames markers: a magenta block at the projection of a world-fixed point, in both eyes, next to the 16-bit frame
    // counter in the left eye image; XR_PROBE_MARKERS_CSV logs where the app put it (what the view pose it used implies)
    FILE* markF = getenv("XR_PROBE_MARKERS_CSV") ? fopen(getenv("XR_PROBE_MARKERS_CSV"), "w") : nullptr;
    if (markF) fprintf(markF, "frame,eye,px,py,w,h,qx,qy,qz,qw,posx,posy,posz,tl,tr,tu,td,display_time,wall_ns\n");
    if (poseF) fprintf(poseF, "frame,yaw,x,y,z,display_time_ns\n");
    const char* inputCsv = (argc > 5 && strcmp(argv[5], "-") != 0) ? argv[5] : nullptr;
    FILE* inputF = inputCsv ? fopen(inputCsv, "w") : nullptr;
    // the last seven columns (2.0.3): the Steam Frame profile's d-pad, View and bumpers (XR_PROBE_FRAME_PROFILE=1; 0 otherwise)
    if (inputF) fprintf(inputF, "frame,display_time_ns,trigger_r,squeeze_l,a_r,x_l,stick_lx,stick_ly,rx,ry,rz,lx,ly,lz,pose_l_valid,pose_r_valid,haptics_sent,"
                                "dpad_up,dpad_down,dpad_left,dpad_right,view,bumper_l,bumper_r\n");
    g_log = fopen(logPath, "w");
    if (!g_log) return 2;
    const char* rt = getenv("XR_RUNTIME_JSON");
    L("start frames=%d timeout=%ds XR_RUNTIME_JSON=%s", frames, timeoutS, rt ? rt : "(unset)");
    ULONGLONG t0 = GetTickCount64();

    const int layerMode = argc > 6 ? atoi(argv[6]) : 0;   // 1: quads/cylinder/order, 2: also cube layers
    const bool layerTest = layerMode != 0;
    const bool cubeTest = layerMode == 2;
    std::vector<const char*> ext = { XR_KHR_D3D11_ENABLE_EXTENSION_NAME };
    if (layerTest) { ext.push_back(XR_KHR_COMPOSITION_LAYER_CYLINDER_EXTENSION_NAME); if (cubeTest) ext.push_back(XR_KHR_COMPOSITION_LAYER_CUBE_EXTENSION_NAME); }
    // XR_PROBE_FRAME_PROFILE=1 (2.0.3, docs/PLAN_CONTROLLER_DPAD.md): the Steam Frame controller's profile, as a game that supports it asks for it: the
    // extension when the runtime offers it, and the d-pad / View / bumpers bound in that profile only (the input log's last columns)
    bool frameProfile = false;
    if (getenv("XR_PROBE_FRAME_PROFILE")) {
        uint32_t ne = 0; xrEnumerateInstanceExtensionProperties(nullptr, 0, &ne, nullptr);
        std::vector<XrExtensionProperties> eps(ne, { XR_TYPE_EXTENSION_PROPERTIES });
        xrEnumerateInstanceExtensionProperties(nullptr, ne, &ne, eps.data());
        for (auto& e : eps) if (strcmp(e.extensionName, "XR_VALVE_frame_controller_interaction") == 0) frameProfile = true;
        if (frameProfile) ext.push_back("XR_VALVE_frame_controller_interaction");
        L("frame profile: XR_VALVE_frame_controller_interaction %s", frameProfile ? "offered, enabled" : "NOT offered by the runtime");
    }
    XrInstanceCreateInfo ici{ XR_TYPE_INSTANCE_CREATE_INFO };
    strcpy(ici.applicationInfo.applicationName, "xr_probe");
    ici.applicationInfo.apiVersion = XR_MAKE_VERSION(1, 0, 0); // 1.0: every runtime accepts it (SteamVR rejects the SDK's 1.1 with API_VERSION_UNSUPPORTED)
    ici.enabledExtensionCount = (uint32_t)ext.size(); ici.enabledExtensionNames = ext.data();
    XrInstance inst;
    CK(xrCreateInstance(&ici, &inst));
    XrInstanceProperties ip{ XR_TYPE_INSTANCE_PROPERTIES };
    CK(xrGetInstanceProperties(inst, &ip));
    L("runtime: %s %u.%u.%u", ip.runtimeName, XR_VERSION_MAJOR(ip.runtimeVersion), XR_VERSION_MINOR(ip.runtimeVersion), XR_VERSION_PATCH(ip.runtimeVersion));

    XrSystemGetInfo sgi{ XR_TYPE_SYSTEM_GET_INFO }; sgi.formFactor = XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY;
    XrSystemId sys;
    CK(xrGetSystem(inst, &sgi, &sys));
    XrSystemProperties sp{ XR_TYPE_SYSTEM_PROPERTIES };
    CK(xrGetSystemProperties(inst, sys, &sp));
    L("system: %s maxSwapchain %ux%u", sp.systemName, sp.graphicsProperties.maxSwapchainImageWidth, sp.graphicsProperties.maxSwapchainImageHeight);

    XrGraphicsRequirementsD3D11KHR req{ XR_TYPE_GRAPHICS_REQUIREMENTS_D3D11_KHR };
    PFN_xrGetD3D11GraphicsRequirementsKHR getReq;
    CK(xrGetInstanceProcAddr(inst, "xrGetD3D11GraphicsRequirementsKHR", (PFN_xrVoidFunction*)&getReq));
    CK(getReq(inst, sys, &req));

    ID3D11Device* dev = nullptr; ID3D11DeviceContext* ctx = nullptr;
    IDXGIFactory1* fac; CreateDXGIFactory1(__uuidof(IDXGIFactory1), (void**)&fac);
    IDXGIAdapter1* ad = nullptr;
    for (UINT i = 0; fac->EnumAdapters1(i, &ad) == S_OK; i++) {
        DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d);
        if (memcmp(&d.AdapterLuid, &req.adapterLuid, sizeof(LUID)) == 0) break;
        ad->Release(); ad = nullptr;
    }
    D3D_FEATURE_LEVEL fl = req.minFeatureLevel;
    HRESULT hr = D3D11CreateDevice(ad, ad ? D3D_DRIVER_TYPE_UNKNOWN : D3D_DRIVER_TYPE_HARDWARE, 0, 0, &fl, 1, D3D11_SDK_VERSION, &dev, nullptr, &ctx);
    if (FAILED(hr)) { L("FAIL D3D11CreateDevice 0x%08x", (unsigned)hr); return 1; }
    L("ok   D3D11CreateDevice");

    Scene scene; bool sceneOn = false;
    ID3D11DepthStencilView* sceneDsv[2] = {};
    UINT sceneDsvW[2] = {}, sceneDsvH[2] = {};
    // XR_PROBE_SCENE=dots: black sky, white rectangles every XR_PROBE_DOT_DEG (default 10) degrees on the horizon ring (world-fixed, drawn per eye from the
    // pose the app located: the simplest scene whose motion is known exactly: the follow-the-frames "judge" of a constant head rotation reads them)
    const bool dotsOn = getenv("XR_PROBE_SCENE") && strcmp(getenv("XR_PROBE_SCENE"), "dots") == 0;
    const bool fovgridOn = getenv("XR_PROBE_SCENE") && strcmp(getenv("XR_PROBE_SCENE"), "fovgrid") == 0;
    const char* fgMode = getenv("XR_PROBE_FOVGRID");
    const bool sweepOn = fovgridOn && fgMode && strcmp(fgMode, "sweep") == 0;
    const bool outlineOn = fovgridOn && fgMode && strcmp(fgMode, "outline") == 0;
    struct SweepRay { int eye; double theta; };
    std::vector<SweepRay> sweepRays; size_t sweepK = 0; int sweepPhase = 0;   // 0 waiting for the first pinch, 1 dwell, 2 dot moving, 3 done
    XrTime sweepT0 = 0, sweepDwellEnd = 0; bool sweepPressed = false;
    const double sweepSpeed = getenv("XR_PROBE_SWEEP_DEG_S") ? atof(getenv("XR_PROBE_SWEEP_DEG_S")) : 1.0;
    const double sweepStartDeg = getenv("XR_PROBE_SWEEP_START_DEG") ? atof(getenv("XR_PROBE_SWEEP_START_DEG")) : 25.0;
    const double sweepMaxDeg = 80.0;
    const double sweepLatencyS = (getenv("XR_PROBE_SWEEP_LATENCY_MS") ? atof(getenv("XR_PROBE_SWEEP_LATENCY_MS")) : 50.0) / 1000.0;
    const std::string sweepFit = getenv("XR_PROBE_SWEEP_FIT") ? getenv("XR_PROBE_SWEEP_FIT") : "1";
    const bool sweepFollowing = getenv("XR_PROBE_SWEEP_GAZE") && strcmp(getenv("XR_PROBE_SWEEP_GAZE"), "following") == 0;
    FILE* sweepF = nullptr;
    if (sweepOn) {
        const char* sp = getenv("XR_PROBE_SWEEP_CSV") ? getenv("XR_PROBE_SWEEP_CSV") : "fov_sweep.csv";
        const bool fresh = GetFileAttributesA(sp) == INVALID_FILE_ATTRIBUTES;
        sweepF = fopen(sp, "a");
        if (sweepF && fresh) fprintf(sweepF, "eye,fit,gaze,theta_deg,ecc_deg,tan_r,x_out,y,timeout,latency_ms,deg_s,display_time_ns\n");
        const char* eyes = getenv("XR_PROBE_SWEEP_EYES") ? getenv("XR_PROBE_SWEEP_EYES") : "01";
        const int nRays = getenv("XR_PROBE_SWEEP_RAYS") ? std::max(4, atoi(getenv("XR_PROBE_SWEEP_RAYS"))) : 24;
        std::mt19937 rng(getenv("XR_PROBE_SWEEP_SEED") ? (unsigned)atoi(getenv("XR_PROBE_SWEEP_SEED")) : (unsigned)GetTickCount64());
        for (const char* e = eyes; *e; e++) {
            if (*e != '0' && *e != '1') continue;
            std::vector<SweepRay> one;
            for (int k = 0; k < nRays; k++) one.push_back({ *e - '0', 360.0 * k / nRays });
            std::shuffle(one.begin(), one.end(), rng);
            sweepRays.insert(sweepRays.end(), one.begin(), one.end());
        }
    }
    float outlineRect[4] = {};   // outer, inner, upper, lower
    bool outlineRectOn = false;
    if (outlineOn && getenv("XR_PROBE_RECT")) outlineRectOn = sscanf(getenv("XR_PROBE_RECT"), "%f,%f,%f,%f", &outlineRect[0], &outlineRect[1], &outlineRect[2], &outlineRect[3]) == 4;
    std::vector<XMFLOAT2> outlinePoly[2];
    if (outlineOn) {
        if (const char* op = getenv("XR_PROBE_OUTLINE")) if (FILE* of = fopen(op, "r")) {
            char line[256]; int oe; double th, tr;
            while (fgets(line, sizeof line, of)) if (sscanf(line, "%d,%lf,%lf", &oe, &th, &tr) == 3 && (oe == 0 || oe == 1))
                outlinePoly[oe].push_back({ (float)(tr * cos(th * 3.14159265358979 / 180.0)), (float)(tr * sin(th * 3.14159265358979 / 180.0)) });
            fclose(of);
        }
        L("outline: %zu / %zu points", outlinePoly[0].size(), outlinePoly[1].size());
    }
    const double dotDeg = getenv("XR_PROBE_DOT_DEG") ? atof(getenv("XR_PROBE_DOT_DEG")) : 10.0;
    // XR_PROBE_MOVING=<amplitude deg>:<Hz>: a moving rectangle 7 deg below the horizon ring, swinging in world yaw as amp * sin(2 pi f t) with t =
    // the frame's predicted display time (so its motion is smooth in display time whatever the frame rate): the simrig viewer measures it on its own row and
    // harness/simrig/judge.py scores how smoothly in-scene motion reaches the display (repeated frames freeze it, generated frames should not)
    double movingAmp = 0, movingHz = 0;
    if (const char* mv = getenv("XR_PROBE_MOVING")) { movingAmp = atof(mv); if (const char* c = strchr(mv, ':')) movingHz = atof(c + 1); }
    // XR_PROBE_MOVING_CLOCK=wall: the marker's time is the wall clock at the frame's start (what a game engine's delta-time animation does), not the
    // predicted display time (quantised to the display grid; two frames can share one).
    const bool movingWall = getenv("XR_PROBE_MOVING_CLOCK") && strcmp(getenv("XR_PROBE_MOVING_CLOCK"), "wall") == 0;
    double movingWallT0 = 0.0, movingFrameStartMs = 0.0;
    long long movingT0 = 0;
    bool soundOn = false;
    if (const char* scenePath = (dotsOn || fovgridOn) ? nullptr : getenv("XR_PROBE_SCENE")) {
        std::string err;
        sceneOn = LoadScene(dev, ctx, scenePath, scene, err);
        if (sceneOn && !scene.room.count) MakeRoom(dev, scene);
        L("scene %s: %s", scenePath, sceneOn ? "loaded" : err.c_str());
        // the scene's music (Sakura Breeze, CC BY 3.0: THIRD_PARTY_NOTICES.md) loops through the Windows default output, like a game's sound: the audio lab and the wizard's
        // scene test hear it end to end. XR_PROBE_SOUND=<file> picks another file, XR_PROBE_SOUND=0 is silence; by default sakura_breeze.mp3 next to the scene file.
        if (sceneOn) {
            const char* sv = getenv("XR_PROBE_SOUND");
            std::string snd = sv ? sv : std::string(scenePath).substr(0, std::string(scenePath).find_last_of("\\/") + 1) + "sakura_breeze.mp3";
            if (!(sv && strcmp(sv, "0") == 0) && GetFileAttributesA(snd.c_str()) != INVALID_FILE_ATTRIBUTES) {
                char cmd[1024], ret[128];
                snprintf(cmd, sizeof cmd, "open \"%s\" type mpegvideo alias xrbgm", snd.c_str());
                MCIERROR e = mciSendStringA(cmd, ret, sizeof ret, nullptr);
                if (!e) e = mciSendStringA("play xrbgm repeat", ret, sizeof ret, nullptr);
                soundOn = !e;
                L("scene sound %s: %s", snd.c_str(), soundOn ? "playing" : "FAILED");
            }
        }
    }
    // the scene is normalised around the origin (~3 m); the benchmark looks at it from (0, 0.2, 1.9): put it where a standing
    // viewer at the mock headset's height (1.5 m) sees the same picture
    // A real headset's LOCAL space has an arbitrary origin and yaw (the tracking floor, the direction it was started in): the scene is re-placed once,
    // from the first valid head pose, 1.9 m ahead of where the head looks horizontally and 0.2 m below the eyes (the mock headset at 1.5 m facing -z gives this same default).
    XMMATRIX scenePlace = XMMatrixTranslation(0.f, 1.3f, -1.9f);
    bool sceneAtHead = false;
    // XR_PROBE_STICK_TURN=<deg/s>:<turn s>:<still s>: a game's stick turn. The scene turns about the vertical axis through the head while the views the
    // app submits stay the runtime's (the head pose does not carry the turn, as with a game's right stick), in display time, cycling: +rate for <turn s>,
    // still for <still s>, -rate, then +rate at once (a reversal), still. The frame generator's camera-turn lab switch is judged on it (e2e_fg_stick_turn_*).
    double stickRate = 0, stickOn = 1, stickOff = 0.5; long long stickT0 = 0;
    if (const char* st = getenv("XR_PROBE_STICK_TURN")) {
        stickRate = atof(st);
        if (const char* c = strchr(st, ':')) { stickOn = std::max(0.05, atof(c + 1)); if (const char* c2 = strchr(c + 1, ':')) stickOff = std::max(0.0, atof(c2 + 1)); }
        L("stick turn: %.0f deg/s, %.2f s turning, %.2f s still", stickRate, stickOn, stickOff);
    }
    auto stickYawDeg = [&](double t) {   // the integral of the cycle's rate up to t (seconds)
        const double dur[5] = { stickOn, stickOff, stickOn, stickOn, stickOff }, rate[5] = { stickRate, 0, -stickRate, stickRate, 0 };
        const double cyc = dur[0] + dur[1] + dur[2] + dur[3] + dur[4], perCycle = stickRate * stickOn;
        double y = std::floor(t / cyc) * perCycle, r = std::fmod(t, cyc);
        for (int k = 0; k < 5 && r > 0; k++) { const double d = std::min(r, dur[k]); y += rate[k] * d; r -= d; }
        return y;
    };

    XrGraphicsBindingD3D11KHR gb{ XR_TYPE_GRAPHICS_BINDING_D3D11_KHR }; gb.device = dev;
    XrSessionCreateInfo sci{ XR_TYPE_SESSION_CREATE_INFO }; sci.next = &gb; sci.systemId = sys;
    XrSession sess;
    CK(xrCreateSession(inst, &sci, &sess));

    XrReferenceSpaceCreateInfo rsi{ XR_TYPE_REFERENCE_SPACE_CREATE_INFO };
    // XR_PROBE_SPACE=stage: locate the views in the STAGE (floor level) space instead of LOCAL (eye level): what a game that thinks in absolute heights sees
    const bool stageSpace = getenv("XR_PROBE_SPACE") && strcmp(getenv("XR_PROBE_SPACE"), "stage") == 0;
    rsi.referenceSpaceType = stageSpace ? XR_REFERENCE_SPACE_TYPE_STAGE : XR_REFERENCE_SPACE_TYPE_LOCAL; rsi.poseInReferenceSpace.orientation.w = 1;
    L("reference space: %s", stageSpace ? "STAGE" : "LOCAL");
    XrSpace space;
    CK(xrCreateReferenceSpace(sess, &rsi, &space));
    XrSpace viewSpace{};
    { XrReferenceSpaceCreateInfo vi{ XR_TYPE_REFERENCE_SPACE_CREATE_INFO }; vi.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_VIEW; vi.poseInReferenceSpace.orientation.w = 1; CK(xrCreateReferenceSpace(sess, &vi, &viewSpace)); }
    int hapticsSent = 0;
    // synthetic load (see the header)
    const double loadCpuMs = getenv("XR_PROBE_CPU_MS") ? atof(getenv("XR_PROBE_CPU_MS")) : 0.0;
    const int loadGpuCopies = getenv("XR_PROBE_GPU_COPIES") ? atoi(getenv("XR_PROBE_GPU_COPIES")) : 0;
    const char* profile = getenv("XR_PROBE_WORKLOAD");
    std::vector<trace_load::Work> work;
    trace_load::GpuTimes queries;
    trace_load::AluLoad aluLoad;
    if (profile && !trace_load::read(profile, frames, work)) {
        L("FAIL invalid XR_PROBE_WORKLOAD at row %zu (need %d frames)", work.size() + 1, frames);
        return 1;
    }
    const bool traceCopies = std::any_of(work.begin(), work.end(), [](const auto& w) { return w.copies > 0; });
    const bool traceAlu = std::any_of(work.begin(), work.end(), [](const auto& w) { return w.alu > 0; });
    const bool traceGpu = traceCopies || traceAlu;
    // load pattern (see the header): a per-frame factor applied to both the CPU time and the GPU copies
    std::string loadPattern = getenv("XR_PROBE_LOAD") ? getenv("XR_PROBE_LOAD") : "steady";
    double lpA = 0, lpB = 0;
    { size_t c1 = loadPattern.find(':'); if (c1 != std::string::npos) { lpA = atof(loadPattern.c_str() + c1 + 1); size_t c2 = loadPattern.find(':', c1 + 1); if (c2 != std::string::npos) lpB = atof(loadPattern.c_str() + c2 + 1); loadPattern = loadPattern.substr(0, c1); } }
    uint64_t lpSeed = 0x9E3779B97F4A7C15ull;
    auto loadFactor = [&](int frame, double tSec) -> double {
        if (loadPattern == "jitter") { lpSeed ^= lpSeed << 13; lpSeed ^= lpSeed >> 7; lpSeed ^= lpSeed << 17; const double u = (double)(lpSeed >> 11) / 9007199254740992.0 * 2.0 - 1.0; return 1.0 + u * lpA / 100.0; }
        if (loadPattern == "fps") { lpSeed ^= lpSeed << 13; lpSeed ^= lpSeed >> 7; lpSeed ^= lpSeed << 17; const double u = (double)(lpSeed >> 11) / 9007199254740992.0; const double fps = lpA + u * (lpB - lpA); return (1000.0 / fps) / std::max(loadCpuMs, 0.001); } // frame time drawn from [lpA, lpB] fps (CPU_MS=1, no GPU copies)
        if (loadPattern == "spikes") { const int every = (int)std::max(1.0, lpA); return (frame % every == every - 1) ? std::max(1.0, lpB) : 1.0; }
        if (loadPattern == "ramp") { const double T = std::max(1.0, lpA); const double ph = fmod(tSec, 2 * T); return ph < T ? 1.0 + ph / T : 3.0 - ph / T; }
        if (loadPattern == "burst") { const double on = std::max(0.1, lpA), off = std::max(0.1, lpB); return fmod(tSec, on + off) < on ? 1.0 : 0.0; }
        return 1.0;
    };
    FILE* timingF = getenv("XR_PROBE_TIMING_CSV") ? fopen(getenv("XR_PROBE_TIMING_CSV"), "w") : nullptr;
    if (profile && !timingF) { L("FAIL trace needs XR_PROBE_TIMING_CSV"); return 1; }
    if (timingF) fprintf(timingF, "frame,display_time_ns,t_wait_return_ms,t_end_ms,load_factor%s\n",
                         profile ? ",cpu_ms,block_ms,gpu_copies,gpu_alu,post_ms,gpu_sample_frame,gpu_load_ms" : "");
    ID3D11Texture2D* loadTex[2] = {};
    if (profile ? traceCopies : loadGpuCopies > 0) {
        D3D11_TEXTURE2D_DESC td{}; td.Width = td.Height = 4096; td.MipLevels = td.ArraySize = 1; td.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT; td.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        dev->CreateTexture2D(&td, nullptr, &loadTex[0]); dev->CreateTexture2D(&td, nullptr, &loadTex[1]);
        if (traceCopies && (!loadTex[0] || !loadTex[1])) {
            L("FAIL could not create workload textures");
            return 1;
        }
    }
    if (traceGpu && !queries.init(dev)) {
        L("FAIL could not create workload timestamps");
        return 1;
    }
    if (traceAlu && !aluLoad.init(dev)) {
        L("FAIL could not build the compute workload (cs_5_0)");
        return 1;
    }
    if (profile) L("load trace: %zu rows, GPU timestamps %d (copies %d, compute %d)", work.size(), (int)traceGpu, (int)traceCopies, (int)traceAlu);
    else L("load cpu_ms=%.2f gpu_copies=%d pattern=%s (%.2f, %.2f)", loadCpuMs, loadGpuCopies, loadPattern.c_str(), lpA, lpB);
    LARGE_INTEGER qpf; QueryPerformanceFrequency(&qpf);
    auto qpcMs = [&] { LARGE_INTEGER t; QueryPerformanceCounter(&t); return (double)t.QuadPart * 1000.0 / (double)qpf.QuadPart; };
    double loopStartMs = 0;

    // ---- input actions (Touch profile), only when an input log was requested
    XrActionSet aset = XR_NULL_HANDLE; XrAction aTrigger{}, aSqueeze{}, aPrimary{}, aStick{}, aPose{}, aHaptic{};
    XrAction aFrame[7] = {};   // the Frame profile's d-pad up / down / left / right, View, left / right bumper
    const char* framePaths[7] = { "/user/hand/left/input/dpad_up/click", "/user/hand/left/input/dpad_down/click", "/user/hand/left/input/dpad_left/click",
                                  "/user/hand/left/input/dpad_right/click", "/user/hand/left/input/view/click", "/user/hand/left/input/bumper/click",
                                  "/user/hand/right/input/bumper/click" };
    std::string lastProfile;
    XrPath hands[2]; XrSpace handSpace[2] = {};
    if (inputF || sweepOn) {
        XrActionSetCreateInfo asci{ XR_TYPE_ACTION_SET_CREATE_INFO }; strcpy(asci.actionSetName, "gameplay"); strcpy(asci.localizedActionSetName, "Gameplay");
        CK(xrCreateActionSet(inst, &asci, &aset));
        xrStringToPath(inst, "/user/hand/left", &hands[0]); xrStringToPath(inst, "/user/hand/right", &hands[1]);
        auto mk = [&](const char* name, XrActionType type, XrAction* out) {
            XrActionCreateInfo ai{ XR_TYPE_ACTION_CREATE_INFO }; strcpy(ai.actionName, name); strcpy(ai.localizedActionName, name);
            ai.actionType = type; ai.countSubactionPaths = 2; ai.subactionPaths = hands; return xrCreateAction(aset, &ai, out); };
        CK(mk("trigger", XR_ACTION_TYPE_FLOAT_INPUT, &aTrigger)); CK(mk("squeeze", XR_ACTION_TYPE_FLOAT_INPUT, &aSqueeze));
        CK(mk("primary", XR_ACTION_TYPE_BOOLEAN_INPUT, &aPrimary)); CK(mk("stick", XR_ACTION_TYPE_VECTOR2F_INPUT, &aStick));
        CK(mk("pose", XR_ACTION_TYPE_POSE_INPUT, &aPose)); CK(mk("haptic", XR_ACTION_TYPE_VIBRATION_OUTPUT, &aHaptic));
        std::vector<XrActionSuggestedBinding> b;
        auto bind = [&](XrAction a, const char* path) { XrPath p; xrStringToPath(inst, path, &p); b.push_back({ a, p }); };
        bind(aTrigger, "/user/hand/left/input/trigger/value"); bind(aTrigger, "/user/hand/right/input/trigger/value");
        bind(aSqueeze, "/user/hand/left/input/squeeze/value"); bind(aSqueeze, "/user/hand/right/input/squeeze/value");
        bind(aPrimary, "/user/hand/left/input/x/click"); bind(aPrimary, "/user/hand/right/input/a/click");
        if (sweepOn) {   // the sweep takes any click as the answer: face buttons and stick clicks of both hands (the trigger is read separately)
            bind(aPrimary, "/user/hand/left/input/y/click"); bind(aPrimary, "/user/hand/right/input/b/click");
            bind(aPrimary, "/user/hand/left/input/thumbstick/click"); bind(aPrimary, "/user/hand/right/input/thumbstick/click");
        }
        bind(aStick, "/user/hand/left/input/thumbstick"); bind(aStick, "/user/hand/right/input/thumbstick");
        bind(aPose, "/user/hand/left/input/grip/pose"); bind(aPose, "/user/hand/right/input/grip/pose");
        bind(aHaptic, "/user/hand/left/output/haptic"); bind(aHaptic, "/user/hand/right/output/haptic");
        XrPath prof; xrStringToPath(inst, "/interaction_profiles/oculus/touch_controller", &prof);
        XrInteractionProfileSuggestedBinding sb{ XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING }; sb.interactionProfile = prof; sb.countSuggestedBindings = (uint32_t)b.size(); sb.suggestedBindings = b.data();
        CK(xrSuggestInteractionProfileBindings(inst, &sb));
        if (frameProfile) {
            std::vector<XrActionSuggestedBinding> fb;
            for (int k = 0; k < 7; k++) {
                char nm[32]; snprintf(nm, sizeof nm, "frame_%d", k);
                XrActionCreateInfo ai{ XR_TYPE_ACTION_CREATE_INFO }; strcpy(ai.actionName, nm); strcpy(ai.localizedActionName, nm); ai.actionType = XR_ACTION_TYPE_BOOLEAN_INPUT;
                CK(xrCreateAction(aset, &ai, &aFrame[k]));
                XrPath p; xrStringToPath(inst, framePaths[k], &p); fb.push_back({ aFrame[k], p });
            }
            XrPath fp; xrStringToPath(inst, "/interaction_profiles/valve/frame_controller_valve", &fp);
            XrInteractionProfileSuggestedBinding fsb{ XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING }; fsb.interactionProfile = fp; fsb.countSuggestedBindings = (uint32_t)fb.size(); fsb.suggestedBindings = fb.data();
            XrResult fr = xrSuggestInteractionProfileBindings(inst, &fsb);
            L("frame profile: %zu bindings suggested -> %d", fb.size(), (int)fr);
        }
    }

    if (inputF || sweepOn) {
        XrSessionActionSetsAttachInfo ai{ XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO }; ai.countActionSets = 1; ai.actionSets = &aset;
        CK(xrAttachSessionActionSets(sess, &ai));
        for (int h = 0; h < 2; h++) {
            XrActionSpaceCreateInfo si{ XR_TYPE_ACTION_SPACE_CREATE_INFO }; si.action = aPose; si.subactionPath = hands[h]; si.poseInActionSpace.orientation.w = 1;
            CK(xrCreateActionSpace(sess, &si, &handSpace[h]));
        }
    }
    uint32_t n; CK(xrEnumerateViewConfigurationViews(inst, sys, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, 0, &n, nullptr));
    std::vector<XrViewConfigurationView> vcv(n, { XR_TYPE_VIEW_CONFIGURATION_VIEW });
    CK(xrEnumerateViewConfigurationViews(inst, sys, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, n, &n, vcv.data()));
    L("views: %u, recommended %ux%u", n, vcv[0].recommendedImageRectWidth, vcv[0].recommendedImageRectHeight);

    CK(xrEnumerateSwapchainFormats(sess, 0, &n, nullptr));
    std::vector<int64_t> fmts(n);
    CK(xrEnumerateSwapchainFormats(sess, n, &n, fmts.data()));
    int64_t fmt = fmts[0];
    for (int64_t f : fmts) if (f == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB) fmt = f;
    L("swapchain formats: %u, using %lld", n, (long long)fmt);

    // Swapchain shapes that take VDXR's copy into a second OVR swapchain (harness scenarios e2e_probe_array*, e2e_probe_msaa):
    // XR_PROBE_ARRAY=1: one swapchain with an array slice per view (single-pass stereo, as Unity's single-pass instanced submits);
    // XR_PROBE_MSAA=<n>: n samples per pixel (VDXR resolves them; not with XR_PROBE_SCENE, whose depth buffer has one sample);
    // XR_PROBE_RESUBMIT=<k>: after each frame, k more wait / begin / end cycles resubmit the same layers without releasing an image
    // (a VR mod's duplicate cycle).
    const bool arrayMode = getenv("XR_PROBE_ARRAY") && atoi(getenv("XR_PROBE_ARRAY")) != 0;
    const uint32_t msaa = getenv("XR_PROBE_MSAA") ? (uint32_t)std::max(1, atoi(getenv("XR_PROBE_MSAA"))) : 1;
    const int resubmit = getenv("XR_PROBE_RESUBMIT") ? std::max(0, atoi(getenv("XR_PROBE_RESUBMIT"))) : 0;
    if (msaa > 1 && sceneOn) return fail("XR_PROBE_MSAA with XR_PROBE_SCENE", XR_ERROR_VALIDATION_FAILURE);
    if (arrayMode || msaa > 1 || resubmit) L("swapchain shape: %s, %u samples, %d resubmits per frame", arrayMode ? "one array (slice per view)" : "one per view", msaa, resubmit);
    std::vector<XrSwapchain> sc(vcv.size());
    std::vector<std::vector<XrSwapchainImageD3D11KHR>> imgs(vcv.size());
    for (size_t i = 0; i < vcv.size(); i++) {
        if (arrayMode && i > 0) {   // every view uses the first swapchain, slice i
            sc[i] = sc[0];
            imgs[i] = imgs[0];
            continue;
        }
        XrSwapchainCreateInfo si{ XR_TYPE_SWAPCHAIN_CREATE_INFO };
        si.usageFlags = XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT | XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        si.format = fmt; si.sampleCount = msaa; si.faceCount = 1; si.arraySize = arrayMode ? (uint32_t)vcv.size() : 1; si.mipCount = 1;
        si.width = vcv[i].recommendedImageRectWidth; si.height = vcv[i].recommendedImageRectHeight;
        CK(xrCreateSwapchain(sess, &si, &sc[i]));
        uint32_t c; CK(xrEnumerateSwapchainImages(sc[i], 0, &c, nullptr));
        imgs[i].assign(c, { XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR });
        CK(xrEnumerateSwapchainImages(sc[i], c, &c, (XrSwapchainImageBaseHeader*)imgs[i].data()));
        L("swapchain %zu: %u images", i, c);
    }
    int resubmitted = 0;

    // ---- composition-layer test resources: phases of 90 frames
    //  0 head-locked quad   1 world-locked rotated quad   2 cylinder   3 cube (behind a transparent projection layer)
    //  4 quad for the LEFT eye only   5 alpha-blended quad over an opaque one (sub-rect of the texture)
    struct LayerSwap { XrSwapchain sc{}; std::vector<XrSwapchainImageD3D11KHR> imgs; uint32_t w = 0, h = 0; };
    LayerSwap quadSw, alphaSw, cubeSw;
    auto makeLayerSwap = [&](LayerSwap& ls, uint32_t w, uint32_t h, uint32_t faces) -> int {
        XrSwapchainCreateInfo si{ XR_TYPE_SWAPCHAIN_CREATE_INFO };
        si.usageFlags = XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT | XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        si.format = fmt; si.sampleCount = 1; si.faceCount = faces; si.arraySize = 1; si.mipCount = 1; si.width = w; si.height = h;
        XrResult r2 = xrCreateSwapchain(sess, &si, &ls.sc); if (XR_FAILED(r2)) return fail("xrCreateSwapchain(layer)", r2);
        uint32_t c; xrEnumerateSwapchainImages(ls.sc, 0, &c, nullptr);
        ls.imgs.assign(c, { XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR });
        xrEnumerateSwapchainImages(ls.sc, c, &c, (XrSwapchainImageBaseHeader*)ls.imgs.data());
        ls.w = w; ls.h = h; return 0;
    };
    if (layerTest) {
        if (makeLayerSwap(quadSw, 512, 512, 1) || makeLayerSwap(alphaSw, 64, 64, 1) || (cubeTest && makeLayerSwap(cubeSw, 256, 256, 6))) return 1;
        L("layer test swapchains created");
    }
    // draws into the next image of a layer swapchain; fn gets one RTV per face (1 or 6) and the context
    auto drawLayerSwap = [&](LayerSwap& ls, const std::function<void(std::vector<ID3D11RenderTargetView*>&)>& fn) -> int {
        XrSwapchainImageAcquireInfo ai{ XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO }; uint32_t idx;
        XrResult r2 = xrAcquireSwapchainImage(ls.sc, &ai, &idx); if (XR_FAILED(r2)) return fail("acquire(layer)", r2);
        XrSwapchainImageWaitInfo wi{ XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO }; wi.timeout = XR_INFINITE_DURATION;
        r2 = xrWaitSwapchainImage(ls.sc, &wi); if (XR_FAILED(r2)) return fail("wait(layer)", r2);
        std::vector<ID3D11RenderTargetView*> rtvs;
        D3D11_TEXTURE2D_DESC td; ls.imgs[idx].texture->GetDesc(&td);
        for (UINT f = 0; f < td.ArraySize; f++) {
            D3D11_RENDER_TARGET_VIEW_DESC rd{}; rd.Format = (DXGI_FORMAT)fmt;
            if (td.ArraySize > 1) { rd.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2DARRAY; rd.Texture2DArray.FirstArraySlice = f; rd.Texture2DArray.ArraySize = 1; }
            else rd.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D;
            ID3D11RenderTargetView* v = nullptr; dev->CreateRenderTargetView(ls.imgs[idx].texture, &rd, &v); rtvs.push_back(v);
        }
        fn(rtvs);
        for (auto* v : rtvs) if (v) v->Release();
        ctx->Flush();
        XrSwapchainImageReleaseInfo rl{ XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO };
        r2 = xrReleaseSwapchainImage(ls.sc, &rl); if (XR_FAILED(r2)) return fail("release(layer)", r2);
        return 0;
    };
    auto pose = [](float x, float y, float z, float yawRad) { XrPosef p{}; p.orientation = { 0.f, sinf(yawRad / 2), 0.f, cosf(yawRad / 2) }; p.position = { x, y, z }; return p; };

    bool running = false, exiting = false; int done = 0; bool sawReady = false, sawSync = false;
    int rc = 0;
    XrTool tool; tool.Init(getenv("XR_PROBE_TOOL"), getenv("XR_PROBE_KEYS"));
    if (tool.On()) L("headset tool: %s (keys %s)", getenv("XR_PROBE_TOOL"), tool.scripted ? "scripted" : "keyboard");
    while (!exiting && !tool.quit && done < frames) {
        if (GetTickCount64() - t0 > (ULONGLONG)timeoutS * 1000) { L("FAIL timeout (done=%d/%d ready=%d)", done, frames, sawReady); rc = 3; break; }
        XrEventDataBuffer ev{ XR_TYPE_EVENT_DATA_BUFFER };
        XrResult pr = xrPollEvent(inst, &ev);
        if (pr == XR_SUCCESS) {
            if (ev.type == XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
                auto* e = (XrEventDataSessionStateChanged*)&ev;
                L("event: session state -> %s", stateName(e->state));
                if (e->state == XR_SESSION_STATE_READY) {
                    XrSessionBeginInfo bi{ XR_TYPE_SESSION_BEGIN_INFO }; bi.primaryViewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;
                    CK(xrBeginSession(sess, &bi)); running = true; sawReady = true;
                } else if (e->state == XR_SESSION_STATE_SYNCHRONIZED) sawSync = true;
                else if (e->state == XR_SESSION_STATE_STOPPING) { CK(xrEndSession(sess)); running = false; }
                else if (e->state == XR_SESSION_STATE_EXITING || e->state == XR_SESSION_STATE_LOSS_PENDING) exiting = true;
            } else L("event: type %d", (int)ev.type);
            continue;
        }
        if (!running) { Sleep(10); continue; }

        XrFrameState fs{ XR_TYPE_FRAME_STATE };
        XrResult r = xrWaitFrame(sess, nullptr, &fs);
        if (XR_FAILED(r)) return fail("xrWaitFrame", r);
        r = xrBeginFrame(sess, nullptr);
        if (XR_FAILED(r)) return fail("xrBeginFrame", r);
        if (done == 0) loopStartMs = qpcMs();
        const double tWaitRet = qpcMs();
        movingFrameStartMs = tWaitRet;
        const double lf = profile ? 1.0 : loadFactor(done, (tWaitRet - loopStartMs) / 1000.0);
        double cpuMs = 0, blockMs = 0, postMs = 0, gpuMs = -1;
        int sampled = 0;
        if (profile) {
            const auto& w = work.at(done);
            auto busy = [&](int us) {
                const double start = qpcMs();
                while (qpcMs() - start < us * 0.001) YieldProcessor();
                return qpcMs() - start;
            };
            cpuMs = busy(w.cpuUs);
            if (w.blockMs) {
                const double start = qpcMs();
                Sleep(w.blockMs);
                blockMs = qpcMs() - start;
            }
            if (traceGpu) {
                auto slot = queries.begin(ctx, done + 1, sampled, gpuMs);
                for (int k = 0; k < w.copies; ++k) ctx->CopyResource(loadTex[(k + 1) & 1], loadTex[k & 1]);
                aluLoad.run(ctx, w.alu);
                queries.end(ctx, slot);
            }
            postMs = busy(w.postUs);
        } else {
            if (loadCpuMs > 0 && lf > 0) { const double t = qpcMs(); while (qpcMs() - t < loadCpuMs * lf) YieldProcessor(); }
            if (loadTex[0] && loadTex[1]) { const int n = (int)(loadGpuCopies * lf + 0.5); for (int k = 0; k < n; k++) ctx->CopyResource(loadTex[(k + 1) & 1], loadTex[k & 1]); }
        }
        if (inputF) {
            XrActiveActionSet act{ aset, XR_NULL_PATH }; XrActionsSyncInfo syn{ XR_TYPE_ACTIONS_SYNC_INFO }; syn.countActiveActionSets = 1; syn.activeActionSets = &act;
            xrSyncActions(sess, &syn);
            auto getF = [&](XrAction a, int h) { XrActionStateGetInfo gi{ XR_TYPE_ACTION_STATE_GET_INFO }; gi.action = a; gi.subactionPath = hands[h]; XrActionStateFloat st{ XR_TYPE_ACTION_STATE_FLOAT }; xrGetActionStateFloat(sess, &gi, &st); return st.currentState; };
            auto getB = [&](XrAction a, int h) { XrActionStateGetInfo gi{ XR_TYPE_ACTION_STATE_GET_INFO }; gi.action = a; gi.subactionPath = hands[h]; XrActionStateBoolean st{ XR_TYPE_ACTION_STATE_BOOLEAN }; xrGetActionStateBoolean(sess, &gi, &st); return (int)st.currentState; };
            XrActionStateGetInfo gs{ XR_TYPE_ACTION_STATE_GET_INFO }; gs.action = aStick; gs.subactionPath = hands[0]; XrActionStateVector2f sv{ XR_TYPE_ACTION_STATE_VECTOR2F }; xrGetActionStateVector2f(sess, &gs, &sv);
            XrSpaceLocation loc[2] = { { XR_TYPE_SPACE_LOCATION }, { XR_TYPE_SPACE_LOCATION } };
            for (int h = 0; h < 2; h++) xrLocateSpace(handSpace[h], space, fs.predictedDisplayTime, &loc[h]);
            const bool vl = (loc[0].locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT) != 0, vr = (loc[1].locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT) != 0;
            // periodic haptics: right hand every 90 frames, left hand offset by 45
            if (done % 90 == 10 || done % 90 == 55) {
                const int h = (done % 90 == 10) ? 1 : 0;
                XrHapticVibration hv{ XR_TYPE_HAPTIC_VIBRATION }; hv.amplitude = h ? 0.8f : 0.5f; hv.frequency = XR_FREQUENCY_UNSPECIFIED; hv.duration = 60000000;
                XrHapticActionInfo hi{ XR_TYPE_HAPTIC_ACTION_INFO }; hi.action = aHaptic; hi.subactionPath = hands[h];
                if (XR_SUCCEEDED(xrApplyHapticFeedback(sess, &hi, (XrHapticBaseHeader*)&hv))) hapticsSent++;
            }
            int fbits[7] = {};
            if (frameProfile) {
                for (int k = 0; k < 7; k++) {
                    XrActionStateGetInfo gi{ XR_TYPE_ACTION_STATE_GET_INFO }; gi.action = aFrame[k];
                    XrActionStateBoolean st{ XR_TYPE_ACTION_STATE_BOOLEAN };
                    if (XR_SUCCEEDED(xrGetActionStateBoolean(sess, &gi, &st))) fbits[k] = st.isActive && st.currentState ? 1 : 0;
                }
                XrInteractionProfileState ps{ XR_TYPE_INTERACTION_PROFILE_STATE };
                if (XR_SUCCEEDED(xrGetCurrentInteractionProfile(sess, hands[0], &ps))) {
                    char buf[XR_MAX_PATH_LENGTH] = ""; uint32_t len = 0;
                    if (ps.interactionProfile != XR_NULL_PATH) xrPathToString(inst, ps.interactionProfile, sizeof buf, &len, buf);
                    if (lastProfile != buf) { lastProfile = buf; L("interaction profile, left hand: %s", buf[0] ? buf : "(none)"); }
                }
            }
            fprintf(inputF, "%d,%lld,%.5f,%.5f,%d,%d,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d\n", done + 1, (long long)fs.predictedDisplayTime,
                getF(aTrigger, 1), getF(aSqueeze, 0), getB(aPrimary, 1), getB(aPrimary, 0), sv.currentState.x, sv.currentState.y,
                loc[1].pose.position.x, loc[1].pose.position.y, loc[1].pose.position.z, loc[0].pose.position.x, loc[0].pose.position.y, loc[0].pose.position.z,
                vl, vr, hapticsSent, fbits[0], fbits[1], fbits[2], fbits[3], fbits[4], fbits[5], fbits[6]);
            fflush(inputF);
        }

        double sweepEcc = -1.0; int sweepEye = -1; double sweepTheta = 0.0; bool sweepCross = false;
        if (sweepOn) {
            XrActiveActionSet act{ aset, XR_NULL_PATH }; XrActionsSyncInfo syn{ XR_TYPE_ACTIONS_SYNC_INFO }; syn.countActiveActionSets = 1; syn.activeActionSets = &act;
            xrSyncActions(sess, &syn);
            float trig = 0.f, th2[2] = { 0.f, 0.f };
            for (int h = 0; h < 2; h++) { XrActionStateGetInfo gi{ XR_TYPE_ACTION_STATE_GET_INFO }; gi.action = aTrigger; gi.subactionPath = hands[h]; XrActionStateFloat st{ XR_TYPE_ACTION_STATE_FLOAT }; xrGetActionStateFloat(sess, &gi, &st); th2[h] = st.currentState; trig = std::max(trig, st.currentState); }
            for (int h = 0; h < 2; h++) { XrActionStateGetInfo gi{ XR_TYPE_ACTION_STATE_GET_INFO }; gi.action = aPrimary; gi.subactionPath = hands[h]; XrActionStateBoolean st{ XR_TYPE_ACTION_STATE_BOOLEAN }; xrGetActionStateBoolean(sess, &gi, &st); if (st.currentState) { trig = 1.f; th2[h] = std::max(th2[h], 0.99f); } }
            const bool wasPressed = sweepPressed;
            if (trig > 0.8f) sweepPressed = true; else if (trig < 0.5f) sweepPressed = false;
            const bool edge = sweepPressed && !wasPressed;
            if (sweepPressed != wasPressed) L("sweep: trigger %s left %.2f right %.2f (phase %d)", sweepPressed ? "DOWN" : "up", th2[0], th2[1], sweepPhase);
            const XrTime now = fs.predictedDisplayTime;
            auto secs = [](XrTime a, XrTime b) { return (double)(a - b) / 1e9; };
            auto nextRay = [&] {
                sweepK++;
                if (sweepK >= sweepRays.size()) { sweepPhase = 3; L("sweep: done, %zu rays", sweepRays.size()); return; }
                sweepPhase = 1; sweepDwellEnd = now + (XrTime)((sweepRays[sweepK].eye != sweepRays[sweepK - 1].eye ? 10.0 : 1.5) * 1e9);
                if (sweepRays[sweepK].eye != sweepRays[sweepK - 1].eye) L("sweep: switch to eye %d", sweepRays[sweepK].eye);
            };
            if (sweepRays.empty()) sweepPhase = 3;
            if (sweepPhase == 0 && edge) { sweepPhase = 1; sweepDwellEnd = now + (XrTime)(2.0e9); L("sweep: start, %zu rays, fit %s, gaze %s", sweepRays.size(), sweepFit.c_str(), sweepFollowing ? "following" : "fixed"); }
            else if (sweepPhase == 1 && now >= sweepDwellEnd) { sweepPhase = 2; sweepT0 = now; }
            if (sweepPhase == 2) {
                const double el = secs(now, sweepT0), ecc = sweepStartDeg + sweepSpeed * el;
                const SweepRay& ry = sweepRays[sweepK];
                const bool timeout = ecc > sweepMaxDeg;
                if ((edge && el > 0.5) || timeout) {
                    const double eccP = timeout ? sweepMaxDeg : sweepStartDeg + sweepSpeed * (el - sweepLatencyS), tr = tan(eccP * 3.14159265358979 / 180.0), th = ry.theta * 3.14159265358979 / 180.0;
                    if (sweepF) { fprintf(sweepF, "%d,%s,%s,%.1f,%.3f,%.5f,%.5f,%.5f,%d,%.0f,%.2f,%lld\n", ry.eye, sweepFit.c_str(), sweepFollowing ? "following" : "fixed", ry.theta, eccP, tr, tr * cos(th), tr * sin(th), timeout ? 1 : 0, sweepLatencyS * 1000.0, sweepSpeed, (long long)now); fflush(sweepF); }
                    L("sweep: eye %d theta %.0f gone at %.2f deg%s (%zu/%zu)", ry.eye, ry.theta, eccP, timeout ? " TIMEOUT" : "", sweepK + 1, sweepRays.size());
                    nextRay();
                } else { sweepEcc = ecc; }
            }
            if (sweepPhase <= 2) { sweepEye = sweepRays[sweepK].eye; sweepTheta = sweepRays[sweepK].theta; sweepCross = sweepPhase < 2 || !sweepFollowing; }
        }

        std::vector<XrCompositionLayerProjectionView> pv(vcv.size(), { XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW });
        XrCompositionLayerProjection layer{ XR_TYPE_COMPOSITION_LAYER_PROJECTION };
        std::vector<const XrCompositionLayerBaseHeader*> lay;
        XrCompositionLayerQuad q1{ XR_TYPE_COMPOSITION_LAYER_QUAD }, q2{ XR_TYPE_COMPOSITION_LAYER_QUAD };
        XrCompositionLayerCylinderKHR cylL{ XR_TYPE_COMPOSITION_LAYER_CYLINDER_KHR };
        XrCompositionLayerCubeKHR cubeL{ XR_TYPE_COMPOSITION_LAYER_CUBE_KHR };
        uint32_t nl = 0;
        if (fs.shouldRender) {
            XrViewLocateInfo li{ XR_TYPE_VIEW_LOCATE_INFO };
            li.viewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO; li.displayTime = fs.predictedDisplayTime; li.space = space;
            XrViewState vs{ XR_TYPE_VIEW_STATE }; std::vector<XrView> views(vcv.size(), { XR_TYPE_VIEW }); uint32_t vc;
            r = xrLocateViews(sess, &li, &vs, (uint32_t)views.size(), &vc, views.data());
            if (XR_FAILED(r)) return fail("xrLocateViews", r);
            static bool fovLogged = false;
            if (!fovLogged && vc >= 2 && (vs.viewStateFlags & XR_VIEW_STATE_POSITION_VALID_BIT)) {   // the field of view the runtime tells the app (the harness compares it with the headset's)
                fovLogged = true;
                for (uint32_t k = 0; k < 2; k++)
                    L("view fov tan eye %u: L %.4f R %.4f U %.4f D %.4f pos %.4f %.4f %.4f", k, -tanf(views[k].fov.angleLeft), tanf(views[k].fov.angleRight), tanf(views[k].fov.angleUp), -tanf(views[k].fov.angleDown),
                      views[k].pose.position.x, views[k].pose.position.y, views[k].pose.position.z);
            }
            if (done % 20 == 0) L("frame %d: viewState 0x%llx pos(%.3f %.3f %.3f) period %lld ns", done, (unsigned long long)vs.viewStateFlags,
                views[0].pose.position.x, views[0].pose.position.y, views[0].pose.position.z, (long long)fs.predictedDisplayPeriod);
            if (poseF) {
                const XrQuaternionf q = views[0].pose.orientation;
                const double yaw = atan2(2.0 * (q.w * q.y + q.x * q.z), 1.0 - 2.0 * (q.y * q.y + q.x * q.x));
                fprintf(poseF, "%d,%.6f,%.5f,%.5f,%.5f,%lld\n", done + 1, yaw, views[0].pose.position.x, views[0].pose.position.y, views[0].pose.position.z, (long long)fs.predictedDisplayTime);
                fflush(poseF);
            }
            // Recenter, as games and mods offer: once 1 s after the first placement (a headset's first valid pose can be before its tracking settled: a Quest
            // put the scene's walls around the head), and on F8 at any time. The scene is placed again from the head's pose of that moment.
            static double placedAt = 0; static bool recenteredOnce = false, f8Was = false;
            bool recenterNow = false;
            if (sceneOn && sceneAtHead) {
                const bool f8 = (GetAsyncKeyState(VK_F8) & 0x8000) != 0;
                // XR_PROBE_REPLACE_EVERY_S=<s>: placed again every s seconds (lab: the streamer's height calibration moves the head's y by 1.5 m a few seconds in; a scene placed
                // before it ends up 1.5 m off, the camera in the ceiling: a cheap, easy-to-encode picture in one build and the facade in another, 2026-11-30)
                static const double replaceEveryMs = getenv("XR_PROBE_REPLACE_EVERY_S") ? atof(getenv("XR_PROBE_REPLACE_EVERY_S")) * 1000.0 : 0.0;
                if (!recenteredOnce && qpcMs() - placedAt >= 1000.0) { recenteredOnce = true; recenterNow = true; }
                else if (replaceEveryMs > 0 && qpcMs() - placedAt >= replaceEveryMs) recenterNow = true;
                else if (f8 && !f8Was) recenterNow = true;
                f8Was = f8;
            }
            if (sceneOn && (!sceneAtHead || recenterNow) && (vs.viewStateFlags & XR_VIEW_STATE_POSITION_VALID_BIT) && (vs.viewStateFlags & XR_VIEW_STATE_ORIENTATION_VALID_BIT)) {
                const XrPosef& hp = views[0].pose;
                const float qx = hp.orientation.x, qy = hp.orientation.y, qz = hp.orientation.z, qw = hp.orientation.w;
                // horizontal forward = the view's -z axis projected on the floor plane (a head looking straight down keeps the previous placement)
                const float fx = -(2.f * (qx * qz + qw * qy)), fz = -(1.f - 2.f * (qx * qx + qy * qy));
                const float n = sqrtf(fx * fx + fz * fz);
                if (n > 0.2f) {
                    const float dx = fx / n, dz = fz / n;
                    // the scene's -z axis must point along (dx, dz): rotate about y by the yaw that maps (0,-1) to it
                    const float yaw = atan2f(dx, -dz);
                    scenePlace = XMMatrixRotationY(yaw) * XMMatrixTranslation(hp.position.x + dx * 1.9f, hp.position.y - 0.2f, hp.position.z + dz * 1.9f);
                    sceneAtHead = true;
                    placedAt = qpcMs();
                    L("scene placed at the head: eyes (%.2f %.2f %.2f), facing yaw %.0f deg", hp.position.x, hp.position.y, hp.position.z, yaw * 57.29578f);
                }
            }
            if (tool.On() && views.size() >= 2) { XrFovf tf[2] = { views[0].fov, views[1].fov }; tool.Update(done, qpcMs(), tf); }
            SceneFrame sceneFrame;
            XMMATRIX placeNow = scenePlace;   // with a stick turn: the scene turned about the vertical axis through the head
            if (stickRate != 0 && !views.empty()) {
                if (stickT0 == 0) stickT0 = (long long)fs.predictedDisplayTime;
                const double ts = (double)((long long)fs.predictedDisplayTime - stickT0) * 1e-9;
                const XrVector3f& hp = views[0].pose.position;
                placeNow = scenePlace * XMMatrixTranslation(-hp.x, 0, -hp.z) * XMMatrixRotationY((float)(stickYawDeg(ts) * 3.14159265358979 / 180.0)) * XMMatrixTranslation(hp.x, 0, hp.z);
            }
            if (sceneOn) BeginSceneFrame(scene, ctx, (qpcMs() - loopStartMs) / 1000.0, sceneFrame, placeNow);
            uint32_t idx = 0;
            for (size_t i = 0; i < vcv.size(); i++) {
                if (!arrayMode || i == 0) {   // an array swapchain is acquired once for all its slices
                    XrSwapchainImageAcquireInfo ai{ XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO };
                    r = xrAcquireSwapchainImage(sc[i], &ai, &idx); if (XR_FAILED(r)) return fail("xrAcquireSwapchainImage", r);
                    XrSwapchainImageWaitInfo wi{ XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO }; wi.timeout = XR_INFINITE_DURATION;
                    r = xrWaitSwapchainImage(sc[i], &wi); if (XR_FAILED(r)) return fail("xrWaitSwapchainImage", r);
                }
                // stamp: dark background, 16 counter blocks and a gray patch in the left eye image
                ID3D11RenderTargetView* rtv = nullptr;
                D3D11_RENDER_TARGET_VIEW_DESC rd{}; rd.Format = (DXGI_FORMAT)fmt;
                if (arrayMode && msaa > 1) {
                    rd.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY; rd.Texture2DMSArray.FirstArraySlice = (UINT)i; rd.Texture2DMSArray.ArraySize = 1;
                } else if (arrayMode) {
                    rd.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2DARRAY; rd.Texture2DArray.FirstArraySlice = (UINT)i; rd.Texture2DArray.ArraySize = 1;
                } else {
                    rd.ViewDimension = msaa > 1 ? D3D11_RTV_DIMENSION_TEXTURE2DMS : D3D11_RTV_DIMENSION_TEXTURE2D;
                }
                if (SUCCEEDED(dev->CreateRenderTargetView(imgs[i][idx].texture, &rd, &rtv))) {
                    float bg[4] = { 0.02f, 0.02f, 0.02f + (i ? 0.1f : 0.f), 1 };
                    if (cubeTest && (done / 90) % 6 == 3) { bg[0] = bg[1] = bg[2] = bg[3] = 0.f; }   // cube phase: transparent, cube is drawn behind
                    if (sceneOn && i < 2) {
                        D3D11_TEXTURE2D_DESC td{}; imgs[i][idx].texture->GetDesc(&td);
                        if (!sceneDsv[i] || sceneDsvW[i] != td.Width || sceneDsvH[i] != td.Height) {
                            if (sceneDsv[i]) { sceneDsv[i]->Release(); sceneDsv[i] = nullptr; }
                            D3D11_TEXTURE2D_DESC dd{}; dd.Width = td.Width; dd.Height = td.Height; dd.MipLevels = 1; dd.ArraySize = 1;
                            dd.Format = DXGI_FORMAT_D32_FLOAT; dd.SampleDesc.Count = 1; dd.Usage = D3D11_USAGE_DEFAULT; dd.BindFlags = D3D11_BIND_DEPTH_STENCIL;
                            ID3D11Texture2D* dt = nullptr;
                            if (SUCCEEDED(dev->CreateTexture2D(&dd, nullptr, &dt))) { dev->CreateDepthStencilView(dt, nullptr, &sceneDsv[i]); dt->Release(); }
                            sceneDsvW[i] = td.Width; sceneDsvH[i] = td.Height;
                        }
                        const float sky[4] = { 0.62f, 0.72f, 0.82f, 1 };
                        ctx->ClearRenderTargetView(rtv, sky);
                        if (sceneDsv[i]) {
                            ctx->ClearDepthStencilView(sceneDsv[i], D3D11_CLEAR_DEPTH, 1, 0);
                            ctx->OMSetRenderTargets(1, &rtv, sceneDsv[i]);
                            const XrPosef& xp = views[i].pose; const XrFovf& xf = views[i].fov;
                            const XMMATRIX pose = XMMatrixRotationQuaternion(XMVectorSet(xp.orientation.x, xp.orientation.y, xp.orientation.z, xp.orientation.w))
                                                * XMMatrixTranslation(xp.position.x, xp.position.y, xp.position.z);
                            const float tan4[4] = { -tanf(xf.angleLeft), tanf(xf.angleRight), tanf(xf.angleUp), -tanf(xf.angleDown) };
                            const XMMATRIX vp = XMMatrixInverse(nullptr, pose) * Projection(tan4, 0.05f, 100.f);
                            D3D11_VIEWPORT v{ 0, 0, (float)td.Width, (float)td.Height, 0, 1 };
                            // XR_PROBE_SCENE_PASSES=n: the scene drawn n times (depth cleared between): GPU work that follows the render size, as a game's does
                            static const int scenePasses = getenv("XR_PROBE_SCENE_PASSES") ? std::max(1, atoi(getenv("XR_PROBE_SCENE_PASSES"))) : 1;
                            for (int pass = 0; pass < scenePasses; pass++) {
                                if (pass) ctx->ClearDepthStencilView(sceneDsv[i], D3D11_CLEAR_DEPTH, 1, 0);
                                DrawSceneEye(scene, ctx, sceneFrame, v, vp, placeNow);
                            }
                            ID3D11RenderTargetView* none = nullptr;
                            ctx->OMSetRenderTargets(1, &none, nullptr);
                        }
                    } else {
                        ctx->ClearRenderTargetView(rtv, bg);
                    }
                    if (dotsOn && i < 2) {
                        D3D11_TEXTURE2D_DESC dt{}; imgs[i][idx].texture->GetDesc(&dt);
                        const XrPosef& dp = views[i].pose; const XrFovf& df = views[i].fov;
                        const XMVECTOR dq = XMVectorSet(dp.orientation.x, dp.orientation.y, dp.orientation.z, dp.orientation.w);
                        const XMMATRIX dpose = XMMatrixRotationQuaternion(dq) * XMMatrixTranslation(dp.position.x, dp.position.y, dp.position.z);
                        const XMMATRIX dview = XMMatrixInverse(nullptr, dpose);
                        const float dtl = -tanf(df.angleLeft), dtr = tanf(df.angleRight), dtu = tanf(df.angleUp), dtd = -tanf(df.angleDown);
                        const float pxPerTanX = (float)dt.Width / (dtl + dtr), pxPerTanY = (float)dt.Height / (dtu + dtd);
                        ID3D11DeviceContext1* dc = nullptr;
                        if (SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&dc))) {
                            const float black[4] = { 0, 0, 0, 1 }, white[4] = { 1, 1, 1, 1 };
                            ctx->ClearRenderTargetView(rtv, black);
                            const int n = (int)(360.0 / dotDeg + 0.5);
                            for (int k = 0; k < n; k++) {
                                const double th = k * dotDeg * 3.14159265358979 / 180.0;
                                // a point 3 m away on the horizon ring around the world origin's height (the head's own height: the ring is level with the eyes)
                                const XMVECTOR wp = XMVectorSet((float)(3.0 * sin(th)), dp.position.y, (float)(-3.0 * cos(th)), 1.f);
                                const XMVECTOR vv = XMVector3TransformCoord(wp, dview);
                                const float vx = XMVectorGetX(vv), vy = XMVectorGetY(vv), vz = XMVectorGetZ(vv);
                                if (vz > -0.1f) continue;                                  // behind the eye
                                const float tx = vx / -vz, ty = vy / -vz;
                                const float cx = (tx + dtl) * pxPerTanX, cy = (1.f - (ty + dtd) / (dtu + dtd)) * (float)dt.Height;
                                const float hw = std::max(2.f, 0.35f * 0.0174533f * pxPerTanX * (k == 0 ? 2.f : 1.f));   // 0.7 deg wide (the 0 deg reference twice that)
                                const float hh = 4.f * 0.0174533f * pxPerTanY * 1.f;
                                D3D11_RECT dr{ (LONG)(cx - hw), (LONG)(cy - hh), (LONG)(cx + hw), (LONG)(cy + hh) };
                                dr.left = std::max<LONG>(dr.left, 0); dr.top = std::max<LONG>(dr.top, 0);
                                dr.right = std::min<LONG>(dr.right, (LONG)dt.Width); dr.bottom = std::min<LONG>(dr.bottom, (LONG)dt.Height);
                                if (dr.right > dr.left && dr.bottom > dr.top) dc->ClearView(rtv, white, &dr, 1);
                            }
                            dc->Release();
                        }
                    }
                    if ((sweepOn || outlineOn) && i < 2) {
                        D3D11_TEXTURE2D_DESC gt{}; imgs[i][idx].texture->GetDesc(&gt);
                        const XrFovf& gf = views[i].fov;
                        const float gtl = -tanf(gf.angleLeft), gtr = tanf(gf.angleRight), gtu = tanf(gf.angleUp), gtd = -tanf(gf.angleDown);
                        const float gW = (float)gt.Width, gH = (float)gt.Height, pxPerTan = gW / (gtl + gtr);
                        ID3D11DeviceContext1* gc = nullptr;
                        if (SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&gc))) {
                            const float black[4] = { 0, 0, 0, 1 }, white[4] = { 1, 1, 1, 1 };
                            ctx->ClearRenderTargetView(rtv, black);
                            // tangent-space point (x to the right of the view axis, y up) -> a square of half-size hs pixels
                            auto dot = [&](float x, float y, float hs, const float* colour = nullptr) {
                                const float cx = (x + gtl) / (gtl + gtr) * gW, cy = (1.f - (y + gtd) / (gtu + gtd)) * gH;
                                D3D11_RECT r{ (LONG)(cx - hs), (LONG)(cy - hs), (LONG)(cx + hs), (LONG)(cy + hs) };
                                r.left = std::max<LONG>(r.left, 0); r.top = std::max<LONG>(r.top, 0);
                                r.right = std::min<LONG>(r.right, (LONG)gt.Width); r.bottom = std::min<LONG>(r.bottom, (LONG)gt.Height);
                                if (r.right > r.left && r.bottom > r.top) gc->ClearView(rtv, colour ? colour : white, &r, 1);
                            };
                            const float green[4] = { 0.2f, 1.f, 0.3f, 1 };
                            const float outSign = (i == 0) ? -1.f : 1.f;   // outward from the nose is left of the view axis for the left eye
                            if (sweepOn && sweepEye == (int)i) {
                                if (sweepCross) for (int k = -40; k <= 40; k++) { dot(k * 0.0005f * 1.f, 0.f, 2.f); dot(0.f, k * 0.0005f, 2.f); }   // ~2.3 deg arms
                                if (sweepEcc >= 0.0) {
                                    const double tr = tan(sweepEcc * 3.14159265358979 / 180.0), th = sweepTheta * 3.14159265358979 / 180.0;
                                    dot(outSign * (float)(tr * cos(th)), (float)(tr * sin(th)), std::max(4.f, 0.0131f * pxPerTan));   // 1.5 deg square
                                }
                            }
                            if (outlineOn) {
                                const auto& pg = outlinePoly[i];
                                for (size_t k = 0; k < pg.size(); k++) {
                                    const XMFLOAT2 a = pg[k], b = pg[(k + 1) % pg.size()];
                                    const int steps = std::max(1, (int)(hypotf(b.x - a.x, b.y - a.y) * pxPerTan / 3.f));
                                    for (int s = 0; s <= steps; s++) dot(outSign * (a.x + (b.x - a.x) * s / steps), a.y + (b.y - a.y) * s / steps, 2.f, outlineRectOn ? green : nullptr);
                                }
                                if (outlineRectOn) {
                                    const float xo = outlineRect[0], xi = outlineRect[1], yu = outlineRect[2], yd = outlineRect[3];
                                    const int nx = (int)((xo + xi) * pxPerTan / 3.f), ny = (int)((yu + yd) * pxPerTan / 3.f);
                                    for (int k = 0; k <= nx; k++) { const float x = -xi + (xo + xi) * k / nx; dot(outSign * x, yu, 2.f); dot(outSign * x, -yd, 2.f); }
                                    for (int k = 0; k <= ny; k++) { const float y = -yd + (yu + yd) * k / ny; dot(outSign * xo, y, 2.f); dot(-outSign * xi, y, 2.f); }
                                    for (int k = -40; k <= 40; k++) { dot(k * 0.0005f, 0.f, 2.f); dot(0.f, k * 0.0005f, 2.f); }
                                }
                            }
                            gc->Release();
                        }
                    } else
                    if (fovgridOn && i < 2) {
                        D3D11_TEXTURE2D_DESC gt{}; imgs[i][idx].texture->GetDesc(&gt);
                        const XrFovf& gf = views[i].fov;
                        const float gtl = -tanf(gf.angleLeft), gtr = tanf(gf.angleRight), gtu = tanf(gf.angleUp), gtd = -tanf(gf.angleDown);
                        const float gW = (float)gt.Width, gH = (float)gt.Height;
                        ID3D11DeviceContext1* gc = nullptr;
                        if (SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&gc))) {
                            const float black[4] = { 0, 0, 0, 1 };
                            ctx->ClearRenderTargetView(rtv, black);
                            static const float pal[9][4] = { {1,1,1,1}, {1,0,0,1}, {1,0.5f,0,1}, {1,1,0,1}, {0,1,0,1}, {0,1,1,1}, {0.2f,0.3f,1,1}, {0.6f,0,1,1}, {1,0,1,1} };
                            const float dim[4] = { 0.35f, 0.35f, 0.35f, 1 };
                            auto fill = [&](float x0, float y0, float x1, float y1, const float* col) {
                                D3D11_RECT r{ (LONG)x0, (LONG)y0, (LONG)x1, (LONG)y1 };
                                r.left = std::max<LONG>(r.left, 0); r.top = std::max<LONG>(r.top, 0);
                                r.right = std::min<LONG>(r.right, (LONG)gt.Width); r.bottom = std::min<LONG>(r.bottom, (LONG)gt.Height);
                                if (r.right > r.left && r.bottom > r.top) gc->ClearView(rtv, col, &r, 1);
                            };
                            for (int deg = -85; deg <= 85; deg += 5) {
                                const float t = tanf((float)deg * 0.0174533f);
                                const int a = abs(deg);
                                const float* col = (a % 10 == 0) ? pal[std::min(a / 10, 8)] : dim;
                                const float w = (a == 0) ? 8.f : (a % 10 == 0) ? 5.f : 2.f;
                                const float px = (t + gtl) / (gtl + gtr) * gW;           // vertical line at this angle to the right (+) / left (-)
                                const float py = (1.f - (t + gtd) / (gtu + gtd)) * gH;   // horizontal line at this angle up (+) / down (-)
                                if (px >= 0.f && px < gW) fill(px - w * 0.5f, 0, px + w * 0.5f, gH, col);
                                if (py >= 0.f && py < gH) fill(0, py - w * 0.5f, gW, py + w * 0.5f, col);
                            }
                            const float white[4] = { 1, 1, 1, 1 };   // the declared FoV's edge
                            fill(0, 0, gW, 6, white); fill(0, gH - 6, gW, gH, white); fill(0, 0, 6, gH, white); fill(gW - 6, 0, gW, gH, white);
                            gc->Release();
                        }
                    }
                    if (tool.On() && i < 2) { ID3D11DeviceContext1* tc = nullptr; if (SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&tc))) { tool.Draw((int)i, dev, ctx, tc, rtv, imgs[i][idx].texture, views[i].fov); tc->Release(); } }
                    if (markF && i < 2) {
                        FILETIME wft; GetSystemTimePreciseAsFileTime(&wft);
                        const unsigned long long wallNs = ((((unsigned long long)wft.dwHighDateTime << 32) | wft.dwLowDateTime) - 116444736000000000ull) * 100ull;
                        D3D11_TEXTURE2D_DESC mt{}; imgs[i][idx].texture->GetDesc(&mt);
                        const XrPosef& xp = views[i].pose; const XrFovf& xf = views[i].fov;
                        static const float markY = xp.position.y - 0.2f;   // the world-fixed point sits 0.2 m below the head's height at the first frame (1.3 m with the mock's 1.5 m head; -0.2 m since the eye-level origin)
                        const XMMATRIX mpose = XMMatrixRotationQuaternion(XMVectorSet(xp.orientation.x, xp.orientation.y, xp.orientation.z, xp.orientation.w))
                                             * XMMatrixTranslation(xp.position.x, xp.position.y, xp.position.z);
                        const float mtan[4] = { -tanf(xf.angleLeft), tanf(xf.angleRight), tanf(xf.angleUp), -tanf(xf.angleDown) };
                        const XMMATRIX mvp = XMMatrixInverse(nullptr, mpose) * Projection(mtan, 0.05f, 100.f);
                        XMFLOAT3 ndc; XMStoreFloat3(&ndc, XMVector3TransformCoord(XMVectorSet(0.f, markY, -3.f, 1.f), mvp));
                        const float mx = (ndc.x * 0.5f + 0.5f) * (float)mt.Width, my = (1.f - (ndc.y * 0.5f + 0.5f)) * (float)mt.Height;
                        fprintf(markF, "%d,%d,%.2f,%.2f,%u,%u,%.7f,%.7f,%.7f,%.7f,%.5f,%.5f,%.5f,%.6f,%.6f,%.6f,%.6f,%lld,%llu\n", done + 1, (int)i, mx, my, mt.Width, mt.Height,
                            xp.orientation.x, xp.orientation.y, xp.orientation.z, xp.orientation.w, xp.position.x, xp.position.y, xp.position.z,
                            mtan[0], mtan[1], mtan[2], mtan[3], (long long)fs.predictedDisplayTime, wallNs);
                        fflush(markF);
                        ID3D11DeviceContext1* mc = nullptr;
                        if (SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&mc))) {
                            const float magenta[4] = { 1, 0, 1, 1 };
                            D3D11_RECT mr{ (LONG)(mx - 24), (LONG)(my - 24), (LONG)(mx + 24), (LONG)(my + 24) };
                            mr.left = std::max<LONG>(mr.left, 0); mr.top = std::max<LONG>(mr.top, 0);
                            mr.right = std::min<LONG>(mr.right, (LONG)mt.Width); mr.bottom = std::min<LONG>(mr.bottom, (LONG)mt.Height);
                            if (mr.right > mr.left && mr.bottom > mr.top) mc->ClearView(rtv, magenta, &mr, 1);
                            mc->Release();
                        }
                    }
                    if (dotsOn && movingAmp > 0 && movingHz > 0 && i < 2) {
                        // drawn after the magenta reference square (XR_PROBE_MARKERS_CSV), which would otherwise hide it near the centre
                        D3D11_TEXTURE2D_DESC dt{}; imgs[i][idx].texture->GetDesc(&dt);
                        const XrPosef& dp = views[i].pose; const XrFovf& df = views[i].fov;
                        const XMVECTOR dq = XMVectorSet(dp.orientation.x, dp.orientation.y, dp.orientation.z, dp.orientation.w);
                        const XMMATRIX dview = XMMatrixInverse(nullptr, XMMatrixRotationQuaternion(dq) * XMMatrixTranslation(dp.position.x, dp.position.y, dp.position.z));
                        const float dtl = -tanf(df.angleLeft), dtr = tanf(df.angleRight), dtu = tanf(df.angleUp), dtd = -tanf(df.angleDown);
                        const float pxPerTanX = (float)dt.Width / (dtl + dtr), pxPerTanY = (float)dt.Height / (dtu + dtd);
                        ID3D11DeviceContext1* dc = nullptr;
                        if (SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&dc))) {
                            const float white[4] = { 1, 1, 1, 1 };
                                if (movingT0 == 0) movingT0 = (long long)fs.predictedDisplayTime;
                                if (movingWall && movingWallT0 == 0.0) movingWallT0 = movingFrameStartMs;
                                const double ts = movingWall ? (movingFrameStartMs - movingWallT0) * 1e-3 : (double)((long long)fs.predictedDisplayTime - movingT0) * 1e-9;
                                const double th = movingAmp * sin(2.0 * 3.14159265358979 * movingHz * ts) * 3.14159265358979 / 180.0;
                                const double drop = 3.0 * tan(7.0 * 3.14159265358979 / 180.0);   // 7 deg below the ring's centre (the ring's rectangles reach 4 deg down)
                                const XMVECTOR wp = XMVectorSet((float)(3.0 * sin(th)), (float)(dp.position.y - drop), (float)(-3.0 * cos(th)), 1.f);
                                const XMVECTOR vv = XMVector3TransformCoord(wp, dview);
                                const float vx = XMVectorGetX(vv), vy = XMVectorGetY(vv), vz = XMVectorGetZ(vv);
                                if (vz < -0.1f) {
                                    const float tx = vx / -vz, ty = vy / -vz;
                                    const float cx = (tx + dtl) * pxPerTanX, cy = (1.f - (ty + dtd) / (dtu + dtd)) * (float)dt.Height;
                                    const float hw = std::max(2.f, 0.35f * 0.0174533f * pxPerTanX), hh = 2.f * 0.0174533f * pxPerTanY;
                                    D3D11_RECT dr{ (LONG)(cx - hw), (LONG)(cy - hh), (LONG)(cx + hw), (LONG)(cy + hh) };
                                    dr.left = std::max<LONG>(dr.left, 0); dr.top = std::max<LONG>(dr.top, 0);
                                    dr.right = std::min<LONG>(dr.right, (LONG)dt.Width); dr.bottom = std::min<LONG>(dr.bottom, (LONG)dt.Height);
                                    if (dr.right > dr.left && dr.bottom > dr.top) dc->ClearView(rtv, white, &dr, 1);
                                }
                            dc->Release();
                        }
                    }
                    ID3D11DeviceContext1* c1 = nullptr;
                    if (i == 0 && !tool.On() && SUCCEEDED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&c1))) {
                        const uint32_t stamp = (uint32_t)(done + 1);
                        const float white[4] = { 1, 1, 1, 1 }, black[4] = { 0, 0, 0, 1 }, gray[4] = { 0.5f, 0.5f, 0.5f, 1 };
                        for (int bi = 0; bi < 16; bi++) {
                            D3D11_RECT r{ bi * 64, 0, (bi + 1) * 64, 64 };
                            c1->ClearView(rtv, ((stamp >> bi) & 1) ? white : black, &r, 1);
                        }
                        D3D11_RECT gr{ 1024, 0, 1088, 64 };
                        c1->ClearView(rtv, gray, &gr, 1);
                        c1->Release();
                        // a 64 x 64 one-pixel checkerboard at x = 1152 (left eye): the composition's downsample test. At 1:1 it reaches the stream as a
                        // checkerboard; with the game denser than the stream (the render quality slider) the compose pass must average it flat (ovrshim
                        // ReprojectPS.hlsl, 2026-10-29). Copied from a texture made once in the swapchain's own format (4 bytes per pixel formats only).
                        D3D11_TEXTURE2D_DESC sd{}; imgs[i][idx].texture->GetDesc(&sd);
                        if (sd.Width >= 1216 && sd.Height >= 64) {
                            static ID3D11Texture2D* checker = nullptr; static DXGI_FORMAT checkerFmt = DXGI_FORMAT_UNKNOWN;
                            if (checker && checkerFmt != sd.Format) { checker->Release(); checker = nullptr; }
                            if (!checker) {
                                const bool tenBit = sd.Format == DXGI_FORMAT_R10G10B10A2_UNORM;
                                std::vector<uint32_t> px(64 * 64);
                                for (int y = 0; y < 64; y++) for (int x = 0; x < 64; x++) px[y * 64 + x] = ((x + y) & 1) ? 0xFFFFFFFFu : (tenBit ? 0xC0000000u : 0xFF000000u);
                                D3D11_TEXTURE2D_DESC cd{}; cd.Width = 64; cd.Height = 64; cd.MipLevels = 1; cd.ArraySize = 1; cd.Format = sd.Format; cd.SampleDesc.Count = 1; cd.Usage = D3D11_USAGE_IMMUTABLE; cd.BindFlags = D3D11_BIND_SHADER_RESOURCE;
                                D3D11_SUBRESOURCE_DATA cdd{ px.data(), 64 * 4, 0 };
                                if (FAILED(dev->CreateTexture2D(&cd, &cdd, &checker))) checker = nullptr;
                                checkerFmt = sd.Format;
                                static bool said = false;
                                if (!said) { said = true; L("checker: %s at 1152,0 64x64 (format %d)", checker ? "drawn" : "not available", (int)sd.Format); }
                            }
                            if (checker && msaa == 1)   // into this view's slice (an MSAA target takes no copy from a one-sample texture)
                                ctx->CopySubresourceRegion(imgs[i][idx].texture, arrayMode ? D3D11CalcSubresource(0, (UINT)i, 1) : 0, 1152, 0, 0, checker, 0, nullptr);
                        }
                    }
                    rtv->Release();
                }
                ctx->Flush();
                if (!arrayMode || i + 1 == vcv.size()) {   // released once every slice is drawn
                    XrSwapchainImageReleaseInfo rl{ XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO };
                    r = xrReleaseSwapchainImage(sc[i], &rl); if (XR_FAILED(r)) return fail("xrReleaseSwapchainImage", r);
                }
                pv[i].pose = views[i].pose; pv[i].fov = views[i].fov;
                pv[i].subImage.swapchain = sc[i]; pv[i].subImage.imageRect = { {0,0}, {(int)vcv[i].recommendedImageRectWidth, (int)vcv[i].recommendedImageRectHeight} };
                pv[i].subImage.imageArrayIndex = arrayMode ? (uint32_t)i : 0;
            }
            layer.space = space; layer.viewCount = (uint32_t)pv.size(); layer.views = pv.data();
            const XrCompositionLayerBaseHeader* proj = (XrCompositionLayerBaseHeader*)&layer;
            if (!layerTest) {
                lay.push_back(proj);
            } else {
                const int phase = (done / 90) % 6;
                const float headY = 0.5f * (views[0].pose.position.y + views[1].pose.position.y);   // the head's height in the app's space: 1.5 m with the mock's own height, 0 since the eye-level origin (the world-locked layers are placed at the head's height, as the oracle in harness/lib.py assumes)
                auto drawQuadrants = [&](std::vector<ID3D11RenderTargetView*>& r) {
                    ID3D11DeviceContext1* c1 = nullptr;
                    if (FAILED(ctx->QueryInterface(__uuidof(ID3D11DeviceContext1), (void**)&c1))) return;
                    const float red[4] = { 1, 0, 0, 1 }, green[4] = { 0, 1, 0, 1 }, blue[4] = { 0, 0, 1, 1 }, white[4] = { 1, 1, 1, 1 };
                    D3D11_RECT tl{ 0, 0, 256, 256 }, tr{ 256, 0, 512, 256 }, bl{ 0, 256, 256, 512 }, br{ 256, 256, 512, 512 };
                    c1->ClearView(r[0], red, &tl, 1); c1->ClearView(r[0], green, &tr, 1); c1->ClearView(r[0], blue, &bl, 1); c1->ClearView(r[0], white, &br, 1);
                    c1->Release();
                };
                auto fillQuad = [&](XrCompositionLayerQuad& q, XrSpace sp, XrPosef ps, float w, float h, const LayerSwap& ls, XrRect2Di rect) {
                    q.space = sp; q.pose = ps; q.size = { w, h }; q.eyeVisibility = XR_EYE_VISIBILITY_BOTH;
                    q.subImage.swapchain = ls.sc; q.subImage.imageRect = rect; q.subImage.imageArrayIndex = 0;
                };
                const XrRect2Di full512{ {0, 0}, {512, 512} };
                if (phase == 3 && cubeTest) {
                    // cube faces +X red, -X green, +Y blue, -Y yellow, +Z magenta, -Z cyan; the cube goes first, the (transparent) projection layer on top
                    if (drawLayerSwap(cubeSw, [&](std::vector<ID3D11RenderTargetView*>& r) {
                            const float c[6][4] = { {1,0,0,1}, {0,1,0,1}, {0,0,1,1}, {1,1,0,1}, {1,0,1,1}, {0,1,1,1} };
                            for (int f = 0; f < 6; f++) ctx->ClearRenderTargetView(r[f], c[f]);
                        })) return 1;
                    cubeL.space = space; cubeL.orientation = { 0, 0, 0, 1 }; cubeL.swapchain = cubeSw.sc; cubeL.imageArrayIndex = 0; cubeL.eyeVisibility = XR_EYE_VISIBILITY_BOTH;
                    layer.layerFlags = XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
                    lay.push_back((XrCompositionLayerBaseHeader*)&cubeL);
                    lay.push_back(proj);
                } else {
                    lay.push_back(proj);
                    if (drawLayerSwap(quadSw, drawQuadrants)) return 1;
                    if (phase == 0) fillQuad(q1, viewSpace, pose(0, 0, -2, 0), 1.0f, 1.0f, quadSw, full512);
                    if (phase == 1) fillQuad(q1, space, pose(0.3f, headY, -2.0f, 25.f * 3.14159265f / 180.f), 1.0f, 1.0f, quadSw, full512);
                    if (phase == 3) {   // submission order: a small green quad submitted after a red one covers its center
                        fillQuad(q1, viewSpace, pose(0, 0, -2, 0), 1.0f, 1.0f, quadSw, { {0, 0}, {256, 256} });
                        fillQuad(q2, viewSpace, pose(0, 0, -2, 0), 0.4f, 0.4f, quadSw, { {256, 0}, {256, 256} });
                    }
                    if (phase == 4) { fillQuad(q1, viewSpace, pose(0, 0, -2, 0), 1.0f, 1.0f, quadSw, full512); q1.eyeVisibility = XR_EYE_VISIBILITY_LEFT; }
                    if (phase == 5) {
                        fillQuad(q1, viewSpace, pose(0, 0, -2, 0), 1.0f, 1.0f, quadSw, { {0, 0}, {256, 256} });   // opaque red (sub-rect)
                        if (drawLayerSwap(alphaSw, [&](std::vector<ID3D11RenderTargetView*>& r) { const float c[4] = { 1, 1, 1, 0.5f }; ctx->ClearRenderTargetView(r[0], c); })) return 1;
                        fillQuad(q2, viewSpace, pose(0, 0, -1.9f, 0), 0.5f, 0.5f, alphaSw, { {0, 0}, {64, 64} });  // white, 50% straight alpha
                        q2.layerFlags = XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT | XR_COMPOSITION_LAYER_UNPREMULTIPLIED_ALPHA_BIT;
                    }
                    if (phase == 2) {
                        cylL.space = space; cylL.pose = pose(0, headY, 0, 0); cylL.radius = 2.5f; cylL.centralAngle = 1.2f; cylL.aspectRatio = 2.0f;
                        cylL.eyeVisibility = XR_EYE_VISIBILITY_BOTH; cylL.subImage.swapchain = quadSw.sc; cylL.subImage.imageRect = full512; cylL.subImage.imageArrayIndex = 0;
                        lay.push_back((XrCompositionLayerBaseHeader*)&cylL);
                    } else {
                        lay.push_back((XrCompositionLayerBaseHeader*)&q1);
                        if (phase == 5 || phase == 3) lay.push_back((XrCompositionLayerBaseHeader*)&q2);
                    }
                }
            }
            nl = (uint32_t)lay.size();
        }
        XrFrameEndInfo fe{ XR_TYPE_FRAME_END_INFO };
        fe.displayTime = fs.predictedDisplayTime; fe.environmentBlendMode = XR_ENVIRONMENT_BLEND_MODE_OPAQUE; fe.layerCount = nl; fe.layers = lay.data();
        r = xrEndFrame(sess, &fe);
        if (XR_FAILED(r)) return fail("xrEndFrame", r);
        if (timingF) {
            fprintf(timingF, "%d,%lld,%.3f,%.3f,%.3f", done + 1, (long long)fs.predictedDisplayTime, tWaitRet, qpcMs(), lf);
            if (profile) fprintf(timingF, ",%.3f,%.3f,%d,%d,%.3f,%d,%.6f", cpuMs, blockMs, work[done].copies, work[done].alu, postMs, sampled, gpuMs);
            fputc('\n', timingF);
            if (done % 30 == 0) fflush(timingF);
        }
        for (int k = 0; k < resubmit && nl > 0; k++) {   // XR_PROBE_RESUBMIT: the same layers again, nothing acquired or released
            XrFrameState fs2{ XR_TYPE_FRAME_STATE };
            r = xrWaitFrame(sess, nullptr, &fs2); if (XR_FAILED(r)) return fail("xrWaitFrame(resubmit)", r);
            r = xrBeginFrame(sess, nullptr); if (XR_FAILED(r)) return fail("xrBeginFrame(resubmit)", r);
            XrFrameEndInfo fe2 = fe; fe2.displayTime = fs2.predictedDisplayTime;
            r = xrEndFrame(sess, &fe2); if (XR_FAILED(r)) return fail("xrEndFrame(resubmit)", r);
            resubmitted++;
        }
        done++;
    }
    if (resubmit) L("resubmitted frames: %d", resubmitted);
    if (soundOn) mciSendStringA("close xrbgm", nullptr, 0, nullptr);
    L("loop done: frames=%d ready=%d synchronized=%d", done, sawReady, sawSync);
    if (done > 1) L("app fps %.2f over %d frames", (done - 1) * 1000.0 / (qpcMs() - loopStartMs), done - 1);
    if (rc == 0 && done < frames && !tool.quit) rc = 4;   // a tool that saved and quit on purpose is not a short run
    if (running) { xrRequestExitSession(sess); }
    xrDestroySession(sess); xrDestroyInstance(inst);
    L("%s (rc=%d)", rc == 0 ? "PASS" : "FAIL", rc);
    return rc;
}
