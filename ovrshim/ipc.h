// IPC contract between OVRShim (LibOVRRT64_1.dll, loaded by VDXR inside the OpenXR app) and alvr_host.
// Both sides open the same named objects (create-or-open); the host fills the "host -> shim" part, the shim the
// "shim -> host" part. Everything is plain old data so both C++ sides can include this header.
//
// Objects (names are prefixed with the session id from env OVRSHIM_SESSION, default "AirFrameXR"):
//   <p>_State   file mapping of IpcState
//   <p>_Vsync   auto-reset event, signaled by the host once per display period
//   <p>_Frame   auto-reset event, signaled by the shim after it published a composed frame
// The composed side-by-side frame lives in a small ring of legacy shared D3D11 textures created by the shim;
// their HANDLE values are published in IpcState::slotHandle.
#pragma once
#include <stdint.h>
#include <atomic>

namespace airframexr_ipc {

constexpr uint32_t kMagic = 0x56414C31; // 'VAL1'
constexpr uint32_t kVersion = 42;   // 42 (2.0.3): the d-pad / View / bumper click bits, HostToShim::controllerModel, ShimToHost::gameGpuMsSum / gameGpuFrames; 41 (refactor): boundaryOffsetMs, headHist, headWaitMs, predictMissingHead, sbsWidth/Height/Format removed; 40 (universal-1.4 candidate): shim.vrGuard; 39 (universal-1.4 Phase B): labIdentity; 38 (1.4-foundation E4): renderCeiling removed
constexpr int kSlots = 6;   // SBS ring: the host holds up to 2 (newest + encoding), 2 may be in flight on the GPU

struct Pose {
    float orientation[4]; // x y z w
    float position[3];
};

// Per-hand controller input in the Quest/Touch layout ALVR emulates (after ALVR's own button mapping).
enum : uint32_t {
    kClickPrimary = 1,     // A (right) / X (left)
    kClickSecondary = 2,   // B (right) / Y (left)
    kClickThumbstick = 4,
    kClickMenu = 8,        // left menu
    kClickSystem = 16,     // right system (Apple intercepts the real Home/Meta buttons)
    // 2.0.3 (docs/PLAN_CONTROLLER_DPAD.md): inputs a controller has beyond Touch, passed through by ALVR whatever the client (the Steam Frame first)
    kClickDpadUp = 32,
    kClickDpadDown = 64,
    kClickDpadLeft = 128,
    kClickDpadRight = 256,
    kClickView = 512,
    kClickBumper = 1024,   // this hand's bumper
};
enum : uint32_t {
    kTouchPrimary = 1,
    kTouchSecondary = 2,
    kTouchThumbstick = 4,
    kTouchTrigger = 8,
    kTouchThumbrest = 16,
};
struct HandInput {
    uint32_t clicks;
    uint32_t touches;
    float trigger, squeeze, stickX, stickY;
};

struct HostToShim {
    uint32_t hostAlive;        // incremented by the host every vsync (shim detects a dead host)
    uint32_t clientConnected;  // 1 while a headset/mock client is streaming
    uint32_t encodeBits;       // 8 or 10: format of the SBS target
    uint32_t configSeq;        // incremented by the host after every config write (FoV/eye offsets can change while an app runs)
    double displayRateHz;
    int32_t eyeWidth, eyeHeight;   // recommended per-eye render size (the SBS frame is 2*eyeWidth x eyeHeight)
    float eyeFovTan[2][4];         // left, right, up, down (positive tangents) per eye
    float eyeOffset[2][3];         // eye position relative to the head
    uint32_t adapterLuidLow;       // LUID of the GPU the host encodes on (the app must render on it too)
    int32_t adapterLuidHigh;

