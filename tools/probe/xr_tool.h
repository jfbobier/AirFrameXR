// The calibration scene of the probe (XR_PROBE_TOOL=fit; docs/FOV_CALIBRATION.md, docs/PLAN_CALIBRATION_UI.md): an ordinary OpenXR app on the PC,
// streamed like a game. One eye at a time (the other black), on black: four yellow edge lines, four dotted blue corner lines (the 1.4 mask) and a
// pointer ring moved by the mouse. The interaction is fitm::Model (fit_model.h, tested on Linux by fit_model_test.cpp): the line in the pointer's
// direction is lit (white, thicker, the dotted corner line solid), a press grabs it (green, the ring too: it follows the pointer), the release or
// a second click drops it, a right click puts it back where it is surely seen. Space or Enter ends an eye (the left, then the right, which saves),
// Esc leaves. Nothing is written in the headset except "Saved": the instructions are in the tool app (tools/gui/Calibrate.cs).
// Input: Space / Enter / Esc from the PC keyboard (GetAsyncKeyState: whatever window has the focus); the mouse from the tool app over stdin
// (XR_PROBE_STDIN_MOUSE=1: lines "m <dx> <dy>" in screen heights, y down, "l 1" / "l 0" the left button, "r" a right click; the app holds the
// Windows cursor, so no click reaches the PC); or the lab's script (XR_PROBE_KEYS, fit_model.h ParseScript; a scripted run ignores the keyboard).
// Start: XR_PROBE_START_BOX=o,i,u,d (outer, inner, upper, lower tangents, capped at the panel; the tool app passes 75 % of the Vision Pro trade-off
// profile) and XR_PROBE_START_CORNERS (8 fractions: left eye, then right), else XR_PROBE_TOOL_START (a fraction of the panel, default 0.85).
// XR_PROBE_TOOL_SAVED_S = how long "Saved" stays (default 3). XR_PROBE_PARENT_PID = the tool app: when it is gone the scene ends.
// Output: one JSON line per change on stdout (fitm::Model::Json): {"tool":"fit","event":"box|start|grab|hold|drop|reset|eye|enter|esc","frame","eye",
// "box":[[outer,inner,upper,lower] per eye],"panel":[...],"pct","corners":[[4 fractions] per eye],"lit","held","line","line_pct"}; tangents.
// The restriction tool, the box style, the numpad, Tab and the Xbox controller were removed in 2.0.1 (docs/PLAN_CALIBRATION_UI.md 4.5).
#pragma once
#include <windows.h>
#include <d3d11_1.h>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>
#include <vector>
#include "fit_model.h"

// the tool app's mouse, read from stdin by a thread of its own (static: the thread may outlive the scene's object at exit)
struct XrToolStdin {
    static std::mutex& Mu() { static std::mutex m; return m; }
    static std::vector<fitm::Input>& Queue() { static std::vector<fitm::Input> q; return q; }
    static void Start() {
        std::thread([] {
            char line[256];
            while (fgets(line, sizeof line, stdin)) {
                fitm::Input in; float a = 0, b = 0;
                if (line[0] == 'm' && sscanf(line + 1, "%f %f", &a, &b) == 2) { in.kind = fitm::Input::Move; in.dx = a; in.dy = b; }
                else if (line[0] == 'l' && sscanf(line + 1, "%f", &a) == 1) in.kind = a > 0.5f ? fitm::Input::LeftDown : fitm::Input::LeftUp;
                else if (line[0] == 'r') in.kind = fitm::Input::RightClick;
                else continue;
                std::lock_guard<std::mutex> lk(Mu());
                auto& q = Queue();
                // moves between two frames add up (a gaming mouse sends 1000 a second)
                if (in.kind == fitm::Input::Move && !q.empty() && q.back().kind == fitm::Input::Move && !q.back().tan) { q.back().dx += in.dx; q.back().dy += in.dy; }
                else q.push_back(in);
            }
        }).detach();
    }
    static std::vector<fitm::Input> Take() { std::lock_guard<std::mutex> lk(Mu()); std::vector<fitm::Input> q; q.swap(Queue()); return q; }
};

