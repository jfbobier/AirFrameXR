// Windows helpers to create-or-open the named IPC objects. Used by OVRShim and by the host's C++ library.
// The objects get a permissive DACL and a Low mandatory label so a non-elevated (medium integrity) OpenXR app can
// share them with an elevated host (SSH sessions are elevated; the OpenXR loader ignores XR_RUNTIME_JSON when elevated).
#pragma once
#include "ipc.h"
#include <windows.h>
#include <sddl.h>
#include <string>

namespace airframexr_ipc {

struct Ipc {
    HANDLE map = nullptr;
    IpcState* state = nullptr;
    HANDLE vsync = nullptr;
    HANDLE frame = nullptr;
    bool created = false; // this process created the mapping (zero-initialized by the OS)
    // the host's reader only (process-local, not in the block; 2.0.5, audit 2026-12-17 T1): each slot's shared handle as it stood when the frame held on
    // that slot was read (a new app writes its own table when it takes the ring: a frame of the app before, still held, keeps its own texture), and the
    // writer and the counter of the last frame read (a new app's frames count from 1 again: its frame 1 is not the old app's frame 1)
    uint64_t takenHandle[kSlots] = {};
    uint64_t lastWriter = 0, lastCounter = 0;
};

inline std::wstring SessionPrefix() {
    wchar_t buf[128];
    DWORD n = GetEnvironmentVariableW(L"OVRSHIM_SESSION", buf, 128);
    return (n > 0 && n < 128) ? std::wstring(buf) : std::wstring(L"AirFrameXR");
}

inline void CloseIpc(Ipc& ipc) {
    if (ipc.state) UnmapViewOfFile(ipc.state);
    if (ipc.map) CloseHandle(ipc.map);
    if (ipc.vsync) CloseHandle(ipc.vsync);
    if (ipc.frame) CloseHandle(ipc.frame);
    ipc = {};
}

// Namespace the objects ended up in ("Global\\" or "Local\\"), for logs.
inline const wchar_t*& IpcNamespace() {
    static const wchar_t* ns = L"";
    return ns;
}

inline bool OpenIpc(Ipc& ipc) {
    SECURITY_ATTRIBUTES sa{sizeof(sa), nullptr, FALSE};
    PSECURITY_DESCRIPTOR sd = nullptr;
    if (ConvertStringSecurityDescriptorToSecurityDescriptorW(L"D:(A;;GA;;;WD)S:(ML;;NW;;;LW)", SDDL_REVISION_1, &sd, nullptr))
        sa.lpSecurityDescriptor = sd;

    // Global\ is needed when host and app run in different Windows sessions (harness: elevated SSH host); creating there needs
    // SeCreateGlobalPrivilege (elevated), opening does not. An elevated process can therefore create a private Global\ object
    // that a non-elevated peer never sees (it uses Local\): so first look for objects that already EXIST in either
    // namespace, and only create one (Global\ if allowed, else Local\) when the other side has not started yet.
    const wchar_t* order[2] = {L"Global\\", L"Local\\"};
    int existing = -1;
    for (int k = 0; k < 2 && existing < 0; k++) {
        if (HANDLE h = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, (std::wstring(order[k]) + SessionPrefix() + L"_State").c_str())) {
            CloseHandle(h);
            existing = k;
        }
    }
    for (int k = 0; k < 2; k++) {
        if (existing >= 0 && k != existing) {
            continue;
        }
        const wchar_t* ns = order[k];
        const std::wstring p = std::wstring(ns) + SessionPrefix();
        ipc.map = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(IpcState), (p + L"_State").c_str());
        if (!ipc.map) {
            continue;
        }
        ipc.created = GetLastError() != ERROR_ALREADY_EXISTS;
        IpcNamespace() = ns;
        ipc.state = (IpcState*)MapViewOfFile(ipc.map, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(IpcState));
        if (ipc.state && (ipc.state->magic != kMagic || ipc.state->version != kVersion)) {
            if (ipc.created || ipc.state->magic == 0) {
                ipc.state->magic = kMagic;
                ipc.state->version = kVersion;
            } else {
                UnmapViewOfFile(ipc.state);
                ipc.state = nullptr; // incompatible version: refuse
            }
        }
        ipc.vsync = CreateEventW(&sa, FALSE, FALSE, (p + L"_Vsync").c_str());
        ipc.frame = CreateEventW(&sa, FALSE, FALSE, (p + L"_Frame").c_str());
        if (ipc.state && ipc.vsync && ipc.frame) {
            break;
        }
        CloseIpc(ipc);
    }
    if (sd) LocalFree(sd);
    return ipc.state && ipc.vsync && ipc.frame;
}

