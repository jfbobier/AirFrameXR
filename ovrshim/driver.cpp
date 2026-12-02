// MIT License
//
// Copyright(c) 2025-2026 Matthieu Bucchianeri
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this softwareand associated documentation files(the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and /or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions :
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

#include "pch.h"

#include "constantsbuffer.h"
#include "render_size.h"
#include "log.h"
#include "driver.h"
#include "utils.h"

#include "ReprojectVS.h"
#include "ReprojectPS.h"
#include "LayerVS.h"
#include "LayerPS.h"
#include "LayerCubePS.h"
#include "layerconstants.h"
#include "ipc_win.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <condition_variable>
#include <d3d11_1.h>   // ID3D11DeviceContext1::ClearView (the layer-rectangle path)
#include <deque>
#include <mmdeviceapi.h>



using namespace airframexr_ipc;

// Logging. General log: <package root>\logs\AirFrameXR.log (the DLL sits in <root>\bin): game start/exit and errors only. With a host alive the
// lines travel through the IPC block's log ring and the host's writer thread owns the file; with no host the shim appends the line itself
// (one WriteFile per line, so several games can share the file). Debug log (verbose): OVRSHIM_LOG = path
// (harness), else shim_<exe>_<pid>.log in the host's debug session folder, which the shim learns through the IPC block; lines
// logged before that are kept in memory and written once the folder is known.
// Compile-time telemetry flag: the per-frame trace (shim_frames.csv), the pose-match diagnostics and the bookkeeping behind them cost CPU
// on every frame. Release builds define AIRFRAMEXR_RELEASE (tools/remote/build_shim.ps1 via CL, run.py build --release) and drop them.
#ifndef AIRFRAMEXR_RELEASE
#define AIRFRAMEXR_TELEMETRY 1
#endif

namespace shimlog {
    static std::mutex g_mutex;
    static std::mutex g_fileMutex;               // the file handles (g_env, g_session) and the writes to them
    static FILE* g_env = nullptr;     // OVRSHIM_LOG (harness / manual debugging)
    static FILE* g_session = nullptr; // shim_<exe>_<pid>.log in the host's debug session folder
    static std::vector<std::string> g_pending;
    static std::wstring g_debugDir;
    static bool g_dirKnown = false;   // the host told us (debug on with a folder, or off)
    static std::atomic<bool> g_debugActive{false}; // debug logging on (read per frame without the lock: the duplicate-frame count only runs then)
    // Can a Debug() line still reach a file? Yes while OVRSHIM_LOG or the session file is open, and before the host has said whether debug is on (the first
    // 200 lines are kept for the session file). No once the host said "off" (or the session file could not be opened) with no OVRSHIM_LOG, or once
    // those 200 lines are kept and still nobody said: from then on a line would be formatted, queued and thrown away. Written under g_mutex
    // (UpdateSinkLocked), read without it by Debug() and by the per-frame callers that build a line's arguments (DebugSink()).
    // Invariant: false only in states where Debug() below would drop the line, so the guard changes nothing that is written.
    static std::atomic<bool> g_debugSink{true};
    static void UpdateSinkLocked() {
        g_debugSink.store(g_env || g_session || (!g_dirKnown && g_pending.size() < 200), std::memory_order_relaxed);
    }
    static bool DebugSink() { return g_debugSink.load(std::memory_order_relaxed); }

    static std::string Now() {
        SYSTEMTIME t;
        GetLocalTime(&t);
        char b[32];
        snprintf(b, sizeof(b), "%04d-%02d-%02d %02d:%02d:%02d.%03d", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
        return b;
    }

    static std::wstring ExePath() {
        wchar_t p[MAX_PATH] = {};
        GetModuleFileNameW(nullptr, p, MAX_PATH);
        return p;
    }

    static std::wstring ExeName() {
        const std::wstring p = ExePath();
        const size_t k = p.find_last_of(L"\\/");
        return k == std::wstring::npos ? p : p.substr(k + 1);
    }

    static std::string Utf8(const std::wstring& w) {
        char b[512];
        const int n = WideCharToMultiByte(CP_UTF8, 0, w.c_str(), -1, b, sizeof(b), nullptr, nullptr);
        return n > 0 ? std::string(b) : std::string();
    }

    static std::wstring DllDir() {
        HMODULE m = nullptr;
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)&DllDir, &m);
        wchar_t p[MAX_PATH] = {};
        GetModuleFileNameW(m, p, MAX_PATH);
        std::wstring d = p;
        const size_t k = d.find_last_of(L"\\/");
        return k == std::wstring::npos ? L"." : d.substr(0, k);
    }

    static std::string Format(const char* fmt, va_list a) {
        char b[2048];
        vsnprintf(b, sizeof(b), fmt, a);
        return b;
    }

    // The host's log ring (ipc.h LogRing): set when the IPC block is open. Lines go to the host, whose writer thread owns the files.
    static airframexr_ipc::LogRing* g_ring = nullptr;
    static const volatile uint32_t* g_hostAlive = nullptr;
    static const volatile uint32_t* g_hostLevel = nullptr;

    static void SetRing(airframexr_ipc::IpcState* st) {
        g_hostAlive = st ? &st->host.hostAlive : nullptr;
        g_hostLevel = st ? &st->host.logLevel : nullptr;
        g_ring = st ? &st->log : nullptr;
    }

    // The host's verbosity (error 0 .. debug 4); info until a host says otherwise.
    static uint32_t HostLevel() { return g_hostLevel ? (*g_hostLevel ? *g_hostLevel : 2u) : 2u; }

    // Is a host alive to drain the ring? Its heartbeat moves every vsync: unchanged for 2 s = gone (the line then goes to the file itself).
    static bool HostDraining() {
        if (!g_ring || !g_hostAlive) return false;
        static uint32_t last = 0;
        static DWORD changed = 0;
        const uint32_t now = *g_hostAlive;
        const DWORD t = GetTickCount();
        if (now != last || changed == 0) { last = now; changed = t; }
        return now != 0 && (t - changed) < 2000;
    }

    // A line of the general log is one ring slot: LogSlot::text holds kSlotText characters. A longer message goes out as several consecutive
    // lines (same level, component and stamp), cut at a space near the limit, each continuation starting with "... " (H3: the "game start" line
    // and the VR guard's warning lost their end, the warning its "Turn it off: ..." advice).
    static constexpr size_t kSlotText = sizeof(airframexr_ipc::LogSlot::text) - 1;
    static constexpr char kContinuation[] = "... ";
    static constexpr size_t kMaxPieces = 24;   // Format() gives at most 2047 characters and a piece is at least 2/3 of a slot: 17 at most
    struct Piece {
        size_t off, len;
    };

    // Cuts `msg` into the pieces the ring's slots hold. A piece ends at the last space of its final third when there is one (the space is
    // dropped), else at the limit, never inside a UTF-8 sequence (a path with accents). Invariant: every piece fits its slot with its prefix
    // (the first kSlotText characters, a continuation kSlotText - 4), the pieces are in order and cover the message except the spaces cut at.
    static size_t SplitForRing(const std::string& msg, Piece* out) {
        size_t n = 0, pos = 0;
        const size_t size = msg.size();
        do {
            const size_t room = n == 0 ? kSlotText : kSlotText - (sizeof(kContinuation) - 1);
            size_t len = size - pos, next = size;
            if (len > room && n + 1 < kMaxPieces) {
                const size_t limit = pos + room;   // the first character that does not fit (limit < size here)
                size_t sp = limit;
                while (sp > pos + room * 2 / 3 && msg[sp] != ' ') {
                    sp--;
                }
                if (msg[sp] == ' ') {
                    len = sp - pos;
                    next = sp + 1;
                } else {
                    size_t cut = limit;
                    while (cut > pos + 1 && ((unsigned char)msg[cut] & 0xC0) == 0x80) {
                        cut--;
                    }
                    len = cut - pos;
                    next = cut;
                }
            }
            out[n++] = {pos, len};
            pos = next;
        } while (pos < size && n < kMaxPieces);
        return n;
    }

    // One message into the ring, as the consecutive lines `pieces` describe (one lock for all of them, so no other producer's line lands in
    // between). True when the ring took it (or counted it as dropped: a full ring is the host not draining, the file would not help).
    static bool Push(uint32_t level, const char* comp, const std::string& stamp, const std::string& msg, const Piece* pieces, size_t count) {
        if (!HostDraining()) return false;
        airframexr_ipc::LogRing& r = *g_ring;
        const uint32_t me = GetTickCount() | 1u;
        bool locked = false;
        for (int spin = 0; spin < 20000 && !locked; spin++) {
            uint32_t exp = 0;
            if (r.lock.compare_exchange_weak(exp, me)) { locked = true; break; }
            if (exp != 0 && spin % 256 == 255 && (GetTickCount() - (exp & ~1u)) > 50 && r.lock.compare_exchange_strong(exp, me)) { locked = true; break; }   // a dead owner
            YieldProcessor();
        }
        if (!locked) { r.dropped.fetch_add((uint32_t)count); return true; }
        for (size_t k = 0; k < count; k++) {
            const uint32_t e = r.enq.load(std::memory_order_relaxed);
            if (e - r.deq.load(std::memory_order_acquire) >= airframexr_ipc::kLogSlots) {
                r.dropped.fetch_add(1);
                continue;
            }
            airframexr_ipc::LogSlot& s = r.slot[e % airframexr_ipc::kLogSlots];
            s.pid = GetCurrentProcessId();
            s.level = level;
            strncpy_s(s.stamp, sizeof(s.stamp), stamp.c_str(), _TRUNCATE);
            strncpy_s(s.comp, sizeof(s.comp), comp, _TRUNCATE);
            // the piece with its prefix; snprintf cuts at the slot's size and terminates (only a piece beyond kMaxPieces could be longer)
            snprintf(s.text, sizeof(s.text), "%s%.*s", k ? kContinuation : "", (int)pieces[k].len, msg.c_str() + pieces[k].off);
            r.enq.store(e + 1, std::memory_order_release);
        }
        r.lock.store(0, std::memory_order_release);
        return true;
    }

    static void General(const char* level, const char* fmt, ...) {
        const uint32_t lvl = _stricmp(level, "ERROR") == 0 ? 0u : _stricmp(level, "WARN") == 0 ? 1u : 2u;
        if (lvl > HostLevel()) return;   // before the line is formatted (ipc.h logLevel)
        va_list a;
        va_start(a, fmt);
        const std::string msg = Format(fmt, a);
        va_end(a);
        const std::string who = "shim:" + Utf8(ExeName());
        const std::string stamp = Now();
        Piece pieces[kMaxPieces];
        const size_t count = SplitForRing(msg, pieces);
        if (Push(lvl, who.c_str(), stamp, msg, pieces, count)) return;
        // no host to take it (the game runs alone, or the host is gone): the line is appended to the file here, whole, one WriteFile
        static const std::wstring path = [] {
            // the DLL sits in <package>\bin\: the logs are in the package root
            std::wstring root = DllDir();
            if (root.size() >= 4 && _wcsicmp(root.c_str() + root.size() - 4, L"\\bin") == 0) root.resize(root.size() - 4);
            const std::wstring logs = root + L"\\logs";
            CreateDirectoryW(logs.c_str(), nullptr);
            return logs + L"\\AirFrameXR.log";
        }();
        std::string lv = level;
        if (lv.size() < 5) {
            lv.append(5 - lv.size(), ' ');
        }
        const std::string line = stamp + " [" + who + "] " + lv + " " + msg + "\r\n";
        HANDLE h = CreateFileW(path.c_str(), FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, nullptr, OPEN_ALWAYS,
                               FILE_ATTRIBUTE_NORMAL, nullptr);
        if (h != INVALID_HANDLE_VALUE) {
            DWORD w = 0;
            WriteFile(h, line.data(), (DWORD)line.size(), &w, nullptr);
            CloseHandle(h);
        }
    }

    static void InitEnvLocked() {
        static bool done = false;
        if (done) {
            return;
        }
        done = true;
        char path[MAX_PATH];
        const DWORD n = GetEnvironmentVariableA("OVRSHIM_LOG", path, MAX_PATH);
        if (n > 0 && n < MAX_PATH && strcmp(path, "0") != 0) {
            fopen_s(&g_env, path, "a");
        }
        UpdateSinkLocked();
    }

    static bool DebugActive() { return g_debugActive.load(std::memory_order_relaxed); }

    // Opens the debug log in the host's debug session folder (empty: debug off).
    static void SetDebugDir(const std::wstring& dir) {
        std::lock_guard lock(g_mutex);
        std::lock_guard fl(g_fileMutex);
        InitEnvLocked();
        if (g_dirKnown && dir == g_debugDir) {
            return;
        }
        g_dirKnown = true;
        g_debugDir = dir;
        g_debugActive.store(!dir.empty(), std::memory_order_relaxed);
        if (g_session) {
            fclose(g_session);
            g_session = nullptr;
        }
        if (!dir.empty()) {
            wchar_t name[64];
            swprintf_s(name, L"_%lu.log", GetCurrentProcessId());
            std::wstring exe = ExeName();
            const size_t dot = exe.find_last_of(L'.');
            if (dot != std::wstring::npos) {
                exe = exe.substr(0, dot);
            }
            _wfopen_s(&g_session, (dir + L"\\shim_" + exe + name).c_str(), L"a");
        }
        if (g_session) {
            for (const auto& l : g_pending) {
                fputs(l.c_str(), g_session);
            }
            fflush(g_session);
        }
        g_pending.clear();
        UpdateSinkLocked();
    }

    // The debug log is written by a thread of its own (no disk write, and no lock held across one, on the game's threads): Debug() formats the line and
    // queues it (bounded; a full queue drops and counts), the thread appends the batch to the files every 200 ms.
    static std::deque<std::string> g_queue;      // guarded by g_mutex
    static std::condition_variable_any g_queueCv;
    static std::atomic<uint64_t> g_queueDropped{0};
    static bool g_writerStarted = false;

    static void WriterLoop() {
        uint64_t reported = 0;
        for (;;) {
            std::deque<std::string> batch;
            {
                std::unique_lock lock(g_mutex);
                g_queueCv.wait_for(lock, std::chrono::milliseconds(200), [] { return !g_queue.empty(); });
                batch.swap(g_queue);
            }
            std::lock_guard fl(g_fileMutex);
            const uint64_t d = g_queueDropped.load();
            if (d > reported) { batch.push_back(Now() + " [" + std::to_string(GetCurrentProcessId()) + "] shim debug log: " + std::to_string(d - reported) + " lines dropped (queue full)\n"); reported = d; }
            if (batch.empty()) continue;
            for (FILE* f : { g_env, g_session }) {
                if (!f) continue;
                for (const auto& l : batch) fputs(l.c_str(), f);
                fflush(f);
            }
        }
    }

    static void Debug(const char* fmt, ...) {
        // H2: with nothing to take the line (g_debugSink) there is no lock, no formatting, no queue and no wake of the writer thread
        if (!DebugSink()) {
            return;
        }
        std::lock_guard lock(g_mutex);
        InitEnvLocked();
        va_list a;
        va_start(a, fmt);
        char pid[16];
        snprintf(pid, sizeof(pid), " [%lu] ", GetCurrentProcessId());
        const std::string line = Now() + pid + Format(fmt, a) + "\n";
        va_end(a);
        if (!g_writerStarted) { g_writerStarted = true; std::thread(WriterLoop).detach(); }
        if (!g_dirKnown && !g_env) {
            if (g_pending.size() < 200) g_pending.push_back(line); // until the host says whether debug is on
            UpdateSinkLocked();   // the 200th kept line closes the sink until the host says
            return;
        }
        if (g_queue.size() >= 8192) { g_queueDropped++; return; }
        g_queue.push_back(line);
        g_queueCv.notify_one();
    }

    // Per-frame trace (follow-the-frames harness): one CSV line per published frame, in the debug session folder
    // (shim_frames_<exe>_<pid>.csv) or at OVRSHIM_FRAME_CSV. Times are shim clock seconds. Telemetry builds only.
#ifdef AIRFRAMEXR_TELEMETRY
    // H2: where the trace stands, readable without the lock, so that a frame formats its row only when a file can take it.
    // g_csvFile: 0 = not opened yet, 1 = open, 2 = the one attempt failed (final, as before: no second attempt).
    // g_csvEnv: OVRSHIM_FRAME_CSV, read once (it was read on every frame while no file was open): 0 = not read yet, 1 = not set, 2 = set.
    static std::atomic<int> g_csvFile{0};
    static std::atomic<int> g_csvEnv{0};

    // Would FrameCsv() write (or open the file for) a row now? Invariant: false only where FrameCsv() below would neither write nor open:
    // the attempt failed, or no file is open, the variable is not set and there is no debug session folder (g_debugActive is exactly
    // "g_dirKnown and a folder", SetDebugDir).
    static bool FrameCsvWanted() {
        const int f = g_csvFile.load(std::memory_order_relaxed);
        if (f != 0) {
            return f == 1;
        }
        return g_csvEnv.load(std::memory_order_relaxed) != 1 || g_debugActive.load(std::memory_order_relaxed);
    }

    static void FrameCsv(const char* line) {
        static FILE* f = nullptr;
        static bool tried = false;
        static int pending = 0;
        static char envPath[MAX_PATH];
        std::lock_guard lock(g_mutex);
        if (!f && !tried) {
            if (g_csvEnv.load(std::memory_order_relaxed) == 0) {
                const DWORD n = GetEnvironmentVariableA("OVRSHIM_FRAME_CSV", envPath, MAX_PATH);
                g_csvEnv.store(n > 0 && n < MAX_PATH ? 2 : 1, std::memory_order_relaxed);
            }
            if (g_csvEnv.load(std::memory_order_relaxed) == 2) {
                fopen_s(&f, envPath, "w");
                tried = true;
            } else if (g_dirKnown && !g_debugDir.empty()) {
                wchar_t name[64];
                swprintf_s(name, L"_%lu.csv", GetCurrentProcessId());
                std::wstring exe = ExeName();
                const size_t dot = exe.find_last_of(L'.');
                if (dot != std::wstring::npos) {
                    exe = exe.substr(0, dot);
                }
                _wfopen_s(&f, (g_debugDir + L"\\shim_frames_" + exe + name).c_str(), L"w");
                tried = true;
            }
            if (f) {
                fputs("counter,slot,client_ts,display_time,t_release,t_read,t_sample_arrive,t_submit,t_compose_start,t_publish,qx,qy,qz,qw,sqx,sqy,sqz,sqw,spx,spy,spz,lpx,lpy,lpz\n", f);
            }
            g_csvFile.store(f ? 1 : tried ? 2 : 0, std::memory_order_relaxed);
        }
        if (f) {
            fputs(line, f);
            if (++pending >= 90) {
                fflush(f);
                pending = 0;
            }
        }
    }
#endif
} // namespace shimlog

#define ShimLog shimlog::Debug

// The shim's lab switches (docs/EXPERIMENTAL_SWITCHES.md, "The shim's lab variables"): an environment variable of the game's process, read once
// when the driver is created. Unset, empty or not a number: the default.
static int EnvInt(const wchar_t* name, int def) {
    wchar_t buf[16];
    const DWORD n = GetEnvironmentVariableW(name, buf, 16);
    if (n == 0 || n >= 16) {
        return def;
    }
    wchar_t* end = nullptr;
    const long v = wcstol(buf, &end, 10);
    return end != buf ? (int)v : def;
}

// what the frame trace records about a frame, gathered at submit and completed at publish
struct FrameTraceRow {
    double displayTime{0}, tRead{0}, tArrive{0}, tSubmit{0};
    float q[4]{0, 0, 0, 1};
    float sq[4]{0, 0, 0, 1}, sp[3]{0, 0, 0}, lp[3]{0, 0, 0}; // the host sample the game read (orientation, position) and the layer's eye-0 position
};

// VDXR's own extension flags (virtualdesktop-openxr/OVR_Ext.h): layer shown to one eye only.
static constexpr int kLayerFlagDisableLeft = 0x100000;
static constexpr int kLayerFlagDisableRight = 0x200000;
// The AirFrameXR fork of VDXR (OVR_Ext.h there), only when ovrshim_Capabilities reports bit 0: the layer's swapchain is a texture
// array read in place (no copy of slices above 0 into a second swapchain); eye e reads slice (Flags >> (24 + 4 e)) & 0xF, a quad
// or cylinder the eye-0 field. Without the flag every slice is 0.
static constexpr unsigned kLayerFlagArraySlices = 0x400000;
// the shaders' cbuffer offsets of the slice field (fxc reflection of ReprojectPS.hlsl / LayerPS.hlsl, 2026-11-18)
static_assert(offsetof(ConstantsBuffer, slice) == 116, "ConstantsBuffer layout must match ReprojectPS.hlsl");
static_assert(offsetof(LayerConstants, slice) == 272, "LayerConstants layout must match LayerPS.hlsl");
static UINT LayerSlice(unsigned flags, int eye, const ovrTextureSwapChainDesc& d) {
    if (!(flags & kLayerFlagArraySlices)) {
        return 0;
    }
    return std::min<UINT>((flags >> (24 + 4 * eye)) & 0xF, std::max(1, d.ArraySize) - 1);
}
extern "C" __declspec(dllexport) uint32_t __cdecl ovrshim_Capabilities() {
    return 1u; // bit 0: texture-array slices in place (kLayerFlagArraySlices)
}

// Per-frame facts from the OpenXR runtime that the libOVR API cannot carry: when the app's frame really started
// (xrWaitFrame returned, xrBeginFrame) and whether a submit holds a newly released picture or resubmits the last one.
// The AirFrameXR fork of VDXR (virtualdesktop-openxr/airframexr_trace.h, deps.lock.json) resolves ovrshim_Trace from this
// DLL and calls it from the app's xrWaitFrame / xrBeginFrame / xrEndFrame; stock VDXR and libOVR games never call it.
// Counted and printed with the pacing lines; the frame-identity arms 1 to 3 (ipc labIdentity; 3 is the default, SubmitFrame) also decide with the
// facts taken since the previous submit; arm 0 decides nothing with them. Times are OVR seconds.
namespace vdxrinfo {
    enum Kind : int { WaitFrameReturn = 1, BeginFrame = 2, EndFrame = 4, FrameContent = 8, FrameCopies = 9 };
    struct Stats {
        uint64_t calls{0}, frames{0}, resubmits{0}, slices{0}, released{0}, copied{0}, unchanged{0}, discarded{0};
        std::vector<float> waitToEndMs, beginToEndMs; // since the last pacing line
    };
    // FrameContent facts since the shim's previous submit, paired with the next submit by arrival order: the fork sends them before the
    // frame goes to its submit (on the app thread, or before the layers go to its async submission thread), and ovr_EndFrame does not
    // pass the frame index on to the driver. count != 1 at a submit is counted (identity line): 0 = no facts (stock VDXR, a libOVR game,
    // a layer VDXR rejected), 2+ = the async thread fell a frame behind.
    struct Facts {
        uint32_t count{0};
        double released{0.0};
    };
    struct Frame {
        long long id{-1};
        double waitRet{0.0}, begin{0.0};
    };
    static std::mutex g_mutex;
    static Stats g_stats;
    static Facts g_facts;
    static Frame g_frames[8]; // frames in flight by id (an app may wait for frame N+1 before it ends N)

    static Facts TakeFacts() {
        std::lock_guard lock(g_mutex);
        const Facts f = g_facts;
        g_facts = Facts{};
        return f;
    }

    static Frame& Slot(long long id) {
        Frame& f = g_frames[(unsigned long long)id % 8];
        if (f.id != id) {
            f = Frame{};
            f.id = id;
        }
        return f;
    }
} // namespace vdxrinfo

extern "C" __declspec(dllexport) void __cdecl ovrshim_Trace(int kind, long long frameId, double now, double a, double b) {
    using namespace vdxrinfo;
    std::lock_guard lock(g_mutex);
    g_stats.calls++;
    switch (kind) {
    case WaitFrameReturn:
        Slot(frameId).waitRet = now;
        break;
    case BeginFrame:
        Slot(frameId).begin = now;
        g_stats.discarded += a != 0.0 ? 1 : 0;
        break;
    case EndFrame: {
        const Frame& f = Slot(frameId);
        if (g_stats.waitToEndMs.size() < 4096) {
            if (f.waitRet > 0.0) {
                g_stats.waitToEndMs.push_back((float)((now - f.waitRet) * 1000.0));
            }
            if (f.begin > 0.0) {
                g_stats.beginToEndMs.push_back((float)((now - f.begin) * 1000.0));
            }
        }
        break;
    }
    case FrameContent: // a = swapchain slices with an image released since the previous frame, b = slices in the frame
        g_stats.frames++;
        g_stats.resubmits += (a == 0.0 && b > 0.0) ? 1 : 0;
        g_stats.released += (uint64_t)a;
        g_stats.slices += (uint64_t)b;
        g_facts.count++;
        g_facts.released += a;
        break;
    case FrameCopies: // a = slices copied into a second OVR swapchain (array slice > 0, MSAA), b = copies skipped (unchanged)
        g_stats.copied += (uint64_t)a;
        g_stats.unchanged += (uint64_t)b;
        break;
    default: // a newer runtime may send kinds this shim does not know
        break;
    }
}

