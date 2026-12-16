#!/usr/bin/env python3
"""The host as the reader of the shim's two rings in the IPC block, against models of the game side, in private memory: no game, no host,
no GPU. 2.0.4, from the audit of 2026-12-16 (findings R1, R2 and R10).

    python harness\\ipc_reader_check.py [checkout]        on Windows, with the Visual Studio C++ tools (the builder, or a laptop that has them)

1. The frame ring (nvenc/hostlib/nvh_ipc.cpp: nvh_ipc_take_frame, nvh_ipc_slot_busy, taken from the source as they are, compiled with the
   real ipc.h; the publisher is a model: two increments of frameSeq around the fields, as ovrshim/driver.cpp PublishFrame):
   - a frame read has its slot claimed in slotBusyMask when the read returns (the claim is inside the read);
   - a new game's empty ring (counter 0) leaves no claim behind;
   - a writer that dies in the middle of a publication: the next writer's frames are read again (at most the first two are lost), with the
     right counter and slot, and a second death flips back (2.0.3's reader: no frame until the host restarts);
   - a writer only descheduled in the middle of a publication (it finishes it later) does not change what the reader takes for stable.
2. The log ring (ovrshim/ipc.h: LogReserve, LogCommit, LogTake, the protocol both sides compile; IPC 43, no lock):
   - lines come out in order; a full ring refuses a message whole and counts its lines; nothing is overwritten;
   - a line reserved and never committed (its producer died in the middle of it) holds the next ones back until the host gives it up
     (kLogGiveUpS), then they go on and one line is counted lost; a slow producer that commits in time loses nothing;
   - four producer threads and a consumer: every message's lines arrive together and in order, each producer's messages in order, and
     lines taken + lines counted lost = lines sent.
Exit 0 = all pass.
"""
import os, subprocess as sp, sys, tempfile
from pathlib import Path

root = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
src = (root / "nvenc" / "hostlib" / "nvh_ipc.cpp").read_text(encoding="utf-8")


def function(name):
    first = src.index(name + "(")
    return src[src.rindex("\n", 0, first) + 1:src.index("\n}", first) + 2]


