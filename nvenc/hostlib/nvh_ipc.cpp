// The shim's IPC block (ovrshim/ipc.h) as the Rust host sees it: what the host publishes to the shim and reads from it.
#include "nvh_internal.h"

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
    // seqlock: the shim may start publishing the next frame while we read; all fields must belong to one frame.
    // A publish takes microseconds. A sequence that stays odd is a game killed in the middle of one: the loop gives up after 2 ms (it spun
    // for ever, at the intake thread's priority, and the host could not stop) and reports no frame; while the same odd value stands, the
    // next calls wait for the frame event instead of spinning again. The next game's first complete frame clears it.
    static uint32_t stuckSeq = 0;
    double spinStart = 0.0;
    for (;;) {
        uint32_t q1 = *(volatile uint32_t*)&s.frameSeq;
        if (q1 & 1) {
            if (spinStart == 0.0) spinStart = airframexr_ipc::QpcSeconds();
            if (q1 == stuckSeq || airframexr_ipc::QpcSeconds() - spinStart > 0.002) {
                stuckSeq = q1;
                WaitForSingleObject(ipc->frame, timeout_ms < 0 ? 0 : timeout_ms);
                return 0;
            }
            YieldProcessor();
            continue;
        }
        stuckSeq = 0;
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

void nvh_ipc_shim_recommended(void* i, int* w, int* h) {
    const auto& s = ((Ipc*)i)->state->shim;
    *w = s.recommendedW; *h = s.recommendedH;
}

void nvh_ipc_set_controller_model(void* i, uint32_t model) { ((Ipc*)i)->state->host.controllerModel = model; }

void nvh_ipc_game_gpu(void* i, double* ms_sum, uint64_t* frames) {
    const auto& s = ((Ipc*)i)->state->shim;
    *frames = s.gameGpuFrames; MemoryBarrier(); *ms_sum = s.gameGpuMsSum;   // the shim writes the sum before the count: over a window the mean is off by one frame at most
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

void nvh_ipc_set_running_start(void* i, float running_start_ms) { ((Ipc*)i)->state->host.runningStartMs = running_start_ms; }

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

void nvh_ipc_close(void* i) { if (i) { airframexr_ipc::CloseIpc(*(Ipc*)i); delete (Ipc*)i; } }