struct XrTool {
    fitm::Model m;
    bool on = false, quit = false, scripted = false;
    int frame = 0;
    std::vector<fitm::ScriptEv> script; size_t nextEv = 0;
    bool keyDown[3] = {};   // Space, Enter, Esc
    double savedMs = 0, savedFor = 3000, lastBoxMs = -1e9;
    bool pendingBox = false; int lastLit = -2;
    HANDLE parentH = nullptr;   // the tool app that started this scene; when it is gone the scene ends (an orphan kept streaming stale textures into every new host)

    bool On() const { return on; }

    void Init(const char* tool, const char* keys) {
        if (!tool || strcmp(tool, "fit") != 0) return;
        on = true;
        if (const char* s = getenv("XR_PROBE_START_CORNERS")) { float v[8]; if (sscanf(s, "%f,%f,%f,%f,%f,%f,%f,%f", v, v + 1, v + 2, v + 3, v + 4, v + 5, v + 6, v + 7) == 8) for (int i = 0; i < 8; i++) m.startCorner[i / 4][i % 4] = std::max(fitm::Model::kCornerMin, std::min(1.f, v[i])); }
        if (const char* s = getenv("XR_PROBE_START_BOX")) { float v[4]; if (sscanf(s, "%f,%f,%f,%f", v, v + 1, v + 2, v + 3) == 4 && v[0] > 0 && v[1] > 0 && v[2] > 0 && v[3] > 0) { memcpy(m.startBox, v, sizeof v); m.useStartBox = !getenv("XR_PROBE_TOOL_START"); } }
        if (const char* s = getenv("XR_PROBE_TOOL_START")) m.startFrac = std::max(0.2f, std::min(1.f, (float)atof(s)));
        if (const char* s = getenv("XR_PROBE_TOOL_SAVED_S")) savedFor = std::max(0.0, atof(s)) * 1000.0;
        if (const char* s = getenv("XR_PROBE_PARENT_PID")) { const DWORD pid = (DWORD)atoi(s); if (pid) parentH = OpenProcess(SYNCHRONIZE, FALSE, pid); }
        if (keys && *keys) { scripted = true; script = fitm::ParseScript(keys); }
        else if (const char* s = getenv("XR_PROBE_STDIN_MOUSE")) { if (atoi(s) == 1) XrToolStdin::Start(); }
    }

    void Emit(const char* ev) const { printf("%s\n", m.Json(ev, frame).c_str()); fflush(stdout); }

    // ---- per frame: the panel from the told views, the inputs, the JSON lines --------------------------------------------------------------------
    void Update(int fr, double nowMs, const XrFovf fov[2]) {
        frame = fr;
        if (parentH && WaitForSingleObject(parentH, 0) == WAIT_OBJECT_0) { quit = true; return; }
        float np[2][4];
        for (int e = 0; e < 2; e++) {
            const float tl = -tanf(fov[e].angleLeft), tr = tanf(fov[e].angleRight), tu = tanf(fov[e].angleUp), td = -tanf(fov[e].angleDown);
            np[e][0] = e == 0 ? tl : tr; np[e][1] = e == 0 ? tr : tl; np[e][2] = tu; np[e][3] = td;
        }
        m.events.clear();
        m.SetPanel(np, nowMs);
        if (m.saved) { if (nowMs - savedMs >= savedFor) quit = true; return; }
        if (scripted) {
            while (nextEv < script.size() && script[nextEv].frame <= fr) m.Apply(script[nextEv++].in, nowMs);
        } else {
            static const int vk[3] = { VK_SPACE, VK_RETURN, VK_ESCAPE };
            for (int k = 0; k < 3; k++) {
                const bool d = (GetAsyncKeyState(vk[k]) & 0x8000) != 0;
                if (d && !keyDown[k]) { fitm::Input in; in.kind = k == 2 ? fitm::Input::Esc : fitm::Input::Enter; m.Apply(in, nowMs); }
                keyDown[k] = d;
            }
            for (const fitm::Input& in : XrToolStdin::Take()) m.Apply(in, nowMs);
        }
        if (m.saved && savedMs == 0) savedMs = nowMs;
        if (m.quit) quit = true;
        // every event at once, except "box" (a state change): while a line is dragged at most every 50 ms (the tool app shows the percentage)
        for (const std::string& ev : m.events) { if (ev == "box") pendingBox = true; else Emit(ev.c_str()); }
        if (m.lit != lastLit) { lastLit = m.lit; pendingBox = true; }
        if (pendingBox && (m.held < 0 || nowMs - lastBoxMs >= 50.0)) { Emit("box"); pendingBox = false; lastBoxMs = nowMs; }
    }

