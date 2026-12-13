#!/usr/bin/env python3
"""NVENC options, measured (docs/PERFORMANCE_FINDINGS.md "Still open", lab plan step 5; lab, perf-lab-201): the quality benchmark's `nvenc` plan
on the builder, then one table. Today's settings (P3, low-latency tuning, one pass, spatial AQ) against each option alone (tuning HQ / ULL,
two passes at quarter / full resolution, AQ off / temporal, 1 or 4 reference frames, weighted prediction) and against a faster preset with
two passes (P1 / P2), read at equal encode time: each option is set beside the one-pass preset whose encode time is nearest.

PSNR penalises spatial AQ by design (it moves bits to where the eye looks): a PSNR loss alone rejects nothing. With --dump (default 10) each
configuration's first frames come back as HEVC and ffmpeg cuts the same crop of the same frame from every one (centre of the left eye, its
left edge) into `crops\\`, plus one montage per crop, to judge the leaders by eye. The sweep needs the GPU to itself (no other harness run).

    python3 harness/nvenc_sweep.py [WxH] [mbps] [--dump N | --no-dump]     # run on the builder, then the report
    python3 harness/nvenc_sweep.py --report <results dir>                   # the report of a saved run
        WxH: the base eye size (default: the lab session's, the Vision Pro's 3552x3200; 1248x1120 = the 3080 Ti run's FG size,
        2624x2368 = Balanced); mbps: default the session's (250)
"""
import json, math, subprocess, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
CROPS = (("center", 512), ("edge", 384))


def load(d):
    events = []
    for line in (d / "stdout.jsonl").read_text(errors="replace").splitlines():
        if line.startswith("{"):
            try:
                events.append(json.loads(line))
            except ValueError:
                pass
    start = next((e["data"] for e in events if e.get("event") == "bq_start"), {})
    res = [e["data"] for e in events if e.get("event") == "bq_result"]
    summ = next((e["data"] for e in events if e.get("event") == "bq_summary"), {})
    return start, res, summ


def short(label):
    for p in ("100% strong foveation ", "100% no foveation "):
        if label.startswith(p):
            return label[len(p):]
    return label


def plain(r, today):
    """a one-pass configuration of the preset curve (today's options, any preset)"""
    return all(r.get(k) == today.get(k) for k in ("tuning", "multipass", "aq", "max_ref_frames", "weighted_pred", "split", "scale", "foveation"))


