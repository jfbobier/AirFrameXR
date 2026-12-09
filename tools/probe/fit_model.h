// The fit's interaction model (docs/PLAN_CALIBRATION_UI.md section 4): per eye eight lines (four edges, four corner lines), a pointer moved by the
// mouse, the line the pointer's direction picks (lit), grab / drop / click-click, the reset to a visible start, one eye after the other.
// No Windows, no D3D: tools/probe/fit_model_test.cpp runs it on Linux (g++); tools/probe/xr_tool.h feeds it the keys, the window's mouse
// (the probe's stdin) or the lab's script (XR_PROBE_KEYS) and draws it.
//
// Coordinates: tangents. A box or a panel is per eye {outer, inner, upper, lower} (outer = away from the nose). The pointer is in the screen
// tangents of the eye being fitted: x to the right, y up, 0 = the view axis; the left eye's outer side is its left (x < 0).
// A corner line (the 1.4 mask, docs/FOV_CONTRACT_PLAN.md) is a straight line across a corner of the box, perpendicular to the direction from the
// view axis to that corner. The profile stores it as a fraction of the corner's distance (1 = through the corner); while fitting it is held as
// its distance from the view axis (`cornerD`), so moving an edge does not move it (the fraction followed the box until 2.0.1, and a corner set
// before an edge was dragged out behind the lens with it).
#pragma once
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

namespace fitm {

enum Line { Outer, Inner, Upper, Lower, CornerUO, CornerUI, CornerLI, CornerLO, NLines };   // the edges in the profile's order, then the mask's corners
static const char* const kLineName[NLines] = { "outer edge", "inner edge", "upper edge", "lower edge",
                                               "upper-outer corner", "upper-inner corner", "lower-inner corner", "lower-outer corner" };

struct Input {
    enum Kind { Move, LeftDown, LeftUp, RightClick, Enter, Esc } kind = Move;
    float dx = 0, dy = 0;      // Move: x to the right, y DOWN (a mouse's), in tangents (`tan`) or in panel heights (the window: screen pixels / screen height)
    bool tan = false;
};

// The lab's script (XR_PROBE_KEYS): "<frame>:<what>[,...]", what = space | enter | esc | ldown | lup | click (down and up in the same frame) |
// rclick | "move <dx> <dy>" (tangents, y down). Frames count from the first rendered frame.
struct ScriptEv { int frame; Input in; };
inline std::vector<ScriptEv> ParseScript(const char* spec) {
    std::vector<ScriptEv> out;
    if (!spec) return out;
    std::string s = spec; size_t p = 0;
    while (p < s.size()) {
        size_t e = s.find(',', p); if (e == std::string::npos) e = s.size();
        std::string item = s.substr(p, e - p); p = e + 1;
        size_t c = item.find(':'); if (c == std::string::npos) continue;
        const int fr = atoi(item.substr(0, c).c_str()); std::string w = item.substr(c + 1);
        while (!w.empty() && w[0] == ' ') w.erase(0, 1);
        Input in;
        if (w == "space" || w == "enter") in.kind = Input::Enter;
        else if (w == "esc") in.kind = Input::Esc;
        else if (w == "ldown") in.kind = Input::LeftDown;
        else if (w == "lup") in.kind = Input::LeftUp;
        else if (w == "rclick") in.kind = Input::RightClick;
        else if (w == "click") { in.kind = Input::LeftDown; out.push_back({ fr, in }); in.kind = Input::LeftUp; }
        else if (w.compare(0, 5, "move ") == 0) { in.kind = Input::Move; in.tan = true; if (sscanf(w.c_str() + 5, "%f %f", &in.dx, &in.dy) != 2) continue; }
        else continue;
        out.push_back({ fr, in });
    }
    std::stable_sort(out.begin(), out.end(), [](const ScriptEv& a, const ScriptEv& b) { return a.frame < b.frame; });
    return out;
}

struct Model {
    // --- the start (set before the first panel): Vision Pro, the tool app's box (XR_PROBE_START_BOX, 75 % of the trade-off profile) and its
    // corner fractions; any other headset, startFrac of the panel and no corner cut
    float startFrac = 0.85f;
    bool useStartBox = false; float startBox[4] = { 0.97f, 0.71f, 0.69f, 0.63f };
    float startCorner[2][4] = { { 1, 1, 1, 1 }, { 1, 1, 1, 1 } };
    // constants of the interaction
    static constexpr float kCornerMin = 0.4f;        // FovMask.Min: a corner line never cuts deeper than 0.4 of its corner
    static constexpr float kEdgeFloor = 0.05f;       // an edge never closer to the axis than 5 % of the panel
    static constexpr float kSecondEye = 0.85f;       // the second eye starts at the first eye's result, pulled in this much
    static constexpr double kClickMs = 300.0;        // a press released sooner, without motion, is a click: the line stays held until the next click
    static constexpr float kClickTravel = 0.004f;    // ... "without motion": less than this (tangents) while pressed
    static constexpr float kHysteresisRad = 0.05f;   // the lit line changes only when another one is nearer by this much (about 3 degrees)
    static constexpr float kDeadZone = 0.12f;        // nothing is lit within this share of the box's smallest half extent around the axis

