// Tests of fit_model.h (the calibration's interaction, docs/PLAN_CALIBRATION_UI.md section 4): the start, the lit line, drag, click-click, the
// reset, the corner lines that keep their place, the eyes, the lab's script. Plain C++: g++ -std=c++17 fit_model_test.cpp && ./a.out
// With --script "<XR_PROBE_KEYS>" [--panel o,i,u,d] [--start o,i,u,d] [--corners 8 fractions]: runs the script at 90 frames per second and prints
// the JSON line of every event (the expectations of the lab scenarios e2e_fov_tool_fit / e2e_fov_tool_mask come from it).
#include "fit_model.h"
#include <cstdio>
using namespace fitm;
static int fails = 0;
static void check(bool ok, const char* name) { printf("%s %s\n", ok ? "PASS" : "FAIL", name); fails += ok ? 0 : 1; }
static bool near(float a, float b, float t = 1e-4f) { return std::fabs(a - b) < t; }
static const float kPanel[2][4] = { { 1.2f, 1.0f, 1.1f, 1.0f }, { 1.2f, 1.0f, 1.1f, 1.0f } };

static Model Make(double& t) {
    Model m; m.useStartBox = true;
    const float sb[4] = { 0.6f, 0.5f, 0.5f, 0.45f }; memcpy(m.startBox, sb, sizeof sb);
    for (int e = 0; e < 2; e++) for (int c = 0; c < 4; c++) m.startCorner[e][c] = 0.8f;
    t = 1000; m.SetPanel(kPanel, t);
    return m;
}
static void Move(Model& m, double& t, float dx, float dy) { Input i; i.kind = Input::Move; i.tan = true; i.dx = dx; i.dy = dy; t += 11; m.Apply(i, t); }
static void Key(Model& m, double& t, Input::Kind k, double after = 11) { Input i; i.kind = k; t += after; m.Apply(i, t); }
static bool Has(const Model& m, const char* ev) { for (auto& e : m.events) if (e == ev) return true; return false; }

static int RunScript(int argc, char** argv) {
    const char* keys = nullptr; float panel[4] = { 1.732f, 1.0f, 1.192f, 1.0f }; Model m;
    for (int a = 1; a + 1 < argc; a++) {
        if (!strcmp(argv[a], "--script")) keys = argv[++a];
        else if (!strcmp(argv[a], "--panel")) sscanf(argv[++a], "%f,%f,%f,%f", panel, panel + 1, panel + 2, panel + 3);
        else if (!strcmp(argv[a], "--start")) { float* s = m.startBox; if (sscanf(argv[++a], "%f,%f,%f,%f", s, s + 1, s + 2, s + 3) == 4) m.useStartBox = true; }
        else if (!strcmp(argv[a], "--corners")) { float* c = &m.startCorner[0][0]; sscanf(argv[++a], "%f,%f,%f,%f,%f,%f,%f,%f", c, c + 1, c + 2, c + 3, c + 4, c + 5, c + 6, c + 7); }
    }
    auto evs = ParseScript(keys);
    const float np[2][4] = { { panel[0], panel[1], panel[2], panel[3] }, { panel[0], panel[1], panel[2], panel[3] } };
    size_t next = 0; const int last = evs.empty() ? 0 : evs.back().frame + 2;
    for (int fr = 0; fr <= last && !m.quit && !m.saved; fr++) {
        const double now = fr * 1000.0 / 90.0;
        m.events.clear(); m.SetPanel(np, now);
        while (next < evs.size() && evs[next].frame <= fr) m.Apply(evs[next++].in, now);
        for (auto& e : m.events) if (e != "box") printf("%s\n", m.Json(e.c_str(), fr).c_str());
    }
    printf("%s\n", m.Json("final", last).c_str());
    return 0;
}

