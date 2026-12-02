// Frame generation (see framegen.h and docs/FRAME_GENERATION.md).
//
// Passes per rendered frame B (Ingest):   copy B into the history
// Passes per pair, neural synthesis (the default; turn source "fields", startPairFields): the network's own prep and run (neural.cpp) | with the
//                                         camera turn: prep (A seen from B's camera and B, both downscaled to the flow size) and one pass per
//                                         flow block that turns RIFE's fields into the measurement's record. No optical-flow engine, no median.
// Passes per pair, edge synthesis (and AIRFRAMEXR_FG_TURN_SOURCE=flow, and an output the network could not make): prep | optical-flow engine:
//                                         backward flow B -> A' on a block grid | our luma cost per block, 3x3 median
// Passes per output (Render):             one full-screen pass per eye: output pixel -> direction in the stamp pose -> B's camera; mode 0
//                                         samples B there; mode 1 synthesises the frame at t between A and B: neural composes from RIFE 4.4's
//                                         fields (neural.h); edge solves the vector where the content comes from, picks the candidate both
//                                         frames agree on at motion boundaries and shrinks doubtful motion toward B. Into the stream-size
//                                         output texture (the lab, the two-pass path: the encoder's foveation pass resamples it), or with a
//                                         FrameGenDirect straight into the encoder's input in its foveated layout (PSOutFov, the streamer).
#define NOMINMAX
#include "framegen.h"
#include "neural.h"
#include <windows.h>
#include <d3dcompiler.h>
#include "nvOpticalFlowD3D11.h"
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

namespace {
const char* kShader = R"(
cbuffer CB : register(b0) {
    float4 oA, oB, oC;      // M_out rows: direction in the output view -> direction in the current frame's view
    float4 pA, pB, pC;      // M_prev rows: direction in the current frame's view -> direction in the previous frame's view
    float4 tanF;            // l r u d tangents of the eye
    float4 eyeRect;         // x: u0 of this eye in the SBS textures, y: u width, z: full-res SBS width (px), w: height (px)
    float4 flowP;           // x, y: flow input scale (small / full), z: grid, w: t
    int4   blocks;          // x0 y0 x1 y1: block bounds of this eye in the flow texture (inclusive)
    float4 mode;            // x: pass mode, y: PSOutFov: the mask polygon's point count (0 = the whole eye), w: 1 = camera turn (the output pass fills the uncovered edge from the older frame)
    float4 flowIn;          // PSUnpack: x flow-input width of one eye, y flow-input height, z max flow (full-res px)
    float4 synth;           // output pass: y motion limit (full-res px), z cost scale, w photometric scale
    float4 neur;            // output pass, neural fields (FG_NEURAL): x 1 = compose from them, y still gate colour threshold, z still gate motion (full-res px)
    float4 neurDims;        // the fields' used width and height, padded width and height (network pixels)
    float4 fovA, fovB;      // PSOutFov: ALVR's FoveationVars: eyeSizeRatio xy, centerSize xy | centerShift xy, edgeRatio xy
};
Texture2D cur : register(t0);
Texture2D prev : register(t1);
Texture2D<int2> flow : register(t2);    // PSUnpack only: the engine's vectors (S10.5)
Texture2D<float4> filt : register(t4);   // the pair's filtered flow (PSFilter): xy backward flow (full-res px), z match cost; PSFilter reads PSUnpack's output here
SamplerState smp : register(s0);
struct VSOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VSOut VS(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id << 1) & 2, id & 2);
    o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1);
    o.uv = p;
    return o;
}
// the output pass with a mask: the eye's visible polygon (screen uv of this eye, convex, clockwise, grown by the margin of FrameGen::SetMask) as a triangle fan
cbuffer Poly : register(b1) { float4 polyPts[32]; };   // two points per float4
VSOut VSPoly(uint id : SV_VertexID) {
    uint t = id / 3, k = id - t * 3;
    uint idx = k == 0 ? 0 : t + k;
    float4 q = polyPts[idx >> 1];
    float2 p = (idx & 1) ? q.zw : q.xy;
    VSOut o;
    o.pos = float4(p.x * 2 - 1, 1 - p.y * 2, 0, 1);
    o.uv = p;
    return o;
}
float3 dirOf(float2 uv) { return float3(lerp(-tanF.x, tanF.y, uv.x), lerp(tanF.z, -tanF.w, uv.y), -1); }
bool projectTo(float3 d, out float2 uv) {
    uv = float2(0, 0);
    if (d.z > -1e-4) return false;
    float2 tt = d.xy / -d.z;
    uv = float2((tt.x + tanF.x) / (tanF.x + tanF.y), 1 - (tt.y + tanF.w) / (tanF.z + tanF.w));
    return all(uv >= 0) && all(uv <= 1);
}
float3 rot(float4 a, float4 b, float4 c, float3 d) { return float3(dot(a.xyz, d), dot(b.xyz, d), dot(c.xyz, d)); }
float2 sbs(float2 uv) { return float2(eyeRect.x + uv.x * eyeRect.y, uv.y); }
float2 uvToPx(float2 uv) { return float2(sbs(uv).x * eyeRect.z, uv.y * eyeRect.w); }
float2 pxToUv(float2 px) { return float2((px.x / eyeRect.z - eyeRect.x) / eyeRect.y, px.y / eyeRect.w); }
// prep: the flow input of one eye (small). mode 0: the current frame as is; 1: the previous frame seen from the current camera (t0 = that frame)
float4 PSPrep(VSOut i) : SV_Target {
    float2 uv = i.uv;
    if (mode.x > 0.5) {
        if (!projectTo(rot(pA, pB, pC, dirOf(i.uv)), uv)) return float4(0, 0, 0, 1);
    }
    return float4(cur.SampleLevel(smp, sbs(uv), 0).rgb, 1);
}
// Catmull-Rom (bicubic) fetch of a colour texture at an SBS uv, 5 bilinear taps (corner taps dropped, weights renormalised). The output is a
// resample of the rendered frame at sub-pixel offsets on every frame (the rotation to the stamp sample, the flow displacement); bilinear
// made every output visibly softer than the game (headset session 2026-10-14). Taps are kept inside this eye's column of the SBS texture.
float3 fetchCR(Texture2D tex, float2 uvS) {
    float2 size = eyeRect.zw;
    float2 inv = 1.0 / size;
    float2 pos = uvS * size;
    float2 tc1 = floor(pos - 0.5) + 0.5;
    float2 f = pos - tc1;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 off12 = w2 / w12;
    float2 t0 = (tc1 - 1.0) * inv, t3 = (tc1 + 2.0) * inv, t12 = (tc1 + off12) * inv;
    float2 lo = float2(eyeRect.x, 0) + 0.5 * inv, hi = float2(eyeRect.x + eyeRect.y, 1) - 0.5 * inv;
    float3 r = 0;
    float wsum = 0;
    float w;
    w = w12.x * w0.y;  r += tex.SampleLevel(smp, clamp(float2(t12.x, t0.y), lo, hi), 0).rgb * w;  wsum += w;
    w = w0.x * w12.y;  r += tex.SampleLevel(smp, clamp(float2(t0.x, t12.y), lo, hi), 0).rgb * w;  wsum += w;
    w = w12.x * w12.y; r += tex.SampleLevel(smp, clamp(t12, lo, hi), 0).rgb * w;                   wsum += w;
    w = w3.x * w12.y;  r += tex.SampleLevel(smp, clamp(float2(t3.x, t12.y), lo, hi), 0).rgb * w;  wsum += w;
    w = w12.x * w3.y;  r += tex.SampleLevel(smp, clamp(float2(t12.x, t3.y), lo, hi), 0).rgb * w;  wsum += w;
    return saturate(r / wsum);
}
// the previous frame at a point given in the current camera (eye-local uv)
bool samplePrev(float2 uvCur, out float3 c) {
    float2 uvP;
    c = float3(0, 0, 0);
    if (!projectTo(rot(pA, pB, pC, dirOf(uvCur)), uvP)) return false;
    c = fetchCR(prev, sbs(uvP));
    return true;
}
)"
// MSVC caps one string literal at 16 KB: the shader continues in a second literal
R"(// ---- edge-aware synthesis (ideas from VectorXR, MPL-2.0, github.com/DienerTech/vectorxr; re-implemented, no VectorXR code) -------------
// PSUnpack (per flow block, blocksW x blocksH): the engine's vector in full-res px (xy) and our own match cost (z): the mean luma difference of
// the block's flow-input texels against the aligned previous frame at the vector, plus a small motion penalty. The engine's cost byte has no
// fixed scale; a luma cost lets one threshold hold. t0 = the current frame (flow input), t1 = the aligned previous one, t2 = the engine's flow.
// blocks: x first block of eye 1, y blocksW, z blocksH, w grid; flowIn: x flow-input width of one eye, y flow-input height, z max flow (full-res px).
float lumaOf(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }
// The record of flow block C for a backward vector D (flow-input px: content at q in the current frame is at q + D in the previous): what the
// edge synthesis filters and the camera turn's measurement reads (FrameGen::harvestTurn). One definition for both sources of D, the engine's
// vector (PSUnpack) and RIFE's fields (PSTurnNeural), so the measurement's thresholds mean the same with either. A macro, not a function: the
// body stands in PSUnpack as it stood before the second source existed and PSUnpack compiles to the same bytecode (check_fg_shaders.sh prints
// its hash). It returns from the entry point. Its steps (no // comment inside: a line continuation would carry it over the next line):
//  - the cost: the previous frame is read at the exact sub-texel vector: a whole-texel offset alone costs ~0.1 at a hard edge moving a fraction
//    of a texel, which zeroed the confidence of correct vectors (rig marker drawn at the real frame's position: judder, 2026-10-24)
//  - a vector must beat no motion (zero <= cst + 0.004: the record is "still", with the still cost): on flat content (sky, a black background)
//    the engine returns noise vectors that match as well as standing still, and they carry thin detail nearby to the wrong place (the rig's
//    dots, 2026-10-24)
//  - w (info): 1 where the block has texture (its vector, or standing still, says something about the motion), 0 on flat content (the
//    camera-turn measurement skips it)
#define FG_BLOCK_RECORD(C, D) \
    int grid = blocks.w; \
    int eyeW = int(flowIn.x), eyeH = int(flowIn.y); \
    int x0 = C.x >= blocks.x ? eyeW : 0; \
    float2 d = D; \
    float sum = 0, zero = 0, n = 0, l1 = 0, l2 = 0; \
    for (int y = 0; y < grid; y++) { \
        for (int x = 0; x < grid; x++) { \
            int2 q = C * grid + int2(x, y); \
            if (q.x - x0 >= eyeW || q.y >= eyeH) continue; \
            float2 sp = float2(q) + 0.5 + d; \
            float lc = lumaOf(cur.Load(int3(q, 0)).rgb); \
            l1 += lc; l2 += lc * lc; \
            bool outside = sp.x < x0 || sp.x > x0 + eyeW || sp.y < 0 || sp.y > eyeH; \
            sum += outside ? 0.25 : abs(lc - lumaOf(prev.SampleLevel(smp, clamp(sp, float2(x0 + 0.5, 0.5), float2(x0 + eyeW - 0.5, eyeH - 0.5)) / float2(2 * eyeW, eyeH), 0).rgb)); \
            zero += abs(lc - lumaOf(prev.Load(int3(q, 0)).rgb)); \
            n += 1; \
        } \
    } \
    float cst = sum / max(n, 1.0) + 0.05 * length(d) / float(eyeW); \
    zero /= max(n, 1.0); \
    float lm = l1 / max(n, 1.0), tex = sqrt(max(l2 / max(n, 1.0) - lm * lm, 0.0)); \
    float info = tex > 0.015 ? 1.0 : 0.0; \
    if (zero <= cst + 0.004) return float4(0, 0, zero, info); \
    float2 f = d / flowP.xy; \
    float m = length(f); \
    if (m > flowIn.z) f *= flowIn.z / m; \
    return float4(f, cst, info);