    float P[2][4] = {};
    float box[2][4] = {};
    float cornerD[2][4] = {};
    float safeBox[2][4] = {};      // the reset: the start box ...
    float safeCornerF[2][4] = {};  // ... and the start corner fractions (of the start box's corners)
    bool havePanel = false;
    int eye = 0;
    bool saved = false, quit = false;
    float px = 0, py = 0;          // the pointer
    int lit = -1, held = -1;
    bool sticky = false;           // held by a click: the next press drops it
    bool swallowUp = false;        // that press's release does nothing
    double downMs = 0; float downTravel = 0;
    double startMs = 0, lastAdvanceMs = 0;
    std::vector<std::string> events;   // what happened this frame (box, start, enter, esc, grab, drop, reset, eye), for the tool app's JSON lines

    // ---- geometry ----------------------------------------------------------------------------------------------------------------------------------
    static float OuterSign(int e) { return e == 0 ? -1.f : 1.f; }   // the screen x direction of the outer edge
    // the box's corner c (upper-outer, upper-inner, lower-inner, lower-outer) in screen tangents
    void CornerOf(const float* b, int e, int c, float& x, float& y) const {
        const bool outer = c == 0 || c == 3, upper = c < 2;
        x = outer ? OuterSign(e) * b[0] : -OuterSign(e) * b[1];
        y = upper ? b[2] : -b[3];
    }
    float CornerLen(const float* b, int e, int c) const { float x, y; CornerOf(b, e, c, x, y); return std::hypot(x, y); }
    // the fraction the profile stores: the line's distance over the corner's, clamped to the mask's range
    float CornerFrac(int e, int c) const {
        const float n = CornerLen(box[e], e, c);
        return n < 1e-5f ? 1.f : std::max(kCornerMin, std::min(1.f, cornerD[e][c] / n));
    }
    // a line's direction (unit, screen tangents) and its distance from the view axis along it
    void Dir(int e, int l, float& ux, float& uy) const {
        switch (l) {
        case Outer: ux = OuterSign(e); uy = 0; return;
        case Inner: ux = -OuterSign(e); uy = 0; return;
        case Upper: ux = 0; uy = 1; return;
        case Lower: ux = 0; uy = -1; return;
        default: { float x, y; CornerOf(box[e], e, l - CornerUO, x, y); const float n = std::max(1e-5f, std::hypot(x, y)); ux = x / n; uy = y / n; }
        }
    }
    float Pos(int e, int l) const { return l < CornerUO ? box[e][l] : CornerFrac(e, l - CornerUO) * CornerLen(box[e], e, l - CornerUO); }
    // the line's position as a share of what it can reach: an edge of the panel, a corner line of its corner (the profile's fraction)
    float Share(int e, int l) const { return l < CornerUO ? box[e][l] / std::max(1e-5f, P[e][l]) : CornerFrac(e, l - CornerUO); }
    // the middle of the line as drawn (xr_tool.h): an edge's segment is centred on the box's middle, a corner line on its corner's direction
    void Middle(int e, int l, float& x, float& y) const {
        const float* b = box[e];
        const float xl = e == 0 ? -b[0] : -b[1], xr = e == 0 ? b[1] : b[0], cx = (xl + xr) / 2, cy = (b[2] - b[3]) / 2;
        switch (l) {
        case Outer: x = OuterSign(e) * b[0]; y = cy; return;
        case Inner: x = -OuterSign(e) * b[1]; y = cy; return;
        case Upper: x = cx; y = b[2]; return;
        case Lower: x = cx; y = -b[3]; return;
        default: { float ux, uy; Dir(e, l, ux, uy); const float d = Pos(e, l); x = d * ux; y = d * uy; }
        }
    }
    void ClampPointer() {
        const float* p = P[eye];
        const float xl = eye == 0 ? -p[0] : -p[1], xr = eye == 0 ? p[1] : p[0];
        px = std::max(xl, std::min(xr, px)); py = std::max(-p[3], std::min(p[2], py));
    }

