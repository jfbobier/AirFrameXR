#!/usr/bin/env python3
"""Step D (the picture-edges design, archived with the 1.4 research line: docs/permanent_record/1.4_research_line.md; its section 5b): the launcher's C# rate-map foveation (tools/gui/PipelineModel.cs RateMapFoveation: rule geometry, zero-loss
geometry, density eye) against the Python oracle (fov_stream_geometry.py), over Apple's frustum, 0.8 x, 0.6 x, the author's fit and an asymmetric box, at three
eye sizes. Builds uitest.exe on the builder and runs --ratemap-selftest. Geometry within 0.002 (the bisection stops at 22 steps), density eye equal.

    python3 harness/ratemap_check.py
"""
import json, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uicheck
import fov_stream_geometry as geo


def cases():
    rm = geo.load_ratemap()
    P = rm["P"]
    views = [("panel", P), ("p80", tuple(round(0.8 * x, 4) for x in P)), ("p60", tuple(round(0.6 * x, 4) for x in P)), ("fit", geo.AUTHOR_FIT), ("asym", (1.2, 0.8, 0.5, 0.9))]
    out = []
    for n, v in views:
        for eye in ((3552, 3200), (4096, 3584), (2848, 2560)):
            for m in (1.0, 0.8):
                out.append({"name": f"{n}_{eye[0]}x{eye[1]}_m{m}", "view": list(v), "eye": list(eye), "m": m})
    return rm, out


def main(argv):
    rm, cs = cases()
    rid = uicheck.build(f"rm_{time.strftime('%H%M%S')}")
    prof = Path(geo.AVP_PROFILE)
    cases_file = uicheck.put_json(rid, "cases.json", {"profile": f"runs\\{rid}\\profile.json", "cases": cs})
    lib.b_put(prof, f"runs/{rid}/profile.json")
    lines = uicheck.run(rid, f"--ratemap-selftest {cases_file} --out runs\\{rid}", "ratemap.txt") or []
    got = {}
    for line in lines:
        f = line.split("|")
        got[f[0]] = {k: v for k, v in (x.split("=", 1) for x in f[1:])}
    fails, n = [], 0
    for c in cs:
        g = got.get(c["name"])
        if g is None:
            fails.append((c["name"], "no line from uitest")); continue
        n += 1
        view, eye = tuple(c["view"]), tuple(c["eye"])
        rg, _ = geo.rule_geometry(view, rm)
        zg, _ = geo.zero_loss_geometry(view, eye, rm, c["m"])
        de = geo.density_eye(view, rm)
        for key, want in (("rule", rg), ("zero", zg)):
            have = [float(x) for x in g[key].split(",")]
            bad = [(i, a, b) for i, (a, b) in enumerate(zip(have, want)) if abs(a - b) > 0.002]
            if bad:
                fails.append((c["name"], f"{key}: C# {have} oracle {[round(x, 4) for x in want]}"))
        if g["density"] != "%dx%d" % tuple(de):
            fails.append((c["name"], f"density: C# {g['density']} oracle {de}"))
    for f in fails[:30]:
        print("  MISMATCH", f[0], f[1])
    print("CHECK", "PASS" if not fails and n == len(cs) else "FAIL", f"rate-map foveation: {n} of {len(cs)} cases compared, {len(fails)} mismatches (runs\\{rid} on the builder)")
    return 0 if not fails and n == len(cs) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