def crops(d, start, ok):
    """the same crop of the same frame of every dumped bitstream; returns {kind: [(label, png)]}"""
    out = {k: [] for k, _ in CROPS}
    dumps = [(r, d / "dump" / r["dump"].replace("\\", "/").split("/")[-1]) for r in ok if r.get("dump")]
    dumps = [(r, f) for r, f in dumps if f.exists() and f.stat().st_size > 0]
    if not dumps:
        return out
    (d / "crops").mkdir(exist_ok=True)
    for r, f in dumps:
        last = int(start.get("warmup", 20)) + int(r.get("dump_frames", 0)) - 1   # frames 0 .. warmup + dump_frames - 1: the last one
        w, h = r["encoded"]
        for kind, size in CROPS:
            s = min(size, w // 2, h)
            x = max(0, w // 4 - s // 2) if kind == "center" else 0
            y = max(0, h // 2 - s // 2)
            png = d / "crops" / f"{f.stem}_{kind}.png"
            p = subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(f), "-vf", f"select=eq(n\\,{last}),crop={s}:{s}:{x}:{y}", "-frames:v", "1",
                                "-pix_fmt", "rgb48be", str(png)], capture_output=True, text=True)
            if p.returncode == 0 and png.exists():
                out[kind].append((r["label"], png))
            else:
                print(f"  crop failed for {f.name}: {p.stderr.strip()[:200]}")
    for kind, size in CROPS:
        items = out[kind]
        if len(items) < 2:
            continue
        cols = min(6, len(items))
        s = min(size, *(r["encoded"][0] // 2 for r, _ in dumps), *(r["encoded"][1] for r, _ in dumps))
        layout = "|".join(f"{(i % cols) * s}_{(i // cols) * s}" for i in range(len(items)))
        cmd = ["ffmpeg", "-v", "error", "-y"]
        for _, png in items:
            cmd += ["-i", str(png)]
        cmd += ["-filter_complex", f"xstack=inputs={len(items)}:layout={layout}:fill=black", "-pix_fmt", "rgb48be", str(d / "crops" / f"montage_{kind}.png")]
        p = subprocess.run(cmd, capture_output=True, text=True)
        if p.returncode != 0:
            print(f"  montage {kind} failed: {p.stderr.strip()[:200]}")
    return out


def report(d):
    start, res, summ = load(d)
    ok = [r for r in res if r.get("ok")]
    bad = [r for r in res if not r.get("ok")]
    if not ok:
        print(f"no configuration ran ({d}): " + "; ".join(f"{r['label']}: {r.get('error')}" for r in bad))
        return 1
    today = (summ.get("today") or {}) if isinstance(summ.get("today"), dict) else {}
    if not today:
        today = next((r for r in ok if r.get("preset") == 3 and r.get("tuning") == 2 and r.get("multipass") == 0 and r.get("aq") == 1), ok[0])
    t50, tw = today["encode_ms"]["p50"], today["psnr"]["weighted"]
    print(f"\n=== NVENC options on {start.get('gpu', '?')}: eye {start.get('eye')}, {start.get('fps')} fps, {start.get('bitrate_mbps')} Mbps, "
          f"budget {summ.get('realtime_limit_ms', 0):.1f} ms (85 % of a frame); today = {short(today['label'])}")
    print(f"{'configuration':44s} {'p50':>5s} {'p95':>5s} {'Mbps':>6s} {'weighted':>8s} {'centre':>7s} {'perif':>6s} {'codec':>6s} {'dW':>6s} {'dp50':>6s} {'sl':>4s}  rt")
    for r in sorted(ok, key=lambda r: r["encode_ms"]["p50"]):
        e, q = r["encode_ms"], r["psnr"]
        mark = " <- today" if r["label"] == today["label"] else ""
        print(f"{short(r['label'])[:44]:44s} {e['p50']:5.2f} {e['p95']:5.2f} {r['produced_mbps']:6.1f} {q['weighted']:8.2f} {q['center']:7.2f} {q['periphery']:6.2f} "
              f"{q['codec']:6.2f} {q['weighted'] - tw:+6.2f} {e['p50'] - t50:+6.2f} {r.get('slices_per_frame', 0):4.1f}  {'yes' if r.get('realtime') else 'NO'}{mark}")
    for r in bad:
        print(f"{short(r['label'])[:44]:44s} FAILED: {r.get('error', '')[:120]}")

    # equal encode time: every option beside the one-pass preset whose p50 is nearest
    curve = [r for r in ok if plain(r, today)]
    print("\n--- at equal encode time: each option against the one-pass preset nearest in p50 (dB: weighted / centre / codec)")
    for r in sorted(ok, key=lambda r: r["encode_ms"]["p50"]):
        if plain(r, today) or not curve:
            continue
        ref = min(curve, key=lambda c: abs(c["encode_ms"]["p50"] - r["encode_ms"]["p50"]))
        dq = {k: r["psnr"][k] - ref["psnr"][k] for k in ("weighted", "center", "codec")}
        de = r["encode_ms"]["p50"] - ref["encode_ms"]["p50"]
        verdict = "better" if dq["weighted"] > 0.1 and de <= 0.3 else "worse" if dq["weighted"] < -0.1 else "same"
        print(f"{short(r['label'])[:40]:40s} vs {short(ref['label'])[:26]:26s} p50 {r['encode_ms']['p50']:5.2f} / {ref['encode_ms']['p50']:5.2f} ({de:+.2f} ms)  "
              f"{dq['weighted']:+.2f} / {dq['center']:+.2f} / {dq['codec']:+.2f}  {verdict}")
    front = (summ.get("proposals") or {}).get("front") or []
    if front:
        print("\n--- Pareto front (encode p95, weighted PSNR): " + "; ".join(f"{short(f['label'])} {f['latency_ms']:.1f} ms {f['psnr']:.1f} dB" for f in front))
    clocks = summ.get("gpu_clocks") or {}
    if clocks and not clocks.get("stable", True):
        print(f"\nWARNING: {clocks.get('note')}")
    print("\nPSNR penalises spatial AQ by design: judge AQ arms by eye (crops), not by these dB alone. A winner goes to the 5090 for latency.")

    c = crops(d, start, ok)
    last = int(start.get("warmup", 20)) + max((int(r.get("dump_frames", 0)) for r in ok), default=0) - 1
    for kind, items in c.items():
        if items:
            cols = min(6, len(items))
            print(f"\ncrops ({kind}, frame {last}): {d / 'crops'}; montage_{kind}.png reads left to right, {cols} per row:")
            for i, (label, _) in enumerate(items):
                print(f"  {i // cols + 1}.{i % cols + 1} {short(label)}")
    json.dump({"today": today["label"], "results": ok, "failed": bad}, open(d / "nvenc_sweep.json", "w"), indent=1)
    return 0


def main(argv):
    if "--report" in argv:
        return report(Path(argv[argv.index("--report") + 1]))
    eye, mbps, dump, i = None, None, 10, 1
    while i < len(argv):
        a = argv[i]
        if a == "--dump":
            dump, i = int(argv[i + 1]), i + 1
        elif a == "--no-dump":
            dump = 0
        elif "x" in a.lower():
            eye = a
        elif a.isdigit():
            mbps = a
        i += 1
    cmd = [sys.executable, str(ROOT / "harness/run.py"), "bench-quality", "nvenc"] + (["--eye", eye] if eye else []) + (["--mbps", mbps] if mbps else []) \
        + (["--dump", str(dump)] if dump else [])
    p = subprocess.run(cmd, capture_output=True, text=True)
    print(p.stdout.strip())
    pattern = "*_bench_quality_nvenc" + (f"_{eye}" if eye else "") + (f"_{mbps}mbps" if mbps else "")
    runs = sorted((ROOT / "harness/results").glob(pattern))
    if not runs:
        print("no results folder: the run did not start (builder reachable? the host built from this branch?)")
        return 1
    return report(runs[-1])


if __name__ == "__main__":
    sys.exit(main(sys.argv))