using namespace ovrnull::driver;
using namespace ovrnull::log;
using namespace ovrnull::utils;

namespace {

    class HostDriver : public IDriver {
      private:
        static inline const OVR::Posef k_HeadToLeftController = {{0, 0, 0, 1}, {-0.15f, -0.2f, -0.35f}};
        static inline const OVR::Posef k_HeadToRightController = {{0, 0, 0, 1}, {0.15f, -0.2f, -0.35f}};

        static constexpr size_t k_SwapchainLength = 3;
        struct Swapchain {
            ComPtr<ID3D11Texture2D> textures[k_SwapchainLength];
            ComPtr<ID3D11ShaderResourceView> SRVs[k_SwapchainLength];
            ComPtr<ID3D11RenderTargetView> RTVs[k_SwapchainLength];
            ovrTextureSwapChainDesc desc{};
            uint32_t lastCommittedIndex{0};
            // The slot holding the frame the app just committed. GetSwapchainImageIndex reports lastCommittedIndex - 1 as the slot to write
            // next, so VDXR commits until lastCommittedIndex - 2 is the slot it rendered/copied frame F into: that is the slot to read (reading
            // lastCommittedIndex itself composed frame F-1's image under frame F's pose).
            uint32_t ComposeIndex() const {
                return desc.StaticImage ? 0u : (uint32_t)((lastCommittedIndex + k_SwapchainLength - 2) % k_SwapchainLength);
            }
        };

      public:
        HostDriver() {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_Ctor");

            {
                ComPtr<IDXGIFactory6> factory;
                CreateDXGIFactory2(0, IID_PPV_ARGS(factory.ReleaseAndGetAddressOf()));
                ComPtr<IDXGIAdapter1> adapter;
                factory->EnumAdapterByGpuPreference(
                    0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IID_PPV_ARGS(adapter.ReleaseAndGetAddressOf()));
                DXGI_ADAPTER_DESC1 desc;
                adapter->GetDesc1(&desc);
                m_adapterLuid = desc.AdapterLuid;
            }
            OpenHost();
            if (m_ipc.state && (m_ipc.state->host.adapterLuidLow || m_ipc.state->host.adapterLuidHigh)) {
                m_adapterLuid.LowPart = m_ipc.state->host.adapterLuidLow;
                m_adapterLuid.HighPart = m_ipc.state->host.adapterLuidHigh;
            }
            m_displayRate = 72.f;
            m_photonsTime = 1.f / m_displayRate;
            m_eyePose[ovrEye_Left].Position.x = -0.0315f;
            m_eyePose[ovrEye_Right].Position.x = 0.0315f;
            m_eyeFov[ovrEye_Left].UpTan = m_eyeFov[ovrEye_Left].DownTan = m_eyeFov[ovrEye_Left].LeftTan =
                m_eyeFov[ovrEye_Left].RightTan = (float)M_PI_2;
            m_eyeFov[ovrEye_Right] = m_eyeFov[ovrEye_Left];
            m_gameFov[ovrEye_Left] = m_eyeFov[ovrEye_Left];
            m_gameFov[ovrEye_Right] = m_eyeFov[ovrEye_Right];
            m_recommendedResolution = {2496, 2688};
            m_preciseRelease = EnvInt(L"OVRSHIM_PRECISE_RELEASE", 1) != 0;
            {
                // Off by default since 2026-12-02: in the field logs (222 multi-layer layouts of 7 games, UEVR menus and cutscene screens) the quads
                // cover 41 to 100 % of an eye (median 54 %) and the one small HUD has 5 quads, so the path would run on a quarter of them and
                // save at most a tenth of a sub-millisecond pass there. 1 = on (lab), 2..100 = on with that largest share of an eye.
                const int v = EnvInt(L"OVRSHIM_LAYER_RECT", 0);
                m_layerRect = v != 0;
                if (v >= 2 && v <= 100) {
                    m_layerRectShare = (float)v / 100.f;
                }
            }
            LoadHostConfig();
            m_controllerButtons.ControllerType = ovrControllerType_Touch;
            m_controllerPose[0].ThePose = OVR::Posef(m_hmdPose.ThePose) * k_HeadToLeftController;
            m_controllerPose[1].ThePose = OVR::Posef(m_hmdPose.ThePose) * k_HeadToRightController;
            m_controllerSides = 0x3;

            LARGE_INTEGER now{};
            QueryPerformanceCounter(&now);
            m_nextFramePredictedDisplayTime = QpcToOvrTime(now);

            TraceLoggingWriteStop(local, "HostDriver_Ctor");
        }

        ~HostDriver() override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_Dtor");

            if (m_serverThread.joinable()) {
                m_terminateServerThread = true;
                m_serverThread.join();
                m_serverThread = {};
            }
            StopPublisher();

            while (!m_swapchains.empty()) {
                Swapchain* swapchain = (Swapchain*)*m_swapchains.begin();
                TraceLoggingWriteTagged(local, "HostDriver_Dtor", TLPArg(swapchain, "DeleteSwapchain"));
                delete swapchain;
                m_swapchains.erase(m_swapchains.begin());
            }

            if (m_ipc.state) {
                // the flag is shared by every app of the session: an app that was told to leave (the desktop mirror, when a game starts) must not clear it
                // for the app that took over (that one wrote its own name into appExe)
                if (_wcsicmp(m_ipc.state->shim.appExe, shimlog::ExeName().c_str()) == 0) m_ipc.state->shim.shimAlive = 0;
                shimlog::General("INFO", "game exit: %llu frames; eyes mapped by their own poses in %llu submits (right eye newer %llu, angle mean %.3f max %.3f deg)",
                                 (unsigned long long)m_framesSubmitted, (unsigned long long)m_eyeMapSubmits, (unsigned long long)m_eyeMapRightRef,
                                 m_eyeMapSubmits ? m_eyeMapAngleSum / (double)m_eyeMapSubmits * 57.29578 : 0.0, m_eyeMapAngleMax * 57.29578);
            }
            airframexr_ipc::CloseIpc(m_ipc);

            TraceLoggingWriteStop(local, "HostDriver_Dtor");
        }

        void SetSubmissionDevice(ID3D11Device* device) override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_SetSubmissionDevice", TLPArg(device, "Device"));
            VrGuardCheck("session");

            if (!m_submissionDevice) {
                m_submissionDevice = device;
                m_submissionDevice->GetImmediateContext(m_submissionContext.ReleaseAndGetAddressOf());

                winrt::check_hresult(m_submissionDevice->CreateVertexShader(
                    k_ReprojectVS, sizeof(k_ReprojectVS), nullptr, m_reprojectVS.ReleaseAndGetAddressOf()));
                winrt::check_hresult(m_submissionDevice->CreatePixelShader(
                    k_ReprojectPS, sizeof(k_ReprojectPS), nullptr, m_reprojectPS.ReleaseAndGetAddressOf()));
                winrt::check_hresult(m_submissionDevice->CreateVertexShader(
                    k_LayerVS, sizeof(k_LayerVS), nullptr, m_layerVS.ReleaseAndGetAddressOf()));
                winrt::check_hresult(m_submissionDevice->CreatePixelShader(
                    k_LayerPS, sizeof(k_LayerPS), nullptr, m_layerPS.ReleaseAndGetAddressOf()));
                winrt::check_hresult(m_submissionDevice->CreatePixelShader(
                    k_LayerCubePS, sizeof(k_LayerCubePS), nullptr, m_layerCubePS.ReleaseAndGetAddressOf()));
                {
                    D3D11_BUFFER_DESC bd{};
                    bd.ByteWidth = ((sizeof(LayerConstants) + 15) / 16) * 16;
                    bd.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
                    bd.Usage = D3D11_USAGE_DYNAMIC;
                    bd.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
                    winrt::check_hresult(
                        m_submissionDevice->CreateBuffer(&bd, nullptr, m_layerConstantsBuffer.ReleaseAndGetAddressOf()));
                    // quads are visible from both sides: no culling
                    D3D11_RASTERIZER_DESC rd{};
                    rd.FillMode = D3D11_FILL_SOLID;
                    rd.CullMode = D3D11_CULL_NONE;
                    rd.DepthClipEnable = TRUE;
                    winrt::check_hresult(
                        m_submissionDevice->CreateRasterizerState(&rd, m_noCullState.ReleaseAndGetAddressOf()));
                    // H1 (the layer-rectangle path): the same state with the scissor test on, and the context's ClearView (a clear of a
                    // rectangle of the linear target). Either one missing: the path stays off (LayerRectPlan), nothing else changes.
                    rd.ScissorEnable = TRUE;
                    if (FAILED(m_submissionDevice->CreateRasterizerState(&rd, m_noCullScissorState.ReleaseAndGetAddressOf()))) {
                        m_noCullScissorState.Reset();
                    }
                    if (FAILED(m_submissionContext.As(&m_submissionContext1))) {
                        m_submissionContext1.Reset();
                    }
                }
                {
                    D3D11_BUFFER_DESC desc{};
                    desc.ByteWidth = ((sizeof(ConstantsBuffer) + 15) / 16) * 16;
                    desc.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
                    desc.Usage = D3D11_USAGE_DYNAMIC;
                    desc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;

                    winrt::check_hresult(
                        m_submissionDevice->CreateBuffer(&desc, nullptr, m_constantsBuffer.ReleaseAndGetAddressOf()));
                }
                {
                    D3D11_DEPTH_STENCIL_DESC desc{};
                    winrt::check_hresult(m_submissionDevice->CreateDepthStencilState(
                        &desc, m_noDepthTestState.ReleaseAndGetAddressOf()));
                }
                {
                    D3D11_BLEND_DESC desc{};
                    desc.RenderTarget[0].BlendEnable = TRUE;
                    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
                    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
                    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
                    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
                    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
                    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
                    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL;
                    winrt::check_hresult(
                        m_submissionDevice->CreateBlendState(&desc, m_blendState.ReleaseAndGetAddressOf()));
                }
                {
                    D3D11_SAMPLER_DESC desc{};
                    desc.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR;
                    desc.AddressU = D3D11_TEXTURE_ADDRESS_CLAMP;
                    desc.AddressV = D3D11_TEXTURE_ADDRESS_CLAMP;
                    desc.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
                    desc.MaxAnisotropy = 1;
                    desc.MinLOD = D3D11_MIP_LOD_BIAS_MIN;
                    desc.MaxLOD = D3D11_MIP_LOD_BIAS_MAX;
                    winrt::check_hresult(
                        m_submissionDevice->CreateSamplerState(&desc, m_linearSampler.ReleaseAndGetAddressOf()));
                }
            }

            CreateSbsRing();
            StartPublisher();

            if (!m_serverThread.joinable()) {
                m_terminateServerThread = false;
                m_serverThread = std::thread([&]() {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                    timeBeginPeriod(1);
                    const DWORD periodMs = (DWORD)(1000.f / m_displayRate);
                    LARGE_INTEGER lastTick{};
                    QueryPerformanceCounter(&lastTick);
                    while (!m_terminateServerThread) {
                        // The host paces the display: wait for its vsync event. If the host is absent or stalls,
                        // fall back to a local timer so the app never hangs.
                        DWORD r = WAIT_TIMEOUT;
                        if (m_ipc.state && m_ipc.vsync) {
                            r = WaitForSingleObject(m_ipc.vsync, periodMs * 2 + 5);
                        } else {
                            Sleep(periodMs);
                        }
                        LARGE_INTEGER now;
                        QueryPerformanceCounter(&now);
                        double tick = QpcToOvrTime(now);
                        if (r == WAIT_OBJECT_0 && m_ipc.state && m_ipc.state->host.nextVsyncTimeS > 0) {
                            tick = m_ipc.state->host.nextVsyncTimeS; // time of the host's latest vsync tick
                        }
                        if (m_ipc.state) {
                            m_ipc.state->shim.shimHeartbeat++;
                        }
                        (r == WAIT_OBJECT_0 ? m_vsyncFromHost : m_vsyncTimeouts)++;
                        std::unique_lock lock(m_frameMutex);
                        // ALVR's pacing clock schedules each tick; use its interval (the grid adapts to the client), not the nominal rate
                        double interval = 1.0 / m_displayRate;
                        if (r == WAIT_OBJECT_0 && m_ipc.state) {
                            const double hostInterval = m_ipc.state->host.vsyncIntervalS;
                            // follow ALVR's grid, but never let one odd tick (e.g. a very short remainder) distort the prediction
                            if (hostInterval > interval * 0.75 && hostInterval < interval * 1.25) {
                                interval = hostInterval;
                            }
                        }
                        m_vsyncInterval = interval;
                        if (!m_rsDisplayTimeOwned) { // else WaitForVsync's running start sets it from the grid
                            std::lock_guard dl(m_displayMutex);
                            m_nextFramePredictedDisplayTime = tick + interval + m_photonsTime;
                        }
                        m_latestTickS = tick;
                        // the host's tick event is a plain event: two ticks can coalesce into one wake. Count by tick time so the
                        // boundary grid (indexed by this counter) stays aligned with the host's ticks.
                        long long advance = 1;
                        if (r == WAIT_OBJECT_0 && m_prevHostTickS > 0) {
                            advance = std::max<long long>(1, (long long)std::llround((tick - m_prevHostTickS) / interval));
                        }
                        if (r == WAIT_OBJECT_0) {
                            m_prevHostTickS = tick;
                        } else {
                            m_prevHostTickS = 0;
                        }
                        m_lastSignaledVsync += advance;
                        m_frameVsync.notify_all();
                    }
                    timeEndPeriod(1);
                });
            }

