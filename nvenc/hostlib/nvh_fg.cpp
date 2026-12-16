// Frame generation for the Rust host: the generator (framegen.cpp) on the encoder's device, its output through the foveation pass into NVENC.
#include "nvh_internal.h"

int nvh_fg_enable(void* hh, int on, int synth, double neural_scale, char* err, int errlen) {
    auto* n = (Nvh*)hh; if (!n) return 0;
    n->fgFfr.reset(); n->fgFfrTex = nullptr; n->fg.reset(); n->fgLast = false; n->fgMaskSerial = -1;
    if (!on) return 1;
    auto fg = std::make_unique<FrameGen>(n->render->GetDevice(), n->render->GetContext());
    FrameGenConfig c;   // the flow engine's input scale, preset and grid are framegen.h's defaults (they were settings: docs/PERFORMANCE_KNOBS.md, "Removed on purpose")
    if (synth == NVH_FG_SYNTH_NEURAL) c.neural = 1;   // neural (the default): the edge synthesis's output pass composing from RIFE 4.4's fields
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
    if (!src) { nvh_ipc_slot_busy(i, slot, 0); return -1; }
    const int r = n->fg->Ingest(src, q_render8, &ipc->state->host.eyeFovTan[0][0], err, errlen, frame_s);
    if (r >= 0) {
        // The history copy is only queued (CopyResource returns at once): the slot stays the host's until the GPU has executed it, which
        // the event query issued behind it tells (nvh_fg_release_read_slots). Until 2.0.4 the slot was freed as soon as this returned: with
        // the ring short of slots (a GPU far behind) the shim could draw the next frame into a texture the host had not read yet.
        if (slot < (uint32_t)airframexr_ipc::kSlots && !n->slotRead[slot]) {
            D3D11_QUERY_DESC qd{ D3D11_QUERY_EVENT, 0 };
            if (FAILED(n->render->GetDevice()->CreateQuery(&qd, &n->slotRead[slot]))) n->slotRead[slot] = nullptr;
        }
        if (slot < (uint32_t)airframexr_ipc::kSlots && n->slotRead[slot]) {
            n->render->GetContext()->End(n->slotRead[slot]);
            n->slotReadPending[slot] = true;
            return r;
        }
    }
    nvh_ipc_slot_busy(i, slot, 0);   // nothing was copied (the ingest failed), or no query could be made: free at once, as before 2.0.4
    return r;
}

// Frees for the shim (ipc.h slotBusyMask) the slots whose history copy the GPU has finished. Returns how many are still being read.
// flush = 0: asks without submitting the device's queued commands (after an encode: they went out with it); 1: submits them, for a caller
// that has no encode coming (the copy would otherwise sit in the queue). Encoder thread only (the device's immediate context).
int nvh_fg_release_read_slots(void* hh, void* i, int flush) {
    auto* n = (Nvh*)hh;
    if (!n) return 0;
    int pending = 0;
    for (uint32_t k = 0; k < (uint32_t)airframexr_ipc::kSlots; k++) {
        if (!n->slotReadPending[k]) continue;
        BOOL done = FALSE;
        const HRESULT hr = n->render->GetContext()->GetData(n->slotRead[k], &done, sizeof(done), flush ? 0 : D3D11_ASYNC_GETDATA_DONOTFLUSH);
        if (hr == S_FALSE) { pending++; continue; }   // any other answer (done, or the device is lost) ends the hold: a slot is never kept for ever
        n->slotReadPending[k] = false;
        if (i) nvh_ipc_slot_busy(i, k, 0);
    }
    return pending;
}

// The generator's foveation pass, bound to the generator's output texture (made again when that texture is): it resamples the output into
// the encoder's input.
static bool ensureFgFfr(Nvh* n, ID3D11Texture2D* tex, char* err, int errlen) {
    if (n->fgFfr && n->fgFfrTex == tex) return true;
    try { n->fgFfr = std::make_unique<FFR>(n->render->GetDevice()); n->fgFfr->Initialize(tex); n->fgFfrTex = tex; }
    catch (Exception& e) { n->fgFfr.reset(); n->fgFfrTex = nullptr; seterr(err, errlen, e.what()); return false; }
    catch (std::exception& e) { n->fgFfr.reset(); n->fgFfrTex = nullptr; seterr(err, errlen, e.what()); return false; }
    return true;
}