    // ---- drawing --------------------------------------------------------------------------------------------------------------------------------------
    struct TextTex { ID3D11Texture2D* tex = nullptr; std::wstring key; int w = 0, h = 0; };
    TextTex tt[2];

    // The tool's picture over the whole eye image. fov = the told view of this eye.
    void Draw(int e, ID3D11Device* dev, ID3D11DeviceContext* ctx, ID3D11DeviceContext1* c1, ID3D11RenderTargetView* rtv, ID3D11Texture2D* tex, const XrFovf& fov) {
        if (!m.havePanel) return;
        D3D11_TEXTURE2D_DESC td{}; tex->GetDesc(&td);
        const float W = (float)td.Width, H = (float)td.Height;
        const float tl = -tanf(fov.angleLeft), tr = tanf(fov.angleRight), tu = tanf(fov.angleUp), tdn = -tanf(fov.angleDown);
        const float ppt = W / (tl + tr);
        auto X = [&](float x) { return (x + tl) / (tl + tr) * W; };
        auto Y = [&](float y) { return (1.f - (y + tdn) / (tu + tdn)) * H; };
        auto fill = [&](float a, float b, float c, float d, const float* col) {
            D3D11_RECT r{ (LONG)floorf(a), (LONG)floorf(b), (LONG)ceilf(c), (LONG)ceilf(d) };
            r.left = std::max<LONG>(r.left, 0); r.top = std::max<LONG>(r.top, 0); r.right = std::min<LONG>(r.right, (LONG)td.Width); r.bottom = std::min<LONG>(r.bottom, (LONG)td.Height);
            if (r.right > r.left && r.bottom > r.top) c1->ClearView(rtv, col, &r, 1);
        };
        auto square = [&](float x, float y, float s, const float* col) { fill(x - s / 2, y - s / 2, x + s / 2, y + s / 2, col); };
        static const float black[4] = { 0, 0, 0, 1 }, yellow[4] = { 1.f, 0.92f, 0.15f, 1 }, cyan[4] = { 0.25f, 0.85f, 1.f, 1 },
                           white[4] = { 1, 1, 1, 1 }, green[4] = { 0.15f, 1.f, 0.3f, 1 };
        c1->ClearView(rtv, black, nullptr, 0);
        if (e != m.eye) return;   // one eye at a time: the other is black
        if (m.saved) {            // the only text in the headset
            const float r12 = tanf(12.f * 0.0174532925f);
            DrawText_(e, dev, ctx, tex, td.Format, (int)X(0.f), (int)Y(0.f), (int)(r12 * ppt), (int)(r12 * (H / (tu + tdn))), L"Saved.\nYou can take the headset off.", (int)std::max(16.f, 2.4f * tanf(0.0174532925f) * ppt));
            return;
        }
        const float* b = m.box[e];
        const float lt = std::max(6.f, ppt * 0.0087f);   // about half a degree
        enum State { Idle, Lit, Held };
        auto state = [&](int l) { return m.held == l ? Held : m.lit == l ? Lit : Idle; };
        auto thick = [&](State s) { return s == Held ? 2.2f * lt : s == Lit ? 1.7f * lt : lt; };
        // the edges: a segment centred on the box's middle, 44 % of the edge's length (a rounded window does not matter)
        const float xlT = e == 0 ? -b[0] : -b[1], xrT = e == 0 ? b[1] : b[0];
        const float x0 = X(xlT), x1 = X(xrT), y0 = Y(b[2]), y1 = Y(-b[3]), cxm = (x0 + x1) / 2, cym = (y0 + y1) / 2, hl = 0.22f * (y1 - y0), hw = 0.22f * (x1 - x0);
        for (int l = fitm::Outer; l <= fitm::Lower; l++) {
            const State s = state(l); const float t = thick(s); const float* col = s == Held ? green : s == Lit ? white : yellow;
            if (l == fitm::Upper) fill(cxm - hw, y0 - t / 2, cxm + hw, y0 + t / 2, col);
            else if (l == fitm::Lower) fill(cxm - hw, y1 - t / 2, cxm + hw, y1 + t / 2, col);
            else { const bool left = (l == fitm::Outer) == (e == 0); const float x = left ? x0 : x1; fill(x - t / 2, cym - hl, x + t / 2, cym + hl, col); }
        }
        // the corner lines: dotted, solid when lit or held; across the corner, inside the box
        for (int c = 0; c < 4; c++) {
            const int l = fitm::CornerUO + c; const State s = state(l); const float t = thick(s); const float* col = s == Held ? green : s == Lit ? white : cyan;
            float ux, uy; m.Dir(e, l, ux, uy);
            const float d = m.Pos(e, l), mx = d * ux, my = d * uy, vx = -uy, vy = ux;
            const float half = 0.18f * std::min(b[0] + b[1], b[2] + b[3]);
            const int n = s == Idle ? 20 : std::min(400, std::max(20, (int)ceilf(half * ppt / (0.5f * t))));
            for (int i = -n; i <= n; i++) {
                const float sv = half * i / n, tx = mx + sv * vx, ty = my + sv * vy;
                if (tx < xlT || tx > xrT || ty > b[2] || ty < -b[3]) continue;
                square(X(tx), Y(ty), t, col);
            }
        }
        // the pointer: a ring with a crosshair, white with a black outline (visible on black and on the lines), green while a line is held; about 5 degrees
        // across, larger than the desktop mirror's cursor
        {
            const float deg = 0.0174532925f;
            const float R = std::max(18.f, tanf(2.4f * deg) * ppt), w = std::max(4.f, tanf(0.45f * deg) * ppt), o = std::max(2.f, tanf(0.2f * deg) * ppt);
            const float cx = X(m.px), cy = Y(m.py), arm = 0.45f * R;
            const int N = std::max(32, std::min(200, (int)(6.2831853f * R / (0.5f * w))));
            const float* col = m.held >= 0 ? green : white;
            for (int pass = 0; pass < 2; pass++) {
                const float s = pass == 0 ? w + 2 * o : w, ext = pass == 0 ? o : 0.f; const float* k = pass == 0 ? black : col;
                for (int i = 0; i < N; i++) { const float a = 6.2831853f * i / N; square(cx + R * cosf(a), cy + R * sinf(a), s, k); }
                fill(cx - arm - ext, cy - s / 2, cx + arm + ext, cy + s / 2, k);   // the crosshair
                fill(cx - s / 2, cy - arm - ext, cx + s / 2, cy + arm + ext, k);
            }
        }
    }