            TraceLoggingWriteStop(local, "HostDriver_SetSubmissionDevice");
        }

        void* CreateSwapchain(const ovrTextureSwapChainDesc& ovrDesc) override {
            // Never let a C++ exception unwind through the OVR C API into the runtime (VDXR): report and return null.
            try {
                return CreateSwapchainImpl(ovrDesc);
            } catch (const winrt::hresult_error& e) {
                ShimLog("CreateSwapchain failed: type=%d format=%d %ux%u array=%d mips=%d samples=%d misc=0x%x bind=0x%x -> HRESULT 0x%08x",
                        (int)ovrDesc.Type, (int)ovrDesc.Format, ovrDesc.Width, ovrDesc.Height, ovrDesc.ArraySize, ovrDesc.MipLevels,
                        ovrDesc.SampleCount, (unsigned)ovrDesc.MiscFlags, (unsigned)ovrDesc.BindFlags, (unsigned)e.code().value);
                shimlog::General("ERROR", "swapchain creation failed (format %d, %ux%u, array %d, samples %d): HRESULT 0x%08x",
                                 (int)ovrDesc.Format, ovrDesc.Width, ovrDesc.Height, ovrDesc.ArraySize, ovrDesc.SampleCount, (unsigned)e.code().value);
            } catch (const std::exception& e) {
                ShimLog("CreateSwapchain failed: %s", e.what());
                shimlog::General("ERROR", "swapchain creation failed: %s", e.what());
            }
            return nullptr;
        }

        void* CreateSwapchainImpl(const ovrTextureSwapChainDesc& ovrDesc) {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local,
                                   "HostDriver_CreateSwapchain",
                                   TLArg(ToString(ovrDesc.Type), "Type"),
                                   TLArg(ToString(ovrDesc.Format), "Format"),
                                   TLArg(ovrDesc.ArraySize, "ArraySize"),
                                   TLArg(ovrDesc.Width, "Width"),
                                   TLArg(ovrDesc.Height, "Height"),
                                   TLArg(ovrDesc.MipLevels, "MipLevels"),
                                   TLArg(ovrDesc.SampleCount, "SampleCount"),
                                   TLArg(!!ovrDesc.StaticImage, "StaticImage"),
                                   TLArg(ovrDesc.MiscFlags, "MiscFlags"),
                                   TLArg(ovrDesc.BindFlags, "BindFlags"));

            Swapchain* swapchain = nullptr;

            const DXGI_FORMAT format = ToDxgiTextureFormat(ovrDesc.Format);
            const bool isDepthSwapchain = (ovrDesc.BindFlags & ovrTextureBind_DX_DepthStencil) || IsDepthFormat(format);

            D3D11_TEXTURE2D_DESC desc{};
            desc.Format = format;
            // Per OVR documentation, depth swapchains are always typeless.
            if ((ovrDesc.MiscFlags & ovrTextureMisc_DX_Typeless) || isDepthSwapchain) {
                desc.Format = GetTypelessFormat(desc.Format);
            }
            desc.Width = ovrDesc.Width;
            desc.Height = ovrDesc.Height;
            desc.SampleDesc.Count = ovrDesc.SampleCount;
            desc.MipLevels = ovrDesc.MipLevels;
            desc.ArraySize = ovrDesc.ArraySize;
            if (ovrDesc.Type == ovrTexture_Cube && (desc.ArraySize == 0 || desc.ArraySize % 6 != 0)) {
                desc.ArraySize = 6 * std::max<UINT>(1, desc.ArraySize); // one cube = 6 faces (VDXR asks for ArraySize 1)
            }
            desc.BindFlags |= D3D11_BIND_SHADER_RESOURCE;
            if (ovrDesc.BindFlags & ovrTextureBind_DX_RenderTarget) {
                desc.BindFlags |= D3D11_BIND_RENDER_TARGET;
            }
            if (ovrDesc.BindFlags & ovrTextureBind_DX_UnorderedAccess) {
                desc.BindFlags |= D3D11_BIND_UNORDERED_ACCESS;
            }
            if (ovrDesc.BindFlags & ovrTextureBind_DX_DepthStencil) {
                desc.BindFlags |= D3D11_BIND_DEPTH_STENCIL;
            }
            desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED;
            if (ovrDesc.Type == ovrTexture_Cube) {
                desc.MiscFlags |= D3D11_RESOURCE_MISC_TEXTURECUBE;
            }
            if (ovrDesc.MiscFlags & ovrTextureMisc_AllowGenerateMips) {
                desc.MiscFlags |= D3D11_RESOURCE_MISC_GENERATE_MIPS;
            }

            swapchain = new Swapchain;
            swapchain->desc = ovrDesc;

            for (size_t i = 0; i < (ovrDesc.StaticImage ? 1 : k_SwapchainLength); i++) {
                // Create the typeless, app swapchain images.
                winrt::check_hresult(m_submissionDevice->CreateTexture2D(
                    &desc, nullptr, swapchain->textures[i].ReleaseAndGetAddressOf()));

                if (!isDepthSwapchain) {
                    // RTV for mirror rendering (single-slice swapchains only: cube/array textures need array views)
                    if ((ovrDesc.BindFlags & ovrTextureBind_DX_RenderTarget) && ovrDesc.ArraySize == 1 && ovrDesc.Type != ovrTexture_Cube) {
                        D3D11_RENDER_TARGET_VIEW_DESC desc{};
                        desc.ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D;
                        desc.Format = format;
                        winrt::check_hresult(m_submissionDevice->CreateRenderTargetView(
                            swapchain->textures[i].Get(), &desc, swapchain->RTVs[i].ReleaseAndGetAddressOf()));
                    }
                    // SRV for compositing.
                    {
                        D3D11_SHADER_RESOURCE_VIEW_DESC desc{};
                        desc.Format = format;
                        if (ovrDesc.Type == ovrTexture_Cube) {
                            desc.ViewDimension = D3D11_SRV_DIMENSION_TEXTURECUBE;
                            desc.TextureCube.MipLevels = -1;
                        } else {
                            // An array view for every 2D image (one slice for a plain texture): D3D11 has no plain 2D view of a texture
                            // array, and VDXR hands single-pass stereo swapchains (OpenXR arraySize 2) to us as arrays. The compose
                            // shaders sample Texture2DArray at the layer's slice (ReprojectPS.hlsl, LayerPS.hlsl).
                            desc.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DARRAY;
                            desc.Texture2DArray.MostDetailedMip = 0;
                            desc.Texture2DArray.MipLevels = -1;
                            desc.Texture2DArray.FirstArraySlice = 0;
                            desc.Texture2DArray.ArraySize = std::max<UINT>(1, ovrDesc.ArraySize);
                        }
                        winrt::check_hresult(m_submissionDevice->CreateShaderResourceView(
                            swapchain->textures[i].Get(), &desc, swapchain->SRVs[i].ReleaseAndGetAddressOf()));
                    }
                }
            }
            {
                std::unique_lock lock(m_swapchainMutex);
                m_swapchains.insert(swapchain);
                m_swapchainGen.fetch_add(1, std::memory_order_relaxed);
            }

            TraceLoggingWriteStop(local, "HostDriver_CreateSwapchain", TLPArg(swapchain, "Swapchain"));

            return swapchain;
        }

        void DestroySwapchain(void* swapchain) override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_DestroySwapchain", TLPArg(swapchain, "Swapchain"));

            std::unique_lock lock(m_swapchainMutex);
            if (m_swapchains.erase(swapchain)) {
                Swapchain* swapchainObject = (Swapchain*)swapchain;
                delete swapchainObject;
                m_swapchainGen.fetch_add(1, std::memory_order_relaxed);
            }

            TraceLoggingWriteStop(local, "HostDriver_DestroySwapchain");
        }

        ovrTextureSwapChainDesc GetSwapchainDesc(void* swapchain) const override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_GetSwapchainDesc", TLPArg(swapchain, "Swapchain"));

            std::shared_lock lock(m_swapchainMutex);
            ovrTextureSwapChainDesc desc{};
            if (m_swapchains.count(swapchain)) {
                Swapchain* swapchainObject = (Swapchain*)swapchain;
                desc = swapchainObject->desc;
            }

            TraceLoggingWriteStop(local, "HostDriver_GetSwapchainDesc");

            return desc;
        }

        ID3D11Texture2D* GetSwapchainImage(void* swapchain, int index) const override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(
                local, "HostDriver_GetSwapchainImage", TLPArg(swapchain, "Swapchain"), TLArg(index, "Index"));

            ID3D11Texture2D* image = nullptr;

            std::shared_lock lock(m_swapchainMutex);
            if (m_swapchains.count(swapchain)) {
                Swapchain* swapchainObject = (Swapchain*)swapchain;
                if (index < (!swapchainObject->desc.StaticImage ? k_SwapchainLength : 1)) {
                    image = swapchainObject->textures[index].Get();
                }
            }

            TraceLoggingWriteStop(local, "HostDriver_GetSwapchainImage", TLPArg(image, "Image"));

            return image;
        }

        int GetSwapchainImageIndex(void* swapchain) const override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_GetSwapchainImageIndex", TLPArg(swapchain, "Swapchain"));

            int index = -1;
            std::shared_lock lock(m_swapchainMutex);
            if (m_swapchains.count(swapchain)) {
                Swapchain* swapchainObject = (Swapchain*)swapchain;
                index = swapchainObject->lastCommittedIndex == 0
                            ? (!swapchainObject->desc.StaticImage ? (k_SwapchainLength - 1) : 0)
                            : (swapchainObject->lastCommittedIndex - 1);
            }

            TraceLoggingWriteStop(local, "HostDriver_GetSwapchainImageIndex", TLArg(index, "Index"));

            return index;
        }

        bool CommitSwapchainImage(void* swapchain) const override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_CommitSwapchainImage", TLPArg(swapchain, "Swapchain"));

            bool success = false;

            std::shared_lock lock(m_swapchainMutex);
            if (m_swapchains.count(swapchain)) {
                Swapchain* swapchainObject = (Swapchain*)swapchain;
                swapchainObject->lastCommittedIndex++;
                if (swapchainObject->lastCommittedIndex >=
                    (!swapchainObject->desc.StaticImage ? k_SwapchainLength : 1)) {
                    swapchainObject->lastCommittedIndex = 0;
                }
                TraceLoggingWriteTagged(
                    local, "HostDriver_CommitSwapchainImage", TLArg(swapchainObject->lastCommittedIndex, "Index"));
                success = true;
            }

            TraceLoggingWriteStop(local, "HostDriver_CommitSwapchainImage", TLArg(success, "Success"));

            return success;
        }

        void SetMirrorTexture(void* swapchain) override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_SetMirrorTexture", TLPArg(swapchain, "Swapchain"));

            if (swapchain) {
                std::shared_lock lock(m_swapchainMutex);
                if (m_swapchains.count(swapchain)) {
                    Swapchain* swapchainObject = (Swapchain*)swapchain;
                    m_mirrorRTV = swapchainObject->RTVs[0];
                    m_mirrorWidth = swapchainObject->desc.Width;
                    m_mirrorHeight = swapchainObject->desc.Height;
                }
            } else {
                m_mirrorRTV.Reset();
            }

            TraceLoggingWriteStop(local, "HostDriver_SetMirrorTexture");
        }

        // Frame generation: the app is paced at 1 / appPeriodMul of the display rate (ipc.h HostToShim::appPeriodMul)
        long long AppPeriodMul() const {
            const uint32_t m = m_ipc.state ? *(volatile uint32_t*)&m_ipc.state->host.appPeriodMul : 0u;
            return m >= 2 ? (long long)std::min<uint32_t>(m, 4) : 1;
        }

        double GetPredictedDisplayTime(long long frameIndex) const override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_GetPredictedDisplayTime", TLArg(frameIndex, "Frame"));

            double predictedDisplayTime;
            std::lock_guard dl(m_displayMutex);
            // Base our prediction on the last successfully waited frame.
            if (frameIndex <= m_lastWaitedFrame) {
                predictedDisplayTime = m_nextFramePredictedDisplayTime;
            } else {
                const auto numFramesInTheFuture = frameIndex - m_lastWaitedFrame;
                predictedDisplayTime = m_nextFramePredictedDisplayTime + numFramesInTheFuture * m_vsyncInterval * AppPeriodMul();
            }

            TraceLoggingWriteStop(
                local, "HostDriver_GetPredictedDisplayTime", TLArg(predictedDisplayTime, "PredictedDisplayTime"));

            return predictedDisplayTime;
        }

        void WaitForVsync(long long frameIndex) override {
            if (m_ipc.state && m_ipc.state->host.configSeq != m_hostConfigSeq) {
                LoadHostConfig(false);
                ShimLog("host config changed: FoV/eye offsets reloaded");
            }
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_WaitForVsync", TLArg(frameIndex, "Frame"));

            std::unique_lock lock(m_frameMutex);
            // Wait when a future frame is being waited on, or when a frame was submitted since the last wait: VDXR's async
            // submission thread asks for the frame id it completed last, which can still be the previous id when the app
            // finished its frame quickly, and skipping that wait let apps run past the display rate (97-111 fps at 90 Hz in
            // the first headset test), rendering frames that were never shown and loading the GPU the encoder shares.
            const bool submittedSinceWait = m_submittedSinceWait.exchange(false);
            m_waitCalls++;
            if (frameIndex <= m_lastWaitedFrame) {
                m_waitRepeatedIndex++;
            }
            // Maximum OpenXR compatibility mode (ipc dropDuplicateFrames): an app that waits again for every repeat it submits (a VR mod: wait / begin /
            // end for the frame, then a second wait / begin / end that only resubmits it) waits right after a real submit for that second
            // time (probe of 2026-10-28: 0 ms after a real submit, 10-15 ms after a duplicate). Those waits pace nothing: each returns at once,
            // takes no boundary and no release, so the real frame's wait is the only one paced (one step per real frame, and the fps lock counts
            // real frames). Only with the fix on and a duplicate pattern confirmed (SubmitFrame: dupPerReal, 1 or 2 extra submits per real
            // frame); a real submit gives dupPerReal free waits, so an app that stops duplicating loses the free waits within a second.
            int budget = m_freeBudget.load(std::memory_order_relaxed);
            if (m_dupPerReal.load(std::memory_order_relaxed) > 0 && budget > 0 && m_ipc.state && *(volatile uint32_t*)&m_ipc.state->host.dropDuplicateFrames != 0 &&
                m_freeBudget.compare_exchange_strong(budget, budget - 1, std::memory_order_relaxed)) {
                m_freeWaits++;
                {
                    std::lock_guard dl(m_displayMutex);
                    m_nextFramePredictedDisplayTime += m_vsyncInterval; // later than the previous frame's time, earlier than the next real wait's
                    m_lastWaitedFrame = std::max(m_lastWaitedFrame, frameIndex);
                }
                {
                    std::lock_guard rq(m_releaseQueueMutex); // the repeat's submit takes one release token when it is published, so this wait gives one
                    m_releaseQueue.push_back(QpcSeconds());
                    while (m_releaseQueue.size() > 4) {
                        m_releaseQueue.pop_front();
                    }
                }
                TraceLoggingWriteStop(local, "HostDriver_WaitForVsync", TLArg(m_nextFramePredictedDisplayTime, "NextFramePredictedDisplayTime"));
                return;
            }
            if (frameIndex > m_lastWaitedFrame || submittedSinceWait) {
                using namespace std::chrono_literals;

                TraceLocalActivity(wait);
                TraceLoggingWriteStart(wait,
                                       "HostDriver_WaitForVsync_DirectModeComponent",
                                       TLArg(m_lastSignaledVsync, "LastSignaledVsync"));

                const float marginMs = m_ipc.state ? m_ipc.state->host.runningStartMs : 0.f;
                if (marginMs > 0.f && m_latestTickS > 0 && m_vsyncInterval > 0) {
                    // Running start (SteamVR's WaitGetPoses, Meta's Phase Sync): release the app so that its frame (release ->
                    // composed and GPU-complete, the envelope m_appTimeS) lands this margin before the host's next compositor
                    // boundary, one release per boundary. An app slower than a display period is released at once and free-runs:
                    // the host picks whatever frame is complete at each boundary and the headset repeats on the empty ones.
                    const double period = m_vsyncInterval;
                    const double lead = m_appTimeS.load() + marginMs * 0.001;
                    // frame generation (ipc appPeriodMul): one release every `step` boundaries, the host fills the boundaries in between
                    const long long step = AppPeriodMul();
                    if (m_lastTargetBoundary == 0) {
                        m_lastTargetBoundary = m_lastSignaledVsync;
                    }
                    // boundary j (counted in host ticks) is at m_latestTickS + (j - m_lastSignaledVsync) * period
                    auto boundaryTime = [&](long long j) {
                        return m_latestTickS + (double)(j - m_lastSignaledVsync) * period;
                    };
                    long long target = m_lastTargetBoundary + step;
                    double now = QpcSeconds();
                    while (boundaryTime(target) - lead < now - period * (double)step) {
                        target += step; // far behind (paused app, very long frame): skip boundaries more than a period in the past
                    }
                    const double plannedRelease = boundaryTime(target) - lead;
                    // Intake gate: the host reports frames a compositor boundary has passed over and still holds (intakeWaiting). That is a
                    // standing queue: the app runs a frame ahead of the stream and every frame waits a period more than it needs to. The
                    // queue cannot drain while the app keeps delivering one frame per period, so one release is skipped: the app renders
                    // one frame fewer, and when that gap reaches the host's intake (the lead later: release -> complete, often more than a
                    // period for a pipelined engine) the boundary takes the waiting frame and the queue is empty. The stream shows every
                    // rendered frame and no hole reaches the headset; the app spends one period less on a frame that only added latency.
                    // After a skip the gate stays quiet until the gap has arrived (lead / period + 2 boundaries), so it never skips twice
                    // for the same queue.
                    const bool gateOn = m_ipc.state->host.intakeGate != 0 && m_ipc.state->host.clientConnected != 0;
                    bool wasGated = false;
                    // the game fps lock (ipc appMinPeriodUs): the release never comes sooner than the lock's period after the last one
                    const double minPeriod = (double)(*(volatile uint32_t*)&m_ipc.state->host.appMinPeriodUs) * 1e-6;
                    const double capRelease = minPeriod > 0 ? m_lastReleaseS.load() + minPeriod : 0.0;
                    if (capRelease > 0) {
                        m_capHolds += capRelease > boundaryTime(target) - lead ? 1 : 0;
                    }
                    double spinLeft = kReleaseSpinMaxS;   // H5: this call's spin budget
                    for (;;) {
                        now = QpcSeconds();
                        const double releaseAt = std::max(boundaryTime(target) - lead, capRelease); // ticks arriving meanwhile refine the grid
                        if (releaseAt > now) {
                            // H5: the condition variable's timeout is millisecond-granular (it rounds up, then expires on a timer tick), so a
                            // wait for the whole remainder released the game up to 1-2 ms after releaseAt: its pose was that much older. Now
                            // the sleep stops kReleaseSleepMarginS short and the last stretch is a spin on the clock, like the host's
                            // sleep-then-spin waits. The spin is bounded by spinLeft over the whole call (a grid that keeps moving later cannot
                            // spin for longer: the old wait then takes the rest), and runs with m_frameMutex released, as the sleep does: the
                            // server thread keeps counting ticks, and the loop recomputes everything after it (`continue`), exactly as after a
                            // sleep. Invariant: the release is never earlier than releaseAt as computed at the top of the last iteration.
                            // OVRSHIM_PRECISE_RELEASE=0: the old wait.
                            const double remaining = releaseAt - now;
                            if (m_preciseRelease && spinLeft > 0.0 && remaining <= kReleaseSpinMaxS) {
                                lock.unlock();
                                const double until = std::min(releaseAt, now + spinLeft);
                                double t = now;
                                while (t < until) {
                                    _mm_pause();
                                    t = QpcSeconds();
                                }
                                spinLeft -= t - now;
                                lock.lock();
                                continue;
                            }
                            const double sleepS = (m_preciseRelease && spinLeft > 0.0) ? remaining - kReleaseSleepMarginS : remaining;
                            const auto waitFor = std::chrono::duration_cast<std::chrono::steady_clock::duration>(
                                std::chrono::duration<double>(std::min(sleepS, 0.1)));
                            m_frameVsync.wait_until(lock, std::chrono::steady_clock::now() + waitFor);
                            continue;
                        }
                        if (gateOn && !wasGated && *(volatile uint32_t*)&m_ipc.state->host.intakeWaiting > 0) {
                            if (target <= m_gateQuietUntil) {
                                m_gateSuppressed++;
                            } else {
                                m_gateHolds++;
                                wasGated = true;
                                // Hold the app until the host's next tick has passed: moving the target alone is not a skip when the
                                // app is late (60-70 % of releases on the Vision Pro), because the next target's release time is already
                                // in the past and the app would be let go at once (End of Abyss 2026-10-13 night: 87 "skips", queue still
                                // standing, 44 drains). One real period without a release is what empties the queue.
                                const long long tickAtHold = m_lastSignaledVsync;
                                const auto holdDeadline = std::chrono::steady_clock::now() +
                                    std::chrono::duration_cast<std::chrono::steady_clock::duration>(std::chrono::duration<double>(1.5 * period));
                                while (m_lastSignaledVsync <= tickAtHold && std::chrono::steady_clock::now() < holdDeadline) {
                                    m_frameVsync.wait_until(lock, std::min(holdDeadline, std::chrono::steady_clock::now() + std::chrono::milliseconds(2)));
                                }
                                now = QpcSeconds();
                                while (boundaryTime(target) - lead < now - 0.0005) {
                                    target += step;
                                }
                                m_gateQuietUntil = target + (long long)std::ceil(lead / period) + 2;
                                continue; // release for the first boundary still ahead
                            }
                        }
                        break;
                    }
                    m_lastTargetBoundary = target;
                    // The display time follows the grid boundary the app was released for, not whichever host tick happens to be the
                    // latest when it wakes: a release landing within a wake-up jitter of a tick otherwise got the previous
                    // boundary's time (duplicate timestamps, then a skip).
                    {
                        // base time and the frame it belongs to change together: VDXR asks GetPredictedDisplayTime from another thread
                        // and extrapolates by (frameIndex - m_lastWaitedFrame) periods
                        std::lock_guard dl(m_displayMutex);
                        // with frame generation the rendered frame is shown one period after its boundary (the interpolated one takes that boundary)
                        m_nextFramePredictedDisplayTime = boundaryTime(target) + m_photonsTime + (double)(step - 1) * period;
                        m_lastWaitedFrame = std::max(m_lastWaitedFrame, frameIndex);
                        m_rsDisplayTimeOwned = true;
                    }
                    if (!wasGated && capRelease <= plannedRelease && plannedRelease < now - 0.0005) {
                        m_releasesLate++;
                    }
                } else {
                    // no running start: release at the host's next display tick
                    m_rsDisplayTimeOwned = false;
                    const auto lastSignaledVsync = m_lastSignaledVsync;
                    if (!m_frameVsync.wait_for(lock, 100ms, [&]() { return m_lastSignaledVsync > lastSignaledVsync; })) {
                        m_waitTimeouts++;
                    }
                }
                m_releases++;
                m_waitWaited++;
                lock.unlock();
                {
                    // GPU throttle, like a real runtime (and SteamVR's WaitGetPoses): the app may start a new frame only when at
                    // most one of its submitted frames is still completing on the GPU. Without it a GPU-bound app runs several
                    // frames ahead, its frames then complete in bunches (two in one display period, then none) and the stream
                    // skips and repeats instead of showing one frame per period.
                    std::unique_lock plock(m_publishMutex);
                    if (!m_publishCv.wait_for(plock, 50ms, [&] { return m_publishQueue.size() <= 1; })) {
                        m_gpuThrottleTimeouts++;
                    }
                }
                lock.lock();
                m_lastReleaseS = QpcSeconds();
                {
                    // the release that starts the frame composed next (a pipelined engine submits frame N after frame N+1's release: the
                    // frame cost read m_lastReleaseS at compose and measured the wrong release, 2 ms "frames" at 1/3, 2026-10-16)
                    std::lock_guard rq(m_releaseQueueMutex);
                    m_releaseQueue.push_back(m_lastReleaseS.load());
                    while (m_releaseQueue.size() > 4) {
                        m_releaseQueue.pop_front();
                    }
                }
                m_lastWaitedFrame = std::max(m_lastWaitedFrame, frameIndex);

                TraceLoggingWriteStop(wait,
                                      "HostDriver_WaitForVsync_DirectModeComponent",
                                      TLArg(m_lastSignaledVsync, "LastSignaledVsync"));
            }

            TraceLoggingWriteStop(local,
                                  "HostDriver_WaitForVsync",
                                  TLArg(m_nextFramePredictedDisplayTime, "NextFramePredictedDisplayTime"));
        }

        static bool IsSrgb(DXGI_FORMAT f) {
            return f == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB || f == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB ||
                   f == DXGI_FORMAT_B8G8R8X8_UNORM_SRGB;
        }

        enum class TargetMode {
            DirectEncode, // UNORM target: sRGB-sourced content is encoded to sRGB values as it is drawn (single-layer fast path)
            Linear,       // FP16 linear target: all sources converted to linear, encoded by a final pass
            Plain         // mirror texture: values pass through unchanged
        };

        // Exponent for the final encoded value: the client decodes with pow(v, encoding gamma); the user's display gamma (> 1 =
        // brighter) is folded into the same pass.
        void UpdateOutputGamma() {
            float user = m_ipc.state ? m_ipc.state->host.userGamma : 1.f;
            if (!(user > 0.2f && user < 5.f)) {
                user = 1.f;
            }
            m_outputGamma = 1.f / (m_encodingGamma * user);
        }

        // The user's colour correction (AirFrameXR.exe sliders, read from the IPC block every frame), for the draw that writes the
        // encoded value only.
        void FillColor(bool final, float& brightness, float& contrast, float& saturation, float& sharpening, int& finalPass) const {
            brightness = contrast = saturation = sharpening = 0.f;
            finalPass = final ? 1 : 0;
            if (!final || !m_ipc.state) {
                return;
            }
            const auto& h = m_ipc.state->host;
            auto clampf = [](float v, float lo, float hi) { return v != v ? 0.f : (v < lo ? lo : (v > hi ? hi : v)); };
            brightness = clampf(h.colorBrightness, -0.5f, 0.5f);
            contrast = clampf(h.colorContrast, -0.5f, 0.5f);
            saturation = clampf(h.colorSaturation, -1.f, 1.f);
            sharpening = clampf(h.colorSharpening, 0.f, 2.f);
        }

        // Follows the host's debug switch: the verbose log goes to its debug session folder.
        void UpdateDebugDir() {
            if (!m_ipc.state) {
                return;
            }
            const auto& h = m_ipc.state->host;
            wchar_t dir[260];
            memcpy(dir, h.debugDir, sizeof(dir));
            dir[259] = 0;
            shimlog::SetDebugDir(h.debugOn ? std::wstring(dir) : std::wstring());
        }

        // The negotiated ALVR encoding gamma is applied where the final encoded value is written (the shared slot), nowhere else.
        float OutputGamma(TargetMode mode) const {
            return mode == TargetMode::DirectEncode ? m_outputGamma : 1.f;
        }

        static void SrgbFlags(TargetMode mode, bool sourceIsSrgb, int& encode, int& decode) {
            encode = (mode == TargetMode::DirectEncode && sourceIsSrgb) ? 1 : 0;
            decode = (mode == TargetMode::Linear && !sourceIsSrgb) ? 1 : 0;
        }

        static bool IsComposedLayerType(const ovrLayerHeader* h) {
            if (!h) {
                return false;
            }
            switch (h->Type) {
            case ovrLayerType_EyeFov:
            case ovrLayerType_EyeFovDepth:
            case ovrLayerType_Quad:
            case ovrLayerType_Cylinder:
            case ovrLayerType_Cube:
                return true;
            default:
                return false;
            }
        }

        void UploadLayerConstants(const LayerConstants& c) {
            D3D11_MAPPED_SUBRESOURCE mapped;
            winrt::check_hresult(
                m_submissionContext->Map(m_layerConstantsBuffer.Get(), 0, D3D11_MAP_WRITE_DISCARD, 0, &mapped));
            memcpy(mapped.pData, &c, sizeof(c));
            m_submissionContext->Unmap(m_layerConstantsBuffer.Get(), 0);
        }

        static D3D11_VIEWPORT EyeViewport(uint32_t eye, uint32_t width, uint32_t height) {
            D3D11_VIEWPORT viewport{};
            viewport.Width = width / 2.f;
            viewport.TopLeftX = eye * viewport.Width;
            viewport.Height = (float)height;
            viewport.MaxDepth = 1.f;
            return viewport;
        }

        // Output-eye NDC -> homogeneous source-eye NDC for the projection-layer pass (ReprojectVS/PS, which divide per pixel):
        // the FoV change and the rotation qRel = qSrc^-1 * qOut from the output orientation to the one the layer was rendered
        // with (identity in a normal game; arm 3 rotates an eye rendered with another head orientation to the frame's, m_eyeMap). Returned in the
        // cbuffer's memory layout (column-major float4x4 for mul(v, M)).
        static DirectX::XMFLOAT4X4 EyeHomography(const ovrFovPort& outFov, const ovrFovPort& srcFov, const OVR::Quatf& qRel) {
            // [x y 1] -> view direction in the output eye (OVR: -Z forward, +Y up, NDC y up)
            const double A[3][3] = {{(outFov.LeftTan + outFov.RightTan) / 2.0, 0, (outFov.RightTan - outFov.LeftTan) / 2.0},
                                    {0, (outFov.UpTan + outFov.DownTan) / 2.0, (outFov.UpTan - outFov.DownTan) / 2.0},
                                    {0, 0, -1}};
            double R[3][3];
            for (int c = 0; c < 3; c++) {
                const OVR::Vector3f r = qRel.Rotate(OVR::Vector3f(c == 0 ? 1.f : 0.f, c == 1 ? 1.f : 0.f, c == 2 ? 1.f : 0.f));
                R[0][c] = r.x;
                R[1][c] = r.y;
                R[2][c] = r.z;
            }
            // direction in the source eye -> (X, Y, Z) with source NDC = (X / Z, Y / Z), Z = -d.z
            const double sx = (srcFov.LeftTan + srcFov.RightTan) / 2.0, sy = (srcFov.UpTan + srcFov.DownTan) / 2.0;
            const double B[3][3] = {{1 / sx, 0, (srcFov.RightTan - srcFov.LeftTan) / 2.0 / sx},
                                    {0, 1 / sy, (srcFov.UpTan - srcFov.DownTan) / 2.0 / sy},
                                    {0, 0, -1}};
            double RA[3][3]{}, H[3][3]{};
            for (int i = 0; i < 3; i++) {
                for (int j = 0; j < 3; j++) {
                    for (int k = 0; k < 3; k++) {
                        RA[i][j] += R[i][k] * A[k][j];
                    }
                }
            }
            for (int i = 0; i < 3; i++) {
                for (int j = 0; j < 3; j++) {
                    for (int k = 0; k < 3; k++) {
                        H[i][j] += B[i][k] * RA[k][j];
                    }
                }
            }
            // HLSL reads the float4x4 column-major, so memory [j][i] is M(i, j) and mul(v, M)_j = sum_i v_i * mem[j][i] = sum_i H[j][i] v_i
            DirectX::XMFLOAT4X4 m{};
            for (int i = 0; i < 3; i++) {
                for (int j = 0; j < 3; j++) {
                    m.m[i][j] = (float)H[i][j];
                }
            }
            return m;
        }

        // Eye poses (in tracking space) that quad/cylinder/cube layers are drawn from: the pose the projection layer
        // was rendered with (so world-locked layers line up with the world), else the head pose the app last read.
        void LayerEyeViews(const std::vector<const ovrLayerHeader*>& layers, ovrPosef eyeView[ovrEye_Count]) const {
            for (const ovrLayerHeader* h : layers) {
                if (h && (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth)) {
                    const auto* l = (const ovrLayerEyeFov*)h;
                    eyeView[0] = l->RenderPose[0];
                    eyeView[1] = l->RenderPose[1];
                    if (m_eyeMap.on) {   // arm 3: world-locked layers line up with the eye as it is drawn
                        for (int e = 0; e < ovrEye_Count; e++) {
                            eyeView[e].Orientation = m_eyeMap.target[e];
                        }
                    }
                    return;
                }
            }
            ovrPosef head;
            {
                std::lock_guard lock(m_lastHeadMutex);
                head = m_lastHeadPose;
            }
            for (int e = 0; e < ovrEye_Count; e++) {
                eyeView[e] = OVR::Posef(head) * OVR::Posef(m_eyePose[e]);
            }
        }

        // model * view * projection of a quad / cylinder layer for one eye (row vectors: clip = local * M). One function for the draw
        // (ComposeLayers stores it transposed for the shader) and for the layer-rectangle path's bound (LayerPixelBound), so the two agree.
        DirectX::XMMATRIX LayerWorldViewProj(const ovrPosef& layerPose, bool headLocked, uint32_t eye, const ovrPosef eyeView[ovrEye_Count]) const {
            // head-locked layers are in head space: the eye sits at its offset from the head
            const auto view = LoadInvertedOvrPose(headLocked ? m_eyePose[eye] : eyeView[eye]);
            const auto proj = DirectX::XMMatrixTranspose(LoadOvrProjection(m_eyeFov[eye], 0.05f, 100.f));
            return LoadOvrPose(layerPose) * view * proj;
        }

        // The projection pass's homography for one eye of a projection layer: the FoV change only; arm 3 (m_eyeMap): also the rotation from
        // the eye's render orientation to the one it is drawn for. One function for the draw and for ProjectionCovers.
        DirectX::XMFLOAT4X4 ProjectionHomography(const ovrLayerEyeFov* eyeFov, uint32_t eye) const {
            const OVR::Quatf src = ((const void*)eyeFov == m_eyeMap.layer) ? m_eyeMap.src[eye] : OVR::Quatf(eyeFov->RenderPose[eye].Orientation);
            const OVR::Quatf qRel = m_eyeMap.on ? src.Inverted() * m_eyeMap.target[eye] : OVR::Quatf();
            return EyeHomography(m_eyeFov[eye], eyeFov->Fov[eye], qRel);
        }

        // ---- H1: the layer-rectangle path -------------------------------------------------------------------------------------------------
        // A frame with a projection layer and a HUD or menu (quad / cylinder layers) used to take two passes over the whole frame: every layer
        // into the linear FP16 target (blending in linear light), then the encode pass into the slot. Where only the projection layer lands,
        // that gives the same value as the one-pass path (see "the seam" below), so: the projection layer goes straight into the slot over
        // the whole frame (DirectEncode, as a single-layer frame), and the linear compose + encode run only inside one rectangle per eye
        // that bounds everything the other layers can touch (scissor). Pixels inside get exactly what the two-pass path gives, pixels
        // outside what the one-pass path gives. Lab switch, off by default: OVRSHIM_LAYER_RECT=1 turns it on.
        //
        // The path is taken only when all of this holds (LayerRectPlan; otherwise the two full passes, unchanged):
        //  - exactly one projection layer, drawn to both eyes, and 1 to kLayerRectMaxLayers quad / cylinder layers; no cube layer;
        //  - every quad / cylinder is bounded for every eye it is drawn to: all its vertices in front of the eye (or all behind: nothing
        //    is rasterized), LayerPixelBound;
        //  - per eye, the rectangle around those bounds is at most m_layerRectShare of the eye (above about half, one full pass plus two
        //    passes over the rectangle cost more than two full passes);
        //  - the seam conditions below.
        //
        // The seam: is the one-pass value D equal to the two-pass value T on a pixel no quad touches?
        //  - Covered by the projection layer, sharpening 0: D = gamma(CC(encode(S))) (ReprojectPS; an sRGB source S is encoded, a UNORM one is
        //    taken as encoded already), T = gamma(CC(encode(fp16(linear(S))))) (ReprojectPS into the linear target, then LayerPS). Same
        //    function, same footprint filter in the same shader; only the FP16 store differs (11 bits of mantissa: under 0.1 of a 10-bit
        //    code, a rounding flip on a few pixels, no structure). That difference already exists between a frame with a HUD and one without.
        //  - Sharpening above 0: NOT the same function. D sharpens the source (taps one source texel apart, in the source's own encoding),
        //    T sharpens the composed picture in the encode pass (taps one output pixel apart, in linear light). They agree only for an
        //    sRGB source at exactly 1:1. A rectangle would show a change of sharpness along its edge that no padding removes, so with
        //    sharpening on the path is not taken (the default is 0).
        //  - Not covered by the projection layer (outside the game's field of view: the shader discards, the clear colour stays): D = 0,
        //    T = gamma(CC(0)), which is 0 only with brightness 0 and contrast >= 0. Otherwise the rectangle must lie inside what the
        //    projection layer covers (ProjectionCovers), so no such pixel is in it.
        //  - The encode pass reads the linear target at the pixel's own centre; its bilinear tap can give a neighbour a weight of the order
        //    of 1e-4. The linear compose therefore covers one pixel more than the encode rectangle on every side (inside the eye's viewport),
        //    so a neighbour holds this frame's value, not an old frame's. (At the edge between the two eyes the neighbour is the other eye's
        //    first column, outside this eye's viewport: there the weight is all that is left, in one column, when the rectangle touches it.)
        //  - The linear target keeps old frames outside the rectangles: nothing reads it there.
        static constexpr int kLayerRectMaxLayers = 4;
        static constexpr int kLayerRectPadPx = 2;        // around the projected vertices (float rounding in the shader, rasterizer snapping)
        static constexpr double kLayerRectMinW = 0.01;   // clip w (metres in front of the eye) below which a vertex is not "in front"

        static bool RectEmpty(const D3D11_RECT& r) {
            return r.right <= r.left || r.bottom <= r.top;
        }

        enum class LayerBound { Empty, Rect, Unbounded };

        // The target pixels a quad / cylinder layer can touch in one eye's half of the frame: the box around its vertices, projected with
        // the draw's own matrix (LayerWorldViewProj) and vertex formulas (LayerVS.hlsl), padded and clamped to the eye's viewport.
        // Invariant: with every vertex at w >= kLayerRectMinW the projection is an ordinary perspective map over the whole surface, each
        // strip quad is flat, so what is rasterized (after the near and far clip, which only remove) lies inside the hull of the projected
        // vertices, inside their box. With every vertex at w <= 0 no point passes the clip (0 <= z <= w): nothing is rasterized. Anything
        // else (a surface that crosses the eye's plane, a NaN) is Unbounded.
        LayerBound LayerPixelBound(const ovrLayer_Union* layer, uint32_t eye, const ovrPosef eyeView[ovrEye_Count], uint32_t width, uint32_t height,
                                   D3D11_RECT& out) const {
            using namespace DirectX;
            const bool isCylinder = layer->Header.Type == ovrLayerType_Cylinder;
            const bool headLocked = (layer->Header.Flags & ovrLayerFlag_HeadLocked) != 0;
            const XMMATRIX m = LayerWorldViewProj(isCylinder ? layer->Cylinder.CylinderPoseCenter : layer->Quad.QuadPoseCenter, headLocked, eye, eyeView);
            const D3D11_VIEWPORT vp = EyeViewport(eye, width, height);
            double minX = 1e30, minY = 1e30, maxX = -1e30, maxY = -1e30;
            int front = 0, behind = 0, total = 0;
            auto vertex = [&](float x, float y, float z) {
                XMFLOAT4 c;
                XMStoreFloat4(&c, XMVector4Transform(XMVectorSet(x, y, z, 1.f), m));
                total++;
                if (c.w >= kLayerRectMinW) {
                    const double px = vp.TopLeftX + ((double)c.x / c.w + 1.0) * 0.5 * vp.Width;
                    const double py = vp.TopLeftY + (1.0 - (double)c.y / c.w) * 0.5 * vp.Height;
                    // a NaN or a position millions of pixels away fails this test and leaves the layer Unbounded (front < total)
                    if (std::abs(px) < 1e7 && std::abs(py) < 1e7) {
                        front++;
                        minX = std::min(minX, px);
                        maxX = std::max(maxX, px);
                        minY = std::min(minY, py);
                        maxY = std::max(maxY, py);
                    }
                } else if (c.w <= 0.f) {
                    behind++;
                }
            };
            if (isCylinder) {
                // LayerVS.hlsl LAYER_KIND_CYLINDER, with the constants ComposeLayers gives it
                const int segments = kCylinderSegments;
                const float radius = layer->Cylinder.CylinderRadius, angle = layer->Cylinder.CylinderAngle;
                const float aspect = layer->Cylinder.CylinderAspectRatio > 0.f ? layer->Cylinder.CylinderAspectRatio : 1.f;
                const float h = radius * angle / aspect;
                for (int i = 0; i <= segments; i++) {
                    const float theta = ((float)i / (float)segments - 0.5f) * angle;
                    const float x = radius * std::sin(theta), z = -radius * std::cos(theta);
                    vertex(x, 0.5f * h, z);
                    vertex(x, -0.5f * h, z);
                }
            } else {
                // LayerVS.hlsl LAYER_KIND_QUAD: the four corners
                const float hx = 0.5f * layer->Quad.QuadSize.x, hy = 0.5f * layer->Quad.QuadSize.y;
                vertex(-hx, hy, 0.f);
                vertex(hx, hy, 0.f);
                vertex(-hx, -hy, 0.f);
                vertex(hx, -hy, 0.f);
            }
            if (behind == total) {
                return LayerBound::Empty;
            }
            if (front != total) {
                return LayerBound::Unbounded;
            }
            const LONG vl = (LONG)std::lround(vp.TopLeftX), vr = (LONG)std::lround(vp.TopLeftX + vp.Width), vb = (LONG)height;
            out.left = std::max(vl, (LONG)std::floor(minX) - kLayerRectPadPx);
            out.right = std::min(vr, (LONG)std::ceil(maxX) + kLayerRectPadPx);
            out.top = std::max((LONG)0, (LONG)std::floor(minY) - kLayerRectPadPx);
            out.bottom = std::min(vb, (LONG)std::ceil(maxY) + kLayerRectPadPx);
            return RectEmpty(out) ? LayerBound::Empty : LayerBound::Rect;
        }

        // Does the projection layer cover every pixel of `rect` for this eye, i.e. does ReprojectPS discard none of them? The shader keeps a
        // pixel when the homography (ProjectionHomography, the draw's own) maps it to source NDC within [-1, 1]. Invariant: with the
        // homogeneous Z positive at the rectangle's four corner pixels the map is projective on the whole rectangle and sends it to a
        // convex quadrilateral, so the four corners inside the (convex) square put every pixel inside; the 1e-4 margin is far above the
        // shader's float interpolation error and below one pixel (2 / width), so a full-view layer still passes at the frame's edge.
        bool ProjectionCovers(const ovrLayerEyeFov* proj, uint32_t eye, const D3D11_RECT& rect, uint32_t width, uint32_t height) const {
            const DirectX::XMFLOAT4X4 hm = ProjectionHomography(proj, eye);
            const D3D11_VIEWPORT vp = EyeViewport(eye, width, height);
            for (int corner = 0; corner < 4; corner++) {
                const double px = ((corner & 1) ? rect.right - 1 : rect.left) + 0.5, py = ((corner & 2) ? rect.bottom - 1 : rect.top) + 0.5;
                const double x = (px - vp.TopLeftX) / vp.Width * 2.0 - 1.0, y = 1.0 - (py - vp.TopLeftY) / vp.Height * 2.0;
                // ReprojectVS: mul(float4(x, y, 1, 0), M) = (sum_i m[j][i] v_i)_j, see EyeHomography
                const double X = hm.m[0][0] * x + hm.m[0][1] * y + hm.m[0][2];
                const double Y = hm.m[1][0] * x + hm.m[1][1] * y + hm.m[1][2];
                const double Z = hm.m[2][0] * x + hm.m[2][1] * y + hm.m[2][2];
                if (!(Z > 1e-6 && std::abs(X) <= (1.0 - 1e-4) * Z && std::abs(Y) <= (1.0 - 1e-4) * Z)) {
                    return false;
                }
            }
            return true;
        }

        // Decides the layer-rectangle path for a frame (conditions and reasons above). True: encodeRect[eye] is where the encode pass writes
        // the slot, composeRect[eye] (one pixel more) where the linear compose draws; an empty rectangle means that eye needs neither.
        bool LayerRectPlan(const std::vector<const ovrLayerHeader*>& layers, uint32_t width, uint32_t height, D3D11_RECT encodeRect[ovrEye_Count],
                           D3D11_RECT composeRect[ovrEye_Count]) const {
            if (!m_layerRect || !m_submissionContext1 || !m_noCullScissorState) {
                return false;
            }
            float brightness, contrast, saturation, sharpening;
            int finalPass;
            FillColor(true, brightness, contrast, saturation, sharpening, finalPass);
            if (sharpening > 0.f) {
                return false;
            }
            const bool blackStaysBlack = brightness == 0.f && contrast >= 0.f;
            const ovrLayerEyeFov* proj = nullptr;
            const ovrLayer_Union* flat[kLayerRectMaxLayers];
            int flatCount = 0;
            for (const ovrLayerHeader* h : layers) {
                if (!h) {
                    continue;
                }
                if (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth) {
                    if (proj) {
                        return false;   // two projection layers blend with each other everywhere
                    }
                    proj = (const ovrLayerEyeFov*)h;
                } else if (h->Type == ovrLayerType_Quad || h->Type == ovrLayerType_Cylinder) {
                    if (flatCount == kLayerRectMaxLayers) {
                        return false;
                    }
                    flat[flatCount++] = (const ovrLayer_Union*)h;
                } else if (h->Type == ovrLayerType_Cube) {
                    return false;       // a cube covers the whole view
                }
                // other types are not composed (ComposeLayers skips them)
            }
            if (!proj || flatCount == 0 || (proj->Header.Flags & (kLayerFlagDisableLeft | kLayerFlagDisableRight)) != 0) {
                return false;
            }
            ovrPosef eyeView[ovrEye_Count];
            LayerEyeViews(layers, eyeView);
            for (uint32_t eye = 0; eye < ovrEye_Count; eye++) {
                D3D11_RECT u{};   // empty
                for (int k = 0; k < flatCount; k++) {
                    const unsigned flags = flat[k]->Header.Flags;
                    if ((eye == 0 && (flags & kLayerFlagDisableLeft)) || (eye == 1 && (flags & kLayerFlagDisableRight))) {
                        continue;   // not drawn to this eye
                    }
                    D3D11_RECT r{};
                    const LayerBound b = LayerPixelBound(flat[k], eye, eyeView, width, height, r);
                    if (b == LayerBound::Unbounded) {
                        return false;
                    }
                    if (b == LayerBound::Rect) {
                        u = RectEmpty(u) ? r : D3D11_RECT{std::min(u.left, r.left), std::min(u.top, r.top), std::max(u.right, r.right), std::max(u.bottom, r.bottom)};
                    }
                }
                encodeRect[eye] = u;
                composeRect[eye] = u;
                if (RectEmpty(u)) {
                    continue;
                }
                const D3D11_VIEWPORT vp = EyeViewport(eye, width, height);
                if ((double)(u.right - u.left) * (double)(u.bottom - u.top) > (double)m_layerRectShare * vp.Width * vp.Height) {
                    return false;
                }
                if (!blackStaysBlack && !ProjectionCovers(proj, eye, u, width, height)) {
                    return false;
                }
                const LONG vl = (LONG)std::lround(vp.TopLeftX), vr = (LONG)std::lround(vp.TopLeftX + vp.Width);
                composeRect[eye] = {std::max(vl, u.left - 1), std::max((LONG)0, u.top - 1), std::min(vr, u.right + 1), std::min((LONG)height, u.bottom + 1)};
            }
            return true;
        }

        // What a ComposeLayers call draws: everything over the whole target (no scope), or, for the layer-rectangle path, the projection layers
        // only, or everything inside one scissor rectangle per eye.
        struct ComposeScope {
            bool projectionOnly{false};
            const D3D11_RECT* eyeRect{nullptr};   // [ovrEye_Count], target pixels: only these are cleared and drawn; an empty one skips the eye
        };

        // Draws all supported layers into `rtv` (left eye in the left half, right eye in the right half), in submission order.
        bool ComposeLayers(const std::vector<const ovrLayerHeader*>& layers,
                           ID3D11RenderTargetView* rtv,
                           uint32_t width,
                           uint32_t height,
                           TargetMode mode,
                           const ComposeScope* scope = nullptr) {
            const float clearColor[] = {0.f, 0.f, 0.f, 1.f};
            const D3D11_RECT* eyeRect = scope ? scope->eyeRect : nullptr;
            const bool projectionOnly = scope && scope->projectionOnly;
            if (eyeRect) {
                // the rectangles only: the rest of the target is neither written nor read in this frame
                D3D11_RECT rects[ovrEye_Count];
                UINT n = 0;
                for (int e = 0; e < ovrEye_Count; e++) {
                    if (!RectEmpty(eyeRect[e])) {
                        rects[n++] = eyeRect[e];
                    }
                }
                if (n) {
                    m_submissionContext1->ClearView(rtv, clearColor, rects, n);
                }
            } else {
                m_submissionContext->ClearRenderTargetView(rtv, clearColor);
            }

            m_submissionContext->OMSetRenderTargets(1, &rtv, nullptr);
            m_submissionContext->RSSetState(eyeRect ? m_noCullScissorState.Get() : m_noCullState.Get());
            m_submissionContext->PSSetSamplers(0, 1, m_linearSampler.GetAddressOf());
            m_submissionContext->OMSetDepthStencilState(m_noDepthTestState.Get(), 0xff);
            m_submissionContext->OMSetBlendState(m_blendState.Get(), nullptr, 0xffffffff);
            // viewport (and scissor) of one eye; false: the scope leaves this eye out
            auto beginEye = [&](uint32_t eye) {
                if (eyeRect) {
                    if (RectEmpty(eyeRect[eye])) {
                        return false;
                    }
                    m_submissionContext->RSSetScissorRects(1, &eyeRect[eye]);
                }
                const D3D11_VIEWPORT viewport = EyeViewport(eye, width, height);
                m_submissionContext->RSSetViewports(1, &viewport);
                return true;
            };

            ovrPosef eyeView[ovrEye_Count];
            LayerEyeViews(layers, eyeView);

            bool ok = true;
            {
                std::shared_lock lock(m_swapchainMutex);

                for (const ovrLayerHeader* layerHeader : layers) {
                    const ovrLayer_Union* layer = (ovrLayer_Union*)layerHeader;

                    // Per OVR documentation, this is legal and equivalent to ovrLayerType_Disabled.
                    if (!layer) {
                        continue;
                    }
                    const unsigned flags = layer->Header.Flags;
                    const bool skipLeft = (flags & kLayerFlagDisableLeft) != 0;
                    const bool skipRight = (flags & kLayerFlagDisableRight) != 0;

                    if (layer->Header.Type == ovrLayerType_EyeFov || layer->Header.Type == ovrLayerType_EyeFovDepth) {
                        const auto eyeFov = &layer->EyeFov;

                        m_submissionContext->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        m_submissionContext->VSSetShader(m_reprojectVS.Get(), nullptr, 0);
                        m_submissionContext->PSSetShader(m_reprojectPS.Get(), nullptr, 0);
                        m_submissionContext->VSSetConstantBuffers(0, 1, m_constantsBuffer.GetAddressOf());
                        m_submissionContext->PSSetConstantBuffers(0, 1, m_constantsBuffer.GetAddressOf());

                        ConstantsBuffer constants{};
                        constants.flipY = flags & ovrLayerFlag_TextureOriginAtBottomLeft;
                        for (uint32_t eye = 0; eye < ovrEye_Count; eye++) {
                            if ((eye == 0 && skipLeft) || (eye == 1 && skipRight)) {
                                continue;
                            }
                            constants.reprojectionMatrix = ProjectionHomography(eyeFov, eye);

                            // OVR allows specifying null texture for the right eye.
                            const auto swapchain = eye == 0 || !eyeFov->ColorTexture[eye] ? eyeFov->ColorTexture[0]
                                                                                          : eyeFov->ColorTexture[eye];
                            if (!m_swapchains.count(swapchain)) {
                                ok = false;
                                continue;
                            }
                            Swapchain* swapchainObject = (Swapchain*)swapchain;
                            SrgbFlags(mode, IsSrgb(ToDxgiTextureFormat(swapchainObject->desc.Format)),
                                      constants.encodeSrgb, constants.decodeSrgb);
                            constants.outputGamma = OutputGamma(mode);
                            FillColor(mode == TargetMode::DirectEncode, constants.brightness, constants.contrast, constants.saturation,
                                      constants.sharpening, constants.finalPass);

                            constants.slice = (int)LayerSlice(flags, (int)eye, swapchainObject->desc);
                            constants.imageRectNormalized.offset = {
                                (float)eyeFov->Viewport[eye].Pos.x / swapchainObject->desc.Width,
                                (float)eyeFov->Viewport[eye].Pos.y / swapchainObject->desc.Height};
                            constants.imageRectNormalized.extent = {
                                (float)eyeFov->Viewport[eye].Size.w / swapchainObject->desc.Width,
                                (float)eyeFov->Viewport[eye].Size.h / swapchainObject->desc.Height};

                            D3D11_MAPPED_SUBRESOURCE mappedResources;
                            winrt::check_hresult(m_submissionContext->Map(
                                m_constantsBuffer.Get(), 0, D3D11_MAP_WRITE_DISCARD, 0, &mappedResources));
                            memcpy(mappedResources.pData, &constants, sizeof(constants));
                            m_submissionContext->Unmap(m_constantsBuffer.Get(), 0);

                            if (!beginEye(eye)) {
                                continue;
                            }
                            m_submissionContext->PSSetShaderResources(
                                0, 1, swapchainObject->SRVs[swapchainObject->ComposeIndex()].GetAddressOf());
                            m_submissionContext->Draw(3, 0);
                        }
                    } else if (projectionOnly) {
                        // the layer-rectangle path's first pass: the other layers are drawn by its second, inside the rectangles
                    } else if (layer->Header.Type == ovrLayerType_Quad || layer->Header.Type == ovrLayerType_Cylinder) {
                        // Quad and cylinder share ColorTexture / Viewport / pose at the same offsets (checked by VDXR too).
                        const bool isCylinder = layer->Header.Type == ovrLayerType_Cylinder;
                        const auto& q = layer->Quad;
                        if (!m_swapchains.count(q.ColorTexture)) {
                            ok = false;
                            continue;
                        }
                        Swapchain* sc = (Swapchain*)q.ColorTexture;
                        const bool headLocked = (flags & ovrLayerFlag_HeadLocked) != 0;
                        const ovrPosef layerPose = isCylinder ? layer->Cylinder.CylinderPoseCenter : q.QuadPoseCenter;

                        LayerConstants c{};
                        c.kind = isCylinder ? LAYER_KIND_CYLINDER : LAYER_KIND_QUAD;
                        c.flipY = (flags & ovrLayerFlag_TextureOriginAtBottomLeft) ? 1 : 0;
                        c.segments = kCylinderSegments;
                        SrgbFlags(mode, IsSrgb(ToDxgiTextureFormat(sc->desc.Format)), c.encodeSrgb, c.decodeSrgb);
                        c.outputGamma = OutputGamma(mode);
                        FillColor(mode == TargetMode::DirectEncode, c.brightness, c.contrast, c.saturation, c.sharpening, c.finalPass);
                        c.slice = (int)LayerSlice(flags, 0, sc->desc);
                        c.uvOffset = {(float)q.Viewport.Pos.x / sc->desc.Width, (float)q.Viewport.Pos.y / sc->desc.Height};
                        c.uvExtent = {(float)q.Viewport.Size.w / sc->desc.Width, (float)q.Viewport.Size.h / sc->desc.Height};
                        if (isCylinder) {
                            c.radius = layer->Cylinder.CylinderRadius;
                            c.angle = layer->Cylinder.CylinderAngle;
                            c.aspect = layer->Cylinder.CylinderAspectRatio > 0.f ? layer->Cylinder.CylinderAspectRatio : 1.f;
                        } else {
                            c.size = {q.QuadSize.x, q.QuadSize.y};
                        }

                        m_submissionContext->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                        m_submissionContext->VSSetShader(m_layerVS.Get(), nullptr, 0);
                        m_submissionContext->PSSetShader(m_layerPS.Get(), nullptr, 0);
                        m_submissionContext->VSSetConstantBuffers(0, 1, m_layerConstantsBuffer.GetAddressOf());
                        m_submissionContext->PSSetConstantBuffers(0, 1, m_layerConstantsBuffer.GetAddressOf());
                        m_submissionContext->PSSetShaderResources(0, 1, sc->SRVs[sc->ComposeIndex()].GetAddressOf());

                        for (uint32_t eye = 0; eye < ovrEye_Count; eye++) {
                            if ((eye == 0 && skipLeft) || (eye == 1 && skipRight)) {
                                continue;
                            }
                            if (!beginEye(eye)) {
                                continue;
                            }
                            DirectX::XMStoreFloat4x4(&c.worldViewProj,
                                                     DirectX::XMMatrixTranspose(LayerWorldViewProj(layerPose, headLocked, eye, eyeView)));
                            UploadLayerConstants(c);
                            m_submissionContext->Draw(isCylinder ? 2 * (c.segments + 1) : 4, 0);
                        }
                    } else if (layer->Header.Type == ovrLayerType_Cube) {
                        const auto& cube = layer->Cube;
                        if (!m_swapchains.count(cube.CubeMapTexture)) {
                            ok = false;
                            continue;
                        }
                        Swapchain* sc = (Swapchain*)cube.CubeMapTexture;
                        const bool headLocked = (flags & ovrLayerFlag_HeadLocked) != 0;

                        LayerConstants c{};
                        c.kind = LAYER_KIND_CUBE;
                        SrgbFlags(mode, IsSrgb(ToDxgiTextureFormat(sc->desc.Format)), c.encodeSrgb, c.decodeSrgb);
                        c.outputGamma = OutputGamma(mode);
                        FillColor(mode == TargetMode::DirectEncode, c.brightness, c.contrast, c.saturation, c.sharpening, c.finalPass);

                        m_submissionContext->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        m_submissionContext->VSSetShader(m_layerVS.Get(), nullptr, 0);
                        m_submissionContext->PSSetShader(m_layerCubePS.Get(), nullptr, 0);
                        m_submissionContext->VSSetConstantBuffers(0, 1, m_layerConstantsBuffer.GetAddressOf());
                        m_submissionContext->PSSetConstantBuffers(0, 1, m_layerConstantsBuffer.GetAddressOf());
                        m_submissionContext->PSSetShaderResources(0, 1, sc->SRVs[sc->ComposeIndex()].GetAddressOf());

                        for (uint32_t eye = 0; eye < ovrEye_Count; eye++) {
                            if ((eye == 0 && skipLeft) || (eye == 1 && skipRight)) {
                                continue;
                            }
                            using namespace DirectX;
                            const ovrPosef& vp = headLocked ? m_eyePose[eye] : eyeView[eye];
                            const XMMATRIX proj = XMMatrixTranspose(LoadOvrProjection(m_eyeFov[eye], 0.05f, 100.f));
                            // view direction -> world (eye orientation) -> cube space (inverse cube orientation), then the
                            // handedness flip: the OVR cube map is left-handed (looking down -Z the +X face is on the left).
                            const XMVECTOR qEye = XMLoadFloat4((const XMFLOAT4*)&vp.Orientation);
                            const XMVECTOR qCube = XMLoadFloat4((const XMFLOAT4*)&cube.Orientation);
                            const XMMATRIX toCube = XMMatrixRotationQuaternion(qEye) *
                                                    XMMatrixRotationQuaternion(XMQuaternionConjugate(qCube)) *
                                                    XMMatrixScaling(-1.f, 1.f, 1.f);
                            XMStoreFloat4x4(&c.invProj, XMMatrixTranspose(XMMatrixInverse(nullptr, proj)));
                            XMStoreFloat4x4(&c.viewToCube, XMMatrixTranspose(toCube));
                            UploadLayerConstants(c);
                            if (!beginEye(eye)) {
                                continue;
                            }
                            m_submissionContext->Draw(3, 0);
                        }
                    }
                    // Disabled / unsupported layer types are skipped.
                }
            }

            ID3D11RenderTargetView* nullRTV[] = {nullptr};
            m_submissionContext->OMSetRenderTargets(1, nullRTV, nullptr);
            ID3D11ShaderResourceView* nullSRV[] = {nullptr};
            m_submissionContext->PSSetShaderResources(0, 1, nullSRV);
            if (eyeRect) {
                m_submissionContext->RSSetState(m_noCullState.Get());   // leave the context without the scissor test, as every other call does
            }
            return ok;
        }

        // Linear FP16 frame -> sRGB-encoded UNORM slot: both eyes at once, or (the layer-rectangle path) one scissor rectangle per eye.
        void EncodeLinearToSlot(ID3D11RenderTargetView* rtv, uint32_t width, uint32_t height, const D3D11_RECT* eyeRect = nullptr) {
            LayerConstants c{};
            c.kind = LAYER_KIND_FULLSCREEN;
            c.uvOffset = {0.f, 0.f};
            c.uvExtent = {1.f, 1.f};
            c.encodeSrgb = 1;
            c.outputGamma = m_outputGamma;
            FillColor(true, c.brightness, c.contrast, c.saturation, c.sharpening, c.finalPass);
            UploadLayerConstants(c);
            m_submissionContext->OMSetRenderTargets(1, &rtv, nullptr);
            m_submissionContext->RSSetState(eyeRect ? m_noCullScissorState.Get() : m_noCullState.Get());
            m_submissionContext->OMSetBlendState(nullptr, nullptr, 0xffffffff); // overwrite
            D3D11_VIEWPORT viewport{};
            viewport.Width = (float)width;
            viewport.Height = (float)height;
            viewport.MaxDepth = 1.f;
            m_submissionContext->RSSetViewports(1, &viewport);
            m_submissionContext->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            m_submissionContext->VSSetShader(m_layerVS.Get(), nullptr, 0);
            m_submissionContext->PSSetShader(m_layerPS.Get(), nullptr, 0);
            m_submissionContext->VSSetConstantBuffers(0, 1, m_layerConstantsBuffer.GetAddressOf());
            m_submissionContext->PSSetConstantBuffers(0, 1, m_layerConstantsBuffer.GetAddressOf());
            m_submissionContext->PSSetSamplers(0, 1, m_linearSampler.GetAddressOf());
            m_submissionContext->PSSetShaderResources(0, 1, m_linearSRV.GetAddressOf());
            if (eyeRect) {
                // the same full-frame triangle and viewport (so a pixel reads the linear target at its own place), cut by the scissor
                for (int e = 0; e < ovrEye_Count; e++) {
                    if (!RectEmpty(eyeRect[e])) {
                        m_submissionContext->RSSetScissorRects(1, &eyeRect[e]);
                        m_submissionContext->Draw(3, 0);
                    }
                }
                m_submissionContext->RSSetState(m_noCullState.Get());
            } else {
                m_submissionContext->Draw(3, 0);
            }
            ID3D11RenderTargetView* nullRTV[] = {nullptr};
            m_submissionContext->OMSetRenderTargets(1, nullRTV, nullptr);
            ID3D11ShaderResourceView* nullSRV[] = {nullptr};
            m_submissionContext->PSSetShaderResources(0, 1, nullSRV);
        }

        bool SubmitFrame(const std::vector<const ovrLayerHeader*>& layers) override {
            TraceLocalActivity(local);
            TraceLoggingWriteStart(local, "HostDriver_SubmitFrame");
#ifdef AIRFRAMEXR_TELEMETRY
            const double tSubmitStart = QpcSeconds();   // the frame trace's t_submit
#endif
            m_submittedSinceWait = true;
            if (m_ipc.state) {
                UpdateOutputGamma(); // the user's gamma can change live
                if (m_framesSubmitted % 90 == 0) {
                    UpdateDebugDir();
                }
            }
            LogLayersIfChanged(layers);

            // Maximum OpenXR compatibility mode (ipc dropDuplicateFrames, docs/EXPERIMENTAL_SWITCHES.md; off by default: OpenXR's letter, every
            // wait paced). A submit that released no new image (the runtime's per-frame facts, arm >= 2) repeats the previous picture: an app that
            // resubmits its last picture for the next display slot (a VR mod that submits from the game's Present). On: once that PATTERN is
            // confirmed (windows of 40 submits, two in a row to start, one to stop: 1 or 2 repeats per real picture, i.e. 40-70 % of the submits),
            // the waits that follow a real picture return at once (free waits, WaitForVsync), so the app is paced once per picture. OpenXR says
            // the runtime "should block" every xrWaitFrame, hence a switch. Nothing is dropped (since 2026-11-24): every submit is composed and
            // published, a repeat leaving with its own picture's timestamp (arm 2). Off: nothing here acts; with debug logging it only counts.
            // Frame-identity lab arm (ipc labIdentity, docs/PLAN_UNIVERSAL_OPENXR.md Phase B): the runtime's facts since the previous submit
            // (taken in every arm so none pile up; arm 0 decides nothing with them).
            const uint32_t idArmRaw = m_ipc.state ? *(volatile uint32_t*)&m_ipc.state->host.labIdentity : 0u;
            const uint32_t idArm = idArmRaw > 3u ? 3u : idArmRaw;
            const vdxrinfo::Facts facts = vdxrinfo::TakeFacts();
            if (!m_vrGuardSubmitChecked) {
                m_vrGuardSubmitChecked = true;
                VrGuardCheck("first frame");
            }
            const bool haveFacts = facts.count > 0;
            const bool nothingReleased = haveFacts && facts.released == 0.0;
            m_idSubmits++;
            m_idNoFacts += haveFacts ? 0 : 1;
            m_idMultiFacts += facts.count > 1 ? 1 : 0;
            if (m_ipc.state) {
                const bool dropOn = *(volatile uint32_t*)&m_ipc.state->host.dropDuplicateFrames != 0;
                if (dropOn || shimlog::DebugActive() || idArm > 0) {
                    const ovrLayerEyeFov* proj = nullptr;
                    for (const ovrLayerHeader* h : layers) {
                        if (h && (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth)) {
                            proj = (const ovrLayerEyeFov*)h;
                            break;
                        }
                    }
                    if (!proj) {
                        m_dupPoseValid = false;
                        m_freeBudget.store(0, std::memory_order_relaxed);
                    } else {
                        const bool samePose = m_dupPoseValid && memcmp(proj->RenderPose, m_dupLastPose, sizeof(m_dupLastPose)) == 0;
                        if (samePose && haveFacts && !nothingReleased) {
                            m_idSamePoseReleased++;   // a new picture under the previous poses (OFXR, a quad redrawn): arm 0 calls it a duplicate
                        }
                        if (m_dupPoseValid && !samePose && nothingReleased) {
                            m_idStalePose++;          // the last picture under new poses
                        }
                        // the repeat decision: arm 0 = poses only (1.5, for the lab's A/B); arm 1 = same poses and nothing released; arms 2-3 = nothing
                        // released, whatever the poses. Without the runtime's facts (stock VDXR, a libOVR game) arms 1-3 call no submit a repeat: no
                        // evidence, no compatibility behaviour (Decision B).
                        const bool same = idArm == 0 ? samePose : !haveFacts ? false : idArm == 1 ? (samePose && nothingReleased) : nothingReleased;
                        memcpy(m_dupLastPose, proj->RenderPose, sizeof(m_dupLastPose));
                        m_dupPoseValid = true;
                        if (same) {
                            m_dupSeen++;
                        } else {
                            m_freeBudget.store(m_dupPerReal.load(std::memory_order_relaxed), std::memory_order_relaxed);   // the waits that follow a real frame
                        }
                        m_dupWinTotal++;
                        m_dupWinSeen += same ? 1 : 0;
                        if (m_dupWinTotal >= 40) {
                            const uint32_t reals = m_dupWinTotal - m_dupWinSeen;
                            const int n = reals ? (int)std::lround((double)m_dupWinSeen / (double)reals) : 0;
                            const double ratio = (double)m_dupWinSeen / (double)m_dupWinTotal;
                            const bool pattern = n >= 1 && n <= 2 && ratio >= 0.4 && ratio <= 0.7;
                            if (!pattern) {
                                m_dupPerReal.store(0, std::memory_order_relaxed);
                                m_freeBudget.store(0, std::memory_order_relaxed);
                                m_dupPatternWindows = 0;
                            } else if (++m_dupPatternWindows >= 2) {
                                m_dupPerReal.store(n, std::memory_order_relaxed);
                            }
                            m_dupWinTotal = m_dupWinSeen = 0;
                        }
                    }
                }
            }

            // The timestamp the frame leaves with: the tracking sample the app rendered with. When it is not newer than the previous
            // frame's the headset skips the frame (5-10 % of the Vision Pro's frames in heavy games, 2026-10-13). Re-stamping with
            // the next sample fixes that on the Quest but trembles on the Vision Pro: parked in branch exp/restamp-2026-10-13 until
            // the visionOS client handles it.
            // Arm 2: a submit that released nothing shows the previous frame's picture, so it leaves with that frame's timestamp (a true
            // repeat, which the headset shows as one: 1.3.10 strobe test), whatever poses the app put on it; the pose matching is skipped so
            // its state (the previous frame's timestamp, never going back) stays the real frames'.
            const bool restamp = idArm >= 2 && nothingReleased && m_idHaveLastTs;
            // Arm 3: each eye mapped by its own render pose (OpenXR gives every projection view its own pose; alternate-eye rendering mods
            // submit one eye a frame older than the other). Off (identity, as arm 2) when the eyes share an orientation: every normal game.
            OVR::Quatf eyeSrc[ovrEye_Count];
            const bool haveEyes = DeclaredEyeOrientations(layers, eyeSrc);
            m_eyeMap = (idArm >= 3 && haveEyes) ? ComputeEyeMap(layers, eyeSrc) : EyeMap{};
            const uint64_t clientTs = restamp ? m_idLastTs
                                              : FrameClientTimestamp(layers, m_eyeMap.on ? m_eyeMap.ref : 0, m_eyeMap.on ? &m_eyeMap.src[m_eyeMap.ref] : nullptr);
            m_idRestamped += restamp ? 1 : 0;
            m_idLastTs = clientTs;
            m_idHaveLastTs = true;

            bool ok = true;
            if (m_mirrorRTV) {
                ok &= ComposeLayers(layers, m_mirrorRTV.Get(), m_mirrorWidth, m_mirrorHeight, TargetMode::Plain);
            }

            if (m_ipc.state && m_sbsWidth) {
                const double composeStart = QpcSeconds();
                const uint32_t slot = PickSlot();
                int composed = 0;
                for (const ovrLayerHeader* h : layers) {
                    composed += IsComposedLayerType(h) ? 1 : 0;
                }
                D3D11_RECT encodeRect[ovrEye_Count], composeRect[ovrEye_Count];
                if (composed > 1 && m_linearRTV && LayerRectPlan(layers, m_sbsWidth, m_sbsHeight, encodeRect, composeRect)) {
                    // H1, the layer-rectangle path: the projection layer straight into the slot as in a single-layer frame, then the
                    // linear-light compose and its encode only where the other layers can land (see LayerRectPlan)
                    ComposeScope first;
                    first.projectionOnly = true;
                    ok &= ComposeLayers(layers, m_sbsRTV[slot].Get(), m_sbsWidth, m_sbsHeight, TargetMode::DirectEncode, &first);
                    if (!RectEmpty(encodeRect[0]) || !RectEmpty(encodeRect[1])) {
                        ComposeScope second;
                        second.eyeRect = composeRect;
                        ok &= ComposeLayers(layers, m_linearRTV.Get(), m_sbsWidth, m_sbsHeight, TargetMode::Linear, &second);
                        EncodeLinearToSlot(m_sbsRTV[slot].Get(), m_sbsWidth, m_sbsHeight, encodeRect);
                    }
                    m_composeRect++;
                } else if (composed > 1 && m_linearRTV) {
                    // Several layers (e.g. quads over the world): blend in linear light like a real compositor, then
                    // sRGB-encode once into the shared slot.
                    ok &= ComposeLayers(layers, m_linearRTV.Get(), m_sbsWidth, m_sbsHeight, TargetMode::Linear);
                    EncodeLinearToSlot(m_sbsRTV[slot].Get(), m_sbsWidth, m_sbsHeight);
                    m_composeTwoPass++;
                } else {
                    ok &= ComposeLayers(layers, m_sbsRTV[slot].Get(), m_sbsWidth, m_sbsHeight, TargetMode::DirectEncode);
                    m_composeOnePass++;
                }

                // the display time the app rendered this frame for (its content time: what its animation and camera were computed for), shim clock
                double displayS = 0.0;
                for (const ovrLayerHeader* lh : layers) {
                    if (lh && (lh->Type == ovrLayerType_EyeFov || lh->Type == ovrLayerType_EyeFovDepth)) {
                        const double st = ((const ovrLayerEyeFov*)lh)->SensorSampleTime;
                        if (st > 0.0) {
                            LARGE_INTEGER qn{};
                            QueryPerformanceCounter(&qn);
                            displayS = QpcSeconds() + (st - QpcToOvrTime(qn));
                        }
                        break;
                    }
                }
                FrameTraceRow trace;
#ifdef AIRFRAMEXR_TELEMETRY
                trace.tSubmit = tSubmitStart;
                for (const ovrLayerHeader* lh : layers) {
                    if (lh && (lh->Type == ovrLayerType_EyeFov || lh->Type == ovrLayerType_EyeFovDepth)) {
                        const ovrLayerEyeFov* e = (const ovrLayerEyeFov*)lh;
                        trace.displayTime = e->SensorSampleTime;
                        trace.q[0] = e->RenderPose[0].Orientation.x;
                        trace.q[1] = e->RenderPose[0].Orientation.y;
                        trace.q[2] = e->RenderPose[0].Orientation.z;
                        trace.q[3] = e->RenderPose[0].Orientation.w;
                        trace.lp[0] = e->RenderPose[0].Position.x;
                        trace.lp[1] = e->RenderPose[0].Position.y;
                        trace.lp[2] = e->RenderPose[0].Position.z;
                        break;
                    }
                }
                {
                    std::lock_guard rl(m_lastHeadMutex);
                    const PoseRead* best = nullptr;
                    for (const auto& r : m_readRing) {
                        if (r.ts == clientTs && (!best || std::abs(r.absTime - trace.displayTime) < std::abs(best->absTime - trace.displayTime))) {
                            best = &r;
                        }
                    }
                    if (best) {
                        trace.tRead = best->tRead;
                        trace.tArrive = best->tArrive;
                        memcpy(trace.sq, best->sq, sizeof(trace.sq));
                        memcpy(trace.sp, best->sp, sizeof(trace.sp));
                    }
                }
#endif
                ++m_framesSubmitted;
                if (m_framesSubmitted % 900 == 0) {
                    const auto& st = m_ipc.state->shim;
                    const double nowS = QpcSeconds();
                    const double rate = m_statT0 > 0 ? (m_lastSignaledVsync - m_statTicks0) / (nowS - m_statT0) : 0;
                    const double fps = m_statT0 > 0 ? 900.0 / (nowS - m_statT0) : 0;
                    m_statT0 = nowS;
                    m_statTicks0 = m_lastSignaledVsync;
                    ShimLog("frames %llu: %.1f fps, vsync %.1f Hz (host %u events, %u local timeouts), last compose+GPU %.2f ms, "
                            "layers %d, ts matched %u (by display time %llu) / fallback %u; vsync ticks %lld, "
                            "WaitToBeginFrame calls %llu (waited %llu, repeated index %llu, timeouts %llu)"
                            // appended (H1, H4); the text before it is unchanged (harness/ofxr_report.py reads "frames N: F fps")
                            "; composed in one pass %llu, layer rectangle %llu, two passes %llu; pose reads answered with the last good pose: head %llu, hands %llu",
                            (unsigned long long)m_framesSubmitted, fps, rate, (unsigned)m_vsyncFromHost, (unsigned)m_vsyncTimeouts,
                            st.lastComposeMs, composed, st.tsMatched, (unsigned long long)m_tsByDisplayTime, st.tsFallback,
                            m_lastSignaledVsync, (unsigned long long)m_waitCalls, (unsigned long long)m_waitWaited,
                            (unsigned long long)m_waitRepeatedIndex, (unsigned long long)m_waitTimeouts,
                            (unsigned long long)m_composeOnePass, (unsigned long long)m_composeRect, (unsigned long long)m_composeTwoPass,
                            (unsigned long long)m_poseKeptHead.load(std::memory_order_relaxed), (unsigned long long)m_poseKeptHand.load(std::memory_order_relaxed));
                    ShimLog("pacing: running start %s (margin %.1f ms), app time envelope %.2f ms, releases %llu "
                            "(late %llu), intake gate %s (skips %llu, standing seen while quiet %llu), GPU throttle timeouts %llu, slot waits %llu, host busy mask 0x%x, "
                            "period mul %u, fps cap %.1f (holds %llu), duplicate frames seen %llu dropped %llu (pacing fix %s, %d duplicates per real frame, free waits %llu)",
                            m_ipc.state->host.runningStartMs > 0.f ? "on" : "off", m_ipc.state->host.runningStartMs,
                            m_appTimeS.load() * 1000.0, (unsigned long long)m_releases.load(),
                            (unsigned long long)m_releasesLate.load(), m_ipc.state->host.intakeGate ? "on" : "off",
                            (unsigned long long)m_gateHolds, (unsigned long long)m_gateSuppressed, (unsigned long long)m_gpuThrottleTimeouts,
                            (unsigned long long)m_slotBusyWaits.load(), (unsigned)m_ipc.state->host.slotBusyMask, (unsigned)m_ipc.state->host.appPeriodMul,
                            m_ipc.state->host.appMinPeriodUs ? 1e6 / (double)m_ipc.state->host.appMinPeriodUs : 0.0, (unsigned long long)m_capHolds,
                            (unsigned long long)m_dupSeen, (unsigned long long)m_dupDropped, m_ipc.state->host.dropDuplicateFrames ? "on" : "off", m_dupPerReal.load(), (unsigned long long)m_freeWaits);
                    ShimLog("identity: arm %u, submits %llu, same poses with an image released %llu, new poses with nothing released %llu, "
                            "re-stamped %llu, without runtime facts %llu, with several %llu; eyes mapped by their own poses %llu (right eye newer %llu, "
                            "angle mean %.3f max %.3f deg)",
                            idArm, (unsigned long long)m_idSubmits, (unsigned long long)m_idSamePoseReleased, (unsigned long long)m_idStalePose,
                            (unsigned long long)m_idRestamped, (unsigned long long)m_idNoFacts, (unsigned long long)m_idMultiFacts,
                            (unsigned long long)m_eyeMapSubmits, (unsigned long long)m_eyeMapRightRef,
                            m_eyeMapSubmits ? m_eyeMapAngleSum / (double)m_eyeMapSubmits * 57.29578 : 0.0, m_eyeMapAngleMax * 57.29578);
                    auto pct = [](std::vector<float>& v, double q) {
                        if (v.empty()) {
                            return 0.0f;
                        }
                        const size_t i = std::min(v.size() - 1, (size_t)(q * v.size()));
                        std::nth_element(v.begin(), v.begin() + i, v.end());
                        return v[i];
                    };
                    const size_t n = m_diagAngleMdeg.size();
                    ShimLog("pose match (%zu frames): residual mdeg p50 %.3f p95 %.3f max %.3f; picked newest/2nd/3rd/older %u/%u/%u/%u, "
                            "age behind newest ms p50 %.1f p95 %.1f max %.1f; ties 1/2/3+ %u/%u/%u; no pose for display time %u; "
                            "same timestamp as the previous frame %u",
                            n, pct(m_diagAngleMdeg, 0.5), pct(m_diagAngleMdeg, 0.95), pct(m_diagAngleMdeg, 1.0), m_diagPickIdx[0],
                            m_diagPickIdx[1], m_diagPickIdx[2], m_diagPickIdx[3], pct(m_diagAgeMs, 0.5), pct(m_diagAgeMs, 0.95),
                            pct(m_diagAgeMs, 1.0), m_diagTies[0], m_diagTies[1], m_diagTies[2], m_diagNoDisplayTime, m_diagSameTs);
                    m_diagAngleMdeg.clear();
                    m_diagAgeMs.clear();
                    memset(m_diagPickIdx, 0, sizeof(m_diagPickIdx));
                    memset(m_diagTies, 0, sizeof(m_diagTies));
                    m_diagNoDisplayTime = 0;
                    m_diagSameTs = 0;
                    vdxrinfo::Stats vs;
                    {
                        std::lock_guard vl(vdxrinfo::g_mutex);
                        vs = vdxrinfo::g_stats;
                        vdxrinfo::g_stats.waitToEndMs.clear();
                        vdxrinfo::g_stats.beginToEndMs.clear();
                    }
                    if (vs.calls) {
                        ShimLog("app frames (VDXR): %llu, resubmitted with no new picture %llu, discarded %llu; swapchain slices %llu "
                                "(newly released %llu, copied into a second swapchain %llu, copy skipped as unchanged %llu); "
                                "xrWaitFrame return -> xrEndFrame ms p50 %.2f p95 %.2f, xrBeginFrame -> xrEndFrame ms p50 %.2f p95 %.2f",
                                (unsigned long long)vs.frames, (unsigned long long)vs.resubmits, (unsigned long long)vs.discarded,
                                (unsigned long long)vs.slices, (unsigned long long)vs.released, (unsigned long long)vs.copied,
                                (unsigned long long)vs.unchanged, pct(vs.waitToEndMs, 0.5), pct(vs.waitToEndMs, 0.95),
                                pct(vs.beginToEndMs, 0.5), pct(vs.beginToEndMs, 0.95));
                    } else if (!m_vdxrInfoNoneLogged) {
                        m_vdxrInfoNoneLogged = true;
                        ShimLog("app frames (VDXR): no per-frame facts from the runtime (a libOVR game, or a VDXR build without ovrshim_Trace)");
                    }
                }
                if (m_publishThread.joinable()) {
                    // The host may only read the slot once the GPU is done with it, and that includes the app's own rendering of
                    // this frame (same device, in order). Waiting here would block the app's render thread for the whole GPU frame
                    // (CPU and GPU work serialised: a 6 ms CPU + 8 ms GPU frame drops from 90 to 45 fps). Like a real compositor,
                    // return now: DXGI signals an event when the GPU is done and the publisher thread hands the frame to the host.
                    std::unique_lock lock(m_publishMutex);
                    // at most 2 frames in flight (the ring has kSlots = 6: the host holds up to 2 more, see ipc.h)
                    m_publishCv.wait_for(lock, std::chrono::milliseconds(50), [&] { return m_publishQueue.size() < 2; });
                    ResetEvent(m_gpuDone[slot]);
                    if (FAILED(m_dxgiDevice2->EnqueueSetEvent(m_gpuDone[slot]))) {
                        // still hand it to the publisher (the only thread that publishes while it runs), already complete
                        WaitGpuIdleSpin();
                        SetEvent(m_gpuDone[slot]);
                    }
                    const double releaseS = TakeFrameRelease();
                    PendingFrame pf{slot, clientTs, composeStart, releaseS, trace};
                    FrameRenderOrientation(layers, pf.renderQ, pf.hasProjection);
                    MappedOrientation(pf.renderQ);
                    pf.displayS = displayS;
                    m_publishQueue.push_back(pf);
                    lock.unlock();
                    m_publishCv.notify_all();
                } else {
                    // OVRSHIM_SYNC_SUBMIT=1: wait for the GPU on the app thread (previous behaviour, kill switch)
                    WaitGpuIdleSpin();
                    float renderQ[2][4];
                    bool hasProjection = false;
                    FrameRenderOrientation(layers, renderQ, hasProjection);
                    MappedOrientation(renderQ);
                    PublishFrame(slot, clientTs, composeStart, TakeFrameRelease(), trace, renderQ, hasProjection, displayS);
                }
            }

            if (!m_ipc.state) {
                // no host: "maintain" the pose time (the game runs, nothing reaches a headset)
                LARGE_INTEGER now{};
                QueryPerformanceCounter(&now);

                std::unique_lock lock(m_hmdPoseMutex);
                m_hmdPose.TimeInSeconds = QpcToOvrTime(now);
                std::unique_lock lock2(m_controllerMutex);
                m_controllerPose[0].TimeInSeconds = m_controllerPose[1].TimeInSeconds =
                    m_controllerButtons.TimeInSeconds = m_hmdPose.TimeInSeconds;
            }

            TraceLoggingWriteStop(local, "HostDriver_SubmitFrame");

            return ok;
        }

        // The shim's own spin wait (OVRSHIM_SYNC_SUBMIT=1, or if EnqueueSetEvent fails): until the GPU is done, at most 50 ms.
        void WaitGpuIdleSpin() {
            m_submissionContext->End(m_doneQuery.Get());
            m_submissionContext->Flush();
            const double t0 = QpcSeconds();
            BOOL done = FALSE;
            while (m_submissionContext->GetData(m_doneQuery.Get(), &done, sizeof(done), 0) != S_OK || !done) {
                if (QpcSeconds() - t0 > 0.05) {
                    break;
                }
                _mm_pause();
            }
        }

        // The orientation each eye's projection layer was rendered with (identity when the frame has no projection layer): the host's
        // frame generation rotates the picture from it to the tracking sample it stamps the frame with.
        static void FrameRenderOrientation(const std::vector<const ovrLayerHeader*>& layers, float q[2][4], bool& hasProjection) {
            hasProjection = false;
            for (int e = 0; e < 2; e++) {
                q[e][0] = q[e][1] = q[e][2] = 0.f;
                q[e][3] = 1.f;
            }
            for (const ovrLayerHeader* h : layers) {
                if (h && (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth)) {
                    const ovrLayerEyeFov* l = (const ovrLayerEyeFov*)h;
                    for (int e = 0; e < 2; e++) {
                        q[e][0] = l->RenderPose[e].Orientation.x; q[e][1] = l->RenderPose[e].Orientation.y;
                        q[e][2] = l->RenderPose[e].Orientation.z; q[e][3] = l->RenderPose[e].Orientation.w;
                    }
                    hasProjection = true;
                    return;
                }
            }
        }

        // Arm 3: the composed eyes stand for the mapped orientations, not the ones the app rendered with.
        void MappedOrientation(float q[2][4]) const {
            if (!m_eyeMap.on) {
                return;
            }
            for (int e = 0; e < 2; e++) {
                q[e][0] = m_eyeMap.target[e].x; q[e][1] = m_eyeMap.target[e].y; q[e][2] = m_eyeMap.target[e].z; q[e][3] = m_eyeMap.target[e].w;
            }
        }

        // Hands a composed (GPU-complete) slot to the host. Called by exactly one thread at a time: the publisher thread, or the
        // app thread when there is no publisher.
        void PublishFrame(uint32_t slot, uint64_t clientTs, double composeStart, double releaseS, const FrameTraceRow& tr,
                          const float renderQ[2][4], bool hasProjection, double displayS) {
            auto& s = m_ipc.state->shim;
            const double nowS = QpcSeconds();
            s.lastComposeMs = (float)((nowS - composeStart) * 1000.0);
            if (releaseS > 0 && nowS > releaseS) {
                // Running-start lead: envelope of release -> GPU-complete. Fast attack, slow decay (0.1 ms per frame: a long frame
                // is forgotten within about a second), kept within [1 ms, 100 ms].
                const double sample = nowS - releaseS;
                double est = std::max(sample, m_appTimeS.load() - 0.0001);
                est = std::min(std::max(est, 0.001), 0.1);
                m_appTimeS = est;
                s.appFrameMs = (float)(est * 1000.0);
            }
            m_lastPublishedSlot = slot;
            s.slotBusyWaits = (uint32_t)m_slotBusyWaits.load();
            s.releases = m_releases.load();
            s.releasesLate = m_releasesLate.load();
            s.gateHolds = m_gateHolds;
            s.gateSuppressed = m_gateSuppressed;
            s.frameSeq++; // odd: the host re-reads until it sees the same even value before and after
            MemoryBarrier();
            s.frameSlot = slot;
            s.frameClientTsNs = clientTs;
            s.frameSubmitTimeS = QpcSeconds();
            s.frameDisplayTimeS = displayS;
            s.frameReleaseTimeS = releaseS;
            memcpy(s.frameRenderQuat, renderQ, sizeof(s.frameRenderQuat));
            s.frameHasProjection = hasProjection ? 1u : 0u;
            s.frameCounter = ++m_framesPublished;
            MemoryBarrier();
            s.frameSeq++; // even: stable
            SetEvent(m_ipc.frame);
#ifdef AIRFRAMEXR_TELEMETRY
            if (shimlog::FrameCsvWanted()) {   // H2: no row is formatted (and no lock taken) when no file can take it
                char line[640];
                snprintf(line, sizeof(line), "%llu,%u,%llu,%.6f,%.6f,%.6f,%.6f,%.6f,%.6f,%.6f,%.7f,%.7f,%.7f,%.7f,%.7f,%.7f,%.7f,%.7f,%.5f,%.5f,%.5f,%.5f,%.5f,%.5f\n",
                         (unsigned long long)m_framesPublished, slot, (unsigned long long)clientTs, tr.displayTime, releaseS, tr.tRead, tr.tArrive,
                         tr.tSubmit, composeStart, s.frameSubmitTimeS, tr.q[0], tr.q[1], tr.q[2], tr.q[3], tr.sq[0], tr.sq[1], tr.sq[2], tr.sq[3],
                         tr.sp[0], tr.sp[1], tr.sp[2], tr.lp[0], tr.lp[1], tr.lp[2]);
                shimlog::FrameCsv(line);
            }
#endif
        }

        // Ring slot for the next frame: never one the host holds (slotBusyMask: its newest frame, or the one its encoder reads),
        // nor one still in flight on the GPU (publish queue), nor the last one published (the host's intake may take it at any
        // moment). Round-robin otherwise. With every slot excluded (not expected with 6 slots), wait for one, 50 ms at most.
        uint32_t PickSlot() {
            std::unique_lock lock(m_publishMutex);
            for (int attempt = 0; attempt < 26; attempt++) {
                const uint32_t busy = m_ipc.state ? *(volatile uint32_t*)&m_ipc.state->host.slotBusyMask : 0;
                const uint32_t lastPublished = m_lastPublishedSlot.load();
                for (int i = 0; i < airframexr_ipc::kSlots; i++) {
                    const uint32_t s = (m_nextSlot + i) % airframexr_ipc::kSlots;
                    if ((busy & (1u << s)) || s == lastPublished) {
                        continue;
                    }
                    bool inFlight = false;
                    for (const auto& p : m_publishQueue) {
                        inFlight |= p.slot == s;
                    }
                    if (inFlight) {
                        continue;
                    }
                    m_nextSlot = (s + 1) % airframexr_ipc::kSlots;
                    return s;
                }
                if (attempt == 0) {
                    m_slotBusyWaits++;
                }
                m_publishCv.wait_for(lock, std::chrono::milliseconds(2));
            }
            const uint32_t s = m_nextSlot;
            m_nextSlot = (s + 1) % airframexr_ipc::kSlots;
            return s;
        }

        void StartPublisher() {
            if (!m_ipc.state || !m_sbsWidth || m_publishThread.joinable()) {
                return;
            }
            wchar_t buf[8];
            const DWORD n = GetEnvironmentVariableW(L"OVRSHIM_SYNC_SUBMIT", buf, 8);
            const bool sync = n > 0 && n < 8 && buf[0] == L'1';
            if (!sync && SUCCEEDED(m_submissionDevice.As(&m_dxgiDevice2))) {
                for (auto& e : m_gpuDone) {
                    e = CreateEventW(nullptr, FALSE, FALSE, nullptr);
                }
                m_stopPublisher = false;
                m_publishThread = std::thread([this]() {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                    for (;;) {
                        PendingFrame f{};
                        {
                            std::unique_lock lock(m_publishMutex);
                            m_publishCv.wait(lock, [&] { return m_stopPublisher || !m_publishQueue.empty(); });
                            if (m_publishQueue.empty()) {
                                return; // stopping and drained
                            }
                            f = m_publishQueue.front();
                        }
                        // same 50 ms cap as the spin wait: a hung GPU must not stall the stream forever
                        WaitForSingleObject(m_gpuDone[f.slot], 50);
                        PublishFrame(f.slot, f.clientTs, f.composeStart, f.releaseS, f.tr, f.renderQ, f.hasProjection, f.displayS);
                        {
                            std::unique_lock lock(m_publishMutex);
                            m_publishQueue.pop_front();
                        }
                        m_publishCv.notify_all();
                    }
                });
            }
            m_ipc.state->shim.submitMode = m_publishThread.joinable() ? 1 : 0;
            ShimLog("submit mode: %s", m_publishThread.joinable() ? "async (publisher thread)" : "sync (GPU wait on the app thread)");
            ShimLog("lab switches: layer rectangle %s (OVRSHIM_LAYER_RECT; at most %.0f %% of an eye), precise release %s (OVRSHIM_PRECISE_RELEASE)",
                    !m_layerRect ? "off" : (m_submissionContext1 && m_noCullScissorState) ? "on" : "on but unavailable (no ClearView or scissor state)",
                    m_layerRectShare * 100.f, m_preciseRelease ? "on" : "off");
            shimlog::General("INFO", "game start: %s | %u x %u %d-bit @ %.0f Hz | fov L %.2f/%.2f/%.2f/%.2f | encoding gamma %.2f | submit %s | IPC %ls",
                             shimlog::Utf8(shimlog::ExePath()).c_str(), m_sbsWidth, m_sbsHeight, m_ipc.state->host.encodeBits == 8 ? 8 : 10, m_displayRate,
                             m_eyeFov[0].LeftTan, m_eyeFov[0].RightTan, m_eyeFov[0].UpTan, m_eyeFov[0].DownTan, m_encodingGamma,
                             m_publishThread.joinable() ? "async" : "sync", IpcNamespace());
        }

        void StopPublisher() {
            if (m_publishThread.joinable()) {
                {
                    std::unique_lock lock(m_publishMutex);
                    m_stopPublisher = true;
                }
                m_publishCv.notify_all();
                m_publishThread.join();
            }
            for (auto& e : m_gpuDone) {
                if (e) {
                    CloseHandle(e);
                    e = nullptr;
                }
            }
        }

        // Arm 3 (ipc labIdentity 3, docs/PLAN_UNIVERSAL_OPENXR.md): each eye of the projection layers is drawn rotated from the pose it was
        // rendered with to the frame's pose, the head pose of the reference eye (the newer one, by the tracking samples the two poses match).
        // The stream carries one pose per frame (ALVR v20) and the headset reprojects the whole frame by it; rotations compose, so a picture
        // that one eye kept from the frame before (alternate-eye rendering) lands where its own pose looked. Rotation only: the eyes' position
        // difference beyond the eye offset is not corrected (no depth). Off when the two eyes' head orientations agree within kEyeMapMinAngle.
        struct EyeMap {
            bool on{false};
            int ref{0};
            OVR::Quatf target[ovrEye_Count];   // the orientation each eye is drawn for: the reference head orientation * that eye's eye-to-head rotation
            OVR::Quatf src[ovrEye_Count];      // the orientation each eye of `layer` was rendered with, as declared
            const void* layer{nullptr};        // the first projection layer, the one `src` describes
            double angle{0.0};                 // between the two eyes' head orientations, rad
        };
        static constexpr double kEyeMapMinAngle = 1e-4;   // rad (~0.006 degree, ~0.2 px at the Vision Pro's density): below it the eyes agree
        EyeMap m_eyeMap;
        uint64_t m_eyeMapSubmits{0}, m_eyeMapRightRef{0};
        double m_eyeMapAngleSum{0.0}, m_eyeMapAngleMax{0.0};

        static double QuatAngle(const OVR::Quatf& a, const OVR::Quatf& b) {   // the rotation angle between two orientations, rad
            const OVR::Quatf d = a.Inverted() * b;
            const double v = std::sqrt((double)d.x * d.x + (double)d.y * d.y + (double)d.z * d.z);
            return 2.0 * std::atan2(v, std::abs((double)d.w));
        }

        // The newest tracking sample (not behind the previous frame's) whose orientation matches `head` within 0.5 degree, as
        // FrameClientTimestamp picks it but without its side effects; 0 when none does.
        uint64_t MatchSampleTs(const OVR::Quatf& head) {
            std::lock_guard lock(m_lastHeadMutex);
            uint64_t bestTs = 0;
            double best = 0.0087;
            for (size_t k = 0; k < m_poseRingCount; k++) {
                const PoseSample& p = m_poseRing[(m_poseRingHead + kPoseRing - 1 - k) % kPoseRing];   // newest first
                if (p.clientTsNs < m_lastFrameTsNs) {
                    continue;
                }
                const double a = QuatAngle(p.orientation, head);
                if (a < best - 2e-6) {
                    best = a;
                    bestTs = p.clientTsNs;
                }
            }
            return bestTs;
        }

        // The orientation each eye of the first projection layer was rendered with, as the app declares it. False without a projection layer.
        static bool DeclaredEyeOrientations(const std::vector<const ovrLayerHeader*>& layers, OVR::Quatf out[ovrEye_Count]) {
            for (const ovrLayerHeader* h : layers) {
                if (h && (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth)) {
                    const ovrLayerEyeFov* l = (const ovrLayerEyeFov*)h;
                    for (int e = 0; e < ovrEye_Count; e++) {
                        out[e] = OVR::Quatf(l->RenderPose[e].Orientation);
                    }
                    return true;
                }
            }
            return false;
        }

        // VR guard (once per game, at its session creation and at its first submit): settings outside AirFrameXR known to break VR in the game's
        // process, reported in the run log and to the streamer (ipc shim.vrGuard -> the game_ended event -> a red line in its window).
        // Bit 0: NVIDIA Smooth Motion (the driver's frame generation, NvPresent64.dll in the game's present path): it presents an extra flat frame
        // per game frame and, after a warm-up, presents from its own thread, so a VR mod that submits from the game's Present repeats every
        // picture and later loses step with the game's rendering (2026-11-24). Not loaded when Smooth Motion is off for the game.
        void VrGuardCheck(const char* when) {
            if (!m_ipc.state) {
                return;
            }
            uint32_t flags = 0;
            if (GetModuleHandleW(L"NvPresent64.dll")) {
                flags |= 1u;
            }
            const uint32_t fresh = flags & ~m_vrGuard;
            m_vrGuard |= flags;
            m_ipc.state->shim.vrGuard = m_vrGuard;
            if (fresh & 1u) {
                shimlog::General("WARN", "VR guard (%s): NVIDIA Smooth Motion is active for this game (NvPresent64.dll is loaded). It presents extra flat frames and "
                                 "later moves the game's Present onto its own thread, which breaks VR mods that submit from Present. Turn it off: NVIDIA App > "
                                 "Graphics > this game > Smooth Motion.", when);
            }
        }
        uint32_t m_vrGuard{0};
        bool m_vrGuardSubmitChecked{false};

        EyeMap ComputeEyeMap(const std::vector<const ovrLayerHeader*>& layers, const OVR::Quatf src[ovrEye_Count]) {
            EyeMap m;
            const ovrLayerEyeFov* l = nullptr;
            for (const ovrLayerHeader* h : layers) {
                if (h && (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth)) {
                    l = (const ovrLayerEyeFov*)h;
                    break;
                }
            }
            // a layer drawn for one eye only gives no pose for the other
            if (!l || (l->Header.Flags & (kLayerFlagDisableLeft | kLayerFlagDisableRight)) != 0) {
                return m;
            }
            OVR::Quatf head[ovrEye_Count];
            for (int e = 0; e < ovrEye_Count; e++) {
                m.src[e] = src[e];
                head[e] = src[e] * OVR::Quatf(m_eyePose[e].Orientation).Inverted();
                head[e].Normalize();
            }
            m.layer = l;
            m.angle = QuatAngle(head[0], head[1]);
            if (!(m.angle > kEyeMapMinAngle)) {
                return m;
            }
            const uint64_t ts0 = MatchSampleTs(head[0]), ts1 = MatchSampleTs(head[1]);
            m.ref = ts1 > ts0 ? 1 : 0;   // the newer eye names the frame; neither matched: the left, as today
            for (int e = 0; e < ovrEye_Count; e++) {
                m.target[e] = head[m.ref] * OVR::Quatf(m_eyePose[e].Orientation);
            }
            m.on = true;
            m_eyeMapSubmits++;
            m_eyeMapRightRef += m.ref;
            m_eyeMapAngleSum += m.angle;
            m_eyeMapAngleMax = std::max(m_eyeMapAngleMax, m.angle);
            return m;
        }

        // Client tracking timestamp to send this frame with: the one of the head pose the projection layer was rendered with.
        // Like ALVR's own SteamVR driver (PoseHistory::GetBestPoseMatch), match the layer's RenderPose against the poses the
        // app read; "the last pose read" is wrong for engines that read the next frame's pose before submitting this one
        // (render-thread pipelining), and the headset then reprojects the frame against the wrong pose.
        uint64_t FrameClientTimestamp(const std::vector<const ovrLayerHeader*>& layers, int refEye = 0, const OVR::Quatf* refSrc = nullptr) {
            const ovrLayerEyeFov* eye = nullptr;
            for (const ovrLayerHeader* h : layers) {
                if (h && (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth)) {
                    eye = (const ovrLayerEyeFov*)h;
                    break;
                }
            }
            uint64_t ts = m_lastPoseClientTsNs.load();
            bool matched = false;
            if (eye) {
                // eye orientation = head orientation * eye-to-head rotation (identity for ALVR's orthogonal views)
                // refEye: the eye whose pose names the frame (arm 3: the newer of two eyes rendered with different poses; else the left)
                // refSrc: the orientation the reference eye's picture was rendered with (the eye map's source), when given
                const OVR::Quatf target = (refSrc ? *refSrc : OVR::Quatf(eye->RenderPose[refEye].Orientation)) *
                                          OVR::Quatf(m_eyePose[refEye].Orientation).Inverted();
                std::lock_guard lock(m_lastHeadMutex);
                auto sample = [&](size_t k) -> const PoseSample& { // k = 0 is the newest
                    return m_poseRing[(m_poseRingHead + kPoseRing - 1 - k) % kPoseRing];
                };
                // Angle between a recorded pose and the layer's, from the vector part of the relative rotation (sin of half the
                // angle): exact down to float rounding (~1e-7 rad). The |dot| = cos(angle / 2) used before cancels near 1 and
                // could not tell apart poses less than ~0.07 degree apart.
                auto angle = [&](const PoseSample& p) {
                    const double pw = p.orientation.w, px = -(double)p.orientation.x, py = -(double)p.orientation.y,
                                 pz = -(double)p.orientation.z; // conjugate of p
                    const double rx = pw * target.x + px * target.w + py * target.z - pz * target.y;
                    const double ry = pw * target.y - px * target.z + py * target.w + pz * target.x;
                    const double rz = pw * target.z + px * target.y - py * target.x + pz * target.w;
                    return 2.0 * std::asin(std::min(1.0, std::sqrt(rx * rx + ry * ry + rz * rz)));
                };
                if (m_poseRingCount && sample(0).clientTsNs < m_lastFrameTsNs) {
                    m_lastFrameTsNs = 0; // the client's clock restarted (new headset session)
                }
                // The pose the app rendered with is the recorded one with the smallest angle; a head that turns back passes the
                // same orientation twice, so never go behind the previous frame's timestamp. Poses within float noise of the best
                // are a tie (a still head): VDXR stamps the layer with the frame's display time (SensorSampleTime), the time the
                // app asked its pose for, so prefer a tie read for that time (pipelined engines read frame N+1's pose before
                // submitting frame N: taking the newest of the ties stamped frame N with N+1's sample, a few pixels of tremble),
                // else the newest. Display time alone is not enough: some engines render with a pose read for another time.
                constexpr double kTie = 2e-6;         // rad (~0.0001 degree)
                constexpr double kMaxAngle = 0.0087;  // rad (~0.5 degree): the app rendered with a pose it read from us
                double best = 1e9;
                for (size_t k = 0; k < m_poseRingCount; k++) {
                    if (sample(k).clientTsNs >= m_lastFrameTsNs) {
                        best = std::min(best, angle(sample(k)));
                    }
                }
                if (best <= kMaxAngle) {
                    size_t pick = kPoseRing, pickTimed = kPoseRing;
                    for (size_t k = 0; k < m_poseRingCount; k++) { // newest first
                        const PoseSample& p = sample(k);
                        if (p.clientTsNs < m_lastFrameTsNs || angle(p) > best + kTie) {
                            continue;
                        }
                        if (pick == kPoseRing) {
                            pick = k;
                        }
                        if (pickTimed == kPoseRing && eye->SensorSampleTime > 0.0 &&
                            std::abs(p.displayTime - eye->SensorSampleTime) < 1e-4) {
                            pickTimed = k;
                        }
                    }
                    if (pickTimed < kPoseRing) {
                        pick = pickTimed;
                        m_tsByDisplayTime++;
                    } else {
                        m_diagNoDisplayTime++;
                    }
                    if (pick < kPoseRing) {
                        ts = sample(pick).clientTsNs;
                        matched = true;
#ifdef AIRFRAMEXR_TELEMETRY // pose-match diagnostics (the 900-frame log line): angle evaluations per recorded pose, every frame
                        uint32_t ties = 0;
                        for (size_t k = 0; k < m_poseRingCount; k++) {
                            if (sample(k).clientTsNs >= m_lastFrameTsNs && angle(sample(k)) <= best + kTie) {
                                ties++;
                            }
                        }
                        m_diagTies[std::min<uint32_t>(ties, 3) - 1]++;
                        m_diagPickIdx[std::min<size_t>(pick, 3)]++;
                        m_diagAngleMdeg.push_back((float)(best * 57295.78));
                        m_diagAgeMs.push_back((float)((sample(0).clientTsNs - sample(pick).clientTsNs) / 1e6));
#endif
                    }
                }
                m_lastFrameTsNs = std::max(m_lastFrameTsNs, ts);
            }
            if (ts != 0 && ts == m_diagPrevTs) {
                m_diagSameTs++;
            }
            m_diagPrevTs = ts;
            if (m_ipc.state) {
                (matched ? m_ipc.state->shim.tsMatched : m_ipc.state->shim.tsFallback)++;
            }
            return ts;
        }

        // Logs the frame's layer layout when it changes (at most every 2 s, 300 lines per process): type, flags, swapchain
        // size/format/array, sub-rect, quad size / FoV. For diagnosing apps whose UI or view lands in the wrong place.
        void LogLayersIfChanged(const std::vector<const ovrLayerHeader*>& layers) {
            // H2: called on every frame. With no debug sink the line could not be written: nothing is built (the state below then stays at the last
            // layout that was compared, so the first frame after debug turns on is compared against it and a layout that changed meanwhile is logged).
            if (m_layerLogs >= 300 || !shimlog::DebugSink()) {
                return;
            }
            // With a sink: a hash of the raw fields the line prints, and the text is built (lock, snprintf, allocations) only when the hash moved.
            // Invariant: the hash covers every field the text depends on (a swapchain's description through its pointer and the count of swapchains
            // created and destroyed, m_swapchainGen), so "same hash" implies "same text" and the lines written are the ones the per-frame text
            // comparison wrote. The hash is settled only when the text was compared equal or logged: a change inside the 2 s limit is retried.
            uint64_t hash = 1469598103934665603ull;   // FNV-1a
            auto mix = [&hash](const void* p, size_t n) {
                const unsigned char* b = (const unsigned char*)p;
                for (size_t i = 0; i < n; i++) {
                    hash = (hash ^ b[i]) * 1099511628211ull;
                }
            };
            {
                const size_t count = layers.size();
                const uint32_t gen = m_swapchainGen.load(std::memory_order_relaxed);
                mix(&count, sizeof(count));
                mix(&gen, sizeof(gen));
                for (const ovrLayerHeader* h : layers) {
                    const int type = h ? (int)h->Type : -1;
                    mix(&type, sizeof(type));
                    if (!h) {
                        continue;
                    }
                    mix(&h->Flags, sizeof(h->Flags));
                    const auto* l = (const ovrLayer_Union*)h;
                    if (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth) {
                        mix(l->EyeFov.ColorTexture, sizeof(l->EyeFov.ColorTexture));
                        mix(l->EyeFov.Viewport, sizeof(l->EyeFov.Viewport));
                        mix(&l->EyeFov.Fov[0], sizeof(l->EyeFov.Fov[0]));
                    } else if (h->Type == ovrLayerType_Quad || h->Type == ovrLayerType_Cylinder) {
                        mix(&l->Quad.ColorTexture, sizeof(l->Quad.ColorTexture));
                        mix(&l->Quad.Viewport, sizeof(l->Quad.Viewport));
                        mix(&l->Quad.QuadSize, sizeof(l->Quad.QuadSize));
                        mix(&l->Quad.QuadPoseCenter.Position, sizeof(l->Quad.QuadPoseCenter.Position));
                    } else if (h->Type == ovrLayerType_Cube) {
                        mix(&l->Cube.CubeMapTexture, sizeof(l->Cube.CubeMapTexture));
                    }
                }
            }
            if (m_layerHashValid && hash == m_layerHash) {
                return;
            }
            std::string sig;
            char b[256];
            std::shared_lock lock(m_swapchainMutex);
            auto sc = [&](void* p) {
                if (!p || !m_swapchains.count(p)) {
                    return std::string("?");
                }
                const auto& d = ((Swapchain*)p)->desc;
                snprintf(b, sizeof(b), "%dx%d fmt%d arr%d ms%d%s", d.Width, d.Height, (int)d.Format, d.ArraySize, d.SampleCount,
                         d.Type == ovrTexture_Cube ? " cube" : "");
                return std::string(b);
            };
            for (const ovrLayerHeader* h : layers) {
                if (!h) {
                    sig += " [null]";
                    continue;
                }
                const auto* l = (const ovrLayer_Union*)h;
                if (h->Type == ovrLayerType_EyeFov || h->Type == ovrLayerType_EyeFovDepth) {
                    const auto& e = l->EyeFov;
                    snprintf(b, sizeof(b), " [eyefov%s f=0x%x L{%s} vp(%d,%d %dx%d) fov(%.2f %.2f %.2f %.2f) R{", h->Type == ovrLayerType_EyeFovDepth ? "+depth" : "",
                             h->Flags, sc(e.ColorTexture[0]).c_str(), e.Viewport[0].Pos.x, e.Viewport[0].Pos.y, e.Viewport[0].Size.w,
                             e.Viewport[0].Size.h, e.Fov[0].LeftTan, e.Fov[0].RightTan, e.Fov[0].UpTan, e.Fov[0].DownTan);
                    sig += b;
                    snprintf(b, sizeof(b), "%s} vp(%d,%d %dx%d)]", e.ColorTexture[1] ? sc(e.ColorTexture[1]).c_str() : "=L", e.Viewport[1].Pos.x,
                             e.Viewport[1].Pos.y, e.Viewport[1].Size.w, e.Viewport[1].Size.h);
                    sig += b;
                } else if (h->Type == ovrLayerType_Quad || h->Type == ovrLayerType_Cylinder) {
                    const auto& q = l->Quad;
                    snprintf(b, sizeof(b), " [%s f=0x%x {%s} vp(%d,%d %dx%d) size(%.2f %.2f) pos(%.2f %.2f %.2f)]",
                             h->Type == ovrLayerType_Quad ? "quad" : "cyl", h->Flags, sc(q.ColorTexture).c_str(), q.Viewport.Pos.x,
                             q.Viewport.Pos.y, q.Viewport.Size.w, q.Viewport.Size.h, q.QuadSize.x, q.QuadSize.y,
                             q.QuadPoseCenter.Position.x, q.QuadPoseCenter.Position.y, q.QuadPoseCenter.Position.z);
                    sig += b;
                } else if (h->Type == ovrLayerType_Cube) {
                    snprintf(b, sizeof(b), " [cube f=0x%x {%s}]", h->Flags, sc(l->Cube.CubeMapTexture).c_str());
                    sig += b;
                } else {
                    snprintf(b, sizeof(b), " [type%d]", (int)h->Type);
                    sig += b;
                }
            }
            const double now = QpcSeconds();
            if (sig == m_lastLayerSig) {
                m_layerHash = hash;   // raw fields moved, the printed text did not (a quad that drifts by less than a centimetre)
                m_layerHashValid = true;
            } else if (now - m_lastLayerLogS >= 2.0) {
                m_lastLayerSig = sig;
                m_lastLayerLogS = now;
                m_layerLogs++;
                m_layerHash = hash;
                m_layerHashValid = true;
                ShimLog("layers (%zu):%s", layers.size(), sig.c_str());
            }
        }

        ovrPoseStatef PropagatePose(const ovrPoseStatef& pose, double time) const {
            const float deltaTime = (float)(time - pose.TimeInSeconds);
            if (deltaTime < FLT_EPSILON) {
                return pose;
            }

            ovrPoseStatef predictedPose;

            // Integrate linear velocity over time.
            OVR::Vector3f linearVelocity = pose.LinearVelocity;
            OVR::Vector3f position = pose.ThePose.Position;
            position += (linearVelocity * deltaTime);
            predictedPose.ThePose.Position = position;
            predictedPose.LinearAcceleration = pose.LinearAcceleration;
            predictedPose.LinearVelocity = pose.LinearVelocity;

            // Integrate angular velocity and acceleration over time. ovrPoseStatef velocities are in tracking (world) space (VDXR
            // hands them to OpenXR as base-space velocities); OVR::Quat::TimeIntegrate expects body-frame rates.
            OVR::Quatf orientation = pose.ThePose.Orientation;
            predictedPose.ThePose.Orientation = orientation.TimeIntegrate(
                orientation.InverseRotate(pose.AngularVelocity), orientation.InverseRotate(pose.AngularAcceleration), deltaTime);
            predictedPose.AngularAcceleration = pose.AngularAcceleration;
            predictedPose.AngularVelocity = pose.AngularVelocity;

            predictedPose.TimeInSeconds = time;

            return predictedPose;
        }

        void OpenHost() {
            char exe[MAX_PATH] = {};
            GetModuleFileNameA(nullptr, exe, MAX_PATH);
            const bool opened = OpenIpc(m_ipc);
            if (opened) shimlog::SetRing(m_ipc.state);   // the shim's lines go to the host from here on
            if (!opened) {
                m_ipc = {}; // run standalone: the head stays at the identity pose, nothing reaches a headset (OVRNull's keyboard mode is gone)
                ShimLog("start: %s: host IPC not available (alvr_host not running, or a different IPC version): standalone", exe);
                shimlog::General("WARN", "AirFrameXR host not reachable (not running, or a different version): this game will not reach the headset");
                return;
            }
            {
                const std::wstring name = shimlog::ExeName();
                wcsncpy_s(m_ipc.state->shim.appExe, name.c_str(), _TRUNCATE);
                m_ipc.state->shim.vrGuard = 0;   // this game's own findings only (VrGuardCheck)
                // the desktop mirror (mirrordesktop.exe, an app like any other) holds the headset between games: any other app starting tells it to leave
                if (_wcsicmp(name.c_str(), L"mirrordesktop.exe") != 0) {
                    if (HANDLE ev = OpenEventW(EVENT_MODIFY_STATE, FALSE, L"Local\\AirFrameXR_GameStarting")) { SetEvent(ev); CloseHandle(ev); ShimLog("start: told the desktop mirror to leave"); }
                    else if (GetLastError() == ERROR_ACCESS_DENIED) ShimLog("start: the desktop mirror's event refused access (error 5): it may stay on screen over this app");
                }
            }
            UpdateDebugDir();
            ShimLog("start: %s: host IPC open (%ls namespace, %s), client %s", exe, IpcNamespace(),
                    m_ipc.created ? "created here: the host has not started yet" : "host's objects",
                    m_ipc.state->host.clientConnected ? "connected" : "not connected yet");
            m_ipc.state->shim.shimAlive = 1;
            // Like SteamVR, wait for the headset (streaming client) before presenting a device.
            const double waitS = 20.0;
            const double t0 = QpcSeconds();
            while (!m_ipc.state->host.clientConnected && QpcSeconds() - t0 < waitS) {
                Sleep(50);
            }
            ShimLog("headset %s after %.1f s", m_ipc.state->host.clientConnected ? "ready" : "NOT connected (gave up waiting)", QpcSeconds() - t0);
            if (!m_ipc.state->host.clientConnected) {
                shimlog::General("WARN", "no headset connected after %.0f s: the game starts with default display settings%s", QpcSeconds() - t0,
                                 m_ipc.created ? " (the IPC block was created here: the host was not running, or runs in another namespace/elevation)" : "");
            }
            UpdateDebugDir();
        }

        // initial: also the display rate and recommended resolution (fixed for the life of the app's session). Later reloads
        // (the host re-publishes the config when the headset sends new views, e.g. an IPD change) only take FoV and eye offsets.
        void LoadHostConfig(bool initial = true) {
            if (!m_ipc.state) {
                return;
            }
            const auto& h = m_ipc.state->host;
            m_hostConfigSeq = h.configSeq;
            if (h.encodingGamma > 0.1f && h.encodingGamma < 10.f) {
                m_encodingGamma = h.encodingGamma;
            }
            UpdateOutputGamma();
            if (initial && h.displayRateHz > 1) {
                m_displayRate = (float)h.displayRateHz;
                m_vsyncInterval = 1.0 / m_displayRate;
                m_photonsTime = 1.f / m_displayRate;
            }
            if (initial && h.eyeWidth > 0 && h.eyeHeight > 0) {
                m_recommendedResolution = {h.eyeWidth, h.eyeHeight};
            }
            for (int e = 0; e < 2; e++) {
                if (h.eyeFovTan[e][0] > 0) {
                    m_eyeFov[e].LeftTan = h.eyeFovTan[e][0];
                    m_eyeFov[e].RightTan = h.eyeFovTan[e][1];
                    m_eyeFov[e].UpTan = h.eyeFovTan[e][2];
                    m_eyeFov[e].DownTan = h.eyeFovTan[e][3];
                    m_eyePose[e].Position = {h.eyeOffset[e][0], h.eyeOffset[e][1], h.eyeOffset[e][2]};
                }
            }
            // The field of view the GAME is told: the headset's, with each edge scaled by the host's fovScale (outer = the side away from the nose, inner,
            // upper, lower; 1 = all of it). The composition above keeps the headset's FoV: a game layer rendered with the smaller one is mapped into the
            // frame by EyeHomography and the rest of the frame stays black. The recommended size follows the area (proportional in tangent space), so the game
            // renders fewer pixels, not the same pixels over less angle. VDXR reads both once, when the app starts: a change is taken by the next game.
            float sc[4];
            for (int k = 0; k < 4; k++) {
                sc[k] = (h.fovScale[k] >= 0.2f && h.fovScale[k] <= 1.f) ? h.fovScale[k] : 1.f;   // 0 / garbage = not restricted
            }
            double widthRatio = 0, heightRatio = 0;
            int measured = 0;
            for (int e = 0; e < 2; e++) {
                if (h.eyeFovTan[e][0] > 0) {
                    const float l = e == 0 ? sc[0] : sc[1], r = e == 0 ? sc[1] : sc[0];
                    const ovrFovPort& f = m_eyeFov[e];
                    m_gameFov[e].LeftTan = f.LeftTan * l;
                    m_gameFov[e].RightTan = f.RightTan * r;
                    m_gameFov[e].UpTan = f.UpTan * sc[2];
                    m_gameFov[e].DownTan = f.DownTan * sc[3];
                    widthRatio += (f.LeftTan * l + f.RightTan * r) / (f.LeftTan + f.RightTan);
                    heightRatio += (f.UpTan * sc[2] + f.DownTan * sc[3]) / (f.UpTan + f.DownTan);
                    measured++;
                }
            }
            const bool restricted = sc[0] < 1.f || sc[1] < 1.f || sc[2] < 1.f || sc[3] < 1.f;
            // not restricted: exactly what it always was (the recommended size is the stream's eye size, whatever its parity); the slider's ceiling is the
            // stream's eye size (1.4-foundation E4: the panel-reference ceiling above it is gone)
            if (initial && restricted && measured && h.eyeWidth > 0 && h.eyeHeight > 0) {
                const RenderSize rs = GameRenderSize(h.eyeWidth, h.eyeHeight, widthRatio / measured, heightRatio / measured, h.renderQuality);
                m_recommendedResolution = {rs.w, rs.h};
                {
                    shimlog::General("INFO", "field of view told to the game: outer %.0f%% inner %.0f%% upper %.0f%% lower %.0f%% of the headset's -> left eye L/R/U/D tan %.3f/%.3f/%.3f/%.3f, recommended %d x %d (stream %d x %d, render quality %.2f)",
                                     sc[0] * 100, sc[1] * 100, sc[2] * 100, sc[3] * 100, m_gameFov[0].LeftTan, m_gameFov[0].RightTan, m_gameFov[0].UpTan,
                                     m_gameFov[0].DownTan, m_recommendedResolution.w, m_recommendedResolution.h, h.eyeWidth, h.eyeHeight, h.renderQuality);
                }
            }
            if (initial && h.eyeWidth > 0 && h.eyeHeight > 0) {
                // what the app will be told (the host's run record reads it back)
                m_ipc.state->shim.recommendedW = m_recommendedResolution.w;
                m_ipc.state->shim.recommendedH = m_recommendedResolution.h;
            }
        }

        void CreateSbsRing() {
            if (!m_ipc.state || m_sbsWidth) {
                return;
            }
            const auto& h = m_ipc.state->host;
            if (h.eyeWidth <= 0 || h.eyeHeight <= 0) {
                return;
            }
            m_sbsWidth = (uint32_t)h.eyeWidth * 2;
            m_sbsHeight = (uint32_t)h.eyeHeight;
            const DXGI_FORMAT fmt = h.encodeBits == 10 ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM;

            D3D11_TEXTURE2D_DESC desc{};
            desc.Width = m_sbsWidth;
            desc.Height = m_sbsHeight;
            desc.MipLevels = 1;
            desc.ArraySize = 1;
            desc.Format = fmt;
            desc.SampleDesc.Count = 1;
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
            desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED;
            for (int i = 0; i < airframexr_ipc::kSlots; i++) {
                winrt::check_hresult(m_submissionDevice->CreateTexture2D(&desc, nullptr, m_sbsTex[i].ReleaseAndGetAddressOf()));
                winrt::check_hresult(m_submissionDevice->CreateRenderTargetView(
                    m_sbsTex[i].Get(), nullptr, m_sbsRTV[i].ReleaseAndGetAddressOf()));
                ComPtr<IDXGIResource> res;
                winrt::check_hresult(m_sbsTex[i].As(&res));
                HANDLE shared = nullptr;
                winrt::check_hresult(res->GetSharedHandle(&shared));
                m_ipc.state->shim.slotHandle[i] = (uint64_t)(uintptr_t)shared;
            }
            {
                // linear-light FP16 intermediate for multi-layer frames
                D3D11_TEXTURE2D_DESC ld{};
                ld.Width = m_sbsWidth;
                ld.Height = m_sbsHeight;
                ld.MipLevels = 1;
                ld.ArraySize = 1;
                ld.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
                ld.SampleDesc.Count = 1;
                ld.Usage = D3D11_USAGE_DEFAULT;
                ld.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
                winrt::check_hresult(m_submissionDevice->CreateTexture2D(&ld, nullptr, m_linearTex.ReleaseAndGetAddressOf()));
                winrt::check_hresult(m_submissionDevice->CreateRenderTargetView(m_linearTex.Get(), nullptr, m_linearRTV.ReleaseAndGetAddressOf()));
                D3D11_SHADER_RESOURCE_VIEW_DESC lsd{};   // an array view: LayerPS samples Texture2DArray (slice 0 here)
                lsd.Format = ld.Format;
                lsd.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2DARRAY;
                lsd.Texture2DArray.MipLevels = 1;
                lsd.Texture2DArray.ArraySize = 1;
                winrt::check_hresult(m_submissionDevice->CreateShaderResourceView(m_linearTex.Get(), &lsd, m_linearSRV.ReleaseAndGetAddressOf()));
            }
            D3D11_QUERY_DESC qd{D3D11_QUERY_EVENT, 0};
            winrt::check_hresult(m_submissionDevice->CreateQuery(&qd, m_doneQuery.ReleaseAndGetAddressOf()));
            ShimLog("ring: encoding gamma %.2f; %u x %u %s-bit, %.2f Hz, fov L(%.3f %.3f %.3f %.3f) R(%.3f %.3f %.3f %.3f) tan", m_encodingGamma, m_sbsWidth, m_sbsHeight,
                    h.encodeBits == 10 ? "10" : "8", m_displayRate, m_eyeFov[0].LeftTan, m_eyeFov[0].RightTan, m_eyeFov[0].UpTan,
                    m_eyeFov[0].DownTan, m_eyeFov[1].LeftTan, m_eyeFov[1].RightTan, m_eyeFov[1].UpTan, m_eyeFov[1].DownTan);
            MemoryBarrier();
            m_ipc.state->shim.frameCounter = 0;
        }

        std::string GetManufacturerName() const override {
            return "Virtual Desktop";
        }

        std::string GetModelNumber() const override {
            return "Emulated Device";
        }

        LUID GetAdapterLuid() const override {
            return m_adapterLuid;
        }

        float GetDisplayRate() const override {
            return m_displayRate;
        }

        ovrSizei GetRecommendedResolution() const override {
            return m_recommendedResolution;
        }

        ovrFovPort GetEyeFov(ovrEyeType eye) const override {
            return m_gameFov[eye];   // the game's (restricted) field of view; composition uses m_eyeFov
        }

        ovrPosef GetEyePose(ovrEyeType eye) const override {
            std::shared_lock lock(m_hmdPoseMutex);
            return m_eyePose[eye];
        }

        void SetStageTracking(bool useStage) override {
            m_useStageTracking = useStage;
        }

        bool IsStageTracking() const override {
            return m_useStageTracking;
        }

        float GetEyeHeight() const override {
            // the user's standing eye height from the host (the launcher's "starting height"): VDXR adds it to the eye-level poses to make the floor-level
            // (STAGE / LOCAL_FLOOR) spaces, so games that think in absolute heights see the player at that height (read every locate: live)
            if (m_ipc.state) {
                const float h = m_ipc.state->host.eyeHeightM;
                if (h > 0.3f && h < 3.0f) {
                    return h;
                }
            }
            return OVR_DEFAULT_EYE_HEIGHT;
        }

        bool IsAswActive() const override {
            return false;
        }

        // H4. The host publishes the head and the hands under one seqlock (ipc.h headSeq: odd while its thread writes). A read that cannot get a
        // stable copy used to give up after 8 tries (well under a microsecond): with the writer preempted in mid-write the game then got the
        // stand-in pose for that call (the identity for the head: one frame rendered at the origin; "not tracked" for a hand: the controller
        // jumped to its place by the head). Now: the read retries for kPoseReadSpinS, and when that fails it returns the last pose that was read
        // successfully, which is what the game would have got had the host not published since (the same sample, extrapolated to the asked time).
        static constexpr double kPoseReadSpinS = 200e-6;
        // The last good read, shared by every thread that reads poses, without a lock: a seqlock of our own. A writer that finds another writer
        // at work (seq odd, or the compare-exchange lost) skips its store: the other thread is storing a read as fresh as its own, so no thread
        // ever waits here. Invariant: a reader uses a copy only when seq was even and unchanged around it, so it never returns a torn pose.
        struct KeptPose {
            std::atomic<uint32_t> seq{0};
            bool have{false};      // a read has succeeded
            bool tracked{false};   // (hands) the host said the hand was tracked at that read
            ovrPoseStatef pose{};
            uint64_t clientTsNs{0};
        };
        mutable KeptPose m_keptHead, m_keptHand[ovrHand_Count];
        mutable std::atomic<uint64_t> m_poseKeptHead{0}, m_poseKeptHand{0};   // reads answered from the kept pose (the frames statistics line)

        static void KeepPose(KeptPose& k, bool tracked, const ovrPoseStatef& pose, uint64_t clientTsNs) {
            uint32_t s = k.seq.load(std::memory_order_relaxed);
            if ((s & 1) || !k.seq.compare_exchange_strong(s, s + 1, std::memory_order_acquire)) {
                return;
            }
            k.have = true;
            k.tracked = tracked;
            k.pose = pose;
            k.clientTsNs = clientTsNs;
            k.seq.store(s + 2, std::memory_order_release);
        }

        // False when nothing was kept yet (or a writer was at work on each of the few tries: the caller's stand-in, as before H4).
        static bool TakeKeptPose(const KeptPose& k, bool& tracked, ovrPoseStatef& pose, uint64_t& clientTsNs) {
            for (int attempt = 0; attempt < 8; attempt++) {
                const uint32_t s = k.seq.load(std::memory_order_acquire);
                if (s & 1) {
                    _mm_pause();
                    continue;
                }
                const bool have = k.have, wasTracked = k.tracked;
                const ovrPoseStatef p = k.pose;
                const uint64_t ts = k.clientTsNs;
                if (k.seq.load(std::memory_order_acquire) != s) {
                    continue;
                }
                if (!have) {
                    return false;
                }
                tracked = wasTracked;
                pose = p;
                clientTsNs = ts;
                return true;
            }
            return false;
        }

        // One more try at the host's seqlock? The first failure starts the clock (no clock read on the normal path), later ones compare with it.
        static bool PoseRetry(double& t0) {
            const double now = QpcSeconds();
            if (t0 == 0.0) {
                t0 = now;
            } else if (now - t0 > kPoseReadSpinS) {
                return false;
            }
            _mm_pause();
            return true;
        }

        // Reads the host's latest head pose (seqlock) as an ovrPoseStatef stamped with the shim-clock receive time. False only when there is no
        // host, or before the first successful read (the caller's stand-in pose).
        bool ReadHostHead(ovrPoseStatef& out, uint64_t& clientTsNs) const {
            if (!m_ipc.state) {
                return false;
            }
            const auto& h = m_ipc.state->host;
            const volatile uint64_t& seq = h.headSeq;   // shared memory: read it afresh every time
            double t0 = 0.0;
            for (;;) {
                const uint64_t s1 = seq;
                if (s1 == 0) {
                    break;   // the host has published nothing yet: nothing to wait for
                }
                if (!(s1 & 1)) {
                    MemoryBarrier();
                    const airframexr_ipc::Pose p = h.head;
                    const double t = h.headHostTimeS;
                    const uint64_t ts = h.headClientTsNs;
                    float lv[3], av[3];
                    memcpy(lv, h.headLinVel, sizeof(lv));
                    memcpy(av, h.headAngVel, sizeof(av));
                    MemoryBarrier();
                    if (seq == s1) {
                        ovrPoseStatef pose{};
                        pose.ThePose.Orientation = {p.orientation[0], p.orientation[1], p.orientation[2], p.orientation[3]};
                        pose.ThePose.Position = {p.position[0], p.position[1], p.position[2]};
                        pose.LinearVelocity = {lv[0], lv[1], lv[2]};
                        pose.AngularVelocity = {av[0], av[1], av[2]};
                        pose.TimeInSeconds = t;
                        KeepPose(m_keptHead, true, pose, ts);
                        out = pose;
                        clientTsNs = ts;
                        return true;
                    }
                }
                if (!PoseRetry(t0)) {
                    break;
                }
            }
            bool tracked = false;
            if (TakeKeptPose(m_keptHead, tracked, out, clientTsNs)) {
                m_poseKeptHead.fetch_add(1, std::memory_order_relaxed);
                return true;
            }
            return false;
        }

        // Reads one hand from the host under the same seqlock as the head (no torn pose). False if the hand is not tracked (when the read
        // fails: if it was not at the last successful read, H4).
        bool ReadHostHand(int side, ovrPoseStatef& out) const {
            const auto& h = m_ipc.state->host;
            const volatile uint64_t& seq = h.headSeq;
            double t0 = 0.0;
            for (;;) {
                const uint64_t s1 = seq;
                if (!(s1 & 1)) {
                    MemoryBarrier();
                    const uint32_t valid = h.handValid[side];
                    const airframexr_ipc::Pose p = h.hand[side];
                    float lv[3], av[3];
                    memcpy(lv, h.handLinVel[side], sizeof(lv));
                    memcpy(av, h.handAngVel[side], sizeof(av));
                    const double t = h.headHostTimeS;
                    MemoryBarrier();
                    if (seq == s1) {
                        if (!valid) {
                            KeepPose(m_keptHand[side], false, ovrPoseStatef{}, 0);
                            return false;
                        }
                        out = {};
                        out.ThePose.Orientation = {p.orientation[0], p.orientation[1], p.orientation[2], p.orientation[3]};
                        out.ThePose.Position = {p.position[0], p.position[1], p.position[2]};
                        {
                            // ALVR (OpenVR Touch) -> LibOVR Touch pose convention, see ipc.h handOffsetQuat
                            const float* oq = h.handOffsetQuat[side];
                            if (oq[0] != 0.f || oq[1] != 0.f || oq[2] != 0.f || oq[3] != 0.f) {
                                const OVR::Quatf offQ(oq[0], oq[1], oq[2], oq[3]);
                                const OVR::Vector3f offP(h.handOffsetPos[side][0], h.handOffsetPos[side][1], h.handOffsetPos[side][2]);
                                const OVR::Quatf q = OVR::Quatf(out.ThePose.Orientation) * offQ;
                                out.ThePose.Orientation = q.Normalized();
                                out.ThePose.Position = OVR::Vector3f(out.ThePose.Position) + q.Rotate(offP);
                            }
                        }
                        out.LinearVelocity = {lv[0], lv[1], lv[2]};
                        out.AngularVelocity = {av[0], av[1], av[2]};
                        out.TimeInSeconds = t;
                        KeepPose(m_keptHand[side], true, out, 0);
                        return true;
                    }
                }
                if (!PoseRetry(t0)) {
                    break;
                }
            }
            bool tracked = false;
            ovrPoseStatef kept;
            uint64_t ts = 0;
            if (TakeKeptPose(m_keptHand[side], tracked, kept, ts)) {
                m_poseKeptHand.fetch_add(1, std::memory_order_relaxed);
                if (tracked) {
                    out = kept;
                }
                return tracked;
            }
            return false;
        }

        ovrPoseStatef GetHmdPose(double absTime) const override {
            ovrPoseStatef latched;
            uint64_t clientTs = 0;
            // The latest head sample. (Consuming the samples in order, with a wait or a predicted timestamp for a late one, was tried and
            // removed: against the real headset the "next" sample is often not there yet, 20-60 % of frames waited then repeated, and a
            // predicted timestamp matched one of the client's own only 16 % of the time; docs/PERFORMANCE_FINDINGS.md.)
            if (ReadHostHead(latched, clientTs)) {
                // Remember which client tracking sample the app is about to render with: the frame it submits
                // must carry this timestamp so the headset can reproject against the right pose.
                m_lastPoseClientTsNs = clientTs;
            } else {
                // no host, or no head pose read from it yet: the identity (H4: a read that fails later returns the last good pose instead)
                std::shared_lock lock(m_hmdPoseMutex);
                latched = m_hmdPose;
            }
            const ovrPoseStatef result = PropagatePose(latched, absTime);
            {
                std::lock_guard lock(m_lastHeadMutex);
#ifdef AIRFRAMEXR_TELEMETRY
                if (clientTs) {
                    m_readRing[m_readNext] = {clientTs, absTime, QpcSeconds(), latched.TimeInSeconds,
                        {latched.ThePose.Orientation.x, latched.ThePose.Orientation.y, latched.ThePose.Orientation.z, latched.ThePose.Orientation.w},
                        {latched.ThePose.Position.x, latched.ThePose.Position.y, latched.ThePose.Position.z}};
                    m_readNext = (m_readNext + 1) % 8;
                }
#endif
                m_lastHeadPose = result.ThePose;
                if (clientTs) {
                    // history of what the app read, for FrameClientTimestamp (skip exact repeats of the newest entry)
                    const OVR::Quatf q = result.ThePose.Orientation;
                    const PoseSample* newest = m_poseRingCount ? &m_poseRing[(m_poseRingHead + kPoseRing - 1) % kPoseRing] : nullptr;
                    if (!newest || newest->clientTsNs != clientTs || newest->displayTime != absTime ||
                        std::abs(newest->orientation.Dot(q)) < 0.9999999f) {
                        m_poseRing[m_poseRingHead] = {clientTs, q, absTime};
                        m_poseRingHead = (m_poseRingHead + 1) % kPoseRing;
                        m_poseRingCount = std::min(m_poseRingCount + 1, kPoseRing);
                    }
                }
            }
            return result;
        }

        bool HasController(ovrHandType side) const override {
            std::shared_lock lock(m_controllerMutex);
            return m_controllerSides & (1 << side);
        }

        ovrPoseStatef GetControllerPose(ovrHandType side, double absTime) const override {
            ovrPoseStatef latched;
            const bool tracked = m_ipc.state && ReadHostHand(side, latched); // the headset tracks this controller
            if (tracked) {
                // pose from the host
            } else if (m_ipc.state) {
                // No tracked controller from the headset: hold the controllers at a fixed offset from the head.
                ovrPoseStatef head;
                uint64_t ts;
                if (!ReadHostHead(head, ts)) {
                    head = m_hmdPose;
                }
                latched = head;
                latched.ThePose = OVR::Posef(head.ThePose) * (side == ovrHand_Left ? k_HeadToLeftController : k_HeadToRightController);
            } else {
                std::shared_lock lock(m_controllerMutex);
                latched = m_controllerPose[side];
            }
            return PropagatePose(latched, absTime);
        }

        ovrInputState GetControllerButtons() const override {
            ovrInputState inputState = m_controllerButtons;
            if (m_ipc.state) {
                using namespace airframexr_ipc;
                const auto& h = m_ipc.state->host;
                unsigned int buttons = 0, touches = 0;
                for (uint32_t side = 0; side < ovrHand_Count; side++) {
                    const HandInput in = h.handInput[side];
                    const bool left = side == ovrHand_Left;
                    if (in.clicks & kClickPrimary) buttons |= left ? ovrButton_X : ovrButton_A;
                    if (in.clicks & kClickSecondary) buttons |= left ? ovrButton_Y : ovrButton_B;
                    if (in.clicks & kClickThumbstick) buttons |= left ? ovrButton_LThumb : ovrButton_RThumb;
                    if ((in.clicks & kClickMenu) && left) buttons |= ovrButton_Enter;
                    if ((in.clicks & kClickSystem) && !left) buttons |= ovrButton_Home;
                    if (in.touches & kTouchPrimary) touches |= left ? ovrTouch_X : ovrTouch_A;
                    if (in.touches & kTouchSecondary) touches |= left ? ovrTouch_Y : ovrTouch_B;
                    if (in.touches & kTouchThumbstick) touches |= left ? ovrTouch_LThumb : ovrTouch_RThumb;
                    if (in.touches & kTouchTrigger) touches |= left ? ovrTouch_LIndexTrigger : ovrTouch_RIndexTrigger;
                    if (in.touches & kTouchThumbrest) touches |= left ? ovrTouch_LThumbRest : ovrTouch_RThumbRest;
                    inputState.IndexTriggerRaw[side] = in.trigger;
                    inputState.HandTriggerRaw[side] = in.squeeze;
                    inputState.ThumbstickRaw[side] = {in.stickX, in.stickY};
                }
                inputState.Buttons = buttons;
                inputState.Touches = touches;
                inputState.TimeInSeconds = QpcSeconds();
            }
            for (uint32_t side = 0; side < ovrHand_Count; side++) {
                inputState.IndexTrigger[side] = inputState.IndexTriggerNoDeadzone[side] =
                    inputState.IndexTriggerRaw[side];
                inputState.HandTrigger[side] = inputState.HandTriggerNoDeadzone[side] = inputState.HandTriggerRaw[side];
                inputState.Thumbstick[side] = inputState.ThumbstickNoDeadzone[side] = inputState.ThumbstickRaw[side];
            }
            return inputState;
        }

        void SetControllerVibration(ovrHandType side, float frequency, float amplitude) override {
            // VDXR re-asserts the current vibration every sync; the host turns changes into ALVR haptic pulses.
            if (m_ipc.state && (side == ovrHand_Left || side == ovrHand_Right)) {
                auto& hap = m_ipc.state->shim.haptic[side];
                hap.frequency = frequency;
                hap.amplitude = amplitude;
                MemoryBarrier();
                hap.seq++;
            }
        }

      private:
        std::thread m_serverThread;
        std::atomic<bool> m_terminateServerThread = false;

        LUID m_adapterLuid{};
        ComPtr<ID3D11Device> m_submissionDevice;
        ComPtr<ID3D11DeviceContext> m_submissionContext;
        ComPtr<ID3D11VertexShader> m_reprojectVS;
        ComPtr<ID3D11PixelShader> m_reprojectPS;
        ComPtr<ID3D11VertexShader> m_layerVS;
        ComPtr<ID3D11PixelShader> m_layerPS;
        ComPtr<ID3D11PixelShader> m_layerCubePS;
        ComPtr<ID3D11Buffer> m_layerConstantsBuffer;
        ComPtr<ID3D11RasterizerState> m_noCullState;
        // H1, the layer-rectangle path (LayerRectPlan)
        ComPtr<ID3D11RasterizerState> m_noCullScissorState;   // m_noCullState with the scissor test
        ComPtr<ID3D11DeviceContext1> m_submissionContext1;    // ClearView
        bool m_layerRect{false};                              // OVRSHIM_LAYER_RECT (unset / 0 = two passes over the whole frame, as before; 1 = on)
        float m_layerRectShare{0.5f};                         // the largest share of an eye the rectangle may take (OVRSHIM_LAYER_RECT=2..100, percent)
        uint64_t m_composeOnePass{0}, m_composeRect{0}, m_composeTwoPass{0};   // frames composed by each path (the frames statistics line)
        static constexpr int kCylinderSegments = 64;          // cylinder tessellation (ComposeLayers and LayerPixelBound)
        ComPtr<ID3D11Texture2D> m_linearTex;
        ComPtr<ID3D11RenderTargetView> m_linearRTV;
        ComPtr<ID3D11ShaderResourceView> m_linearSRV;
        mutable std::mutex m_lastHeadMutex;
        mutable ovrPosef m_lastHeadPose = OVR::Posef::Identity();
        ComPtr<ID3D11Buffer> m_constantsBuffer;
        ComPtr<ID3D11DepthStencilState> m_noDepthTestState;
        ComPtr<ID3D11BlendState> m_blendState;
        ComPtr<ID3D11SamplerState> m_linearSampler;

        float m_displayRate{};
        float m_photonsTime{0};
        float m_outputGamma{1.f};   // exponent written into the stream: 1 / (encoding gamma * user gamma)
        float m_encodingGamma{1.f}; // negotiated ALVR encoding gamma
        uint32_t m_hostConfigSeq = 0;
        ovrSizei m_recommendedResolution{};
        ovrFovPort m_eyeFov[ovrEye_Count]{};   // the headset's: the stream frame's field of view (composition target, what the client maps the frame over)
        ovrFovPort m_gameFov[ovrEye_Count]{};  // what the game is told (GetEyeFov): the headset's restricted per edge by the host's fovScale, see LoadHostConfig
        bool m_useStageTracking{false};

        mutable std::shared_mutex m_swapchainMutex;
        std::unordered_set<void*> m_swapchains;
        ComPtr<ID3D11RenderTargetView> m_mirrorRTV;
        uint32_t m_mirrorWidth{0};
        uint32_t m_mirrorHeight{0};

        mutable std::shared_mutex m_controllerMutex;
        uint32_t m_controllerSides{0};
        ovrPoseStatef m_controllerPose[ovrHand_Count]{{OVR::Posef::Identity()}, {OVR::Posef::Identity()}};
        ovrInputState m_controllerButtons{};

        mutable std::shared_mutex m_hmdPoseMutex;
        ovrPoseStatef m_hmdPose{OVR::Posef::Identity()};
        ovrPosef m_eyePose[ovrEye_Count]{OVR::Posef::Identity(), OVR::Posef::Identity()};

        mutable std::mutex m_frameMutex;
        long long m_lastSignaledVsync{};
        double m_prevHostTickS{0.0};
