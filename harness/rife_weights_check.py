#!/usr/bin/env python3
"""The shipped RIFE weights against our recipe, locally, no builder (2.0.7: the build no longer exports them, it copies the checked-in file).

    python3 harness/rife_weights_check.py          # CHECK PASS / FAIL lines; exit 0 PASS, 1 FAIL, 2 BLOCKED (the checkpoint could not be fetched)

nvenc/rife/build.ps1 stages nvenc/rife/runtime/rife44.afxw as it is (checked against $RifeModelSha in nvenc/rife/runtime.ps1); until 2.0.6 it
exported the file from the published checkpoint at every build. This check keeps the two tied: it fetches the pinned checkpoint (vs-rife's
flownet_v4.4.pkl, cached in harness/cache, its SHA-256 = export_weights.PKL_SHA256), runs nvenc/rife/export_weights.py on it (Python standard
library, about 16 s) and fails unless the output is byte for byte the checked-in file and runtime.ps1 pins that file's hash. Run it after
changing the exporter, the checked-in weights or the pins. First run 2026-12-18: byte-identical (b38fe9bc...).
"""
import hashlib, re, subprocess, sys, tempfile, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RIFE = ROOT / "nvenc" / "rife"
CACHE = ROOT / "harness" / "cache"
URL = "https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.4.pkl"   # docs/NEURAL_RIFE_CUDA.md "Optional offline regeneration"


def sha(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def main():
    fails = []

    def check(name, ok, detail):
        print(f"CHECK {'PASS' if ok else 'FAIL'} {name}: {detail}")
        if not ok:
            fails.append(name)

    exporter = (RIFE / "export_weights.py").read_text(encoding="utf-8")
    m = re.search(r'^PKL_SHA256 = "([0-9a-f]{64})"', exporter, re.M)
    if not m:
        print("CHECK FAIL exporter_pin: no PKL_SHA256 in nvenc/rife/export_weights.py")
        return 1
    pkl_sha = m.group(1)
    m = re.search(r"\$RifeModelSha = '([0-9a-f]{64})'", (RIFE / "runtime.ps1").read_text(encoding="utf-8"))
    pinned = m.group(1) if m else None
    shipped = RIFE / "runtime" / "rife44.afxw"
    shipped_sha = sha(shipped)
    check("runtime_pin", pinned == shipped_sha, f"runtime.ps1 pins {pinned}, nvenc/rife/runtime/rife44.afxw is {shipped_sha}")

    CACHE.mkdir(parents=True, exist_ok=True)
    pkl = CACHE / f"flownet_v4.4_{pkl_sha[:12]}.pkl"   # the name holds the hash: a stale or partial download is never taken for the pinned one
    if not pkl.exists() or sha(pkl) != pkl_sha:
        try:
            part = pkl.with_suffix(".part")
            with urllib.request.urlopen(URL, timeout=120) as r, open(part, "wb") as f:
                f.write(r.read())
            part.replace(pkl)
        except Exception as e:
            print(f"BLOCKED: the checkpoint could not be fetched from {URL}: {e}")
            return 2
    got = sha(pkl)
    check("checkpoint_pin", got == pkl_sha, f"{pkl.name} sha256 {got} (pinned {pkl_sha})")
    if got != pkl_sha:
        return 1

    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "regenerated.afxw"
        # -I: the exporter reads the downloaded checkpoint (data), nothing is imported from beside it or from the current folder
        p = subprocess.run([sys.executable, "-I", str(RIFE / "export_weights.py"), str(pkl), str(out)], capture_output=True, text=True, timeout=900)
        if p.returncode or not out.exists():
            check("export_runs", False, (p.stderr or p.stdout).strip()[-400:])
            return 1
        same = out.read_bytes() == shipped.read_bytes()
        check("export_matches_shipped", same, f"regenerated {out.stat().st_size} bytes sha256 {sha(out)}; shipped {shipped.stat().st_size} bytes sha256 {shipped_sha}")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