// ---- who writes the frame ring (ipc.h ShimToHost::ringWriter, IPC 43) ------------------------------------------------------
// The frame fields are a seqlock with one writer, and the block outlives every process that maps it. Two things went wrong without an
// owner: a game killed in the middle of a publication left the sequence odd for the next game (whose publications, two increments each,
// then all ended odd: the host read no frame until it restarted), and two apps alive at once (the desktop mirror on its way out, a game
// on its way in) both wrote the fields. With an owner: a starting app waits for the previous one to go, then takes the ring; the
// previous one gone means it is the only writer, so it may put the sequence right; and an app that lost the ring stops publishing.
inline uint64_t RingToken(HANDLE process, DWORD pid) {
    FILETIME created{}, exited{}, kernel{}, user{};
    const uint32_t low = GetProcessTimes(process, &created, &exited, &kernel, &user) ? (created.dwLowDateTime | 1u) : 1u;   // never 0
    return ((uint64_t)pid << 32) | low;
}
inline uint64_t RingTokenSelf() { return RingToken(GetCurrentProcess(), GetCurrentProcessId()); }

// Is the process a token names still running? (A process we may not open, another elevation, exists: yes.)
inline bool RingWriterAlive(uint64_t token) {
    if (!token) return false;
    const DWORD pid = (DWORD)(token >> 32);
    HANDLE h = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!h) return GetLastError() == ERROR_ACCESS_DENIED;
    const bool alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT && RingToken(h, pid) == token;
    CloseHandle(h);
    return alive;
}

// Takes the frame ring for the process `me` names, waiting up to waitMs for the previous writer to go (it was told to leave when this
// app started). True: the previous writer is gone (no token, its process ended, or it was this process): this is the only writer, and the
// frame fields are in a known state (the sequence even, the counter 0: "nothing published yet"). False: the previous writer was still
// running at the end of the wait. The ring is taken all the same (the newest app wins; the other stops publishing when it sees the
// token), the counter is 0, but the sequence is left as it is: that writer may be in the middle of a publication.
inline bool TakeFrameRing(IpcState& st, uint64_t me, DWORD waitMs) {
    auto* token = (volatile LONG64*)&st.shim.ringWriter;
    const DWORD t0 = GetTickCount();
    for (;;) {
        const uint64_t cur = (uint64_t)*token;
        const bool gone = cur == me || !RingWriterAlive(cur);
        if (!gone && GetTickCount() - t0 < waitMs) { Sleep(10); continue; }
        if ((uint64_t)InterlockedCompareExchange64(token, (LONG64)me, (LONG64)cur) != cur) continue;   // another app took it meanwhile: look again
        if (gone && (st.shim.frameSeq & 1)) st.shim.frameSeq++;   // a writer that died in the middle of a publication
        MemoryBarrier();
        st.shim.frameCounter = 0;
        return gone;
    }
}
inline bool OwnsFrameRing(const IpcState& st, uint64_t me) { return (uint64_t) * (volatile LONG64*)&st.shim.ringWriter == me; }
// The app's session ends: the ring is nobody's (only if it is still this app's).
inline void LeaveFrameRing(IpcState& st, uint64_t me) { InterlockedCompareExchange64((volatile LONG64*)&st.shim.ringWriter, 0, (LONG64)me); }

inline double QpcSeconds() {
    static const double inv = [] { LARGE_INTEGER f; QueryPerformanceFrequency(&f); return 1.0 / (double)f.QuadPart; }();
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return (double)t.QuadPart * inv; // identical to ovrnull::utils::QpcToOvrTime
}

// The ring's owner, as its publication starts (2.0.5, audit 2026-12-17 T1): the sequence is even then, unless the app before it is in the middle
// of a publication. That app checked that it owned the ring just before this one took it (it then finishes within microseconds), or it stopped or
// died there: after a takeover at the end of TakeFrameRing's wait (the app before still running), then ended in the middle of a publication, the
// sequence stayed odd for good, every publication of the owner added two, and the host read none. Waits up to waitS for the other writer to finish;
// still odd, puts it right (a writer that comes back later can only make it odd again, and the owner's next publication puts it right again).
// True when it put it right. The owner's publishing thread only.
inline bool SettleFrameSeq(IpcState& st, double waitS) {
    auto seq = [&] { return *(volatile uint32_t*)&st.shim.frameSeq; };
    if (!(seq() & 1)) return false;
    const double t0 = QpcSeconds();
    while ((seq() & 1) && QpcSeconds() - t0 < waitS) YieldProcessor();
    if (!(seq() & 1)) return false;
    st.shim.frameSeq++;
    MemoryBarrier();
    return true;
}

} // namespace airframexr_ipc
