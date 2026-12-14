#!/usr/bin/env python3
"""P3 against P4: NVENC encode time by eye resolution, on the machine of tools/builder.local (lab, perf-lab-201; harness only, no engine change).

The quality benchmark's `quick` plan (presets P1..P5 on one stream, split encode where the GPU has several NVENC engines) at several eye
resolutions, repeated, interleaved by size so a slow minute hits every size. Reads only P3 and P4: encode p50 / p95, the engines used, the
produced Mbps, the median over the repeats and each run's value (the spread tells whether a gap is noise).

    python3 harness/preset_p3_p4.py [--repeat 5] [--sizes 1248x1120,1920x2368,2624x2368,3552x3200] [--mbps N] [--wait]
    python3 harness/preset_p3_p4.py --report            # only summarise the results folders already there
    --wait : poll the builder every 60 s until it answers (start it before the machine is up)

The 5090: AIRFRAMEXR_BUILDER=jean-@192.168.1.2 AIRFRAMEXR_BUILDER_ROOT=<its root> (tools/builder.sh convention), the host built from this
checkout first (`python3 harness/run.py build nvenc host`) and build/bench/littlest_tokyo.vab present in the checkout (gitignored).
Close the owner's installed streamer first (the lab refuses to run beside it).

Measured on the 3080 Ti (1 NVENC engine, 2026-12-14, 3 runs): P4 minus P3 at p50 = ~0 ms at 1.6 Mpx, +0.45 ms at 2.5 Mpx, +1.0 ms at 3.9 Mpx,
+1.9 ms at 7.0 Mpx (about +0.27 ms per encoded Mpx, 14-16 %)."""
import json, re, statistics as st, subprocess, sys, time
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
RES = ROOT / "harness/results"


def builder_up():
    r = subprocess.run(["bash", str(ROOT / "tools/builder.sh"), "run", "hostname"], capture_output=True, text=True, timeout=90)
    return r.returncode == 0 and r.stdout.strip() != ""


def collect(since=""):
    rows = {}
    for d in sorted(RES.glob("*_bench_quality_quick_*")):
        m = re.search(r"quick_(\d+x\d+)(?:_\d+mbps)?$", d.name)
        if not m or d.name < since:
            continue
        for line in (d / "stdout.jsonl").read_text(errors="replace").splitlines():
            if '"bq_result"' in line:
                e = json.loads(line)["data"]
                if e.get("preset") in (3, 4) and e.get("ok"):
                    rows.setdefault((m.group(1), e["preset"]), []).append(
                        (e["encode_ms"]["p50"], e["encode_ms"]["p95"], e["encoded_mpix"], e["produced_mbps"], e.get("nvenc_engines")))
    return rows


def report(rows, sizes):
    print("eye          Mpx   eng  n |  P3 p50  p95 |  P4 p50  p95 | P4-P3 p50  p95  (%)  | runs p50 P3 / P4")
    for s in sizes:
        a, b = rows.get((s, 3), []), rows.get((s, 4), [])
        if not a or not b:
            print(f"{s}  missing (P3 {len(a)}, P4 {len(b)})")
            continue
        f = lambda r, i: st.median(x[i] for x in r)
        print(f"{s:11} {a[0][2]:5.2f} {a[0][4]!s:>4} {len(a):2} | {f(a,0):7.2f} {f(a,1):5.2f} | {f(b,0):7.2f} {f(b,1):5.2f} | "
              f"{f(b,0)-f(a,0):+7.2f} {f(b,1)-f(a,1):+5.2f} ({(f(b,0)/f(a,0)-1)*100:+.0f}%) | "
              f"{[round(x[0],2) for x in a]} / {[round(x[0],2) for x in b]}")


def main(argv):
    arg = lambda k, d: argv[argv.index(k) + 1] if k in argv else d
    sizes = arg("--sizes", "1248x1120,1920x2368,2624x2368,3552x3200").split(",")
    if "--report" in argv:
        report(collect(arg("--since", "")), sizes)
        return 0
    if "--wait" in argv:
        while not builder_up():
            time.sleep(60)
    stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    for r in range(int(arg("--repeat", "5"))):
        for s in sizes:
            cmd = [sys.executable, str(ROOT / "harness/run.py"), "bench-quality", "quick", "--eye", s] + (["--mbps", arg("--mbps", "")] if "--mbps" in argv else [])
            p = subprocess.run(cmd, capture_output=True, text=True)
            print(f"run {r + 1} {s}: {p.stdout.strip().splitlines()[-1] if p.stdout.strip() else p.stderr.strip()[-200:]}", flush=True)
    report(collect(stamp), sizes)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