    // ---- the panel (the views the runtime tells, every frame) ----------------------------------------------------------------------------------------
    // np[e] = {outer, inner, upper, lower}; nowMs = the clock. The first panel sets the start; a later change (a restart told another view) keeps the
    // lines' shares.
    void SetPanel(const float np[2][4], double nowMs) {
        if (!havePanel) {
            for (int e = 0; e < 2; e++) {
                memcpy(P[e], np[e], sizeof P[e]);
                for (int k = 0; k < 4; k++) box[e][k] = std::max(kEdgeFloor * P[e][k], useStartBox ? std::min(P[e][k], startBox[k]) : P[e][k] * startFrac);
                for (int c = 0; c < 4; c++) {
                    safeCornerF[e][c] = std::max(kCornerMin, std::min(1.f, startCorner[e][c]));
                    cornerD[e][c] = safeCornerF[e][c] * CornerLen(box[e], e, c);
                }
                memcpy(safeBox[e], box[e], sizeof box[e]);
            }
            havePanel = true; startMs = lastAdvanceMs = nowMs;
            events.push_back("box"); events.push_back("start");
            return;
        }
        for (int e = 0; e < 2; e++) {
            bool changed = false;
            for (int k = 0; k < 4; k++) if (std::fabs(np[e][k] - P[e][k]) > 1e-5f) changed = true;
            if (!changed) continue;
            float f[4]; for (int c = 0; c < 4; c++) f[c] = CornerFrac(e, c);
            for (int k = 0; k < 4; k++) { const float r = np[e][k] / std::max(P[e][k], 1e-4f); box[e][k] *= r; safeBox[e][k] *= r; }
            memcpy(P[e], np[e], sizeof P[e]);
            for (int c = 0; c < 4; c++) cornerD[e][c] = f[c] * CornerLen(box[e], e, c);
            if (e == eye) ClampPointer();
            events.push_back("box");
        }
    }

    // ---- the lit line: the pointer's direction, nearest line direction (so the sector boundaries lie halfway between neighbouring lines) -----------
    void UpdateLit() {
        if (held >= 0) { lit = held; return; }
        const float* b = box[eye];
        const float dead = kDeadZone * std::min(std::min(b[0], b[1]), std::min(b[2], b[3]));
        if (std::hypot(px, py) < dead) { lit = -1; return; }
        const float a = std::atan2(py, px);
        auto dist = [&](int l) { float ux, uy; Dir(eye, l, ux, uy); float d = std::fabs(a - std::atan2(uy, ux)); return d > 3.14159265f ? 6.2831853f - d : d; };
        int best = 0; float bd = 1e9f;
        for (int l = 0; l < NLines; l++) { const float d = dist(l); if (d < bd) { bd = d; best = l; } }
        if (lit >= 0 && lit != best && dist(lit) < bd + kHysteresisRad) return;
        lit = best;
    }

    // a held line follows the pointer: its distance along its direction is the pointer's, within its range
    void Follow() {
        if (held < 0) return;
        float ux, uy; Dir(eye, held, ux, uy);
        const float d = px * ux + py * uy;
        if (held < CornerUO) box[eye][held] = std::max(kEdgeFloor * P[eye][held], std::min(P[eye][held], d));
        else { const int c = held - CornerUO; const float n = CornerLen(box[eye], eye, c); cornerD[eye][c] = std::max(kCornerMin * n, std::min(n, d)); }
        events.push_back("box");
    }

    void Drop() { if (held >= 0) { held = -1; sticky = false; events.push_back("drop"); } }

    // the reset: the line back to the start (a position the wearer surely sees), and the pointer onto it
    void Reset(int l) {
        if (l < CornerUO) box[eye][l] = std::min(P[eye][l], safeBox[eye][l]);
        else { const int c = l - CornerUO; cornerD[eye][c] = std::min(CornerLen(box[eye], eye, c), safeCornerF[eye][c] * CornerLen(safeBox[eye], eye, c)); }
        held = -1; sticky = false; swallowUp = false;
        Middle(eye, l, px, py); ClampPointer();
        lit = l;
        events.push_back("reset"); events.push_back("box");
    }

