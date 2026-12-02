#!/usr/bin/env python3
"""The Diagnose suggestions (tools/gui/Advice.cs, from docs/PERFORMANCE_KNOBS.md): every rule against synthetic wizard metrics and fixture debug logs / game
records, and a clean setup that must stay quiet. Builds uitest.exe on the builder first (harness/uicheck.py).

    python3 harness/advice_check.py
"""
import sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck

rid = uicheck.build("advice_" + time.strftime("%Y%m%d_%H%M%S"))
lines = uicheck.run(rid, f"--advice-selftest --out runs\\{rid}", "advice.txt", timeout=120)
if lines is None:
    print("BLOCKED: no output (uitest.exe --advice-selftest wrote no advice.txt)"); sys.exit(2)
print("\n".join(lines).rstrip())
fails = uicheck.fails(lines)
print("advice_check:", "OK" if fails == 0 else f"{fails} FAILED")
sys.exit(1 if fails else 0)