#ifdef AIRFRAMEXR_TELEMETRY   // the frame trace's record of the poses the app read (guarded by m_lastHeadMutex)
        struct PoseRead { uint64_t ts; double absTime, tRead, tArrive; float sq[4], sp[3]; };
        mutable PoseRead m_readRing[8]{};
        mutable int m_readNext{0};
#endif
        mutable std::mutex m_displayMutex;
        std::atomic<bool> m_rsDisplayTimeOwned{false};
        long long m_lastWaitedFrame{};
        std::atomic<bool> m_submittedSinceWait{false};
        uint64_t m_waitCalls{0}, m_waitWaited{0}, m_waitRepeatedIndex{0}, m_waitTimeouts{0};
        double m_statT0{0};
        long long m_statTicks0{0};
        std::atomic<uint32_t> m_vsyncFromHost{0}, m_vsyncTimeouts{0};
        std::string m_lastLayerSig;
        double m_lastLayerLogS{0};
        int m_layerLogs{0};
        uint64_t m_layerHash{0};                   // LogLayersIfChanged: the hash of the layout whose text was last compared equal or logged
        bool m_layerHashValid{false};
        std::atomic<uint32_t> m_swapchainGen{0};   // swapchains created + destroyed (a new swapchain can reuse a destroyed one's address)
        double m_nextFramePredictedDisplayTime{0.0};
        double m_vsyncInterval{1.0 / 72.0}; // latest tick-to-tick interval (host-scheduled), nominal until the host reports one
        std::condition_variable m_frameVsync;

        // Host IPC and the composed side-by-side frame ring.
        airframexr_ipc::Ipc m_ipc{};
        mutable std::atomic<uint64_t> m_lastPoseClientTsNs{0};
        uint64_t m_framesPublished{0}; // frames handed to the host (frameCounter)
        uint64_t m_framesSubmitted{0}; // frames composed (picks the ring slot)
        // Running start (see WaitForVsync): the app is released appTime + margin before the host's next compositor boundary.
        std::atomic<double> m_lastReleaseS{0.0};   // shim clock when WaitForVsync last released the app
        // the releases not yet matched to a composed frame, oldest first (frames are composed in release order): the frame's own release
        // for its cost (release -> GPU done) and CPU time, right for a pipelined engine too
        std::mutex m_releaseQueueMutex;
        std::deque<double> m_releaseQueue;
        double TakeFrameRelease() {
            std::lock_guard rq(m_releaseQueueMutex);
            if (m_releaseQueue.empty()) {
                return m_lastReleaseS.load();
            }
            const double r = m_releaseQueue.front();
            m_releaseQueue.pop_front();
            return r;
        }
        // H5 (WaitForVsync): the release time is met by a sleep that stops kReleaseSleepMarginS short of it, then a spin of at most kReleaseSpinMaxS
        static constexpr double kReleaseSleepMarginS = 0.001, kReleaseSpinMaxS = 0.0015;
        bool m_preciseRelease{true};               // OVRSHIM_PRECISE_RELEASE (0 = the millisecond-granular wait alone, as before)
        uint64_t m_capHolds{0};                    // releases the fps cap (ipc appMinPeriodUs) pushed past their boundary
        ovrPosef m_dupLastPose[2]{};               // render poses of the previous submitted frame (duplicate-frame check, SubmitFrame)
        bool m_dupPoseValid{false};
        uint32_t m_dupWinTotal{0}, m_dupWinSeen{0}, m_dupPatternWindows{0};
        std::atomic<int> m_dupPerReal{0};          // confirmed duplicate pattern: extra submits per real frame (1 or 2), 0 = none (the fix idles)
        std::atomic<int> m_freeBudget{0};          // waits after the last real submit that return at once (WaitForVsync)
        uint64_t m_freeWaits{0};                   // waits of a duplicate cycle returned at once (pacing fix)
        bool m_vdxrInfoNoneLogged{false};          // the "no per-frame facts from the runtime" line was printed once (vdxrinfo)
        uint64_t m_dupSeen{0}, m_dupDropped{0};    // submits the repeat decision called repeats / dropped (always 0 since 2026-11-24: nothing is dropped; kept for the log format)
        // frame-identity lab (ipc labIdentity, SubmitFrame; the identity statistics line): submits, those without runtime facts or with several,
        // same poses with an image released, new poses with nothing released, and the ones arm 2 sent with the previous frame's timestamp
        uint64_t m_idSubmits{0}, m_idNoFacts{0}, m_idMultiFacts{0}, m_idSamePoseReleased{0}, m_idStalePose{0}, m_idRestamped{0};
        uint64_t m_idLastTs{0};                    // the timestamp the previous published frame left with
        bool m_idHaveLastTs{false};
        std::atomic<double> m_appTimeS{0.004};     // envelope of release -> frame GPU-complete (published), seconds
        long long m_lastTargetBoundary{0};         // boundary (tick index) the last release aimed at: one release per boundary
        double m_latestTickS{0.0};                 // shim-clock time of the host's latest display tick (under m_frameMutex)
        std::atomic<uint64_t> m_releases{0}, m_releasesLate{0}, m_slotBusyWaits{0};
        uint64_t m_gpuThrottleTimeouts{0};
        uint64_t m_gateHolds{0}, m_gateSuppressed{0}; // intake gate (WaitForVsync): releases skipped for a standing host queue, standing seen while quiet
        long long m_gateQuietUntil{0};                 // boundary index until which the gate stays quiet after a skip (its effect is still in flight)
        uint32_t m_nextSlot{0};                    // round-robin position of PickSlot
        std::atomic<uint32_t> m_lastPublishedSlot{0xFFFFFFFFu};
        // head poses the app read, with their client timestamps (guarded by m_lastHeadMutex)
        struct PoseSample {
            uint64_t clientTsNs;
            OVR::Quatf orientation;
            double displayTime; // the absTime the app asked the pose for (its frame's predicted display time)
        };
        uint64_t m_tsByDisplayTime{0}; // frames matched through SensorSampleTime (FrameClientTimestamp)
        // matching diagnostics since the last stats line: residual angle of the match (millidegrees), which sample was picked
        // (0 = the newest the app had read), its age behind the newest, and how many recorded poses tied with it
        std::vector<float> m_diagAngleMdeg, m_diagAgeMs;
        uint32_t m_diagPickIdx[4]{};   // picked sample index 0, 1, 2, 3+
        uint32_t m_diagTies[3]{};      // 1, 2, 3+ poses within the tie window
        uint32_t m_diagNoDisplayTime{0}; // no recorded pose for the frame's display time
        uint32_t m_diagSameTs{0};        // frames stamped with the previous frame's timestamp (the client may skip those)
        uint64_t m_diagPrevTs{0};
        static constexpr size_t kPoseRing = 256;
        mutable PoseSample m_poseRing[kPoseRing]{};
        mutable size_t m_poseRingHead{0};
        mutable size_t m_poseRingCount{0};
        uint64_t m_lastFrameTsNs{0}; // timestamp of the previous frame (frames never go back in time)
        // async publish: frames composed but not yet GPU-complete, oldest first
        struct PendingFrame {
            uint32_t slot;
            uint64_t clientTs;
            double composeStart;
            double releaseS; // when WaitForVsync released the app for this frame (running-start envelope)
            FrameTraceRow tr;
            float renderQ[2][4]; // per-eye render orientation (ipc frameRenderQuat), identity when there is no projection layer
            bool hasProjection;
            double displayS;                   // the display time the app rendered for (shim clock), 0 when there is no projection layer
        };
        ComPtr<IDXGIDevice2> m_dxgiDevice2;
        HANDLE m_gpuDone[airframexr_ipc::kSlots]{};
        std::thread m_publishThread;
        std::mutex m_publishMutex;
        std::condition_variable m_publishCv;
        std::deque<PendingFrame> m_publishQueue;
        bool m_stopPublisher{false};
        uint32_t m_sbsWidth{0};
        uint32_t m_sbsHeight{0};
        ComPtr<ID3D11Texture2D> m_sbsTex[airframexr_ipc::kSlots];
        ComPtr<ID3D11RenderTargetView> m_sbsRTV[airframexr_ipc::kSlots];
        ComPtr<ID3D11Query> m_doneQuery;
    };

} // namespace