    // GDI text into a BGRA bitmap, then into a texture of the swapchain's own format (4 bytes per pixel, R8G8B8A8 / B8G8R8A8 families) copied into the eye image.
    void DrawText_(int e, ID3D11Device* dev, ID3D11DeviceContext* ctx, ID3D11Texture2D* eyeTex, DXGI_FORMAT fmt, int cx, int cy, int halfW, int halfH, const std::wstring& s, int fontPx) {
        // the runtime's swapchain images may be TYPELESS (VDXR's are): the same bytes, the same copy family
        const bool bgra = fmt == DXGI_FORMAT_B8G8R8A8_UNORM || fmt == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB || fmt == DXGI_FORMAT_B8G8R8A8_TYPELESS;
        const bool rgba = fmt == DXGI_FORMAT_R8G8B8A8_UNORM || fmt == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB || fmt == DXGI_FORMAT_R8G8B8A8_TYPELESS;
        if (!bgra && !rgba) return;
        const int areaW = std::max(64, 2 * halfW), areaH = std::max(48, 2 * halfH);
        const std::wstring key = s + L"|" + std::to_wstring(areaW) + L"x" + std::to_wstring(areaH) + L"|" + std::to_wstring(fontPx) + L"|" + std::to_wstring((int)fmt);
        TextTex& t = tt[e];
        if (t.key != key || !t.tex) {
            if (t.tex) { t.tex->Release(); t.tex = nullptr; }
            HDC dc = CreateCompatibleDC(nullptr);
            BITMAPINFO bi{}; bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER); bi.bmiHeader.biWidth = areaW; bi.bmiHeader.biHeight = -areaH; bi.bmiHeader.biPlanes = 1; bi.bmiHeader.biBitCount = 32; bi.bmiHeader.biCompression = BI_RGB;
            void* bits = nullptr; HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
            HGDIOBJ oldB = SelectObject(dc, bmp);
            const RECT all{ 0, 0, areaW, areaH };
            HBRUSH br = CreateSolidBrush(RGB(32, 32, 32)); FillRect(dc, &all, br); DeleteObject(br);
            SetBkMode(dc, TRANSPARENT); SetTextColor(dc, RGB(255, 255, 255));
            // the largest font (down to 10 px) whose wrapped text fits the area
            int fp = fontPx; RECT calc{ 0, 0, areaW - 16, 0 }; HFONT font = nullptr, oldF = nullptr;
            for (;; fp = std::max(10, fp - 2)) {
                if (font) { SelectObject(dc, oldF); DeleteObject(font); }
                font = CreateFontW(-fp, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, DEFAULT_PITCH, L"Segoe UI");
                oldF = (HFONT)SelectObject(dc, font);
                calc = { 0, 0, areaW - 16, 0 }; DrawTextW(dc, s.c_str(), -1, &calc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_CENTER);
                if (calc.bottom <= areaH - 16 || fp <= 10) break;
            }
            RECT at{ 8, (LONG)std::max(8, (int)((areaH - calc.bottom) / 2)), (LONG)areaW - 8, (LONG)areaH - 8 };
            DrawTextW(dc, s.c_str(), -1, &at, DT_WORDBREAK | DT_NOPREFIX | DT_CENTER);
            SelectObject(dc, oldF); DeleteObject(font);
            std::vector<uint32_t> out((size_t)areaW * areaH);
            const uint32_t* src = (const uint32_t*)bits;
            for (size_t i = 0; i < out.size(); i++) {
                const uint32_t v = src[i]; const uint32_t B = v & 255, G = (v >> 8) & 255, R = (v >> 16) & 255;
                out[i] = 0xFF000000u | (bgra ? (R << 16 | G << 8 | B) : (B << 16 | G << 8 | R));
            }
            SelectObject(dc, oldB); DeleteObject(bmp); DeleteDC(dc);
            D3D11_TEXTURE2D_DESC cd{}; cd.Width = areaW; cd.Height = areaH; cd.MipLevels = 1; cd.ArraySize = 1; cd.Format = fmt; cd.SampleDesc.Count = 1; cd.Usage = D3D11_USAGE_IMMUTABLE; cd.BindFlags = D3D11_BIND_SHADER_RESOURCE;
            D3D11_SUBRESOURCE_DATA sd{ out.data(), (UINT)areaW * 4, 0 };
            if (FAILED(dev->CreateTexture2D(&cd, &sd, &t.tex))) { t.tex = nullptr; return; }
            t.key = key; t.w = areaW; t.h = areaH;
        }
        D3D11_TEXTURE2D_DESC ed{}; eyeTex->GetDesc(&ed);
        int dx = cx - t.w / 2, dy = cy - t.h / 2;
        D3D11_BOX src{ 0, 0, 0, (UINT)t.w, (UINT)t.h, 1 };
        if (dx < 0) { src.left = -dx; dx = 0; }
        if (dy < 0) { src.top = -dy; dy = 0; }
        if (dx + (int)(src.right - src.left) > (int)ed.Width) src.right = src.left + (ed.Width - dx);
        if (dy + (int)(src.bottom - src.top) > (int)ed.Height) src.bottom = src.top + (ed.Height - dy);
        if (src.right > src.left && src.bottom > src.top) ctx->CopySubresourceRegion(eyeTex, 0, dx, dy, 0, t.tex, 0, &src);
    }
};
