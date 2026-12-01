#!/usr/bin/env python3
"""The neural network's input scale (tools/gui/PipelineModel.cs StreamDensity.NeuralScale, docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8, rule B) against a Python
oracle, over the cases of the plan's table 8.1: the owner's settings (must land on exactly 0.5), Sharp, a raised golden resolution, the stock FoV, no box.
The stream eye of each case is computed here the way StreamDensity.Eye does (Performance / Balanced / Sharp from the golden resolution over the box), the scale
by the C# code. Builds uitest.exe on the builder (harness/uibuild.py) and runs its --neural-scale-selftest.

    python3 harness/neural_scale_check.py
"""
import json, math, sys, tempfile, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uibuild

PROFILE = json.load(open(lib.ROOT / "profiles" / "apple-vision-pro.profile.json"))
FT, LP = PROFILE["ratemap"]["frustum_tan"], PROFILE["ratemap"]["logical_px"]
DENSITY = [LP[0] / (FT[0] + FT[1]), LP[1] / (FT[2] + FT[3])]          # RateMap.Density: the headset's cap, px per tangent unit
REFERENCE = PROFILE["stream"]["eye_resolution"]                        # RateMap.RecommendedEye: 3648 x 3200
AVP1 = [1.7909, 1.02175, 1.2211, 1.02175]                              # StreamDensity.AvpBoxAtFov1
CAP = 0.5


def a32(v):
    return int(math.floor(v / 32.0)) * 32


def eye(mode, golden, box):
    """StreamDensity.Eye"""
    sx, sy = box[0] + box[1], box[2] + box[3]
    share = 0.75 if mode == "performance" else 1.0
    dx = golden[0] / sx if mode == "sharp" else share * golden[0] / (AVP1[0] + AVP1[1])
    dy = golden[1] / sy if mode == "sharp" else share * golden[1] / (AVP1[2] + AVP1[3])
    dx, dy = min(dx, DENSITY[0]), min(dy, DENSITY[1])
    return [max(256, min(4096, a32(dx * sx + 1e-6))), max(256, min(8192, a32(dy * sy + 1e-6)))]


def oracle(e, box, ref):
    if e is None or box is None or ref is None:
        return CAP
    kx, ky = CAP * ref[0] / (AVP1[0] + AVP1[1]), CAP * ref[1] / (AVP1[2] + AVP1[3])
    s = max(kx * (box[0] + box[1]) / e[0], ky * (box[2] + box[3]) / e[1])
    return max(0.1, min(CAP, math.ceil(s * 1000 - 1e-9) / 1000))


OWNER_BOX = [0.92, 0.58, 0.90, 0.77]


def cases():
    out = []
    boxes = [("owner", OWNER_BOX), ("kt", [1.20, 0.80, 0.70, 1.00]), ("avp_opt_perf", [0.97, 0.71, 0.69, 0.63]), ("fov1", AVP1)]
    for gname, golden in (("golden", REFERENCE), ("golden4096", [4096, 3584])):
        for bname, box in boxes:
            for mode in ("performance", "balanced", "sharp"):
                out.append({"name": f"{bname}_{mode}_{gname}", "eye": eye(mode, golden, box), "box": box, "reference": REFERENCE})
    out.append({"name": "no_box", "eye": [2064, 2208], "box": None, "reference": REFERENCE})
    return out


def main():
    cs = cases()
    rid = f"ns_{time.strftime('%H%M%S')}"
    errs = uibuild.build(rid)
    if errs:
        print("uitest.exe does not build:\n" + "\n".join(errs[:10]))
        return 2
    loc = Path(tempfile.mkdtemp(prefix="ns_"))
    (loc / "cases.json").write_text(json.dumps({"cases": cs}))
    lib.b_put(loc / "cases.json", f"runs/{rid}/cases.json")
    lib.b_run(f"_tmp\\uitest\\run\\uitest.exe --neural-scale-selftest runs\\{rid}\\cases.json --out runs\\{rid}")
    lib.b_get(f"runs/{rid}/neural_scale.txt", loc / "neural_scale.txt")
    got = {}
    if (loc / "neural_scale.txt").exists():
        for line in (loc / "neural_scale.txt").read_text(errors="replace").splitlines():
            name, _, rest = line.partition("|")
            got[name] = rest.partition("=")[2]
    fails = []
    for c in cs:
        want = "%.3f" % oracle(c["eye"], c["box"], c["reference"])
        g = got.get(c["name"])
        e = c["eye"]
        print(f"  {c['name']:32} eye {e[0]}x{e[1]:<5} scale C# {g} oracle {want}  network {round(e[0] * float(g or 0))}x{round(e[1] * float(g or 0))}")
        if g != want:
            fails.append(f"{c['name']}: C# {g} oracle {want}")
    # the owner's optimized settings (Balanced over his box, the stock golden): the network as before, exactly the cap
    if got.get("owner_balanced_golden") != "0.500":
        fails.append(f"owner_balanced_golden: {got.get('owner_balanced_golden')} (must be exactly 0.500, the owner's settings unchanged)")
    print(f"RESULT: {'PASS' if not fails else 'FAIL'} ({len(cs)} cases)" + "".join("\n  " + f for f in fails))
    return 0 if not fails else 1


if __name__ == "__main__":
    sys.exit(main())