float4 PSUnpack(VSOut i) : SV_Target {
    int2 c = int2(i.pos.xy);
    FG_BLOCK_RECORD(c, float2(flow.Load(int3(c, 0))) * (1.0 / 32.0))
}
// PSFilter: cost-weighted vector median over the 3x3 blocks around (within the eye): an isolated wrong vector loses to its neighbours without
// the averaging that would blur a motion boundary. t7 = PSUnpack's output.
float4 PSFilter(VSOut i) : SV_Target {
    int2 c = int2(i.pos.xy);
    int lo = c.x >= blocks.x ? blocks.x : 0, hi = c.x >= blocks.x ? blocks.y - 1 : blocks.x - 1;
    float4 s[9];
    [unroll] for (int k = 0; k < 9; k++) {
        int2 q = c + int2(k % 3 - 1, k / 3 - 1);
        q = int2(clamp(q.x, lo, hi), clamp(q.y, 0, blocks.z - 1));
        s[k] = filt.Load(int3(q, 0));
    }
    int best = 4;
    float bestScore = 1e30;
    [unroll] for (int a = 0; a < 9; a++) {
        float score = 0;
        [unroll] for (int b = 0; b < 9; b++) score += length(s[a].xy - s[b].xy) / (s[b].z + 0.01);
        if (score < bestScore) { bestScore = score; best = a; }
    }
    return float4(s[best].xy, min(s[best].z, s[4].z), 1);
}
// the filtered flow at a full-res SBS pixel, bilinear over the block grid (within this eye's blocks)
float4 filtAt(float2 px) {
    float2 fc = (px * flowP.xy + 0.5) / flowP.z - 0.5;
    fc = clamp(fc, float2(blocks.xy), float2(blocks.zw));
    int2 tl = int2(floor(fc));
    int2 br = min(tl + int2(1, 1), blocks.zw);
    float2 fr = fc - float2(tl);
    return lerp(lerp(filt.Load(int3(tl, 0)), filt.Load(int3(br.x, tl.y, 0)), fr.x), lerp(filt.Load(int3(tl.x, br.y, 0)), filt.Load(int3(br, 0)), fr.x), fr.y);
}
float maxDiff(float3 a, float3 b) { float3 d = abs(a - b); return max(d.r, max(d.g, d.b)); }
// how differently the two frames see the content candidate f brings to pO at time t (s = 1 - t): B at pO - f s, A at pO - f s + f
float candidateError(float2 pO, float2 f, float s) {
    float2 uvC = pxToUv(pO - f * s);
    float2 uvA = pxToUv(pO - f * s + f);
    if (any(uvC < 0) || any(uvC > 1)) return 1;
    float2 uvP;
    if (!projectTo(rot(pA, pB, pC, dirOf(uvA)), uvP)) return 1;
    return maxDiff(cur.SampleLevel(smp, sbs(uvC), 0).rgb, prev.SampleLevel(smp, sbs(uvP), 0).rgb);
}
// One output pixel at pO (B's camera): the vector is solved where the content comes from (two fixed-point steps: the flow at the output pixel
// belongs to whatever B shows there, not to what moves onto it); at a motion boundary (the block vectors around disagree by more than half a
// pixel) the candidate both frames agree on wins, which gives pixel-sharp edges instead of a smear of the block vectors; doubtful motion
// shrinks toward the still image of B (local judder) instead of crossfading two positions (a double image); A is blended in only where it
// agrees with B at the matched points.
float3 edgeSynth(float2 pO, float t) {
    float s = 1 - t;
    float4 here = filtAt(pO);
    float4 sol = filtAt(pO - here.xy * s);
    sol = filtAt(pO - sol.xy * s);
    float4 cand[7];
    cand[0] = sol; cand[1] = here;
    float2 fc = clamp((pO * flowP.xy + 0.5) / flowP.z - 0.5, float2(blocks.xy), float2(blocks.zw));
    int2 base = int2(floor(fc));
    [unroll] for (int k = 0; k < 4; k++) cand[2 + k] = filt.Load(int3(min(base + int2(k & 1, k >> 1), blocks.zw), 0));
    cand[6] = float4(0, 0, here.z, 1);
    float4 chosen = cand[0];
    float spread = 0;
    [unroll] for (int j = 1; j < 6; j++) spread = max(spread, length(cand[j].xy - chosen.xy));
    [branch] if (spread > 0.5) {
        float best = candidateError(pO, chosen.xy, s);
        [unroll] for (int k = 1; k < 7; k++) {
            float e = candidateError(pO, cand[k].xy, s) + (k == 6 ? 0.03 : 0.01);
            if (e < best) { best = e; chosen = cand[k]; }
        }
    }
    float shift = length(chosen.xy * s);
    // no agreement term on the confidence (VectorXR has none when interpolating): every pixel along a moving hard edge is a motion boundary
    // whose bilinear samples always disagree a little, and shrinking those vectors held the edges back (rig marker position error x2,
    // 2026-10-24). Noise vectors on flat content are zeroed in PSUnpack instead.
    float conf = saturate((synth.y - shift) / (0.25 * synth.y)) * saturate(1 - max(chosen.z - 0.02, 0) * synth.z);
    float2 f = chosen.xy * conf;
    float2 uvC = pxToUv(pO - f * s);
    float3 cc = fetchCR(cur, sbs(clamp(uvC, 0, 1)));
    float3 pc;
    if (!samplePrev(pxToUv(pO - f * s + f), pc)) return cc;
    // A is blended in by the time weight; the photometric gate applies only as far as the vector is doubted: a trusted vector's two ends,
    // blended, cancel its small error (each end is off the other way), and gating them at hard edges (they always differ a little there)
    // left the error in (rig marker position error x2, 2026-10-24); a doubted, shrunk vector blends only where the frames agree (no double image)
    float photo = lerp(saturate(1 - max(maxDiff(pc, cc) - 0.03, 0) * synth.w), 1, conf);
    return lerp(cc, pc, s * photo);
}
#ifdef FG_NEURAL
)"
// (a third literal: the 16 KB cap)
R"(// ---- neural fields (fg-neural; FrameGenConfig::neural, neural.h): RIFE 4.4's fields at the network's resolution, composed here at full resolution
StructuredBuffer<float> nFlow : register(t11);   // per eye 4 planes: x y to the older frame, x y to the newer one (network pixels)
StructuredBuffer<float> nMask : register(t12);   // per eye 1 plane: the logit of the older frame's weight
float nLerp(StructuredBuffer<float> buf, uint base, uint W, int2 p0, int2 p1, float2 f) {
    const float a = buf[base + p0.y * W + p0.x], b = buf[base + p0.y * W + p1.x], c = buf[base + p1.y * W + p0.x], d = buf[base + p1.y * W + p1.x];
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}
// One output pixel at uvB (the newer frame's camera, eye uv): the fields there, ONE sample of each original frame (the older one through the rotation
// into its own camera), blended by the network's mask; where both frames already agree and the fields barely move, the still frames themselves
// (the fields are never exactly zero: resampling still content through them costs detail; harness/rife/rife_compose.py, the still gate)
float3 neuralSynth(float2 uvB, float t) {
    const uint e = eyeRect.x > 0.25 ? 1u : 0u;
    const uint W = (uint)neurDims.z, pl = W * (uint)neurDims.w;
    const float2 p = clamp(uvB * neurDims.xy - 0.5, 0, neurDims.xy - 1);
    const int2 p0 = int2(floor(p));
    const int2 p1 = min(p0 + 1, int2(neurDims.xy) - 1);
    const float2 f = p - float2(p0);
    const float4 fl = float4(nLerp(nFlow, (e * 4 + 0) * pl, W, p0, p1, f), nLerp(nFlow, (e * 4 + 1) * pl, W, p0, p1, f),
                             nLerp(nFlow, (e * 4 + 2) * pl, W, p0, p1, f), nLerp(nFlow, (e * 4 + 3) * pl, W, p0, p1, f));
    const float wA = 1.0 / (1.0 + exp(-nLerp(nMask, e * pl, W, p0, p1, f)));
    const float2 toUv = 1.0 / neurDims.xy;
    const float3 cb = fetchCR(cur, sbs(clamp(uvB + fl.zw * toUv, 0, 1)));
    float3 ca;
    float3 o = samplePrev(uvB + fl.xy * toUv, ca) ? lerp(cb, ca, wA) : cb;
    const float pxScale = eyeRect.y * eyeRect.z / neurDims.x;   // full-resolution pixels per network pixel
    [branch] if (max(length(fl.xy), length(fl.zw)) * pxScale < neur.z) {
        float3 pz;
        if (samplePrev(uvB, pz)) {
            const float3 bz = fetchCR(cur, sbs(uvB));
            if (maxDiff(pz, bz) < neur.y) o = lerp(pz, bz, t);
        }
    }
    return o;
}
// ---- the camera turn's measurement from the fields (FrameGen::stageTurnFromFields; AIRFRAMEXR_FG_TURN_SOURCE) -------------------------------------
// The four planes at an eye uv (bilinear, as neuralSynth reads them): xy = displacement from the output-time pixel to the older frame, zw = to the
// newer one, network pixels; a frame is sampled at uv + displacement / neurDims.xy.
float4 nFlowAt(uint e, float2 uv) {
    const uint W = (uint)neurDims.z, pl = W * (uint)neurDims.w;
    const float2 p = clamp(uv * neurDims.xy - 0.5, 0, neurDims.xy - 1);
    const int2 p0 = int2(floor(p));
    const int2 p1 = min(p0 + 1, int2(neurDims.xy) - 1);
    const float2 f = p - float2(p0);
    return float4(nLerp(nFlow, (e * 4 + 0) * pl, W, p0, p1, f), nLerp(nFlow, (e * 4 + 1) * pl, W, p0, p1, f),
                  nLerp(nFlow, (e * 4 + 2) * pl, W, p0, p1, f), nLerp(nFlow, (e * 4 + 3) * pl, W, p0, p1, f));
}
// PSTurnNeural (per flow block, PSUnpack's target, constants and record): the block's backward vector from RIFE's fields instead of the engine.
// Both of the network's frames are in the newer frame's camera (the older one aligned into it, as the flow's inputs), and the fields are given at
// the output-time pixel o: the content shown at o is at o + zw in the newer frame and at o + xy in the aligned older one. So the content at the
// block's centre b in the newer frame is the one of the o with o + zw(o) = b (two fixed-point steps, as edgeSynth solves its vector), and its
// match in the older frame is o + xy(o) = b + (xy - zw)(o): the backward vector is xy - zw, whatever the fields' time t. Network pixels -> eye uv
// (/ neurDims.xy) -> flow-input pixels (x the eye's flow-input size), the unit of PSUnpack's vector; FG_BLOCK_RECORD turns it into full-resolution
// pixels. t0 = the current frame (flow input), t1 = the aligned previous one, t11 = the fields.
float4 PSTurnNeural(VSOut i) : SV_Target {
    const int2 c = int2(i.pos.xy);
    const bool right = c.x >= blocks.x;
    const float2 eyeSz = float2(flowIn.x, flowIn.y);
    const float2 toUv = 1.0 / neurDims.xy;
    const float2 uvb = (float2(c) * float(blocks.w) + 0.5 * float(blocks.w) - float2(right ? flowIn.x : 0.0, 0.0)) / eyeSz;
    const uint e = right ? 1u : 0u;
    float2 uo = uvb - nFlowAt(e, uvb).zw * toUv;
    uo = uvb - nFlowAt(e, uo).zw * toUv;
    const float4 fl = nFlowAt(e, uo);
    const float2 back = (fl.xy - fl.zw) * toUv * eyeSz;
    // a field that is not a number (a broken run) carries no information: cost 1, flag 0 (the measurement skips the block)
    const bool finite = abs(back.x) < 1e6 && abs(back.y) < 1e6;
    [branch] if (finite) {
        FG_BLOCK_RECORD(c, back)
    }
    return float4(0, 0, 1, 0);
}
#endif
)"
R"(
// One output pixel at UV (this eye's screen uv in the stream frame, u = 0 at the eye's left edge): the output pass's whole logic, for the
// full-size output (PSOut: UV = the pixel) and for the foveated one (PSOutFov: UV = where the foveation takes that pixel from). A macro, not
// a function: the body then stands in each entry point as it stood in PSOut before the direct output existed, and PSOut compiles to the same
// bytecode as before (tools/wsl/check_fg_shaders.sh prints its hash; as a function the compiler ordered the whole pass differently).
// Its steps: outside the newer frame's view, the camera turn (mode.w) takes the edge from the older frame where that one covers it (a turned
// view always uncovers one), else black; with the neural fields (FG_NEURAL, compiled in only with FrameGenConfig::neural: without it the
// output pass is the edge synthesis's bytecode) the neural compose; else the edge synthesis; mode 0: the rendered frame, rotated to the stamp.
// (No // comment inside the macro: a line continuation would carry it over the next line.)
#ifdef FG_NEURAL
#define FG_OUT_NEURAL [branch] if (mode.x > 0.5 && neur.x > 0.5) return float4(neuralSynth(uvB, flowP.w), 1);
#else
#define FG_OUT_NEURAL
#endif
#define FG_OUT_AT(UV) \
    float2 uvB; \
    float3 dB = rot(oA, oB, oC, dirOf(UV)); \
    if (!projectTo(dB, uvB)) { \
        float2 uvA; \
        [branch] if (mode.w > 0.5 && mode.x > 0.5 && projectTo(rot(pA, pB, pC, dB), uvA)) return float4(fetchCR(prev, sbs(uvA)), 1); \
        return float4(0, 0, 0, 1); \
    } \
    FG_OUT_NEURAL \
    [branch] if (mode.x > 0.5) return float4(edgeSynth(uvToPx(uvB), flowP.w), 1); \
    return float4(fetchCR(cur, sbs(uvB)), 1);
float4 PSOut(VSOut i) : SV_Target {
    FG_OUT_AT(i.uv)
}
// ---- direct output (FrameGen::Render with a FrameGenDirect; AIRFRAMEXR_FG_DIRECT): the output drawn in the encoder's foveated layout ----------
// ALVR's foveation: where the foveated frame takes a pixel from. The lines between the two marks are CompressAxisAlignedPixelShader.hlsl's own
// (nvenc/encoder/alvr_server/shader), with its FoveationVars read from fovA / fovB; tools/wsl/check_fg_shaders.sh compiles them inside that
// shader's frame and compares the result with the committed bytecode of the encoder's pass, so the two cannot drift apart unseen.
// eyeUV: the foveated eye's uv as that shader's TextureToEyeUV gives it (u = 0 at the eye's OUTER edge: the right eye is mirrored); the
// result: the source eye's uv in the same convention (what it hands to EyeToTextureUV).
float2 fovSource(float2 eyeUV) {
    const float2 eyeSizeRatio = fovA.xy, centerSize = fovA.zw, centerShift = fovB.xy, edgeRatio = fovB.zw;   // FOV_CONSTANTS
    // FOV_BEGIN
    eyeUV = eyeUV / eyeSizeRatio;

    float2 c0 = (1. - centerSize) / 2.;
    float2 c1 = (edgeRatio - 1.) * c0 * (centerShift + 1.) / edgeRatio;
    float2 c2 = (edgeRatio - 1.) * centerSize + 1.;

    float2 loBound = c0 * (centerShift + 1.) / c2;
    float2 hiBound = c0 * (centerShift - 1.) / c2 + 1.;
    float2 underBound = float2(eyeUV.x < loBound.x, eyeUV.y < loBound.y);
    float2 inBound = float2(loBound.x < eyeUV.x && eyeUV.x < hiBound.x,
                            loBound.y < eyeUV.y && eyeUV.y < hiBound.y);
    float2 overBound = float2(eyeUV.x > hiBound.x, eyeUV.y > hiBound.y);

    float2 center = eyeUV * c2 / edgeRatio + c1;
    float2 d2 = eyeUV * c2;
    float2 d3 = (eyeUV - 1.) * c2 + 1.;
    float2 g1 = eyeUV / loBound;
    float2 g2 = (1. - eyeUV) / (1. - hiBound);

    float2 leftEdge = g1 * center + (1. - g1) * d2;
    float2 rightEdge = g2 * center + (1. - g2) * d3;

    float2 compressedUV = underBound * leftEdge + inBound * center + overBound * rightEdge;
    // FOV_END
    return compressedUV;
}
// PSOutFov: one pixel of the encoder's foveated frame (one eye's half of it, drawn as a full-screen triangle in that half's viewport). The
// two-pass path draws the output at the stream size and lets the encoder's foveation pass resample it; here the foveated pixel's source
// position is computed with that pass's own mapping and the output is shaded there, once. Invariants: the same mapping (fovSource); the same
// picture logic (FG_OUT_AT); the mask is the same polygon, tested where it is defined (the source eye's screen uv, exact: the mapping bends a
// straight edge at the foveated frame's edges, so the polygon cannot be drawn as geometry here), black outside it; the frame's padding (the
// foveated size rounded up to 32: a source uv past 1) repeats the eye's edge pixel instead of reading the other eye as the two-pass sampler does.
float4 PSOutFov(VSOut i) : SV_Target {
    const bool right = eyeRect.x > 0.25;
    const float2 src = fovSource(float2(right ? 1.0 - i.uv.x : i.uv.x, i.uv.y));
    const float2 uv = saturate(float2(right ? 1.0 - src.x : src.x, src.y));   // EyeToTextureUV, as this eye's screen uv
    const int n = int(mode.y);
    [loop] for (int k = 0; k < n; k++) {
        // inside a convex polygon given clockwise on the screen (FrameGen::SetMask): on the inner side of every edge (a doubled point: 0, inside)
        const int j = k + 1 < n ? k + 1 : 0;
        const float4 qa = polyPts[k >> 1], qb = polyPts[j >> 1];
        const float2 a = (k & 1) ? qa.zw : qa.xy, b = (j & 1) ? qb.zw : qb.xy;
        if ((b.x - a.x) * (uv.y - a.y) - (b.y - a.y) * (uv.x - a.x) < 0) return float4(0, 0, 0, 1);
    }
    FG_OUT_AT(uv)
}
)";