double nvh_fg_encode(void* hh, void* i, int mode, double t, const float* q_out4, uint32_t frame_no, uint64_t ts_ns, int force_idr, char* err, int errlen) {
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
    const float* fov8 = &ipc->state->host.eyeFovTan[0][0];
    n->lastFgRenderMs = 0; n->lastTransmitMs = 0;
    const double r0 = nowMs();
    ID3D11Texture2D* tex = n->fg->Render(mode, (float)t, q_out4, fov8, err, errlen);
    n->lastFgRenderMs = (float)(nowMs() - r0);
    if (!tex) { n->fg->stats.renderErrors++; return -1; }
    if (!ensureFgFfr(n, tex, err, errlen)) return -1;
    n->fgLast = true;
    const double ms = encodeWithFfr(n, n->fgFfr.get(), frame_no, ts_ns, force_idr, err, errlen);
    n->fg->CollectTimings();
    return ms < 0 ? ms : nowMs() - a;
}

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
                    "\"cam_turn\":{\"on\":%d,\"last_deg\":%.3f,\"pred_deg\":%.3f,\"agree\":%.2f,\"blocks\":%d,\"cpu_ms\":%.2f,\"measured\":%llu,\"doubtful\":%llu,\"not_ready\":%llu,\"late\":%llu,\"corrections\":%llu,\"waits\":%llu,\"wait_ms_avg\":%.2f,\"wait_ms_max\":%.2f,"
                    "\"source\":\"%s\",\"from_fields\":%llu,\"from_flow\":%llu},"   // the turn source and the pairs measured from each
                    "\"flow_runs\":%llu,"                                                // optical-flow engine runs (fields source: only for outputs the edge synthesis drew)
                    "\"neural\":{\"on\":%d,\"size\":[%d,%d],\"runs\":%llu,\"outputs\":%llu,\"failures\":%llu,\"ms\":%.2f,\"ms_avg\":%.2f,\"cpu_ms\":%.2f,\"info\":\"%s\"}}",
                    s.nvofReady ? 1 : 0, info, (unsigned long long)s.ingests, (unsigned long long)s.pairs, (unsigned long long)s.synths, (unsigned long long)s.reals, (unsigned long long)s.copies,
                    (unsigned long long)s.flowErrors, (unsigned long long)s.renderErrors, s.lastFlowMs, s.flowN ? s.flowMsSum / s.flowN : 0.0, s.lastSynthMs,
                    s.synthN ? s.synthMsSum / s.synthN : 0.0, s.flowW, s.flowH, s.blocksW, s.blocksH, s.maskPts[0], s.maskPts[1], s.maskVisible[0], s.maskVisible[1],
                    strstr(s.nvofInfo, "camera turn") ? 1 : 0, s.camTurnDeg, s.camTurnPredDeg, s.camTurnAgree, s.camTurnBlocks, s.camTurnCpuMs,
                    (unsigned long long)s.camTurnMeasured, (unsigned long long)s.camTurnDoubtful, (unsigned long long)s.camTurnNotReady, (unsigned long long)s.camTurnLate,
                    (unsigned long long)s.camTurnCorrections, (unsigned long long)s.camTurnWaits, s.camTurnWaits ? s.camTurnWaitMsSum / s.camTurnWaits : 0.0, s.camTurnWaitMsMax,
                    s.turnFromFields ? "fields" : "flow", (unsigned long long)s.camTurnFromFields, (unsigned long long)s.camTurnFromFlow,
                    (unsigned long long)s.flowRuns,
                    s.neuralOn ? 1 : 0, s.neuralW, s.neuralH, (unsigned long long)s.neuralRuns, (unsigned long long)s.neuralOutputs, (unsigned long long)s.neuralFailures,
                    s.neuralMs, s.neuralMsAvg, s.neuralCpuMs, ninfo);
}
