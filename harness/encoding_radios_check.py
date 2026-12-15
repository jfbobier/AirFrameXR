#!/usr/bin/env python3
"""The Foveation radio buttons of the settings panel are one group (three since 2.0.3), and the codec's two: checking Full frame unchecks Foveated and back (1.0 had them in different containers, both could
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
# 2.0.3: three Foveation radios (Foveated, Full frame with QP map, Full frame) and the codec's two
ok = (lines[:1] == ["radios=3"] and "full_then: fov=False full=True asr=False" in lines and "asr_then: fov=False full=False asr=True" in lines
      and "fov_then: fov=True full=False asr=False" in lines and "codec_then: hevc=True av1=False" in lines)
print("CHECK", "PASS" if ok else "FAIL", "the Foveation radio buttons exclude each other, and the codec's")
sys.exit(0 if ok else 1)