namespace ovrnull::driver {

    IDriver* CreateDriver() {
        return new HostDriver();
    }

} // namespace ovrnull::driver

// Audio endpoints. VDXR answers XR_OCULUS_audio_device_guid with ovr_GetAudioDeviceOutGuidStr. Unity's OpenXR plugin calls
// it every frame and looks the string up among the Windows endpoints; OVRNull's stub returned an empty string (and zeroed
// only sizeof(pointer) bytes), the lookup failed every frame ("[XR] GetAduioDeviceGUIDFromIDString Failed.") and its
// failure path corrupted the heap after a while (Unity games crashing in UnityOpenXR -> MMDevAPI -> PropVariantClear).
// The headset's audio is ALVR's capture of the Windows default output, so that endpoint is the right answer; the default
// input is the one ALVR's microphone feeds. tools/remote/build_shim.ps1 removes OVRNull's versions of these two functions.
namespace {
    struct EndpointIdCache {
        std::mutex mutex;
        std::wstring id;
        ULONGLONG at{0};
    };

    // IMMDevice::GetId of the default endpoint for `flow`, refreshed at most once a second (callers poll every frame).
    std::wstring DefaultEndpointId(EDataFlow flow) {
        static EndpointIdCache caches[2];
        auto& c = caches[flow == eCapture ? 1 : 0];
        std::lock_guard lock(c.mutex);
        const ULONGLONG now = GetTickCount64();
        if (c.at != 0 && now - c.at < 1000) {
            return c.id;
        }
        c.at = now;
        const HRESULT init = CoInitializeEx(nullptr, COINIT_MULTITHREADED); // RPC_E_CHANGED_MODE: the thread already has COM
        std::wstring id;
        {
            ComPtr<IMMDeviceEnumerator> enumerator;
            ComPtr<IMMDevice> device;
            LPWSTR raw = nullptr;
            if (SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, IID_PPV_ARGS(&enumerator))) &&
                SUCCEEDED(enumerator->GetDefaultAudioEndpoint(flow, eConsole, &device)) && SUCCEEDED(device->GetId(&raw))) {
                id = raw;
                CoTaskMemFree(raw);
            }
        }
        if (SUCCEEDED(init)) {
            CoUninitialize();
        }
        if (id != c.id) {
            shimlog::Debug("audio: default %s endpoint %s", flow == eCapture ? "input" : "output",
                           id.empty() ? "(none)" : shimlog::Utf8(id).c_str());
        }
        c.id = id;
        return id;
    }

    ovrResult CopyEndpointId(EDataFlow flow, WCHAR* buffer) {
        if (!buffer) {
            return ovrError_InvalidParameter;
        }
        ZeroMemory(buffer, OVR_AUDIO_MAX_DEVICE_STR_SIZE * sizeof(WCHAR));
        const std::wstring id = DefaultEndpointId(flow);
        // no endpoint: an empty string, as before (an error would make VDXR fail the OpenXR call every frame)
        if (!id.empty() && id.size() < OVR_AUDIO_MAX_DEVICE_STR_SIZE) {
            wcsncpy_s(buffer, OVR_AUDIO_MAX_DEVICE_STR_SIZE, id.c_str(), _TRUNCATE);
        }
        return ovrSuccess;
    }
} // namespace

OVR_PUBLIC_FUNCTION(ovrResult) ovr_GetAudioDeviceOutGuidStr(WCHAR deviceOutStrBuffer[OVR_AUDIO_MAX_DEVICE_STR_SIZE]) {
    return CopyEndpointId(eRender, deviceOutStrBuffer);
}

OVR_PUBLIC_FUNCTION(ovrResult) ovr_GetAudioDeviceInGuidStr(WCHAR deviceInStrBuffer[OVR_AUDIO_MAX_DEVICE_STR_SIZE]) {
    return CopyEndpointId(eCapture, deviceInStrBuffer);
}
