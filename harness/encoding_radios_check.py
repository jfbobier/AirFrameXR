#!/usr/bin/env python3
"""The Encoding radio buttons of the settings panel are one group: checking Full frame unchecks Foveated and back (1.0 had them in different containers, both could
be checked and the save then stored full frame: a user's foveated choice came back as full frame after a restart). Builds uitest.exe on the builder first (harness/uicheck.py).

    python3 harness/encoding_radios_check.py
"""
import sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck

rid = uicheck.build(f"enc_{time.strftime('%H%M%S')}")
lines = uicheck.run(rid, f"--encoding-selftest 1 --out runs\\{rid}", "encoding.txt") or []
print("\n".join(lines))
ok = lines[:1] == ["radios=2"] and "full_then: fov=False full=True" in lines and "fov_then: fov=True full=False" in lines
print("CHECK", "PASS" if ok else "FAIL", "the Encoding radio buttons exclude each other")
sys.exit(0 if ok else 1)