struct Cb {
    float oA[4], oB[4], oC[4];
    float pA[4], pB[4], pC[4];
    float tanF[4];
    float eyeRect[4];
    float flowP[4];
    int blocks[4];
    float mode[4];
    float flowIn[4];
    float synth[4];
    float neur[4];
    float neurDims[4];
    float fovA[4], fovB[4];
};

void qmatRow(const float* q, double m[9]) {   // row-major rotation matrix of a unit quaternion (x y z w)
    double x = q[0], y = q[1], z = q[2], w = q[3];
    const double n = std::sqrt(x * x + y * y + z * z + w * w);
    if (n > 0) { x /= n; y /= n; z /= n; w /= n; } else { x = y = z = 0; w = 1; }
    m[0] = 1 - 2 * (y * y + z * z); m[1] = 2 * (x * y - z * w);     m[2] = 2 * (x * z + y * w);
    m[3] = 2 * (x * y + z * w);     m[4] = 1 - 2 * (x * x + z * z); m[5] = 2 * (y * z - x * w);
    m[6] = 2 * (x * z - y * w);     m[7] = 2 * (y * z + x * w);     m[8] = 1 - 2 * (x * x + y * y);
}
// M = Ra^T * Rb: a direction in frame b -> world -> frame a
void relRot(const float* qa, const float* qb, float out[9]) {
    double ra[9], rb[9];
    qmatRow(qa, ra); qmatRow(qb, rb);
    for (int r = 0; r < 3; r++) for (int c = 0; c < 3; c++) { double acc = 0; for (int k = 0; k < 3; k++) acc += ra[k * 3 + r] * rb[k * 3 + c]; out[r * 3 + c] = (float)acc; }
}
void rows(const float m[9], float* a, float* b, float* c) {
    a[0] = m[0]; a[1] = m[1]; a[2] = m[2]; a[3] = 0;
    b[0] = m[3]; b[1] = m[4]; b[2] = m[5]; b[3] = 0;
    c[0] = m[6]; c[1] = m[7]; c[2] = m[8]; c[3] = 0;
}
// Hamilton product a * b (x y z w): the rotation b, then a
void qmul(const float* a, const float* b, float* o) {
    const float x = a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1];
    const float y = a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0];
    const float z = a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3];
    const float w = a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2];
    o[0] = x; o[1] = y; o[2] = z; o[3] = w;
}
// the orientation q (x y z w), then a turn of `yaw` radians about the tracking up axis: what a game's stick turn does to the view
void withYaw(const float* q, double yaw, float* o) {
    if (yaw == 0) { memcpy(o, q, 16); return; }
    const float y[4] = { 0.f, (float)std::sin(yaw * 0.5), 0.f, (float)std::cos(yaw * 0.5) };
    qmul(y, q, o);
}
// IEEE half -> float, exact (the bits rebuilt; no libm call: the camera turn reads four per flow block)
float half2f(uint16_t h) {
    const uint32_t sgn = (uint32_t)(h & 0x8000) << 16, ex = (h >> 10) & 31;
    uint32_t man = h & 1023, bits;
    if (ex == 31) bits = sgn | 0x7F800000u | (man << 13);                 // infinity, NaN
    else if (ex != 0) bits = sgn | ((ex + 112) << 23) | (man << 13);      // normal
    else if (man == 0) bits = sgn;                                        // zero
    else {                                                                // subnormal: man * 2^-24
        uint32_t e = 113;
        while (!(man & 1024)) { man <<= 1; e--; }
        bits = sgn | (e << 23) | ((man & 1023) << 13);
    }
    float v; memcpy(&v, &bits, 4);
    return v;
}
void seterr(char* err, int n, const char* s) { if (err && n > 0) { strncpy(err, s, n - 1); err[n - 1] = 0; } }
template <class T> void rel(T*& p) { if (p) { p->Release(); p = nullptr; } }
}

struct FrameGen::Impl {
    FrameGenConfig cfg;
    // D3D pipeline
    ID3D11VertexShader* vs = nullptr; ID3D11PixelShader* psPrep = nullptr; ID3D11PixelShader* psOut = nullptr;
    // the mask (SetMask): per eye the polygon the output pass draws, in this eye's screen uv (two points per float4), and its point count
    ID3D11VertexShader* vsPoly = nullptr; ID3D11Buffer* cbPoly = nullptr;
    float poly[2][128] = {}; int polyN[2] = {};
    ID3D11Buffer* cb = nullptr; ID3D11SamplerState* smp = nullptr;
    // frame history: a ring of kHist rendered frames and their per-eye render orientations; pair k = (k-1, k) has its filtered flow in pairFilt[k]
    static constexpr int H = FrameGen::kHist;
    ID3D11Texture2D* real[H] = {}; ID3D11ShaderResourceView* realSrv[H] = {};
    float realQ[H][8] = {};
    // edge-aware synthesis: the engine's vectors with our luma cost (unpack), then the 3x3 median (filter) per history pair
    ID3D11PixelShader* psUnpack = nullptr; ID3D11PixelShader* psFilter = nullptr;
    ID3D11Texture2D* unpackTex = nullptr; ID3D11ShaderResourceView* unpackSrv = nullptr; ID3D11RenderTargetView* unpackRtv = nullptr;
    ID3D11Texture2D* pairFilt[H] = {}; ID3D11ShaderResourceView* pairFiltSrv[H] = {}; ID3D11RenderTargetView* pairFiltRtv[H] = {};
    ID3D11Texture2D* zeroFilt = nullptr; ID3D11ShaderResourceView* zeroFiltSrv = nullptr;   // no flow: zero motion at the maximum cost
    // the pair's flow is computed by the first render that needs it (a synthetic output), not at ingest
    bool pairFlowValid[H] = {};
    int cur = 0;                      // ring index of the newest rendered frame in real[]
    DXGI_FORMAT fmt = DXGI_FORMAT_UNKNOWN;
    ID3D11RenderTargetView* outRtv = nullptr;
    // optical flow
    HMODULE dll = nullptr;
    NV_OF_D3D11_API_FUNCTION_LIST api{};
    NvOFHandle of = nullptr;
    int flowW = 0, flowH = 0, blocksW = 0, blocksH = 0, grid = 4;
    ID3D11Texture2D* flowIn[2] = {}; ID3D11RenderTargetView* flowInRtv[2] = {}; ID3D11ShaderResourceView* flowInSrv[2] = {};
    ID3D11Texture2D* flowOut = nullptr; ID3D11ShaderResourceView* flowOutSrv = nullptr;
    NvOFGPUBufferHandle hIn[2] = {}, hFlow = nullptr;
    // timings
    ID3D11Query* qDisjoint = nullptr; ID3D11Query* qDisjointR = nullptr; ID3D11Query* qT[4] = {};
    bool flowTimed = false, synthTimed = false;
    float fov8[8] = {};
    // camera turn (cfg.camTurn): each history frame's yaw on top of its head orientation, the turn predicted for the next pair, and the
    // measurement in flight (the pair's filtered flow copied to a staging texture, read one pair later without waiting)
    double camYaw[H] = {}; double turnPred = 0;
    double realT[H] = {};       // each history frame's content time (s, 0 = unknown)
    double turnRate = 0;        // the last measured turn per second of content time (0 = none, or no times: turnPred per pair instead)
    bool haveRate = false;
    // the turn predicted for pair (a, b): the rate times its time step when both times are known, else the last pair's turn
    double predictTurn(int a, int b) const {
        const double dt = realT[b] - realT[a];
        return haveRate && realT[a] > 0 && realT[b] > 0 && dt > 0 && dt < 0.25 ? turnRate * dt : turnPred;
    }
    ID3D11Texture2D* turnStage[H] = {};   // per pair (indexed by its newer frame): its unpacked vectors, read without waiting
    bool turnPending[H] = {}; float turnQ[H][8] = {}; float turnFov[H][8] = {}; double turnUsed[H] = {};
    bool turnRecompute = false;           // computeFlow is redoing a pair with a corrected turn: no new measurement
    // Turn source (AIRFRAMEXR_FG_TURN_SOURCE, read once in Init; FrameGen::startPairFields has the order of operations). fieldsMode: the network is
    // on and the switch is not "flow": the camera turn's measurement comes from RIFE's fields and the optical-flow engine runs only for an output
    // the edge synthesis draws. Off: the flow of every pair, as before.
    bool fieldsMode = false;
    ID3D11PixelShader* psTurnNeural = nullptr;
    // Direct output (Render with a FrameGenDirect; AIRFRAMEXR_FG_DIRECT is the caller's switch, nvh_fg.cpp): the output pass in the encoder's
    // foveated layout, and the render-target views of the encoder's input frames it draws into (a short ring the encoder cycles through; a view
    // holds its texture, and the generator dies before the encoder: nvh_destroy). psOutFov null: the shader did not compile, two passes only.
    ID3D11PixelShader* psOutFov = nullptr;
    struct DirectTarget { ID3D11Texture2D* tex; ID3D11RenderTargetView* rtv; int w, h; };
    DirectTarget directTargets[16] = {}; int directN = 0;
    const DirectTarget* directTarget(ID3D11Device* dev, ID3D11Texture2D* tex) {
        if (!tex) return nullptr;
        for (int k = 0; k < directN; k++) if (directTargets[k].tex == tex) return &directTargets[k];
        D3D11_TEXTURE2D_DESC td{}; tex->GetDesc(&td);
        ID3D11RenderTargetView* rtv = nullptr;
        if (!(td.BindFlags & D3D11_BIND_RENDER_TARGET) || td.SampleDesc.Count != 1 || FAILED(dev->CreateRenderTargetView(tex, nullptr, &rtv)) || !rtv) return nullptr;
        if (directN == 16) { for (auto& d : directTargets) rel(d.rtv); directN = 0; }   // more textures than an encoder has: start again
        directTargets[directN] = DirectTarget{ tex, rtv, (int)td.Width, (int)td.Height };
        return &directTargets[directN++];
    }
    bool turnStaged[H] = {};              // fields mode: the pair's measurement has been staged (from the fields or, on the edge path, the flow): once per pair
    int prepPair = -1;                    // fields mode: flowIn[] hold this pair's prep at its present orientations (-1: none; a new frame or a corrected turn resets it)
    uint64_t frameSerial[H] = {};         // each history frame's ingest number: with its predecessor's it names a pair's contents (the network's prep cache)
    std::vector<float> turnHist, turnEps, turnWts, turnU, turnPeakU;   // harvestTurn's working lists, kept between pairs (no allocation per pair)
    // the effective orientation of history frame k, eye e: its render orientation turned by its camera yaw
    void effQ(int k, int e, float* o) const { withYaw(realQ[k] + e * 4, cfg.camTurn ? camYaw[k] : 0.0, o); }
    // neural fields (cfg.neural): the network, and which pair and time its fields belong to (one set: the pair being shown)
    std::unique_ptr<NeuralFields> neural;
    int neuralPair = -1; float neuralT = -1.f;
    // the times of the two latest synthetic outputs: equal (the 1/2 rate's 0.5) = a steady pattern, worth running a new pair's fields early, at
    // that time; different (the 1/3 rate: 1/3 and 2/3 within each pair) = each output runs its own
    float lastSynthT[2] = { 0.5f, 0.5f };
};

FrameGen::FrameGen(ID3D11Device* dev, ID3D11DeviceContext* ctx) : m_i(new Impl()), m_dev(dev), m_ctx(ctx) {}

FrameGen::~FrameGen() {
    Impl& I = *m_i;
    if (I.of) {
        for (auto& h : I.hIn) if (h) I.api.nvOFUnregisterResourceD3D11(h);
        if (I.hFlow) I.api.nvOFUnregisterResourceD3D11(I.hFlow);
        I.api.nvOFDestroy(I.of);
    }
    if (I.dll) FreeLibrary(I.dll);
    for (int k = 0; k < 2; k++) { rel(I.flowInRtv[k]); rel(I.flowInSrv[k]); rel(I.flowIn[k]); }
    for (int k = 0; k < Impl::H; k++) { rel(I.pairFiltSrv[k]); rel(I.pairFiltRtv[k]); rel(I.pairFilt[k]); }
    rel(I.unpackSrv); rel(I.unpackRtv); rel(I.unpackTex); rel(I.zeroFiltSrv); rel(I.zeroFilt); rel(I.psUnpack); rel(I.psFilter); rel(I.psTurnNeural); rel(I.psOutFov);
    for (auto& d : I.directTargets) rel(d.rtv);
    for (int k = 0; k < Impl::H; k++) { rel(I.realSrv[k]); rel(I.real[k]); }
    rel(I.flowOutSrv); rel(I.flowOut); rel(I.outRtv); rel(m_out);
    for (auto& t : I.turnStage) rel(t);
    rel(I.vs); rel(I.psPrep); rel(I.psOut); rel(I.cb); rel(I.smp); rel(I.qDisjoint); rel(I.qDisjointR); rel(I.vsPoly); rel(I.cbPoly);
    for (auto& q : I.qT) rel(q);
    delete m_i;
}