int main(int argc, char** argv) {
    if (argc > 1) return RunScript(argc, argv);
    double t;
    // ---- the start
    {
        Model m = Make(t);
        check(near(m.box[0][0], 0.6f) && near(m.box[1][3], 0.45f), "the start box is the tool app's (XR_PROBE_START_BOX), both eyes");
        check(near(m.CornerFrac(0, 0), 0.8f) && near(m.cornerD[0][0], 0.8f * std::hypot(0.6f, 0.5f)), "the corner lines start at their fractions of the start box's corners");
        check(Has(m, "start") && m.eye == 0 && m.lit < 0 && m.held < 0, "the scene opens on the left eye, nothing lit or held");
        Model n; n.SetPanel(kPanel, 0);
        check(near(n.box[0][0], 0.85f * 1.2f) && near(n.CornerFrac(0, 2), 1.f), "without a start box: 85 % of the panel, no corner cut");
        Model c; c.useStartBox = true; const float big[4] = { 2, 2, 2, 2 }; memcpy(c.startBox, big, sizeof big); c.SetPanel(kPanel, 0);
        check(near(c.box[0][0], 1.2f) && near(c.box[0][2], 1.1f), "a start box beyond the panel is capped at it");
    }
    // ---- the lit line: the pointer's direction
    {
        Model m = Make(t);
        Move(m, t, -0.2f, 0); check(m.lit == Outer, "left eye: pointing left lights the outer edge");
        Move(m, t, 0.4f, 0); check(m.lit == Inner, "pointing right lights the inner edge");
        Move(m, t, -0.2f, -0.3f); check(m.lit == Upper, "pointing up lights the upper edge (y up on screen = mouse moved up)");
        Move(m, t, 0, 0.6f); check(m.lit == Lower, "pointing down lights the lower edge");
        // the upper-outer corner of the left eye is at (-0.6, 0.5): its direction lights the corner line
        m.px = 0; m.py = 0; m.lit = -1; Move(m, t, -0.3f, -0.25f); check(m.lit == CornerUO, "pointing at the box's upper-outer corner lights that corner line");
        m.px = 0.01f; m.py = 0.01f; m.UpdateLit(); check(m.lit < 0, "nothing is lit at the view axis (dead zone)");
        // hysteresis: halfway between the outer edge (180 deg) and the upper-outer corner (about 140 deg) the current one stays
        m.px = -0.3f; m.py = 0; m.lit = -1; m.UpdateLit(); check(m.lit == Outer, "outer lit");
        const float a = 3.14159265f - 0.5f * std::atan2(0.5f, 0.6f) + 0.02f;   // just past the bisector, towards the corner
        m.px = 0.3f * std::cos(a); m.py = 0.3f * std::sin(a); m.UpdateLit(); check(m.lit == Outer, "just past the boundary the lit line does not flicker (hysteresis)");
        Model r = Make(t); r.eye = 1; Move(r, t, 0.2f, 0); check(r.lit == Outer, "right eye: pointing right lights the outer edge");
    }
    // ---- drag: press, move, release
    {
        Model m = Make(t);
        Move(m, t, -0.2f, 0); Key(m, t, Input::LeftDown);
        check(m.held == Outer && Has(m, "grab"), "a press grabs the lit line");
        check(near(m.px, -0.6f) && near(m.py, (0.5f - 0.45f) / 2), "the pointer jumps onto the line's middle: the line does not jump");
        Move(m, t, -0.1f, 0.05f); check(near(m.box[0][Outer], 0.7f), "the line follows the pointer along its direction (0.6 + 0.1), not across it");
        Move(m, t, -5.f, 0); check(near(m.box[0][Outer], 1.2f) && near(m.px, -1.2f), "it stops at the panel (100 %), the pointer too");
        Move(m, t, 1.25f, 0); check(near(m.box[0][Outer], 0.05f * 1.2f), "it never comes closer to the axis than 5 % of the panel");
        Move(m, t, -0.5f, 0); m.events.clear(); Key(m, t, Input::LeftUp, 400);
        check(m.held < 0 && Has(m, "drop") && near(m.box[0][Outer], 0.45f, 1e-3f), "the release drops it where it is (the pointer went to +0.05, then back to -0.45)");
        Move(m, t, -0.1f, 0.0f); check(near(m.box[0][Outer], 0.45f, 1e-3f), "moving after the drop leaves it");
        Key(m, t, Input::LeftDown); Key(m, t, Input::LeftUp, 50); check(m.held == Outer && m.sticky, "a quick press without motion keeps it held (click)");
    }
    // ---- click-click (a touchpad)
    {
        Model m = Make(t);
        Move(m, t, 0, -0.3f); Key(m, t, Input::LeftDown); Key(m, t, Input::LeftUp, 80);
        check(m.held == Upper && m.sticky && Has(m, "hold"), "a click grabs and keeps holding");
        Move(m, t, 0, -0.2f); check(near(m.box[0][Upper], 0.7f), "held by a click, the line follows");
        Key(m, t, Input::LeftDown); check(m.held < 0 && Has(m, "drop"), "the next click drops it");
        Key(m, t, Input::LeftUp, 60); check(m.held < 0 && !m.sticky, "its release does nothing");
        Move(m, t, 0, 0.1f); check(near(m.box[0][Upper], 0.7f), "and the line stays");
        Key(m, t, Input::LeftDown); Key(m, t, Input::LeftUp, 60); check(m.held == Upper, "clicked again: held again");
    }
    // ---- the reset (right click)
    {
        Model m = Make(t);
        Move(m, t, -0.2f, 0); Key(m, t, Input::LeftDown); Move(m, t, -5.f, 0); Key(m, t, Input::LeftUp, 400);
        check(near(m.box[0][Outer], 1.2f), "the outer edge pushed to 100 % (behind a real lens)");
        m.events.clear(); Key(m, t, Input::RightClick);
        check(near(m.box[0][Outer], 0.6f) && Has(m, "reset"), "right click puts the lit line back at its start");
        check(near(m.px, -0.6f) && m.lit == Outer && m.held < 0, "and the pointer onto it, nothing held");
        Key(m, t, Input::LeftDown); Move(m, t, -0.3f, 0); Key(m, t, Input::RightClick);
        check(near(m.box[0][Outer], 0.6f) && m.held < 0, "right click while holding: reset and released");
        Key(m, t, Input::LeftUp, 30); check(m.held < 0 && near(m.box[0][Outer], 0.6f), "the release after it does nothing");
        // a corner: dragged out, reset
        m.px = 0; m.py = 0; Move(m, t, -0.3f, -0.25f); Key(m, t, Input::LeftDown); Move(m, t, -1.f, -1.f); Key(m, t, Input::LeftUp, 400);
        check(near(m.CornerFrac(0, 0), 1.f), "the upper-outer corner line pushed to the box's corner");
        Key(m, t, Input::RightClick); check(near(m.CornerFrac(0, 0), 0.8f), "right click: back to its start fraction");
        m.px = 0.005f; m.py = 0; m.lit = -1; m.UpdateLit(); m.events.clear(); Key(m, t, Input::RightClick); check(m.lit < 0 && m.events.empty(), "right click with nothing lit does nothing");
    }
    // ---- a corner line keeps its place when an edge moves
    {
        Model m = Make(t);
        const float d0 = m.cornerD[0][0];
        Move(m, t, -0.2f, 0); Key(m, t, Input::LeftDown); Move(m, t, -0.2f, 0); Key(m, t, Input::LeftUp, 400);   // outer 0.6 -> 0.8
        check(near(m.cornerD[0][0], d0) && m.CornerFrac(0, 0) < 0.8f - 0.05f, "the outer edge pushed out: the corner line keeps its distance (its fraction drops)");
        check(near(m.CornerFrac(0, 0), d0 / std::hypot(0.8f, 0.5f)), "the stored fraction is the distance over the new corner's");
        Key(m, t, Input::LeftDown); Move(m, t, 0.75f, 0); Key(m, t, Input::LeftUp, 400);   // the outer edge still lit: pulled in to its floor, the corner gets nearer
        check(near(m.box[0][Outer], 0.06f), "the outer edge pulled in to its floor");
        check(near(m.CornerFrac(0, 0), 1.f) || m.CornerFrac(0, 0) <= 1.f, "pulled in past the line: the fraction is clamped at 1 (through the corner)");
        check(near(m.cornerD[0][0], d0), "and the line's distance is still kept for when the edge goes out again");
    }
    // ---- the eyes
    {
        Model m = Make(t);
        Key(m, t, Input::Enter, 200); check(m.eye == 0, "Enter in the first 1.5 s does nothing (a key pressed while the headset goes on)");
        t = 4000;
        Move(m, t, -0.2f, 0); Key(m, t, Input::LeftDown); Move(m, t, -0.2f, 0); Key(m, t, Input::LeftUp, 400);   // left outer 0.8
        Key(m, t, Input::Enter);
        check(m.eye == 1 && Has(m, "eye") && near(m.box[1][Outer], 0.85f * 0.8f) && near(m.box[1][Lower], 0.85f * 0.45f), "Enter: the right eye starts at the left eye's result, 85 %");
        check(near(m.CornerFrac(1, 0), m.CornerFrac(0, 0), 1e-3f) && m.px == 0 && m.lit < 0, "... the same corner fractions, the pointer at the centre");
        Key(m, t, Input::Enter, 200); check(m.eye == 1 && !m.saved, "a second Enter within 0.6 s does nothing (double tap)");
        m.events.clear(); Key(m, t, Input::Enter, 700); check(m.saved && Has(m, "enter"), "Enter on the right eye saves");
        Move(m, t, -0.2f, 0); check(m.events.size() == 1, "after the save nothing moves");
        Model q = Make(t); Key(q, t, Input::Esc); check(q.quit && Has(q, "esc"), "Esc leaves");
    }
    // ---- the panel changes under the tool (a restart told another view): the shares stay
    {
        Model m = Make(t);
        const float f = m.CornerFrac(0, 1);
        float np[2][4]; memcpy(np, kPanel, sizeof np); for (int k = 0; k < 4; k++) np[0][k] *= 0.5f;
        m.SetPanel(np, t);
        check(near(m.box[0][Outer], 0.3f) && near(m.CornerFrac(0, 1), f) && near(m.box[1][Outer], 0.6f), "a smaller panel: the box keeps its shares, the corner its fraction, the other eye unchanged");
    }
    // ---- the script
    {
        auto s = ParseScript("150:move -0.2 0,151:ldown,152:move -0.05 0.01,160:lup,170:click,175:rclick,200:space,201:esc,9:bogus");
        check(s.size() == 9 && s[0].frame == 9 - 9 + 150 && s[0].in.kind == Input::Move && s[0].in.tan && near(s[0].in.dx, -0.2f), "move: tangents");
        check(s[4].in.kind == Input::LeftDown && s[5].in.kind == Input::LeftUp && s[4].frame == 170 && s[5].frame == 170, "click = down and up in the same frame");
        check(s[6].in.kind == Input::RightClick && s[7].in.kind == Input::Enter && s[8].in.kind == Input::Esc, "rclick, space = enter, esc; an unknown word is skipped");
    }
    printf("%s (%d failed)\n", fails ? "FAILED" : "ALL PASS", fails);
    return fails ? 1 : 0;
}
