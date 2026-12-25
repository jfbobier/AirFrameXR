#!/usr/bin/env python3
"""The warp checkbox keeps QP mapping active. Full frame clears warp.
    python3 harness/encoding_radios_check.py
"""
import sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck

rid = uicheck.build(f"enc_{time.strftime('%H%M%S')}")
lines = uicheck.run(rid, f"--encoding-selftest 1 --out runs\\{rid}", "encoding.txt") or []
print("\n".join(lines))
ok = ("full_then: fov=False full=True asr=False" in lines and "asr_then: fov=False full=False asr=True" in lines
      and "fov_then: fov=True full=True asr=False" in lines and "codec_then: hevc=True av1=False" in lines)
print("CHECK", "PASS" if ok else "FAIL", "warp, QP map, full frame and codec selection")
sys.exit(0 if ok else 1)