    // Latest head pose, tagged with the client tracking timestamp it belongs to.
    uint64_t headSeq;              // seqlock: odd while the host is writing
    uint64_t headClientTsNs;       // client tracking timestamp (ALVR "target timestamp")
    double headHostTimeS;          // shim clock (QPC seconds) when the host received the sample
    Pose head;
    float headLinVel[3], headAngVel[3];
    uint32_t handValid[2];
    Pose hand[2];
    float handLinVel[2][3], handAngVel[2][3];
    double nextVsyncTimeS;         // shim clock when the host signalled its latest display tick (the name is historical)
    HandInput handInput[2];        // left, right
    double vsyncIntervalS;         // time from the latest tick to the next one, as scheduled by ALVR's pacing clock
    float encodingGamma;           // negotiated ALVR encoding gamma: the client decodes with pow(v, gamma), so frames are sent as pow(v, 1/gamma)
    float userGamma;               // the user's display gamma (AirFrameXR.exe slider): > 1 brighter; 0 or 1 = none. Read every frame
    float colorBrightness, colorContrast, colorSaturation, colorSharpening; // user colour correction (0 = neutral), on the final output
    uint32_t debugOn;              // 1: write the verbose shim log into debugDir
    wchar_t debugDir[260];         // the host's debug session folder (logs/debug/<time>), empty when debug is off
    uint32_t slotBusyMask;         // bit i: the host holds ring slot i (newest published frame, or being read by its encoder): the shim never renders into it.
                                   // 2.0.4: set by the host inside its read of the frame (before it checks frameSeq), kept with frame generation until the GPU
                                   // has executed the history copy, and cleared by a host that starts (the bits of a host that was killed)
    float runningStartMs;          // > 0: WaitToBeginFrame releases the app appFrameMs + this margin before the next boundary (running start); 0: at the tick
    // Hand pose convention fix: ALVR's controller poses follow its SteamVR driver's (OpenVR Touch) convention; LibOVR's Touch poses
    // differ by a fixed local transform (VDXR's grip/aim offsets were calibrated against the Oculus runtime). Applied per hand as
    // pose' = (q * offsetQ, p + q * offsetQ * offsetP); the right hand mirrors the rotation (x, -y, -z) like ALVR's own offsets.
    float handOffsetQuat[2][4];    // x y z w, per side (left, right); all zero = identity
    float handOffsetPos[2][3];
    // The user's standing eye height above the floor (m), reported to games as OVR_KEY_EYE_HEIGHT. VDXR treats this LibOVR as an eye-level
    // origin runtime: LOCAL space = the head pose as published (y about 0 at the anchor), STAGE / LOCAL_FLOOR = that + this eye height. 0 = default (1.675).
    float eyeHeightM;
    // Intake gate (the host's frame queue, pipeline.rs): intakeWaiting = frames the host holds that compositor boundaries have passed over
    // for several boundaries in a row (a standing queue: the app runs a frame ahead of the stream, every frame a period late; a single
    // left-behind frame is jitter and stays 0). With intakeGate set the shim skips one release of the app while it is > 0, so the queue
    // drains when that gap reaches the host, without dropping a rendered frame.
    uint32_t intakeWaiting;
    uint32_t intakeGate;
    // Frame generation (host pipeline.rs / nvenc/hostlib/framegen.cpp): the app is paced at 1 / appPeriodMul of the display rate (2 = every
    // other compositor boundary; the host interpolates the frame in between from the optical flow of the last two rendered frames) and its
    // predicted display time moves one display period later (an interpolated frame is shown before each rendered one). 0 or 1 = every boundary.
    uint32_t appPeriodMul;
    // The game fps lock (`video.frame_gen_cap_fps`): a minimum spacing between releases, in every mode, chosen by the user. 0 = no lock.
    uint32_t appMinPeriodUs;
    // the field of view the GAME is told, as fractions of the headset's tangents (eyeFovTan): outer (the side away from the nose), inner, upper, lower; 1 = all of it.
    // The stream frame keeps covering the headset's whole FoV (the client maps it over the FoV it declared); an app that started later takes new values.
    float fovScale[4];
    // with a restricted field of view: where the recommended size sits between the floor (the stream's pixel density over the smaller view) and the ceiling
    // (the stream's eye size itself), 0..1; 0 = the floor, the way it was. Read with the recommended size, so an app that started later takes a new value.
    float renderQuality;
    // Game frame pacing fix (docs/EXPERIMENTAL_SWITCHES.md): 1 = when the app resubmits its last frame for the next display slot (a game or
    // mod; decided by labIdentity's rule), its next wait is not paced (a free wait). Nothing is dropped since 2026-11-24: every submit is
    // composed and published; the name is historical.
    uint32_t dropDuplicateFrames;
    // The host's log verbosity (logsink.rs Level: 0 error, 1 warn, 2 info, 3 verbose, 4 debug): the shim filters its own lines with it, before it formats them.
    uint32_t logLevel;
    // Frame-identity lab arm (docs/PLAN_UNIVERSAL_OPENXR.md Phase B; host --lab-identity N / stdin `lab_identity N`; no GUI, no config file):
    // 0 = 1.5's rule (a duplicate = the previous submit's exact render poses); 1 = U1: a duplicate needs the same poses AND the runtime's word
    // that no image was released since the previous frame; 2 = U1, and a submit that released nothing goes out with the previous frame's
    // timestamp whatever its poses (the picture keeps the pose it was first submitted with); 3 (the default) = arm 2, and each eye of the projection layers is drawn rotated from its own render pose to the frame's (the newer eye's)
    // when the two eyes were rendered with different head orientations (alternate-eye rendering; normal games: identity, as arm 2). Arm 4 (an eye
    // with no new image keeping its earlier pose) was tried on 2026-11-24 and removed: its field case was a configuration mistake.
    // No arm drops anything (since 2026-11-24: the compatibility mode only frees waits). Without the runtime's per-frame facts (stock VDXR,
    // a libOVR game) arms 1-3 call no submit a duplicate; arm 0 still decides by the poses.
    uint32_t labIdentity;
    // The controller the games are told (VDXR's HmdModel values, docs/PLAN_CONTROLLER_DPAD.md): 0 = Touch (the default), 12 = Steam Frame. Set by the host
    // at a connection from what the client reports (tools/host/src/controllers.rs), 0 at a disconnection; the shim answers ovr_GetInt("HmdModel") with it.
    uint32_t controllerModel;
};

struct Haptic {
    uint32_t seq;                  // incremented by the shim on every ovr_SetControllerVibration call
    float frequency, amplitude;
};

struct ShimToHost {
    uint32_t shimAlive;            // set by the shim while an OVR session exists
    uint32_t shimHeartbeat;        // incremented by the shim every display tick (stops if the app dies)
    Haptic haptic[2];              // left, right
    uint64_t frameCounter;         // frames published by the shim
    uint32_t frameSlot;            // ring slot of the latest frame
    uint32_t frameSeq;             // seqlock for the frame fields: odd while the shim is writing them
    uint64_t frameClientTsNs;      // client tracking timestamp of the pose the app rendered that frame with
    double frameSubmitTimeS;       // shim clock when the frame was submitted
    double frameDisplayTimeS;      // the display time the app rendered the frame for (its projection layer's SensorSampleTime, shim clock); 0 = none
    double frameReleaseTimeS;      // shim clock when WaitToBeginFrame released the app for this frame: the frame's start, what a wall-clock engine animates from
    float frameRenderQuat[2][4];   // orientation (x y z w, tracking space) each eye's projection layer was rendered with (frame generation rotates from it)
    uint32_t frameHasProjection;   // 1 when the frame has a projection layer (frameRenderQuat valid)
    uint64_t slotHandle[kSlots];   // legacy shared texture handles (HANDLE values)
    float lastComposeMs;           // compose start -> GPU done for the last published frame (ms)
    uint32_t submitMode;           // 0: SubmitFrame waits for the GPU on the app thread, 1: a shim thread waits and publishes
    uint32_t tsMatched;            // frames whose timestamp was found by matching the layer's RenderPose to a pose the app read
    uint32_t tsFallback;           // frames stamped with the last pose the app read (no projection layer, or no pose matched)
    wchar_t appExe[128];           // file name of the app's executable (for the logs)
    uint32_t slotBusyWaits;        // SubmitFrame had to wait for a free ring slot (host too slow, or a GPU hang)
    float appFrameMs;              // envelope of release (WaitToBeginFrame return) -> frame GPU-complete: the running-start lead
    uint64_t releases;             // WaitToBeginFrame releases
    uint64_t releasesLate;         // releases whose computed time was already past (app slower than a display period: free-running)
    uint64_t gateHolds;            // releases the intake gate skipped for a standing host queue (see HostToShim::intakeGate)
    uint64_t gateSuppressed;       // standing queue seen while the gate was quiet after a skip (its effect still in flight)
    int32_t recommendedW, recommendedH;   // the per-eye render size the shim told the app (GetRecommendedResolution), for the host's run record
    // The game's GPU time per frame as VDXR measures it (xrBeginFrame to xrEndFrame on the game's queue, timer queries; the fork hands it over with
    // ovrshim_Trace kind 10): running sum (ms) and count, the host takes a window's mean from two readings (the VR guard's GPU-bound selector).
    double gameGpuMsSum;
    uint64_t gameGpuFrames;
    uint32_t vrGuard;              // VR guard findings for the running game (bit 0: NVIDIA Smooth Motion active; bit 1: the repeat pattern seen with the compatibility mode off); reset at the game's start
};

// The shim's log lines travel to the host (its writer thread owns every log file: no disk write on the game's threads, no concurrent appends,
// the lines survive a game crash because they are already in shared memory). Many producers (the shim's threads, and the shims of several games), one
// consumer (the host). A producer takes the small spin lock (an owner stale for 50 ms is taken over: it died holding it), copies its line in and
// publishes it by moving `enq`; a full ring or a lock that stays busy drops the line and counts it. The host reads from `deq` up to `enq`.
constexpr uint32_t kLogSlots = 256;
struct LogSlot {
    uint32_t pid;
    uint32_t level;        // 0 error, 1 warn, 2 info, 3 verbose, 4 debug
    char stamp[24];        // "yyyy-mm-dd hh:mm:ss.mmm" (local time, taken by the producer)
    char comp[32];         // component, e.g. "shim:Game.exe"
    char text[192];        // the message; the shim sends a longer one as several consecutive lines ("... " continuations)
};
struct LogRing {
    std::atomic<uint32_t> lock;      // 0 free, else the owner's tick count (GetTickCount | 1)
    std::atomic<uint32_t> enq;       // lines published (slot index = enq % kLogSlots)
    std::atomic<uint32_t> deq;       // lines the host has taken
    std::atomic<uint32_t> dropped;   // lines lost (ring full, lock busy)
    LogSlot slot[kLogSlots];
};
static_assert(std::atomic<uint32_t>::is_always_lock_free, "the log ring is shared between processes");

struct IpcState {
    uint32_t magic;
    uint32_t version;
    HostToShim host;
    ShimToHost shim;
    LogRing log;
};

} // namespace airframexr_ipc