bool FrameGen::Init(int w, int h, const FrameGenConfig& cfg, char* err, int errlen) {
    Impl& I = *m_i;
    I.cfg = cfg;
    if (const char* v = getenv("AIRFRAMEXR_FG_NEURAL_SCALE")) I.cfg.neuralScale = (float)atof(v);
    if (const char* v = getenv("AIRFRAMEXR_FG_NEURAL_STILL")) I.cfg.neuralStill = (float)atof(v);
    if (const char* v = getenv("AIRFRAMEXR_FG_NEURAL_STILL_PX")) I.cfg.neuralStillPx = (float)atof(v);
    if (const wchar_t* v = _wgetenv(L"AIRFRAMEXR_FG_NEURAL_DIR")) wcsncpy_s(I.cfg.neuralDir, v, _TRUNCATE);
    m_w = w; m_h = h;
    // shaders
    ID3DBlob *vb = nullptr, *vp = nullptr, *p1 = nullptr, *p2 = nullptr, *p5 = nullptr, *p6 = nullptr, *e = nullptr;
    const D3D_SHADER_MACRO neuralDefs[] = { { "FG_NEURAL", "1" }, { nullptr, nullptr } };   // the output pass with the neural compose (cfg.neural only)
    if (FAILED(D3DCompile(kShader, strlen(kShader), "framegen", nullptr, nullptr, "VS", "vs_5_0", 0, 0, &vb, &e)) ||
        FAILED(D3DCompile(kShader, strlen(kShader), "framegen", nullptr, nullptr, "VSPoly", "vs_5_0", 0, 0, &vp, &e)) ||
        FAILED(D3DCompile(kShader, strlen(kShader), "framegen", nullptr, nullptr, "PSPrep", "ps_5_0", 0, 0, &p1, &e)) ||
        FAILED(D3DCompile(kShader, strlen(kShader), "framegen", I.cfg.neural ? neuralDefs : nullptr, nullptr, "PSOut", "ps_5_0", 0, 0, &p2, &e)) ||
        FAILED(D3DCompile(kShader, strlen(kShader), "framegen", nullptr, nullptr, "PSUnpack", "ps_5_0", 0, 0, &p5, &e)) ||
        FAILED(D3DCompile(kShader, strlen(kShader), "framegen", nullptr, nullptr, "PSFilter", "ps_5_0", 0, 0, &p6, &e))) {
        seterr(err, errlen, e ? (const char*)e->GetBufferPointer() : "frame generation shader compile failed");
        if (e) e->Release();
        return false;
    }
    m_dev->CreateVertexShader(vb->GetBufferPointer(), vb->GetBufferSize(), nullptr, &I.vs);
    m_dev->CreateVertexShader(vp->GetBufferPointer(), vp->GetBufferSize(), nullptr, &I.vsPoly);
    m_dev->CreatePixelShader(p1->GetBufferPointer(), p1->GetBufferSize(), nullptr, &I.psPrep);
    m_dev->CreatePixelShader(p2->GetBufferPointer(), p2->GetBufferSize(), nullptr, &I.psOut);
    m_dev->CreatePixelShader(p5->GetBufferPointer(), p5->GetBufferSize(), nullptr, &I.psUnpack);
    m_dev->CreatePixelShader(p6->GetBufferPointer(), p6->GetBufferSize(), nullptr, &I.psFilter);
    vb->Release(); vp->Release(); p1->Release(); p2->Release(); p5->Release(); p6->Release();
    {
        // the direct output's pass (the output pass in the encoder's foveated layout): the same macro set as PSOut. Not fatal: without it every
        // output takes the two passes (stats.directReady stays false)
        ID3DBlob* p8 = nullptr; ID3DBlob* e8 = nullptr;
        if (SUCCEEDED(D3DCompile(kShader, strlen(kShader), "framegen", I.cfg.neural ? neuralDefs : nullptr, nullptr, "PSOutFov", "ps_5_0", 0, 0, &p8, &e8)) && p8) {
            m_dev->CreatePixelShader(p8->GetBufferPointer(), p8->GetBufferSize(), nullptr, &I.psOutFov);
        }
        if (p8) p8->Release();
        if (e8) e8->Release();
        stats.directReady = I.psOutFov != nullptr;
    }
    if (I.cfg.neural) {
        // the camera turn's measurement from the fields (turn source "fields"): it reads the buffers the neural compose reads
        ID3DBlob* p7 = nullptr;
        if (FAILED(D3DCompile(kShader, strlen(kShader), "framegen", neuralDefs, nullptr, "PSTurnNeural", "ps_5_0", 0, 0, &p7, &e))) {
            seterr(err, errlen, e ? (const char*)e->GetBufferPointer() : "frame generation shader compile failed");
            if (e) e->Release();
            return false;
        }
        m_dev->CreatePixelShader(p7->GetBufferPointer(), p7->GetBufferSize(), nullptr, &I.psTurnNeural);
        p7->Release();
        if (!I.psTurnNeural) { seterr(err, errlen, "frame generation pipeline objects"); return false; }
    }
    D3D11_BUFFER_DESC bd{}; bd.ByteWidth = sizeof(Cb); bd.Usage = D3D11_USAGE_DEFAULT; bd.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    m_dev->CreateBuffer(&bd, nullptr, &I.cb);
    bd.ByteWidth = sizeof(I.poly[0]);
    m_dev->CreateBuffer(&bd, nullptr, &I.cbPoly);
    D3D11_SAMPLER_DESC sd{}; sd.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR; sd.AddressU = sd.AddressV = sd.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP; sd.MaxLOD = D3D11_FLOAT32_MAX;
    m_dev->CreateSamplerState(&sd, &I.smp);
    if (!I.vs || !I.vsPoly || !I.psPrep || !I.psOut || !I.psUnpack || !I.psFilter || !I.cb || !I.cbPoly || !I.smp) { seterr(err, errlen, "frame generation pipeline objects"); return false; }
    D3D11_QUERY_DESC qd{ D3D11_QUERY_TIMESTAMP_DISJOINT, 0 }, qt{ D3D11_QUERY_TIMESTAMP, 0 };
    m_dev->CreateQuery(&qd, &I.qDisjoint);
    m_dev->CreateQuery(&qd, &I.qDisjointR);
    for (auto& q : I.qT) m_dev->CreateQuery(&qt, &q);

    // the optical-flow engine (driver library; absent on non-NVIDIA or pre-Turing systems)
    I.dll = LoadLibraryA("nvofapi64.dll");
    if (!I.dll) { seterr(err, errlen, "nvofapi64.dll not found: this driver / GPU has no optical-flow engine (Turing or later needed)"); snprintf(stats.nvofInfo, sizeof stats.nvofInfo, "no nvofapi64.dll"); return false; }
    typedef NV_OF_STATUS(NVOFAPI * PFNCreate)(uint32_t, NV_OF_D3D11_API_FUNCTION_LIST*);
    auto create = (PFNCreate)GetProcAddress(I.dll, "NvOFAPICreateInstanceD3D11");
    if (!create) { seterr(err, errlen, "NvOFAPICreateInstanceD3D11 missing in nvofapi64.dll"); return false; }
    NV_OF_STATUS st = create(NV_OF_API_VERSION, &I.api);
    if (st != NV_OF_SUCCESS) {
        char b[160]; snprintf(b, sizeof b, "NvOFAPICreateInstanceD3D11 (API %d.%d) failed: status %d (driver too old?)", NV_OF_API_MAJOR_VERSION, NV_OF_API_MINOR_VERSION, (int)st);
        seterr(err, errlen, b); snprintf(stats.nvofInfo, sizeof stats.nvofInfo, "%s", b); return false;
    }
    st = I.api.nvCreateOpticalFlowD3D11(m_dev, m_ctx, &I.of);
    if (st != NV_OF_SUCCESS || !I.of) {
        char b[160]; snprintf(b, sizeof b, "nvCreateOpticalFlowD3D11 failed: status %d (no optical-flow engine on this GPU?)", (int)st);
        seterr(err, errlen, b); snprintf(stats.nvofInfo, sizeof stats.nvofInfo, "%s", b); I.of = nullptr; return false;
    }
    // supported output grids: the requested one, else the nearest larger, else the largest
    uint32_t grids[8] = {}; uint32_t n = 8;
    I.grid = cfg.grid;
    if (I.api.nvOFGetCaps(I.of, NV_OF_CAPS_SUPPORTED_OUTPUT_GRID_SIZES, grids, &n) == NV_OF_SUCCESS && n > 0) {
        bool ok = false; uint32_t best = 0, largest = 0;
        for (uint32_t k = 0; k < n && k < 8; k++) {
            if ((int)grids[k] == cfg.grid) ok = true;
            if (grids[k] > (uint32_t)cfg.grid && (best == 0 || grids[k] < best)) best = grids[k];
            largest = std::max(largest, grids[k]);
        }
        if (!ok) I.grid = (int)(best ? best : largest);
    }
    uint32_t wmin = 32, hmin = 32, wmax = 8192, hmax = 8192, one = 1;
    I.api.nvOFGetCaps(I.of, NV_OF_CAPS_WIDTH_MIN, &wmin, &one); one = 1; I.api.nvOFGetCaps(I.of, NV_OF_CAPS_HEIGHT_MIN, &hmin, &one);
    one = 1; I.api.nvOFGetCaps(I.of, NV_OF_CAPS_WIDTH_MAX, &wmax, &one); one = 1; I.api.nvOFGetCaps(I.of, NV_OF_CAPS_HEIGHT_MAX, &hmax, &one);
    const float sc = std::min(1.f, std::max(0.1f, cfg.flowScale));
    auto align = [](int v, int a) { return (v + a - 1) / a * a; };
    I.flowW = std::min<int>((int)wmax, std::max<int>((int)wmin, align((int)std::lround(w * sc), 2 * I.grid)));
    I.flowH = std::min<int>((int)hmax, std::max<int>((int)hmin, align((int)std::lround(h * sc), 2 * I.grid)));
    I.blocksW = (I.flowW + I.grid - 1) / I.grid; I.blocksH = (I.flowH + I.grid - 1) / I.grid;
    NV_OF_INIT_PARAMS ip{};
    ip.width = I.flowW; ip.height = I.flowH; ip.outGridSize = (NV_OF_OUTPUT_VECTOR_GRID_SIZE)I.grid; ip.hintGridSize = NV_OF_HINT_VECTOR_GRID_SIZE_UNDEFINED;
    ip.mode = NV_OF_MODE_OPTICALFLOW; ip.perfLevel = (NV_OF_PERF_LEVEL)cfg.perfLevel; ip.enableExternalHints = NV_OF_FALSE; ip.enableOutputCost = NV_OF_FALSE;   // our own luma cost (PSUnpack) is the one used
    ip.disparityRange = NV_OF_STEREO_DISPARITY_RANGE_UNDEFINED; ip.enableRoi = NV_OF_FALSE; ip.predDirection = NV_OF_PRED_DIRECTION_FORWARD; ip.enableGlobalFlow = NV_OF_FALSE;
    ip.inputBufferFormat = NV_OF_BUFFER_FORMAT_ABGR8;
    st = I.api.nvOFInit(I.of, &ip);
    if (st != NV_OF_SUCCESS) {
        char le[MIN_ERROR_STRING_SIZE + 1] = ""; uint32_t ls = MIN_ERROR_STRING_SIZE; I.api.nvOFGetLastError(I.of, le, &ls);
        char b[200]; snprintf(b, sizeof b, "nvOFInit %dx%d grid %d perf %d failed: status %d %s", I.flowW, I.flowH, I.grid, cfg.perfLevel, (int)st, le);
        seterr(err, errlen, b); snprintf(stats.nvofInfo, sizeof stats.nvofInfo, "%s", b); return false;
    }
    // buffers: ours, registered with the engine (B8G8R8A8 inputs, R16G16_SINT flow in S10.5)
    auto tex = [&](int tw, int th, DXGI_FORMAT f, UINT bind, ID3D11Texture2D** out) {
        D3D11_TEXTURE2D_DESC td{}; td.Width = tw; td.Height = th; td.MipLevels = 1; td.ArraySize = 1; td.Format = f; td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT; td.BindFlags = bind;
        return SUCCEEDED(m_dev->CreateTexture2D(&td, nullptr, out));
    };
    for (int k = 0; k < 2; k++) {
        if (!tex(I.flowW, I.flowH, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, &I.flowIn[k]) ||
            FAILED(m_dev->CreateRenderTargetView(I.flowIn[k], nullptr, &I.flowInRtv[k])) ||
            FAILED(m_dev->CreateShaderResourceView(I.flowIn[k], nullptr, &I.flowInSrv[k]))) { seterr(err, errlen, "flow input texture"); return false; }
        if (I.api.nvOFRegisterResourceD3D11(I.of, I.flowIn[k], &I.hIn[k]) != NV_OF_SUCCESS) { seterr(err, errlen, "nvOFRegisterResourceD3D11 (input)"); return false; }
    }
    if (!tex(I.blocksW, I.blocksH, DXGI_FORMAT_R16G16_SINT, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET | D3D11_BIND_UNORDERED_ACCESS, &I.flowOut) ||
        FAILED(m_dev->CreateShaderResourceView(I.flowOut, nullptr, &I.flowOutSrv))) { seterr(err, errlen, "flow output texture"); return false; }
    if (I.api.nvOFRegisterResourceD3D11(I.of, I.flowOut, &I.hFlow) != NV_OF_SUCCESS) { seterr(err, errlen, "nvOFRegisterResourceD3D11 (flow)"); return false; }
    {
        auto filtTex = [&](ID3D11Texture2D** t, ID3D11ShaderResourceView** sv, ID3D11RenderTargetView** rt) {
            return tex(I.blocksW, I.blocksH, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET, t) &&
                   SUCCEEDED(m_dev->CreateShaderResourceView(*t, nullptr, sv)) && SUCCEEDED(m_dev->CreateRenderTargetView(*t, nullptr, rt));
        };
        bool ok = filtTex(&I.unpackTex, &I.unpackSrv, &I.unpackRtv);
        for (int k = 0; k < Impl::H && ok; k++) ok = filtTex(&I.pairFilt[k], &I.pairFiltSrv[k], &I.pairFiltRtv[k]);
        // half floats (0, 0, 1, 1): zero motion, cost 1
        std::vector<uint16_t> zf((size_t)I.blocksW * I.blocksH * 4, 0);
        for (size_t k = 0; k < zf.size(); k += 4) { zf[k + 2] = 0x3C00; zf[k + 3] = 0x3C00; }
        D3D11_TEXTURE2D_DESC zd{}; zd.Width = I.blocksW; zd.Height = I.blocksH; zd.MipLevels = 1; zd.ArraySize = 1; zd.SampleDesc.Count = 1;
        zd.Usage = D3D11_USAGE_IMMUTABLE; zd.BindFlags = D3D11_BIND_SHADER_RESOURCE; zd.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        D3D11_SUBRESOURCE_DATA zi{ zf.data(), (UINT)(I.blocksW * 8), 0 };
        ok = ok && SUCCEEDED(m_dev->CreateTexture2D(&zd, &zi, &I.zeroFilt)) && SUCCEEDED(m_dev->CreateShaderResourceView(I.zeroFilt, nullptr, &I.zeroFiltSrv));
        if (!ok) { seterr(err, errlen, "filtered flow textures"); return false; }
    }
    if (I.cfg.camTurn) {
        D3D11_TEXTURE2D_DESC sd2{}; sd2.Width = I.blocksW; sd2.Height = I.blocksH; sd2.MipLevels = 1; sd2.ArraySize = 1; sd2.SampleDesc.Count = 1;
        sd2.Format = DXGI_FORMAT_R16G16B16A16_FLOAT; sd2.Usage = D3D11_USAGE_STAGING; sd2.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        for (auto& t : I.turnStage) if (FAILED(m_dev->CreateTexture2D(&sd2, nullptr, &t))) { seterr(err, errlen, "camera turn staging texture"); return false; }
    }
    stats.flowW = I.flowW; stats.flowH = I.flowH; stats.blocksW = I.blocksW; stats.blocksH = I.blocksH;
    stats.nvofReady = true;
    if (I.cfg.neural) {
        // neural fields: a failure (no DLLs, no model, an old driver) leaves the edge synthesis in charge, with the reason in the stats
        wchar_t dir[300] = L"";
        if (I.cfg.neuralDir[0]) wcsncpy_s(dir, I.cfg.neuralDir, _TRUNCATE);
        else {
            GetModuleFileNameW(nullptr, dir, 300);
            if (wchar_t* sl = wcsrchr(dir, L'\\')) *sl = 0;
            wcsncat_s(dir, L"\\neural", _TRUNCATE);
        }
        I.neural = std::make_unique<NeuralFields>(m_dev, m_ctx);
        char ne[200] = "";
        if (I.neural->Init(w / 2, h, I.cfg.neuralScale, dir, ne, sizeof ne)) {
            stats.neuralOn = true; stats.neuralW = I.neural->NetW; stats.neuralH = I.neural->NetH;
        } else {
            I.neural.reset();
        }
        snprintf(stats.neuralInfo, sizeof stats.neuralInfo, "%s", stats.neuralOn ? "" : ne);
        if (stats.neuralOn) snprintf(stats.neuralInfo, sizeof stats.neuralInfo, "%s", "on");
    }
    {
        // AIRFRAMEXR_FG_TURN_SOURCE (read once, here): unset / "neural" = with the network on, the camera turn is measured from its fields and the
        // optical flow runs only for an output the edge synthesis draws; "flow" = the flow of every pair, the generation before this switch. Without
        // the network (the edge synthesis, missing files, an old GPU) there is nothing to choose: the flow.
        const char* v = getenv("AIRFRAMEXR_FG_TURN_SOURCE");
        I.fieldsMode = I.neural && I.psTurnNeural && !(v && _stricmp(v, "flow") == 0);
        stats.turnFromFields = I.fieldsMode;
    }
    snprintf(stats.nvofInfo, sizeof stats.nvofInfo, "NVOF API %d.%d, flow input %dx%d, grid %d (%dx%d vectors), perf %d, frame %dx%d, synthesis %s%s%s",
             NV_OF_API_MAJOR_VERSION, NV_OF_API_MINOR_VERSION, I.flowW, I.flowH, I.grid, I.blocksW, I.blocksH, cfg.perfLevel, w, h, stats.neuralOn ? "neural" : "edge",
             I.cfg.camTurn ? ", camera turn" : "", I.fieldsMode ? ", flow on demand" : "");
    return true;
}