    // ---- one input -----------------------------------------------------------------------------------------------------------------------------------
    void Apply(const Input& in, double nowMs) {
        if (!havePanel || saved) return;
        switch (in.kind) {
        case Input::Move: {
            const float h = P[eye][2] + P[eye][3];
            const float dx = in.tan ? in.dx : in.dx * h, dy = in.tan ? in.dy : in.dy * h;
            px += dx; py -= dy; ClampPointer();
            if (held >= 0) { downTravel += std::hypot(dx, dy); Follow(); }
            else UpdateLit();
            break;
        }
        case Input::LeftDown:
            if (held >= 0 && sticky) { Drop(); swallowUp = true; UpdateLit(); break; }   // the second click of click-click
            UpdateLit();
            if (lit < 0) break;
            held = lit; sticky = false; downMs = nowMs; downTravel = 0;
            Middle(eye, held, px, py); ClampPointer();                                     // the pointer onto the line: the line does not jump
            events.push_back("grab");
            break;
        case Input::LeftUp:
            if (swallowUp) { swallowUp = false; break; }
            if (held < 0 || sticky) break;
            if (nowMs - downMs < kClickMs && downTravel < kClickTravel) { sticky = true; events.push_back("hold"); }   // a click: held until the next one
            else { Drop(); UpdateLit(); }
            break;
        case Input::RightClick: {
            const int l = held >= 0 ? held : lit;
            if (l >= 0) Reset(l);
            break;
        }
        case Input::Enter: {
            // ignored for 1.5 s after the scene opens (a key pressed while the headset goes on) and for 0.6 s after an eye ended (a double tap)
            if (nowMs - lastAdvanceMs < (eye == 0 && nowMs - startMs < 1500 ? 1500.0 : 600.0)) break;
            lastAdvanceMs = nowMs;
            Drop(); swallowUp = false;
            if (eye == 0) {   // the second eye starts at the first one's result (the same outer / inner / upper / lower = mirrored on screen), pulled in
                for (int k = 0; k < 4; k++) box[1][k] = std::max(kEdgeFloor * P[1][k], std::min(P[1][k], kSecondEye * box[0][k]));
                for (int c = 0; c < 4; c++) cornerD[1][c] = CornerFrac(0, c) * CornerLen(box[1], 1, c);
                eye = 1; px = py = 0; lit = -1;
                events.push_back("eye"); events.push_back("box");
            } else { saved = true; events.push_back("enter"); }
            break;
        }
        case Input::Esc: events.push_back("esc"); quit = true; break;
        }
    }

    // the share of the panel's pixels the box keeps (both eyes)
    float Pct() const {
        float g = 0, v = 0;
        for (int e = 0; e < 2; e++) { g += (box[e][0] + box[e][1]) * (box[e][2] + box[e][3]); v += (P[e][0] + P[e][1]) * (P[e][2] + P[e][3]); }
        return v > 0 ? 100.f * g / v : 100.f;
    }

    // the tool app's JSON line (tools/gui/Calibrate.cs HandleLine, harness/lib_analyse.py analyse_tool)
    std::string Json(const char* ev, int frame) const {
        char b[1400];
        const int l = held >= 0 ? held : lit;
        snprintf(b, sizeof b,
                 "{\"tool\":\"fit\",\"event\":\"%s\",\"frame\":%d,\"eye\":%d,\"box\":[[%.5f,%.5f,%.5f,%.5f],[%.5f,%.5f,%.5f,%.5f]],"
                 "\"panel\":[[%.5f,%.5f,%.5f,%.5f],[%.5f,%.5f,%.5f,%.5f]],\"pct\":%.2f,\"corners\":[[%.3f,%.3f,%.3f,%.3f],[%.3f,%.3f,%.3f,%.3f]],"
                 "\"lit\":%d,\"held\":%d,\"line\":\"%s\",\"line_pct\":%.1f}",
                 ev, frame, eye, box[0][0], box[0][1], box[0][2], box[0][3], box[1][0], box[1][1], box[1][2], box[1][3],
                 P[0][0], P[0][1], P[0][2], P[0][3], P[1][0], P[1][1], P[1][2], P[1][3], Pct(),
                 CornerFrac(0, 0), CornerFrac(0, 1), CornerFrac(0, 2), CornerFrac(0, 3), CornerFrac(1, 0), CornerFrac(1, 1), CornerFrac(1, 2), CornerFrac(1, 3),
                 lit, held, l >= 0 ? kLineName[l] : "", l >= 0 ? 100.f * Share(eye, l) : 0.f);
        return b;
    }
};

}   // namespace fitm
