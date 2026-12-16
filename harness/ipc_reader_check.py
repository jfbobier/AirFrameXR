#!/usr/bin/env python3
"""The host's reader of the shim's frame ring (nvenc/hostlib/nvh_ipc.cpp: nvh_ipc_wait_frame, nvh_ipc_slot_busy) against a model of the
shim's publisher, in private memory: no game, no host, no GPU. 2.0.4, from the audit of 2026-12-16 (findings R1 and R2), which showed with
such a model that after a writer died in the middle of a publication no frame was read again.

    python harness\\ipc_reader_check.py [checkout]        on Windows, with the Visual Studio C++ tools (the builder, or a laptop that has them)

The two functions are taken from the source as they are and compiled with the real ipc.h; the publisher is the model (two increments of
frameSeq around the fields, as ovrshim/driver.cpp PublishFrame). Cases:
- a frame read has its slot claimed in slotBusyMask when the read returns (the claim is inside the read);
- a new game's empty ring (counter 0) leaves no claim behind;
- a writer that dies in the middle of a publication: the next writer's frames are read again (at most the first two are lost), with the
  right counter and slot, and a second death flips back;
- a writer only descheduled in the middle of a publication (it finishes it later) does not change what the reader takes for stable.
Exit 0 = all pass. 2.0.3's reader fails the first and the third.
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
''' + function("nvh_ipc_slot_busy") + "\n" + function("nvh_ipc_wait_frame") + r'''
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
    auto read = [&]() { return nvh_ipc_wait_frame(&ipc, 0, &counter, &slot, &ts, &submit, nullptr, nullptr, nullptr, nullptr); };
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
    printf("ipc_reader_check: %s\n", fails ? "FAIL" : "PASS");
    return fails ? 1 : 0;
}
'''
vswhere = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Microsoft Visual Studio" / "Installer" / "vswhere.exe"
vs = sp.check_output([str(vswhere), "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"], text=True).strip()
if not vs:
    print("ipc_reader_check: BLOCKED (no Visual Studio C++ tools)")
    sys.exit(2)
with tempfile.TemporaryDirectory(prefix="ipc-reader-") as d:
    p = Path(d)
    (p / "ipc_test.cpp").write_text(body, encoding="utf-8")
    (p / "compile.cmd").write_text('@echo off\ncall "' + vs + '\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul\ncl.exe /nologo /std:c++20 /EHsc /O2 /I"' + str(root / "ovrshim") + '" ipc_test.cpp\n')
    if sp.run(["cmd.exe", "/d", "/c", "compile.cmd"], cwd=p).returncode != 0:
        print("ipc_reader_check: FAIL (the reader did not compile)")
        sys.exit(1)
    sys.exit(sp.run([str(p / "ipc_test.exe")], cwd=p).returncode)