bool FrameGen::ensureFrames(ID3D11Texture2D* like, char* err, int errlen) {
    Impl& I = *m_i;
    D3D11_TEXTURE2D_DESC ld{}; like->GetDesc(&ld);
    if (I.real[0] && I.fmt == ld.Format && (int)ld.Width == m_w && (int)ld.Height == m_h) return true;
    if ((int)ld.Width != m_w || (int)ld.Height != m_h) {
        char b[160]; snprintf(b, sizeof b, "frame generation: slot %ux%u differs from the stream frame %dx%d", ld.Width, ld.Height, m_w, m_h);
        seterr(err, errlen, b); return false;
    }
    for (int k = 0; k < Impl::H; k++) { rel(I.realSrv[k]); rel(I.real[k]); }
    rel(I.outRtv); rel(m_out);
    m_have = 0;
    D3D11_TEXTURE2D_DESC td{}; td.Width = ld.Width; td.Height = ld.Height; td.MipLevels = 1; td.ArraySize = 1; td.Format = ld.Format; td.SampleDesc.Count = 1; td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    for (int k = 0; k < Impl::H; k++) {
        if (FAILED(m_dev->CreateTexture2D(&td, nullptr, &I.real[k])) || FAILED(m_dev->CreateShaderResourceView(I.real[k], nullptr, &I.realSrv[k]))) { seterr(err, errlen, "frame history texture"); return false; }
    }
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET;
    if (FAILED(m_dev->CreateTexture2D(&td, nullptr, &m_out)) || FAILED(m_dev->CreateRenderTargetView(m_out, nullptr, &I.outRtv))) { seterr(err, errlen, "frame generation output texture"); return false; }
    const float black[4] = { 0, 0, 0, 1 };
    m_ctx->ClearRenderTargetView(I.outRtv, black);   // with a mask the output pass never writes outside it: black until a copied frame fills it
    I.fmt = ld.Format;
    return true;
}

int FrameGen::Ingest(ID3D11Texture2D* src, const float* qRender8, const float* fov8, char* err, int errlen, double frameS) {
    Impl& I = *m_i;
    if (!stats.nvofReady) { seterr(err, errlen, "frame generation not initialised"); return -1; }
    if (!ensureFrames(src, err, errlen)) return -1;
    const int next = m_have == 0 ? 0 : (I.cur + 1) % Impl::H;
    m_ctx->CopyResource(I.real[next], src);
    memcpy(I.realQ[next], qRender8, sizeof(float) * 8);
    I.realT[next] = frameS;
    I.frameSerial[next] = stats.ingests + 1;   // 1-based: 0 means "unknown" to the network's prep cache
    I.camYaw[next] = m_have == 0 ? 0.0 : I.camYaw[I.cur] + I.predictTurn(I.cur, next);   // provisional: computeFlow sets it again with the newest prediction
    memcpy(I.fov8, fov8, sizeof(float) * 8);
    I.cur = next;
    m_have = std::min(Impl::H, m_have + 1);
    stats.ingests++;
    if (m_have < 2) return 0;
    stats.pairs++;
    I.pairFlowValid[I.cur] = false;   // computed by the first render of this pair that needs it (computeFlow)
    I.turnPending[I.cur] = false; I.turnStaged[I.cur] = false;
    I.prepPair = -1;                  // the flow inputs hold the pair before
    if (I.cfg.camTurn) {
        if (I.fieldsMode) {
            startPairFields(I.cur);   // the measurement from the network's fields: no optical flow (the order of operations is written there)
        } else {
            // camera turn: the flow now, not at the first output, so that the pair's own turn measurement has finished on the GPU when the first
            // output of the pair needs it (the outputs run a lag behind the newest frame)
            char e2[160];
            computeFlow(I.cur, e2, sizeof e2);
        }
    }
    return 1;
}

// Prep of pair (n-1, n): flowIn[0] = the previous frame seen from the current camera, flowIn[1] = the current frame, both downscaled to the flow
// size (four small draws). The optical-flow engine's inputs, and what the match cost of a block is measured on (PSUnpack and PSTurnNeural, the
// same blockRecord). Leaves the full-screen-triangle state bound (input layout, topology, vertex shader, sampler, constants), no target, no inputs.
void FrameGen::prepFlowInputs(int n) {
    Impl& I = *m_i;
    const float* fov8 = I.fov8;
    const int prev = (n + Impl::H - 1) % Impl::H;
    m_ctx->IASetInputLayout(nullptr); m_ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    m_ctx->VSSetShader(I.vs, nullptr, 0); m_ctx->PSSetShader(I.psPrep, nullptr, 0);
    m_ctx->PSSetSamplers(0, 1, &I.smp); m_ctx->PSSetConstantBuffers(0, 1, &I.cb);
    ID3D11ShaderResourceView* nulls[4] = {};
    for (int pass = 0; pass < 2; pass++) {   // 0: previous (rotated), 1: current
        const int frame = pass == 0 ? prev : n;
        m_ctx->OMSetRenderTargets(1, &I.flowInRtv[pass], nullptr);
        m_ctx->PSSetShaderResources(0, 1, &I.realSrv[frame]);
        for (int e = 0; e < 2; e++) {
            Cb c{};
            float m[9];
            float qa[4], qb[4];
            I.effQ(prev, e, qa); I.effQ(n, e, qb);
            relRot(qa, qb, m);   // direction in the current view -> the previous view (with the camera turn: the effective views)
            rows(m, c.pA, c.pB, c.pC);
            memcpy(c.tanF, fov8 + e * 4, sizeof(float) * 4);
            c.eyeRect[0] = e ? 0.5f : 0.f; c.eyeRect[1] = 0.5f; c.eyeRect[2] = (float)m_w; c.eyeRect[3] = (float)m_h;
            c.mode[0] = pass == 0 ? 1.f : 0.f;
            m_ctx->UpdateSubresource(I.cb, 0, nullptr, &c, 0, 0);
            D3D11_VIEWPORT vp{}; vp.TopLeftX = e ? I.flowW * 0.5f : 0.f; vp.Width = I.flowW * 0.5f; vp.Height = (float)I.flowH; vp.MaxDepth = 1.f;
            m_ctx->RSSetViewports(1, &vp);
            m_ctx->Draw(3, 0);
        }
    }
    m_ctx->PSSetShaderResources(0, 4, nulls);
    ID3D11RenderTargetView* nullRtv = nullptr; m_ctx->OMSetRenderTargets(1, &nullRtv, nullptr);
    I.prepPair = n;
}

// Turn source "fields" (the default with the network on; AIRFRAMEXR_FG_TURN_SOURCE=flow: computeFlow for every pair, as before): what Ingest does
// for a new pair (n-1, n) with the camera turn on. THE ORDER OF OPERATIONS, per pair:
//   Ingest (here)  1. the pair before: its measurement if no output read it (late: its yaw and the newer frames' move, nothing is drawn again)
//                  2. this pair's yaw = the prediction
//                  3. x2 (the outputs keep one time, 1/2): the fields at that time, early, as before; then the measurement is staged from them
//                     (stageTurnFromFields: the flow-size prep, PSTurnNeural, the copy to the staging texture).
//                     x3 (1/3 and 2/3): nothing here: fields belong to one output time, each output runs its own (Render).
//   Render         4. a staged measurement is read (x2: by the first output; x3: by the second): without waiting, or waiting for it while a
//                     turn is in progress; a correction moves the yaws and drops the pair's fields (made with the old yaw)
//                  5. the fields of this output's time, if they are not there (x3: every output; x2: after a correction or a failed early run)
//                  6. not staged yet (x3's first output; x2 if 3. did not run): staged from the fields just made, then read as in 4.: a turn in
//                     progress waits for the network run this output is composed from anyway; a correction runs the fields once more
//                  7. no fields for this output (a failed run): the optical flow, lazily, for the edge synthesis that draws it; its vectors
//                     stage the measurement if 3. / 6. did not
// The estimator's contract is kept: one measurement per pair (turnStaged), read once (turnPending), a correction shifts the pair's and the newer
// frames' yaws and what was computed with the old yaw is redone before it is drawn. Against the flow source: the first output of a pair cannot
// read the measurement before the pair's fields exist, so a wait (a turn in progress) now covers the network run, not the flow engine's; where
// the first output follows the ingest at once (the streamer) nothing else moves; where it comes later (the judge waits for the GPU in between)
// an x3 pair's turn START is corrected from its second output on, not its first.
void FrameGen::startPairFields(int n) {
    Impl& I = *m_i;
    const int prev = (n + Impl::H - 1) % Impl::H;
    if (I.turnPending[prev]) harvestTurn(prev, true, false);                                  // 1.
    I.camYaw[n] = I.camYaw[prev] + I.predictTurn(prev, n);                                    // 2.
    if (std::fabs(I.lastSynthT[0] - I.lastSynthT[1]) <= 0.01f && neuralPass(n, I.lastSynthT[0])) stageTurnFromFields(n);   // 3.
}

