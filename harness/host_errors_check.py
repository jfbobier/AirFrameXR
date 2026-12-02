#!/usr/bin/env python3
"""What alvr_host.exe writes to its error output reaches the general log and the window that started it (tools/gui/Host.cs HostErrors; tools/gui/UiTest.cs
HostErrorsSelfTest, uitest.exe --host-errors-selftest), on this PC (WSL interop, no builder, no GPU). Builds the GUIs first (tools/wsl/check_gui.sh).

    python3 harness/host_errors_check.py        prints the self-test's CHECK lines; exit 0 when none failed

The host here is a stand-in: uitest.exe copied as bin\\alvr_host.exe, which writes a setup error, a panic with its backtrace note and an empty line to its error
output and ends with code 3 (and answers --system-check with a line of error output next to its answer). Checked: every line is in logs\\AirFrameXR.log as
"[host] ERROR", the last line that says something is kept for the window's message, the events and the system check's answer are read as before. Not checked
here: the real host's own lines (a GPU is needed to start it), and the streamer window's footer.
"""
import shutil, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck
from density_check import build_gui
from settings_save_check import local_root, run_selftest


def main():
    build_gui()
    root = local_root("airframexr_host_errors_", as_host=True)
    lines = run_selftest(root, ["--host-errors-selftest"], "host_errors.txt", timeout=120)
    if lines is None:
        print(f"BLOCKED: no output (uitest.exe --host-errors-selftest wrote no host_errors.txt in {root})"); return 2
    print("\n".join(lines).rstrip())
    fails = uicheck.fails(lines)
    ok = fails == 0 and bool(lines)
    print("host_errors_check:", "PASS" if ok else f"FAIL ({fails}) ({root})")
    if ok:
        shutil.rmtree(root, ignore_errors=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