body = r'''
#include <cstdio>
#include "ipc_win.h"
using airframexr_ipc::Ipc;
''' + function("nvh_ipc_slot_busy") + "\n" + function("nvh_ipc_take_frame") + r'''
static int fails = 0;
static void check(const char* name, bool ok) { printf("%s %s\n", ok ? "PASS" : "FAIL", name); fails += ok ? 0 : 1; }
int main() {
    airframexr_ipc::IpcState state{};
    Ipc ipc{}; ipc.state = &state;
    ipc.frame = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    auto& x = state.shim;
    auto begin = [&](uint64_t id, uint32_t slot) { x.frameSeq++; MemoryBarrier(); x.frameSlot = slot; x.frameClientTsNs = id * 100; x.frameCounter = id; MemoryBarrier(); };
    auto end = [&]() { x.frameSeq++; SetEvent(ipc.frame); };
    auto publish = [&](uint64_t id, uint32_t slot) { begin(id, slot); end(); };
    uint64_t counter = 0, ts = 0; uint32_t slot = 0; double submit = 0;
    auto read = [&]() { return nvh_ipc_take_frame(&ipc, 0, &counter, &slot, &ts, &submit, nullptr, nullptr, nullptr, nullptr); };
    auto busy = [&](uint32_t s) { return (state.host.slotBusyMask >> s) & 1u; };

    publish(1, 1);
    check("a published frame is read", read() == 1 && counter == 1 && slot == 1 && ts == 100);
    check("its slot is claimed when the read returns", busy(1) == 1);
    check("nothing new: no frame, no other claim", read() == 0 && state.host.slotBusyMask == 2u);
    nvh_ipc_slot_busy(&ipc, 1, 0);

    // a new game's ring: the counter back to 0, the other fields still the last game's
    x.frameCounter = 0;
    check("an empty new ring reads nothing and leaves no claim", read() == 0 && state.host.slotBusyMask == 0u);

    // the writer dies in the middle of a publication (the sequence stays odd); the next game publishes from 1
    x.frameSeq++;
    x.frameCounter = 0; read();
    int got = 0; bool right = true;
    for (uint64_t i = 1; i <= 6; i++) {
        publish(i, (uint32_t)(i % 6));
        if (read()) { got++; right = right && counter == i && slot == (uint32_t)(i % 6) && busy(slot); nvh_ipc_slot_busy(&ipc, slot, 0); }
    }
    printf("after a writer died in mid-publication: %d of 6 frames read (sequence now %u)\n", got, x.frameSeq);
    check("frames are read again after a writer died in mid-publication (at most the first two lost)", got >= 4 && right);
    publish(7, 1);
    check("and the next one at once, with no claim left behind", read() == 1 && counter == 7 && state.host.slotBusyMask == 2u);
    nvh_ipc_slot_busy(&ipc, 1, 0);

    // a second death puts the parity back
    x.frameSeq++;
    x.frameCounter = 0; read();
    got = 0; right = true;
    for (uint64_t i = 1; i <= 6; i++) {
        publish(i, (uint32_t)(i % 6));
        if (read()) { got++; right = right && counter == i && slot == (uint32_t)(i % 6); nvh_ipc_slot_busy(&ipc, slot, 0); }
    }
    check("a second death in mid-publication recovers the same way", got >= 4 && right && state.host.slotBusyMask == 0u);

    // a writer descheduled in the middle of one publication (over 2 ms) finishes it: the stable parity must not change
    const uint32_t restParity = x.frameSeq & 1u;
    begin(8, 2);
    const int during = read();              // spins 2 ms, gives up
    Sleep(5);
    const int during2 = read();             // the same value still stands: waits for the event, no spin
    end();
    const int after = read();
    check("a publication that takes 5 ms is not read half-way", during == 0 && during2 == 0);
    check("and is read once finished", after == 1 && counter == 8 && slot == 2 && (x.frameSeq & 1u) == restParity);
    nvh_ipc_slot_busy(&ipc, 2, 0);
    publish(9, 3);
    check("the reader's stable parity did not change", read() == 1 && counter == 9 && slot == 3);
    CloseHandle(ipc.frame);
    printf("ipc_reader_check (frame ring): %s\n", fails ? "FAIL" : "PASS");
    return fails ? 1 : 0;
}
'''
log_body = r"""
#include <chrono>
#include <cstdio>
#include <cstring>
#include <thread>
#include <vector>
#include "ipc.h"
using namespace airframexr_ipc;
static int fails = 0;
static void check(const char* name, bool ok) { printf("%s %s\n", ok ? "PASS" : "FAIL", name); fails += ok ? 0 : 1; }
struct Line { uint32_t level = 0, pid = 0; char stamp[24] = {}, comp[32] = {}, text[192] = {}; };
static LogRing r{};
static bool put(uint32_t pid, const char* text, uint32_t count) {
    uint32_t first = 0;
    if (!LogReserve(r, count, first)) return false;
    for (uint32_t k = 0; k < count; k++) {
        LogSlot& s = LogSlotOf(r, first + k);
        s.pid = pid; s.level = k;
        snprintf(s.stamp, sizeof s.stamp, "stamp"); snprintf(s.comp, sizeof s.comp, "comp");
        snprintf(s.text, sizeof s.text, "%s", text);
        LogCommit(r, first + k);
    }
    return true;
}
int main() {
    LogWait w; Line l;
    auto take = [&](double now) { return LogTake(r, w, now, &l.level, &l.pid, l.stamp, l.comp, l.text); };
    auto is = [&](const char* t) { return strcmp(l.text, t) == 0; };

    put(1, "a", 1); put(1, "b", 1);
    bool order = take(0) == 1 && is("a") && l.pid == 1 && strcmp(l.stamp, "stamp") == 0 && strcmp(l.comp, "comp") == 0;
    order = order && take(0) == 1 && is("b") && take(0) == 0;
    check("lines come out in order, whole", order);

    int took = 0;
    for (int i = 0; i < 300; i++) took += put(1, "x", 1) ? 1 : 0;
    check("a full ring refuses the lines it has no room for and counts them", took == (int)kLogSlots && r.dropped.load() == 300 - kLogSlots);
    take(0); take(0);                                   // room for two
    const uint32_t d0 = r.dropped.load();
    check("a message that does not fit whole is refused whole", !put(1, "three", 3) && r.dropped.load() == d0 + 3 && put(1, "two", 2));
    int drained = 0, xs = 0, twos = 0;
    while (take(0) == 1) { drained++; xs += is("x") ? 1 : 0; twos += is("two") ? 1 : 0; }
    check("nothing was overwritten in the full ring", drained == (int)kLogSlots && xs == (int)kLogSlots - 2 && twos == 2);

    uint32_t dead = 0;
    LogReserve(r, 1, dead);                             // its producer dies before the commit
    put(2, "after", 1);
    const uint32_t d1 = r.dropped.load();
    check("a line never committed holds the next one back", take(10.0) == 0 && take(10.0 + kLogGiveUpS * 0.8) == 0);
    check("until the host gives it up: the next one goes on, one line counted lost", take(10.0 + kLogGiveUpS * 1.2) == 1 && is("after") && r.dropped.load() == d1 + 1);

    uint32_t slow = 0;
    LogReserve(r, 1, slow);
    put(2, "behind", 1);
    const bool held = take(20.0) == 0;
    snprintf(LogSlotOf(r, slow).text, sizeof l.text, "slow"); LogSlotOf(r, slow).pid = 3; LogCommit(r, slow);
    check("a slow producer that commits in time loses nothing", held && take(20.0 + kLogGiveUpS * 0.5) == 1 && is("slow") && take(20.3) == 1 && is("behind") && r.dropped.load() == d1 + 1);

    // four producers, one consumer
    const int producers = 4, messages = 20000, lines = 3;
    const uint32_t d2 = r.dropped.load();
    std::atomic<int> done{0};
    std::vector<std::thread> th;
    for (int p = 0; p < producers; p++) th.emplace_back([p, &done] {
        char text[64];
        for (int m = 0; m < messages; m++) {
            snprintf(text, sizeof text, "p%d m%d", p, m);
            if (!put(100 + p, text, lines)) std::this_thread::yield();
        }
        done++;
    });
    long long taken = 0; bool together = true, rising = true;
    int last[4] = { -1, -1, -1, -1 }; int expectK = 0; char cur[192] = {};
    const auto t0 = std::chrono::steady_clock::now();
    for (;;) {
        const double now = 100.0 + std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
        if (take(now) == 1) {
            taken++;
            if ((int)l.level != expectK) together = false;
            if (expectK == 0) {
                int p = -1, m = -1;
                if (sscanf(l.text, "p%d m%d", &p, &m) != 2 || p < 0 || p > 3 || (int)l.pid != 100 + p) together = false;
                else { if (m <= last[p]) rising = false; last[p] = m; }
                snprintf(cur, sizeof cur, "%s", l.text);
            } else if (strcmp(cur, l.text) != 0) together = false;
            expectK = (expectK + 1) % lines;
        } else if (done.load() == producers && r.tail.load() == r.head.load()) break;
    }
    for (auto& t : th) t.join();
    const long long lost = (long long)(r.dropped.load() - d2), sent = (long long)producers * messages * lines;
    printf("four producers: %lld lines sent, %lld taken, %lld refused by a full ring\n", sent, taken, lost);
    check("every message's lines arrive together and in order", together && expectK == 0);
    check("each producer's messages arrive in order", rising);
    check("lines taken + lines counted lost = lines sent", taken + lost == sent && taken > 0);
    printf("ipc_reader_check (log ring): %s\n", fails ? "FAIL" : "PASS");
    return fails ? 1 : 0;
}
"""
vswhere = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Microsoft Visual Studio" / "Installer" / "vswhere.exe"
vs = sp.check_output([str(vswhere), "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"], text=True).strip()
if not vs:
    print("ipc_reader_check: BLOCKED (no Visual Studio C++ tools)")
    sys.exit(2)
rc = 0
with tempfile.TemporaryDirectory(prefix="ipc-reader-") as d:
    p = Path(d)
    for name, source in (("frame", body), ("log", log_body)):
        (p / f"{name}.cpp").write_text(source, encoding="utf-8")
        (p / "compile.cmd").write_text('@echo off\ncall "' + vs + '\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\ncl.exe /nologo /std:c++20 /EHsc /O2 /I"' + str(root / "ovrshim") + f'" {name}.cpp\n')
        if sp.run(["cmd.exe", "/d", "/c", "compile.cmd"], cwd=p).returncode != 0:
            print(f"ipc_reader_check: FAIL (the {name} ring test did not compile)")
            rc = 1
            continue
        rc = sp.run([str(p / f"{name}.exe")], cwd=p).returncode or rc
print("ipc_reader_check:", "FAIL" if rc else "PASS")
sys.exit(rc)