// The measurement of pair (n-1, n) staged from the pair's fields (they must be this pair's: neuralPair == n): the record PSUnpack writes for the
// engine's vectors, written by PSTurnNeural from RIFE's, into the same texture, copied to the pair's staging texture and read by harvestTurn as
// before. Invariant: called once per pair (turnStaged), with the yaws the fields were made with (turnUsed / turnQ are taken here).
void FrameGen::stageTurnFromFields(int n) {
    Impl& I = *m_i;
    const int prev = (n + Impl::H - 1) % Impl::H;
    m_ctx->Begin(I.qDisjoint);
    m_ctx->End(I.qT[0]);
    // the cost is measured on the flow-size prep, not on the full-resolution frames or the network's inputs: it is then the number the estimator's
    // thresholds were set on (0.08, 0.008: the Hellraiser dumps), at the same size whatever the network's scale
    prepFlowInputs(n);
    Cb c{};
    c.flowP[0] = (float)I.flowW / (float)m_w; c.flowP[1] = (float)I.flowH / (float)m_h;
    c.blocks[0] = I.blocksW / 2; c.blocks[1] = I.blocksW; c.blocks[2] = I.blocksH; c.blocks[3] = I.grid;
    c.flowIn[0] = (float)(I.flowW / 2); c.flowIn[1] = (float)I.flowH; c.flowIn[2] = I.cfg.maxFlowPx;
    c.neurDims[0] = (float)I.neural->NetW; c.neurDims[1] = (float)I.neural->NetH; c.neurDims[2] = (float)I.neural->PadW; c.neurDims[3] = (float)I.neural->PadH;
    m_ctx->UpdateSubresource(I.cb, 0, nullptr, &c, 0, 0);
    D3D11_VIEWPORT vp{}; vp.Width = (float)I.blocksW; vp.Height = (float)I.blocksH; vp.MaxDepth = 1.f;
    m_ctx->RSSetViewports(1, &vp);
    ID3D11ShaderResourceView* in2[2] = { I.flowInSrv[1], I.flowInSrv[0] };   // t0 cur = the current frame, t1 prev = the aligned previous
    ID3D11ShaderResourceView* nf = I.neural->FlowSrv();
    ID3D11ShaderResourceView* nulls[2] = {};
    m_ctx->OMSetBlendState(nullptr, nullptr, 0xffffffff);   // the record's alpha is data, as PSUnpack's (computeFlow)
    m_ctx->OMSetRenderTargets(1, &I.unpackRtv, nullptr);
    m_ctx->PSSetShader(I.psTurnNeural, nullptr, 0);
    m_ctx->PSSetShaderResources(0, 2, in2);
    m_ctx->PSSetShaderResources(11, 1, &nf);
    m_ctx->Draw(3, 0);
    m_ctx->PSSetShaderResources(0, 2, nulls);
    m_ctx->PSSetShaderResources(11, 1, nulls);
    ID3D11RenderTargetView* nullRtv = nullptr; m_ctx->OMSetRenderTargets(1, &nullRtv, nullptr);
    m_ctx->CopyResource(I.turnStage[n], I.unpackTex);
    I.turnPending[n] = true; I.turnStaged[n] = true;
    for (int e = 0; e < 2; e++) I.effQ(n, e, I.turnQ[n] + e * 4);
    memcpy(I.turnFov[n], I.fov8, sizeof(float) * 8);
    I.turnUsed[n] = I.camYaw[n] - I.camYaw[prev];
    m_ctx->End(I.qT[1]);
    m_ctx->End(I.qDisjoint);
    I.flowTimed = true;   // "flow" time in this mode: the measurement's own passes (prep, the record, the copy)
    stats.camTurnFromFields++;
}

// The optical flow of pair (n-1, n), the previous frame aligned into the current camera first: run by the first synthetic render of the pair
// (turn source "fields": only by an output the edge synthesis draws).
bool FrameGen::computeFlow(int n, char* err, int errlen) {
    Impl& I = *m_i;
    const float* fov8 = I.fov8;
    const int prev = (n + Impl::H - 1) % Impl::H;
    if (I.cfg.camTurn && !I.turnRecompute && !I.fieldsMode) {   // (fields mode: startPairFields did this at ingest, once)
        // the previous pair's measurement if no output of it has read it yet (frames arrive a lag before their outputs): with its correction
        if (I.turnPending[prev]) harvestTurn(prev, true, false);
        I.camYaw[n] = I.camYaw[prev] + I.predictTurn(prev, n);   // this pair's turn: the prediction, removed before the flow like the head's rotation
    }
    m_ctx->Begin(I.qDisjoint);
    m_ctx->End(I.qT[0]);
    // prep (fields mode: the pair's prep is kept if the measurement's cost already made it with these orientations)
    if (!I.fieldsMode || I.prepPair != n) {
        prepFlowInputs(n);
    } else {
        m_ctx->IASetInputLayout(nullptr); m_ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        m_ctx->VSSetShader(I.vs, nullptr, 0);
        m_ctx->PSSetSamplers(0, 1, &I.smp); m_ctx->PSSetConstantBuffers(0, 1, &I.cb);
    }
    ID3D11ShaderResourceView* nulls[4] = {};
    ID3D11RenderTargetView* nullRtv = nullptr;
    // the engine: backward flow from the current frame to the aligned previous one
    NV_OF_EXECUTE_INPUT_PARAMS in{};
    in.inputFrame = I.hIn[1]; in.referenceFrame = I.hIn[0]; in.externalHints = nullptr; in.disableTemporalHints = NV_OF_FALSE;
    NV_OF_EXECUTE_OUTPUT_PARAMS out{};
    out.outputBuffer = I.hFlow;
    const NV_OF_STATUS st = I.api.nvOFExecute(I.of, &in, &out);
    stats.flowRuns++;
    if (st == NV_OF_SUCCESS) {
        I.pairFlowValid[n] = true;
        // edge-aware synthesis: the vectors with our luma cost, then the 3x3 median, into this pair's filtered flow
        Cb c{};
        c.flowP[0] = (float)I.flowW / (float)m_w; c.flowP[1] = (float)I.flowH / (float)m_h;
        c.blocks[0] = I.blocksW / 2; c.blocks[1] = I.blocksW; c.blocks[2] = I.blocksH; c.blocks[3] = I.grid;
        c.flowIn[0] = (float)(I.flowW / 2); c.flowIn[1] = (float)I.flowH; c.flowIn[2] = I.cfg.maxFlowPx;
        m_ctx->UpdateSubresource(I.cb, 0, nullptr, &c, 0, 0);
        D3D11_VIEWPORT vp{}; vp.Width = (float)I.blocksW; vp.Height = (float)I.blocksH; vp.MaxDepth = 1.f;
        m_ctx->RSSetViewports(1, &vp);
        ID3D11ShaderResourceView* in3[3] = { I.flowInSrv[1], I.flowInSrv[0], I.flowOutSrv };   // t0 cur = the current frame, t1 prev = the aligned previous
        // no blending: PSUnpack's alpha is data (w = 0: no motion information), and a caller's alpha blend left bound (the benchmark scene's) would
        // drop those texels (first camera-turn lab run, 2026-11-20: every edge result wrong)
        m_ctx->OMSetBlendState(nullptr, nullptr, 0xffffffff);
        m_ctx->OMSetRenderTargets(1, &I.unpackRtv, nullptr);
        m_ctx->PSSetShader(I.psUnpack, nullptr, 0);
        m_ctx->PSSetShaderResources(0, 3, in3);
        m_ctx->Draw(3, 0);
        m_ctx->PSSetShaderResources(0, 3, nulls);
        if (I.cfg.camTurn && !I.turnRecompute && !(I.fieldsMode && I.turnStaged[n])) {   // (fields mode: unless the pair's fields already staged it)
            // this pair's measurement: its unpacked vectors to its staging texture, read by its first output (Render) without waiting
            m_ctx->CopyResource(I.turnStage[n], I.unpackTex);
            I.turnPending[n] = true; I.turnStaged[n] = true;
            for (int e = 0; e < 2; e++) I.effQ(n, e, I.turnQ[n] + e * 4);
            memcpy(I.turnFov[n], fov8, sizeof(float) * 8);
            I.turnUsed[n] = I.camYaw[n] - I.camYaw[prev];
            stats.camTurnFromFlow++;
        }
        m_ctx->OMSetRenderTargets(1, &I.pairFiltRtv[n], nullptr);
        m_ctx->PSSetShader(I.psFilter, nullptr, 0);
        m_ctx->PSSetShaderResources(4, 1, &I.unpackSrv);
        m_ctx->Draw(3, 0);
        m_ctx->PSSetShaderResources(4, 1, nulls);
        m_ctx->OMSetRenderTargets(1, &nullRtv, nullptr);
    }
    m_ctx->End(I.qT[1]);
    m_ctx->End(I.qDisjoint);
    I.flowTimed = true;
    // the fields early (with the pair's possibly corrected camera turn, as the flow just saw it), only when the outputs keep one time: RIFE's fields
    // belong to one output time, and an output shown with another time's fields puts the content at the wrong place (field 2026-11-22: the 2/3
    // rate, removed in 1.5.0, shook on menu text with the 0.5 fields reused for its 1/3 and 2/3 outputs)
    // (fields mode: the flow runs here because the network could not make this output's fields: no run from here)
    if (I.neural && !I.fieldsMode && std::fabs(I.lastSynthT[0] - I.lastSynthT[1]) <= 0.01f) neuralPass(n, I.lastSynthT[0]);
    if (st != NV_OF_SUCCESS) {
        stats.flowErrors++;
        char le[MIN_ERROR_STRING_SIZE + 1] = ""; uint32_t ls = MIN_ERROR_STRING_SIZE; I.api.nvOFGetLastError(I.of, le, &ls);
        char b[160]; snprintf(b, sizeof b, "nvOFExecute failed: status %d %s", (int)st, le);
        seterr(err, errlen, b);
        return false;
    }
    return true;
}

// Neural fields of pair (n-1, n) at time t: the older frame turned into the newer one's camera (the effective views, camera turn included), as the
// optical flow sees them. On success the output pass may compose from them; a failure leaves the edge synthesis for this output.
bool FrameGen::neuralPass(int n, float t) {
    Impl& I = *m_i;
    if (!I.neural) return false;
    const int prev = (n + Impl::H - 1) % Impl::H;
    float rot[2][12] = {};
    for (int e = 0; e < 2; e++) {
        float qa[4], qb[4], m[9];
        I.effQ(prev, e, qa); I.effQ(n, e, qb);
        relRot(qa, qb, m);   // direction in the newer view -> the older view
        rows(m, rot[e], rot[e] + 4, rot[e] + 8);
    }
    char e2[200] = "";
    // the pair's contents by name (the newer frame's ingest number: its predecessor is the frame before it): the network keeps its prep between
    // two runs of one pair with the same views (x3's second output)
    if (!I.neural->Run(I.realSrv[prev], I.realSrv[n], rot, I.fov8, t, e2, sizeof e2, I.frameSerial[n])) {
        stats.neuralFailures++;
        snprintf(stats.neuralInfo, sizeof stats.neuralInfo, "run failed: %s", e2);
        I.neuralPair = -1;
        return false;
    }
    I.neuralPair = n; I.neuralT = t;
    stats.neuralRuns++;
    return true;
}

bool FrameGen::DirectReady(ID3D11Texture2D* target) {
    Impl& I = *m_i;
    return I.psOutFov && m_have >= 1 && m_out && I.directTarget(m_dev, target) != nullptr;
}

// With `direct`: the same output, drawn once, in the encoder's foveated layout, straight into the encoder's input frame (PSOutFov), instead of
// into the stream-size output texture that the encoder's foveation pass then resamples. What differs from the two-pass path is written at each
// step below (search "direct"); everything before the output pass (the camera turn, the fields, the flow) is the same code.
ID3D11Texture2D* FrameGen::Render(int mode, float t, const float* qOut4, const float* fov8, char* err, int errlen, const FrameGenDirect* direct) {
    Impl& I = *m_i;
    if (m_have < 1 || !m_out) { seterr(err, errlen, "frame generation: no rendered frame yet"); return nullptr; }
    // direct: the target's view first, before anything is changed, so that a caller told "not possible" can still take the two passes
    const Impl::DirectTarget* dt = direct && I.psOutFov ? I.directTarget(m_dev, direct->target) : nullptr;
    if (direct && !dt) { seterr(err, errlen, "frame generation: no direct output on this target"); return nullptr; }
    const bool havePair = m_have >= 2;
    if (mode == 1 && !havePair) mode = 0;
    const int n = I.cur;                                    // the newest rendered frame: the pair's newer frame
    const int prev = (n + Impl::H - 1) % Impl::H;           // its predecessor (valid with havePair)
    bool asIs = false;                                      // direct: a rendered frame whose stamp orientation is its render orientation
    if (mode == 0) {
        // The stamp sample's orientation equals the render orientation within 0.02 deg (0.7 px at 3552 px per 100 deg; the head is still): copy
        // the rendered frame as is. The resample through the rotation warp costs sharpness on every frame otherwise (headset session 2026-10-14).
        float worst = 0.f;
        for (int e = 0; e < 2; e++) {
            const float* a = I.realQ[n] + e * 4;
            float d = fabsf(a[0] * qOut4[0] + a[1] * qOut4[1] + a[2] * qOut4[2] + a[3] * qOut4[3]);
            worst = std::max(worst, 2.f * acosf(std::min(1.f, d)) * 57.29578f);
        }
        if (worst < I.cfg.copyDeg) {
            if (!dt) {
                m_ctx->CopyResource(m_out, I.real[n]);
                stats.reals++; stats.copies++;
                return m_out;
            }
            // direct: no copy to resample afterwards. The frame goes through the output pass with the identity as its rotation: where the
            // foveation is 1:1 (the centre) the Catmull-Rom fetch at a pixel centre returns that pixel, as the copy did; at the edges the frame
            // is filtered like every other direct output (the two-pass path's copy went through the foveation pass's bilinear tap instead).
            asIs = true;
        }
    }
    bool neuralOk = false;
    static constexpr double kTurning = 0.1 * 3.14159265358979 / 180.0;   // a predicted turn over this: the pair's first output waits for its measurement
    if (!I.fieldsMode) {
        // camera turn: the pair's own measurement (no wait); a prediction it contradicts (a turn starting, stopping, reversing) is corrected and the
        // pair's flow redone with the corrected turn, once
        if (I.cfg.camTurn && mode == 1 && havePair && I.pairFlowValid[n]) {
            const bool turning = std::fabs(I.turnUsed[n]) > kTurning;
            if (I.turnPending[n]) { if (!harvestTurn(n, true, turning)) stats.camTurnLate++; }
        }
        // the pair's optical flow, once, by the first synthetic output that needs it
        if (mode == 1 && havePair && !I.pairFlowValid[n]) {
            char e2[160];
            computeFlow(n, e2, sizeof e2);   // a failure leaves the zero filtered flow bound below: the rendered frame
        }
        // neural fields: this pair's, at this output's time
        if (I.neural && mode == 1 && havePair) {
            // this output's own time: fields of another time are run again (a 0.01 tolerance: the steady 1/2 rate reuses its early run)
            neuralOk = (I.neuralPair == n && std::fabs(t - I.neuralT) <= 0.01f) || neuralPass(n, t);
            if (neuralOk) stats.neuralOutputs++;
            I.lastSynthT[1] = I.lastSynthT[0]; I.lastSynthT[0] = t;
        }
    } else if (mode == 1 && havePair) {
        // turn source "fields": steps 4 to 7 of startPairFields's order
        // 4. the pair's measurement if it is staged (a correction drops the fields: neuralPair = -1, and 5. makes them again)
        if (I.cfg.camTurn && I.turnPending[n]) { if (!harvestTurn(n, true, std::fabs(I.turnUsed[n]) > kTurning)) stats.camTurnLate++; }
        // 5. this pair's fields at this output's own time (a 0.01 tolerance: the steady 1/2 rate reuses its early run)
        neuralOk = (I.neuralPair == n && std::fabs(t - I.neuralT) <= 0.01f) || neuralPass(n, t);
        // 6. the measurement, if the pair has none yet, from the fields just made; read at once only when the GPU has it (never, in practice) or a
        //    turn is in progress (it waits for the run above)
        if (neuralOk && I.cfg.camTurn && !I.turnStaged[n]) {
            stageTurnFromFields(n);
            if (!harvestTurn(n, true, std::fabs(I.turnUsed[n]) > kTurning)) stats.camTurnLate++;
            else if (I.neuralPair != n) neuralOk = neuralPass(n, t);   // corrected: the fields once more, with the corrected turn
        }
        if (neuralOk) stats.neuralOutputs++;
        I.lastSynthT[1] = I.lastSynthT[0]; I.lastSynthT[0] = t;
        // 7. no fields: the edge synthesis draws this output and needs the pair's optical flow (a failure leaves the zero filtered flow bound below:
        //    the rendered frame)
        if (!neuralOk && !I.pairFlowValid[n]) {
            char e2[160];
            computeFlow(n, e2, sizeof e2);
        }
    }
    // camera turn: the output view is the stamp's head orientation turned by the camera yaw at t (the newer frame's for a rendered output)
    const double yawOut = !I.cfg.camTurn ? 0.0 : (mode == 1 && havePair) ? I.camYaw[prev] + (double)t * (I.camYaw[n] - I.camYaw[prev]) : I.camYaw[n];
    float qOutE[4]; withYaw(qOut4, yawOut, qOutE);
    m_ctx->Begin(I.qDisjointR);
    m_ctx->End(I.qT[2]);
    // direct: the target is the encoder's input frame (the two eyes' halves of the foveated frame), the pass PSOutFov; no blending, whatever a
    // caller left bound (every pixel of the frame is written, alpha 1)
    m_ctx->OMSetRenderTargets(1, dt ? &dt->rtv : &I.outRtv, nullptr);
    if (dt) m_ctx->OMSetBlendState(nullptr, nullptr, 0xffffffff);
    m_ctx->IASetInputLayout(nullptr); m_ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    m_ctx->VSSetShader(I.vs, nullptr, 0); m_ctx->PSSetShader(dt ? I.psOutFov : I.psOut, nullptr, 0);
    m_ctx->PSSetSamplers(0, 1, &I.smp); m_ctx->PSSetConstantBuffers(0, 1, &I.cb);
    if (dt) m_ctx->PSSetConstantBuffers(1, 1, &I.cbPoly);   // direct: the mask polygon is tested per pixel (PSOutFov), not drawn as geometry
    const bool flowOk = havePair && I.pairFlowValid[n];
    ID3D11ShaderResourceView* srvs[2] = { I.realSrv[n], havePair ? I.realSrv[prev] : I.realSrv[n] };
    m_ctx->PSSetShaderResources(0, 2, srvs);
    m_ctx->PSSetShaderResources(4, 1, flowOk ? &I.pairFiltSrv[n] : &I.zeroFiltSrv);
    if (neuralOk) { ID3D11ShaderResourceView* ns[2] = { I.neural->FlowSrv(), I.neural->MaskSrv() }; m_ctx->PSSetShaderResources(11, 2, ns); }
    for (int e = 0; e < 2; e++) {
        Cb c{};
        c.synth[1] = std::max(1.f, I.cfg.motionLimit * m_w * 0.5f);
        c.synth[2] = I.cfg.costScale; c.synth[3] = I.cfg.photoScale;
        if (neuralOk) {
            c.neur[0] = 1.f; c.neur[1] = I.cfg.neuralStill; c.neur[2] = I.cfg.neuralStillPx;
            c.neurDims[0] = (float)I.neural->NetW; c.neurDims[1] = (float)I.neural->NetH; c.neurDims[2] = (float)I.neural->PadW; c.neurDims[3] = (float)I.neural->PadH;
        }
        float m[9];
        float qn[4], qp[4];
        I.effQ(n, e, qn); I.effQ(havePair ? prev : n, e, qp);
        relRot(qn, qOutE, m);               // direction in the output (stamp) view -> the pair's newer frame's view
        if (asIs) { static const float ident[9] = { 1, 0, 0, 0, 1, 0, 0, 0, 1 }; memcpy(m, ident, sizeof m); }   // direct: the frame as it was rendered
        rows(m, c.oA, c.oB, c.oC);
        relRot(qp, qn, m);   // newer view -> its predecessor's view
        rows(m, c.pA, c.pB, c.pC);
        memcpy(c.tanF, fov8 + e * 4, sizeof(float) * 4);
        c.eyeRect[0] = e ? 0.5f : 0.f; c.eyeRect[1] = 0.5f; c.eyeRect[2] = (float)m_w; c.eyeRect[3] = (float)m_h;
        c.flowP[0] = (float)I.flowW / (float)m_w; c.flowP[1] = (float)I.flowH / (float)m_h; c.flowP[2] = (float)I.grid; c.flowP[3] = t;
        const int x0 = (e * I.flowW / 2) / I.grid, x1 = std::min(I.blocksW - 1, ((e + 1) * I.flowW / 2 - 1) / I.grid);
        c.blocks[0] = x0; c.blocks[1] = 0; c.blocks[2] = std::max(x0, x1); c.blocks[3] = I.blocksH - 1;
        c.mode[0] = mode == 1 ? 1.f : 0.f; c.mode[3] = I.cfg.camTurn && havePair ? 1.f : 0.f;
        if (dt) {
            // direct: this eye's half of the foveated frame, the whole of it (a full-screen triangle in its viewport: every pixel of the encoder's
            // input is written, nothing of an earlier frame stays); the foveation's constants; the mask as a per-pixel test
            c.mode[1] = I.polyN[e] >= 3 ? (float)I.polyN[e] : 0.f;
            memcpy(c.fovA, direct->fov, sizeof(float) * 4); memcpy(c.fovB, direct->fov + 4, sizeof(float) * 4);
            m_ctx->UpdateSubresource(I.cb, 0, nullptr, &c, 0, 0);
            if (I.polyN[e] >= 3) m_ctx->UpdateSubresource(I.cbPoly, 0, nullptr, I.poly[e], 0, 0);
            D3D11_VIEWPORT vp{}; vp.TopLeftX = e ? dt->w * 0.5f : 0.f; vp.Width = dt->w * 0.5f; vp.Height = (float)dt->h; vp.MaxDepth = 1.f;
            m_ctx->RSSetViewports(1, &vp);
            m_ctx->Draw(3, 0);
            continue;
        }
        m_ctx->UpdateSubresource(I.cb, 0, nullptr, &c, 0, 0);
        D3D11_VIEWPORT vp{}; vp.TopLeftX = e ? m_w * 0.5f : 0.f; vp.Width = m_w * 0.5f; vp.Height = (float)m_h; vp.MaxDepth = 1.f;
        m_ctx->RSSetViewports(1, &vp);
        if (I.polyN[e] >= 3) {   // the mask: only the eye's visible polygon is generated
            m_ctx->VSSetShader(I.vsPoly, nullptr, 0);
            m_ctx->UpdateSubresource(I.cbPoly, 0, nullptr, I.poly[e], 0, 0);
            m_ctx->VSSetConstantBuffers(1, 1, &I.cbPoly);
            m_ctx->Draw(3 * (I.polyN[e] - 2), 0);
            m_ctx->VSSetShader(I.vs, nullptr, 0);
        } else {
            m_ctx->Draw(3, 0);
        }
    }
    ID3D11ShaderResourceView* nulls[5] = {}; m_ctx->PSSetShaderResources(0, 5, nulls);
    if (neuralOk) m_ctx->PSSetShaderResources(11, 2, nulls);
    ID3D11RenderTargetView* nullRtv = nullptr; m_ctx->OMSetRenderTargets(1, &nullRtv, nullptr);
    m_ctx->End(I.qT[3]);
    m_ctx->End(I.qDisjointR);
    I.synthTimed = true;
    if (mode == 1) stats.synths++; else stats.reals++;
    if (asIs) stats.copies++;   // direct: counted as the copy it replaces
    if (dt) { stats.directOutputs++; return direct->target; }
    return m_out;
}

void FrameGen::DescribeCaps(char* out, int outlen) {
    Impl& I = *m_i;
    if (!out || outlen <= 0) return;
    out[0] = 0;
    if (!I.of) return;
    auto list = [&](NV_OF_CAPS c, std::string& txt) {
        uint32_t v[16] = {}; uint32_t n = 16;
        if (I.api.nvOFGetCaps(I.of, c, v, &n) != NV_OF_SUCCESS) { txt = "?"; return; }
        txt.clear();
        // the driver fills the whole array: the list ends at the first 0 (a 0 in the first place is the answer "no")
        for (uint32_t k = 0; k < n && k < 16 && (k == 0 || v[k] != 0); k++) txt += (k ? " " : "") + std::to_string(v[k]);
    };
    std::string hintOf, hintGrids, outGrids, roi;
    list(NV_OF_CAPS_SUPPORT_HINT_WITH_OF_MODE, hintOf);
    list(NV_OF_CAPS_SUPPORTED_HINT_GRID_SIZES, hintGrids);
    list(NV_OF_CAPS_SUPPORTED_OUTPUT_GRID_SIZES, outGrids);
    list(NV_OF_CAPS_SUPPORT_ROI, roi);
    snprintf(out, outlen, "hints in optical-flow mode: %s; hint grids: %s; output grids: %s; ROI: %s",
             hintOf == "1" ? "yes" : hintOf == "0" ? "no" : hintOf.c_str(), hintGrids.c_str(), outGrids.c_str(), roi.c_str());
}

void FrameGen::SetMask(int eye, const float* uv, int n, float band) {
    Impl& I = *m_i;
    if (eye < 0 || eye > 1) return;
    I.polyN[eye] = 0; stats.maskPts[eye] = 0; stats.maskVisible[eye] = 1.f;
    if (!uv || n < 3 || n > 64 || m_w <= 0 || m_h <= 0) return;
    // into this eye's screen uv (the right eye's outer edge is its right side: u -> 1 - u), in pixels for the margin
    const double ew = m_w * 0.5, eh = m_h;
    std::vector<double> x(n), y(n);
    for (int k = 0; k < n; k++) { x[k] = (eye ? 1.0 - uv[2 * k] : uv[2 * k]) * ew; y[k] = uv[2 * k + 1] * eh; }
    double a2 = 0, cx = 0, cy = 0;
    for (int k = 0; k < n; k++) { const int j = (k + 1) % n; a2 += x[k] * y[j] - x[j] * y[k]; cx += x[k]; cy += y[k]; }
    cx /= n; cy /= n;
    if (std::fabs(a2) < 1.0) return;   // degenerate: the whole eye
    // the margin (2 px + the band): scaled about the vertex centroid (inside a convex polygon) so the nearest edge moves out by the margin and every
    // other edge by more (the eye's viewport clips what passes its edges)
    double dmin = 1e30;
    for (int k = 0; k < n; k++) {
        const int j = (k + 1) % n; const double ex = x[j] - x[k], ey = y[j] - y[k], len = std::sqrt(ex * ex + ey * ey);
        if (len > 1e-9) dmin = std::min(dmin, std::fabs((cx - x[k]) * ey - (cy - y[k]) * ex) / len);
    }
    if (!(dmin > 0.5)) return;
    const double margin = 2.0 + (std::isfinite(band) ? std::max(0.0, std::min(1.0, (double)band)) : 0.0) * ew;
    const double sc = 1.0 + margin / dmin;
    // clockwise on the screen (y down: a positive shoelace sum), the orientation the full-screen triangle has, so the rasterizer's culling keeps it
    const bool reverse = a2 < 0;
    for (int k = 0; k < n; k++) {
        const int s = reverse ? n - 1 - k : k;
        I.poly[eye][2 * k] = (float)((cx + (x[s] - cx) * sc) / ew);
        I.poly[eye][2 * k + 1] = (float)((cy + (y[s] - cy) * sc) / eh);
    }
    I.polyN[eye] = n;
    stats.maskPts[eye] = n;
    stats.maskVisible[eye] = (float)std::min(1.0, std::fabs(a2) * 0.5 / (ew * eh));
}

void FrameGen::CollectTimings() {
    Impl& I = *m_i;
    auto pair = [&](ID3D11Query* dis, ID3D11Query* a, ID3D11Query* b, float* last, double* sum, uint64_t* n) {
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT dj{};
        if (m_ctx->GetData(dis, &dj, sizeof dj, D3D11_ASYNC_GETDATA_DONOTFLUSH) != S_OK) return false;
        UINT64 t0 = 0, t1 = 0;
        if (m_ctx->GetData(a, &t0, 8, D3D11_ASYNC_GETDATA_DONOTFLUSH) != S_OK || m_ctx->GetData(b, &t1, 8, D3D11_ASYNC_GETDATA_DONOTFLUSH) != S_OK) return false;
        if (!dj.Disjoint && dj.Frequency && t1 > t0) { *last = (float)((t1 - t0) * 1000.0 / (double)dj.Frequency); *sum += *last; (*n)++; }
        return true;
    };
    if (I.flowTimed && pair(I.qDisjoint, I.qT[0], I.qT[1], &stats.lastFlowMs, &stats.flowMsSum, &stats.flowN)) I.flowTimed = false;
    if (I.synthTimed && pair(I.qDisjointR, I.qT[2], I.qT[3], &stats.lastSynthMs, &stats.synthMsSum, &stats.synthN)) I.synthTimed = false;
    if (I.neural) {
        I.neural->CollectTiming();
        const auto& ns = I.neural->stats;
        stats.neuralMs = ns.lastMs; stats.neuralMsAvg = ns.msN ? (float)(ns.msSum / ns.msN) : 0.f; stats.neuralCpuMs = ns.lastCpuMs;
        stats.neuralPrepReused = ns.prepReused;
    }
}

void FrameGen::ResetHistory() {
    Impl& I = *m_i;
    m_have = 0;
    I.neuralPair = -1;
    I.turnPred = 0; I.turnRate = 0; I.haveRate = false;
    for (auto& t : I.realT) t = 0;
    for (auto& p : I.turnPending) p = false;
    for (auto& p : I.turnStaged) p = false;
    I.prepPair = -1;
    for (auto& y : I.camYaw) y = 0;
}

// Camera turn: the oldest measurement in flight, if the GPU has finished it. Per textured block (PSUnpack w = 1, a trusted cost), the backward
// vector gives the block's direction in the newer frame and its match in the aligned older one, both in the newer frame's effective view; in
// the tracking space, the azimuth about the up axis of the two differs by the part of the turn the prediction missed. The weighted mode of those
// differences (a histogram, then the mean around its peak) rejects what does not turn with the camera: the HUD, moving things, parallax.
// The pair's turn = the prediction used - the miss; it becomes the prediction for the next pair, or 0 when too few blocks agree (a cut, chaos).
bool FrameGen::harvestTurn(int n, bool correct, bool wait) {
    Impl& I = *m_i;
    if (!I.turnPending[n] || !I.turnStage[n]) return false;
    D3D11_MAPPED_SUBRESOURCE ms{};
    HRESULT hr = m_ctx->Map(I.turnStage[n], 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, &ms);
    if (hr == DXGI_ERROR_WAS_STILL_DRAWING && wait) {
        // a turn in progress: this pair's first output waits for its own measurement (the rest of our flow work on the GPU), so that a turn
        // stopping or reversing is corrected before it is shown
        LARGE_INTEGER w0, w1, wq; QueryPerformanceCounter(&w0); QueryPerformanceFrequency(&wq);
        hr = m_ctx->Map(I.turnStage[n], 0, D3D11_MAP_READ, 0, &ms);
        QueryPerformanceCounter(&w1);
        const float ms_ = (float)((w1.QuadPart - w0.QuadPart) * 1000.0 / wq.QuadPart);
        stats.camTurnWaits++; stats.camTurnWaitMsSum += ms_; stats.camTurnWaitMsMax = std::max(stats.camTurnWaitMsMax, ms_);
    }
    if (hr == DXGI_ERROR_WAS_STILL_DRAWING) { stats.camTurnNotReady++; return false; }
    I.turnPending[n] = false;
    if (FAILED(hr)) return false;
    const int sl = n;
    LARGE_INTEGER f0, f1, fq; QueryPerformanceCounter(&f0); QueryPerformanceFrequency(&fq);
    // diagnostics (AIRFRAMEXR_FG_CAM_TURN_DUMP=<dir>): every 8th measurement up to 120, the raw unpacked vectors with what the estimator needs
    // (harness/cam_turn_dump.py re-runs the estimator offline on them), and one CSV line per measurement
    static const std::string dumpDir = [] { const char* v = getenv("AIRFRAMEXR_FG_CAM_TURN_DUMP"); return std::string(v ? v : ""); }();
    static uint64_t dumpSeq = 0, dumped = 0;
    const uint64_t seq = dumpSeq++;
    if (!dumpDir.empty() && seq % 8 == 0 && dumped < 120) {
        char path[600]; snprintf(path, sizeof path, "%s\\turn_%06llu.bin", dumpDir.c_str(), (unsigned long long)seq);
        if (FILE* f = fopen(path, "wb")) {
            const int pvd = (n + Impl::H - 1) % Impl::H;
            int32_t hdr[8] = { 0x4E525554 /* TURN */, I.blocksW, I.blocksH, I.grid, I.flowW, I.flowH, m_w, m_h };
            double meta[2] = { I.turnUsed[sl], I.realT[n] - I.realT[pvd] };
            fwrite(hdr, sizeof hdr, 1, f); fwrite(I.turnQ[sl], sizeof(float), 8, f); fwrite(I.turnFov[sl], sizeof(float), 8, f); fwrite(meta, sizeof meta, 1, f);
            for (int by = 0; by < I.blocksH; by++) fwrite((const uint8_t*)ms.pData + (size_t)by * ms.RowPitch, 8, I.blocksW, f);
            fclose(f); dumped++;
        }
    }
    static constexpr double kRange = 20.0 * 3.14159265358979 / 180.0, kBin = 0.05 * 3.14159265358979 / 180.0;   // misses within +-20 deg, 0.05 deg bins
    static constexpr int kBins = 801;
    std::vector<float>& hist = I.turnHist; std::vector<float>& eps = I.turnEps; std::vector<float>& wts = I.turnWts; std::vector<float>& ucol = I.turnU;
    hist.assign(kBins, 0.f); eps.clear(); wts.clear(); ucol.clear();
    double M[2][9];
    for (int e = 0; e < 2; e++) qmatRow(I.turnQ[sl] + e * 4, M[e]);
    const float fx = (float)I.flowW / (float)m_w, fy = (float)I.flowH / (float)m_h;
    const int half = I.blocksW / 2, step = 2;
    for (int by = 0; by < I.blocksH; by += step) {
        const uint16_t* row = (const uint16_t*)((const uint8_t*)ms.pData + (size_t)by * ms.RowPitch);
        for (int bx = 0; bx < I.blocksW; bx += step) {
            const uint16_t* px = row + (size_t)bx * 4;
            if (half2f(px[3]) < 0.5f) continue;                 // no motion information (flat, or standing still wins)
            const float cost = half2f(px[2]);
            if (!(cost < 0.08f)) continue;                      // a doubtful match
            const float vx = half2f(px[0]), vy = half2f(px[1]);
            if (!std::isfinite(vx) || !std::isfinite(vy)) continue;
            // standing still won here: a vote only if that match is good. Noise (a dark, grainy scene) matches equally badly everywhere, so standing
            // still "wins" on it and voted "the prediction was right" (Hellraiser 2026-11-21: median cost of such blocks 0.020 against the lab's 0.002;
            // it hid every turn start)
            if (vx == 0.f && vy == 0.f && !(cost < 0.008f)) continue;
            const int e = bx >= half ? 1 : 0;
            const float* tf = I.turnFov[sl] + e * 4;            // l r u d
            const double sx = ((bx + 0.5) * I.grid) / fx, sy = ((by + 0.5) * I.grid) / fy;   // full-res SBS px of the block's centre
            const double ub = (sx / m_w - (e ? 0.5 : 0.0)) / 0.5, vb = sy / m_h;
            const double ua = ((sx + vx) / m_w - (e ? 0.5 : 0.0)) / 0.5, va = (sy + vy) / m_h;
            if (ua < 0 || ua > 1 || va < 0 || va > 1) continue;
            auto dirW = [&](double u, double v, double* w) {
                const double d[3] = { -tf[0] + u * (tf[0] + tf[1]), tf[2] - v * (tf[2] + tf[3]), -1.0 };
                for (int r = 0; r < 3; r++) w[r] = M[e][r * 3] * d[0] + M[e][r * 3 + 1] * d[1] + M[e][r * 3 + 2] * d[2];
            };
            double wb[3], wa[3];
            dirW(ub, vb, wb); dirW(ua, va, wa);
            const double hb = std::sqrt(wb[0] * wb[0] + wb[2] * wb[2]), nb = std::sqrt(hb * hb + wb[1] * wb[1]);
            if (hb < 0.2 * nb) continue;                        // near the up axis an azimuth means nothing
            double d = std::atan2(wb[0], wb[2]) - std::atan2(wa[0], wa[2]);
            if (d > 3.14159265358979) d -= 2 * 3.14159265358979; else if (d < -3.14159265358979) d += 2 * 3.14159265358979;
            if (d < -kRange || d > kRange) continue;
            const float w = (float)(hb / nb);
            hist[(int)std::lround((d + kRange) / kBin)] += w;
            eps.push_back((float)d); wts.push_back(w); ucol.push_back((float)ub);
        }
    }
    m_ctx->Unmap(I.turnStage[sl], 0);
    double total = 0; for (float h : hist) total += h;
    // the peak: the heaviest +-0.2 deg window (a real game's turn is a broad peak: walking adds depth-dependent motion; the lab's is sharp), then
    // the weighted mean within +-0.3 deg of it
    static constexpr int kHw = 4;
    int peak = -1; double best = 0, win = 0;
    for (int k = 0; k < 2 * kHw + 1 && k < kBins; k++) win += hist[k];
    for (int k = kHw; k < kBins - kHw; k++) {
        if (k > kHw) win += hist[k + kHw] - hist[k - kHw - 1];
        if (win > best) { best = win; peak = k; }
    }
    double miss = 0, agree = total > 0 ? best / total : 0, spread = 0;
    if (peak >= 0) {
        const double c = peak * kBin - kRange; double sw = 0, sd = 0;
        std::vector<float>& us = I.turnPeakU; us.clear();
        for (size_t k = 0; k < eps.size(); k++) if (std::fabs(eps[k] - c) <= (kHw + 2) * kBin) { sw += wts[k]; sd += wts[k] * eps[k]; us.push_back(ucol[k]); }
        miss = sw > 0 ? sd / sw : c;
        if (us.size() >= 10) {   // how wide the peak's blocks are across the eye (p10 - p90 of u): a camera turn moves the whole view, a moving object does not
            std::sort(us.begin(), us.end());
            spread = us[(size_t)(0.9 * (us.size() - 1))] - us[(size_t)(0.1 * (us.size() - 1))];
        }
    }
    const double used = I.turnUsed[sl];
    const bool smallMiss = std::fabs(miss) < 0.15 * 3.14159265358979 / 180.0;
    const bool ok = eps.size() >= 200 && agree >= 0.30 && (smallMiss || spread >= 0.35);
    // a doubtful measurement (too few blocks, a weak or narrow peak) is no evidence against the prediction: half of it is kept (a cut fades in a few
    // pairs) and nothing is corrected
    double turn = ok ? used - miss : 0.5 * used;
    if (std::fabs(turn) < 0.03 * 3.14159265358979 / 180.0) turn = 0;   // still: no turn (sub-pixel noise)
    I.turnPred = turn;
    {
        const int pv = (n + Impl::H - 1) % Impl::H;
        const double dt = I.realT[n] - I.realT[pv];
        I.haveRate = I.realT[n] > 0 && I.realT[pv] > 0 && dt > 0 && dt < 0.25;
        I.turnRate = I.haveRate ? turn / dt : 0.0;
    }
    if (ok) stats.camTurnMeasured++; else stats.camTurnDoubtful++;
    if (correct && ok && std::fabs(turn - used) > 0.25 * 3.14159265358979 / 180.0) {
        // the prediction missed: this pair and every newer frame turn by the difference (their own steps are kept), and the newest pair's flow is redone
        const double d = turn - used;
        for (int k = n, guard = 0; guard < Impl::H; guard++) {
            I.camYaw[k] += d;
            if (k == I.cur) break;
            k = (k + 1) % Impl::H;
        }
        if (n == I.cur) {   // only the newest pair is ever drawn (Render): an older pair's flow and fields would be redone for nothing
            // everything made with the old yaw is void: the pair's flow, its flow-size prep and its fields. (The fields were dropped only by the
            // flow source's early run until this switch: at x3 a correction read by the second output kept the first output's fields if both asked
            // for one time. They never do at 1/3 and 2/3, so nothing was seen; the rule is now explicit.)
            I.pairFlowValid[n] = false;
            I.prepPair = -1;
            I.neuralPair = -1;
            if (!I.fieldsMode) {
                I.turnRecompute = true;
                char e2[160];
                computeFlow(n, e2, sizeof e2);
                I.turnRecompute = false;
            }
            // fields mode: nothing is redone here. harvestTurn(n == cur) is only called by Render, which then makes the fields again at its output's
            // time with the corrected turn (step 5 / 6), and the flow only if the edge synthesis draws (step 7).
        }
        stats.camTurnCorrections++;
    }
    stats.camTurnDeg = (float)(turn * 180.0 / 3.14159265358979);
    stats.camTurnPredDeg = (float)(I.turnPred * 180.0 / 3.14159265358979);
    stats.camTurnAgree = (float)agree;
    stats.camTurnBlocks = (int)eps.size();
    QueryPerformanceCounter(&f1);
    stats.camTurnCpuMs = (float)((f1.QuadPart - f0.QuadPart) * 1000.0 / fq.QuadPart);
    if (!dumpDir.empty()) {
        static FILE* csv = nullptr;
        if (!csv) { char path[600]; snprintf(path, sizeof path, "%s\\turn_log.csv", dumpDir.c_str()); csv = fopen(path, "w"); if (csv) fprintf(csv, "seq,used_deg,miss_deg,turn_deg,agree,blocks,ok,corrected,dt_ms\n"); }
        if (csv) {
            const int pvd = (n + Impl::H - 1) % Impl::H;
            fprintf(csv, "%llu,%.4f,%.4f,%.4f,%.3f,%zu,%d,%d,%.2f\n", (unsigned long long)seq, used * 57.29578, miss * 57.29578, turn * 57.29578, agree, eps.size(), ok ? 1 : 0,
                    (correct && ok && std::fabs(turn - used) > 0.25 * 3.14159265358979 / 180.0) ? 1 : 0, (I.realT[n] - I.realT[pvd]) * 1000.0);
            if (seq % 50 == 0) fflush(csv);
        }
    }
    return true;
}
