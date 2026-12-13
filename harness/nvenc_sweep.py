#!/usr/bin/env python3
"""NVENC options, measured (docs/PERFORMANCE_FINDINGS.md "Still open", lab plan step 5; lab, perf-lab-201).

The quality benchmark's `nvenc` plan on the builder, once per camera motion, then a report. Today's settings (P3, low-latency tuning, one
pass, spatial AQ at the driver's strength) against each option alone (tuning HQ / ULL, two passes at quarter / full resolution, AQ off /
temporal / spatial + temporal, spatial AQ strength 3 / 8 / 15, 1 or 4 reference frames, weighted prediction) and against a faster preset
with two passes (P1 / P2), read at equal encode time.

Motions (the camera on top of the scripted head, bench.cpp RenderBenchFrame): look (the script: up to ~30 deg/s), turn (fast head turns up
to ~150 deg/s), pan (a 90 deg/s stick turn), walk (a 1 m/s strafe).

The judge. The benchmark's own number (luma PSNR in display space, foveation-weighted, every 10th frame) cannot see what decides AQ:
clarity, perceptual masking, anything over time. So each configuration's stream comes back (--dump) with the encoder's input of the
same frames (--ref-frames, dumped once per sweep), and the offline metrics run here on the decoded frames, in the encoded domain:
  XPSNR      PSNR weighted by local detail and motion (ffmpeg xpsnr), made to follow viewers' scores
  VMAF       Netflix's viewer-trained score with a motion term (ffmpeg libvmaf; trained on TV viewing, not VR or foveated pictures)
  SSIM       structure (ffmpeg ssim, luma), in dB: 0.99 = 20, 0.999 = 30
  PSNR       luma, its mean and its worst 5 % of frames (a mean hides the bad moments)
  tPSNR      temporal PSNR: the error of the frame-to-frame change (flicker, pumping, detail popping)
  detail     the edge energy kept (100 = no blur) and added (ringing, noise) against the reference, as a share of the reference's
Calibration: the metrics are first checked against what the owner's eye already decided (spatial AQ clearer than temporal AQ; AQ on
better than off). Only the metrics that agree are used for the rest; the side-by-side clips (today | option, the left eye's centre, at
full rate, FFV1 10-bit: mpv or VLC) give the eye the last word; then the 5090 and the headset for latency.

    python3 harness/nvenc_sweep.py [WxH] [mbps] [--motions look,turn,pan,walk] [--ref-frames N] [--no-dump]
    python3 harness/nvenc_sweep.py --report <results dir> [<results dir> ...]
        WxH: the base eye size (default: the lab session's, the Vision Pro's 3552x3200; 1248x1120 = the 3080 Ti run's FG size,
        2624x2368 = Balanced); mbps: default the session's (250); --ref-frames: the metric window in frames (default 45)
"""
import json, math, subprocess, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
CROPS = (("center", 512), ("edge", 384))
CLIP = 640
NAMES = ["look", "turn", "pan", "walk"]
# every metric: higher is better
METRICS = [("bench", "bench PSNR (display)"), ("xpsnr", "XPSNR"), ("vmaf", "VMAF"), ("ssim", "SSIM (dB)"), ("psnr", "PSNR-Y"),
           ("psnr_p5", "PSNR-Y worst 5%"), ("tpsnr", "tPSNR"), ("detail", "detail kept %")]
PREFERRED = ("xpsnr", "vmaf", "detail", "ssim", "tpsnr", "psnr")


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
    refev = next((e["data"] for e in events if e.get("event") == "bq_reference"), None)
    return start, res, summ, refev


def short(label):
    for p in ("100% strong foveation ", "100% no foveation "):
        if label.startswith(p):
            return label[len(p):]
    return label


def stream_of(d, r):
    if not r.get("dump"):
        return None
    f = d / "dump" / r["dump"].replace("\\", "/").split("/")[-1]
    return f if f.exists() and f.stat().st_size > 0 else None


KEYS = ("preset", "tuning", "multipass", "aq", "aq_strength", "max_ref_frames", "weighted_pred", "split", "scale", "foveation")


def plain(r, today):
    """a one-pass configuration of the preset curve (today's options, any preset)"""
    return all(r.get(k, 0) == today.get(k, 0) for k in KEYS if k != "preset")


def same_but(r, today, **diff):
    return all(r.get(k, 0) == diff.get(k, today.get(k, 0)) for k in KEYS)


# ---------------------------------------------------------------- offline metrics

def heads(meta, first, n, matrix):
    """ffmpeg filter heads on input 0: the stream's frames first .. first + n - 1; the encoder's input (raw) in the stream's YUV (NVENC's
    matrix, full range: the benchmark's calibration). Both cropped to the encoded size. Frames are paired by their index, never by
    timestamps (a raw HEVC stream has none of its own). Luma only below: NVENC's chroma downsampling is not ffmpeg's."""
    w, h = meta.get("encoded") or [meta["width"], meta["height"]]
    ts = f"settb=1/90000,setpts=round(N*90000/{float(meta['fps'])})"   # the same time base and expression on both sides: identical times
    d = f"trim=start_frame={first}:end_frame={first + n},{ts},crop={w}:{h}:0:0,format=yuv420p10le"
    r = f"{ts},crop={w}:{h}:0:0,scale=in_range=pc:out_range=pc:out_color_matrix={matrix},format=yuv420p10le"
    return d, r, w, h


def stream_input(f, meta):
    return ["-framerate", str(meta["fps"]), "-i", str(f)]


def ref_input(ref_raw, meta):
    return ["-f", "rawvideo", "-pix_fmt", meta["pix_fmt"], "-s", f"{meta['width']}x{meta['height']}", "-framerate", str(meta["fps"]), "-i", str(ref_raw)]


def ffmpeg_metrics(stream, ref_raw, meta, first, n, matrix, work):
    d, r, _, _ = heads(meta, first, n, matrix)
    logs = {k: work / f"{stream.stem}.{k}" for k in ("psnr", "ssim", "xpsnr", "vmaf")}
    for p in logs.values():
        p.unlink(missing_ok=True)
    fc = (f"[0:v]{d},split=4[d1][d2][d3][d4];[1:v]{r},split=4[r1][r2][r3][r4];"
          f"[d1][r1]psnr=stats_file={logs['psnr']}[o1];[d2][r2]ssim=stats_file={logs['ssim']}[o2];"
          f"[d3][r3]xpsnr=stats_file={logs['xpsnr']}[o3];[d4][r4]libvmaf=log_path={logs['vmaf']}:log_fmt=json:n_threads=8[o4]")
    cmd = ["ffmpeg", "-v", "error", "-y"] + stream_input(stream, meta) + ref_input(ref_raw, meta) + ["-filter_complex", fc]
    for o in ("o1", "o2", "o3", "o4"):
        cmd += ["-map", f"[{o}]", "-f", "null", "-"]
    p = subprocess.run(cmd, capture_output=True, text=True)
    out = {}
    if p.returncode != 0:
        out["error"] = p.stderr.strip()[-300:]
    psnr = [float(x.split("psnr_y:")[1].split()[0]) for x in logs["psnr"].read_text().splitlines() if "psnr_y:" in x] if logs["psnr"].exists() else []
    psnr = [v if math.isfinite(v) else 100.0 for v in psnr]
    if psnr:
        s = sorted(psnr)
        out["psnr"] = 10 * math.log10(1 / (sum(10 ** (-v / 10) for v in psnr) / len(psnr)))   # the mean of the errors, not of the dB
        out["psnr_p5"] = s[max(0, int(len(s) * 0.05) - 1)] if len(s) >= 20 else s[0]
        out["psnr_std"] = (sum((v - sum(psnr) / len(psnr)) ** 2 for v in psnr) / len(psnr)) ** 0.5
    ssim = [float(x.split("Y:")[1].split()[0]) for x in logs["ssim"].read_text().splitlines() if "Y:" in x] if logs["ssim"].exists() else []
    if ssim:
        out["ssim"] = -10 * math.log10(max(1e-9, 1 - sum(ssim) / len(ssim)))
    xp = []
    if logs["xpsnr"].exists():
        for x in logs["xpsnr"].read_text().splitlines():
            if "XPSNR y:" in x:
                try:
                    xp.append(float(x.split("XPSNR y:")[1].split()[0]))
                except ValueError:
                    pass
    xp = [v if math.isfinite(v) else 100.0 for v in xp]
    if xp:
        out["xpsnr"] = 10 * math.log10(1 / (sum(10 ** (-v / 10) for v in xp) / len(xp)))
    if logs["vmaf"].exists():
        try:
            v = json.loads(logs["vmaf"].read_text())
            out["vmaf"] = v["pooled_metrics"]["vmaf"]["mean"]
            out["vmaf_min"] = v["pooled_metrics"]["vmaf"]["min"]
        except (ValueError, KeyError):
            pass
    return out


def luma_frames(inputs, head, w, h, n):
    """yields the luma planes (float32, 0..1023) of `head` applied to input 0"""
    import numpy as np
    p = subprocess.Popen(["ffmpeg", "-v", "error"] + inputs + ["-filter_complex", f"[0:v]{head},extractplanes=y[o]", "-map", "[o]",
                          "-f", "rawvideo", "-pix_fmt", "gray10le", "-"], stdout=subprocess.PIPE)
    size = w * h * 2
    try:
        for _ in range(n):
            b = p.stdout.read(size)
            if len(b) < size:
                break
            yield np.frombuffer(b, dtype="<u2").reshape(h, w).astype(np.float32)
    finally:
        p.stdout.close()
        p.wait()


def numpy_metrics(stream, ref_raw, meta, first, n, matrix):
    """temporal PSNR and the edge energy kept / added, on the luma"""
    try:
        import numpy as np
    except ImportError:
        return {}
    d, r, w, h = heads(meta, first, n, matrix)
    dist = luma_frames(stream_input(stream, meta), d, w, h, n)
    ref = luma_frames(ref_input(ref_raw, meta), r, w, h, n)
    t_mse, t_n, lost, added, total, frames = 0.0, 0, 0.0, 0.0, 0.0, 0
    prev = None
    for a, b in zip(dist, ref):
        e = a - b
        if prev is not None:
            t_mse += float(np.mean((e - prev) ** 2))
            t_n += 1
        prev = e
        for ax in (0, 1):
            ga, gb = np.abs(np.diff(a, axis=ax)), np.abs(np.diff(b, axis=ax))
            lost += float(np.sum(np.maximum(0, gb - ga)))
            added += float(np.sum(np.maximum(0, ga - gb)))
            total += float(np.sum(gb))
        frames += 1
    out = {"frames": frames}
    if t_n:
        out["tpsnr"] = 10 * math.log10(1023.0 ** 2 / max(1e-9, t_mse / t_n))
    if total > 0:
        out["detail"] = 100 * (1 - lost / total)
        out["detail_added"] = 100 * added / total
    return out


def offline(d, ok, refev):
    """attaches r["off"] = {metric: value} to every result with a stream, when the reference is there (cached in metrics/offline.json)"""
    raw, meta_f = d / "dump" / "reference.raw", d / "dump" / "reference.raw.json"
    if not (refev and raw.exists() and meta_f.exists()):
        return None
    meta = json.loads(meta_f.read_text())
    first, n = int(meta["first_frame"]), int(meta["frames"])
    work = d / "metrics"
    work.mkdir(exist_ok=True)
    cache = work / "offline.json"
    done = json.loads(cache.read_text()) if cache.exists() else {}
    for r in ok:
        f = stream_of(d, r)
        if not f:
            continue
        if r["label"] not in done:
            matrix = "bt601" if r.get("luma") == "bt601" else "bt709"
            m = ffmpeg_metrics(f, raw, meta, first, n, matrix, work)
            m.update(numpy_metrics(f, raw, meta, first, n, matrix))
            done[r["label"]] = m
            print(f"  metrics {short(r['label'])[:50]}: " + ", ".join(f"{k} {v:.2f}" for k, v in m.items() if isinstance(v, float)), flush=True)
        r["off"] = done[r["label"]]
    cache.write_text(json.dumps(done, indent=1))
    return meta


# ---------------------------------------------------------------- viewing aids

def crops(d, start, ok):
    """the same crop of the same frame (the stream's last) of every stream, plus a montage per crop; returns {kind: [(label, png)]}"""
    out = {k: [] for k, _ in CROPS}
    dumps = [(r, f) for r, f in ((r, stream_of(d, r)) for r in ok) if f]
    if not dumps:
        return out
    (d / "crops").mkdir(exist_ok=True)
    for r, f in dumps:
        last = int(start.get("warmup", 20)) + int(r.get("dump_frames", 0)) - 1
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


def clips(d, ok, today, meta):
    """today | option, the left eye's centre over the metric window at full rate (FFV1 10-bit), and the encoder's input | today"""
    tf = stream_of(d, today) if meta else None
    if not tf:
        return []
    first, n = int(meta["first_frame"]), int(meta["frames"])
    w, h = meta.get("encoded") or [meta["width"], meta["height"]]
    s = min(CLIP, w // 2, h)
    crop = f"crop={s}:{s}:{max(0, w // 4 - s // 2)}:{max(0, h // 2 - s // 2)}"
    matrix = "bt601" if today.get("luma") == "bt601" else "bt709"
    dh, rh, _, _ = heads(meta, first, n, matrix)
    (d / "clips").mkdir(exist_ok=True)
    jobs = [("00_reference_vs_today", stream_input(tf, meta) + ref_input(d / "dump" / "reference.raw", meta),
             f"[1:v]{rh},{crop}[a];[0:v]{dh},{crop}[b];[a][b]hstack[o]")]
    for r in ok:
        f = stream_of(d, r)
        if f and r["label"] != today["label"]:
            jobs.append((f"{f.stem}_vs_today", stream_input(tf, meta) + stream_input(f, meta), f"[0:v]{dh},{crop}[a];[1:v]{dh},{crop}[b];[a][b]hstack[o]"))
    made = []
    for name, ins, fc in jobs:
        out = d / "clips" / f"{name}.mkv"
        p = subprocess.run(["ffmpeg", "-v", "error", "-y"] + ins + ["-filter_complex", fc, "-map", "[o]", "-c:v", "ffv1", "-level", "3", "-r", str(meta["fps"]), str(out)],
                           capture_output=True, text=True)
        if p.returncode == 0:
            made.append(out)
        else:
            print(f"  clip {name} failed: {p.stderr.strip()[:200]}")
    return made


# ---------------------------------------------------------------- report

def value(r, key):
    if r is None:
        return None
    if key == "bench":
        return r["psnr"]["weighted"]
    return (r.get("off") or {}).get(key)


def calibration(ok, today):
    """which metrics agree with the owner's eye: spatial AQ clearer than temporal AQ, AQ on better than off"""
    temporal = next((r for r in ok if same_but(r, today, aq=2)), None)
    off = next((r for r in ok if same_but(r, today, aq=0)), None)
    p1 = next((r for r in ok if same_but(r, today, preset=1)), None)
    pairs = [("spatial > temporal AQ (eye)", temporal), ("AQ on > off (eye)", off)]
    print("\n--- calibration: does each metric agree with what the eye decided? (today minus the other; + = agrees)")
    print(f"{'metric':22s} " + " ".join(f"{p[0]:>28s}" for p in pairs) + f" {'P3 > P1 (sanity)':>18s}  verdict")
    trusted = []
    for key, name in METRICS:
        cells, agree, seen = [], 0, 0
        for _, other in pairs:
            a, b = value(today, key), value(other, key)
            if a is None or b is None:
                cells.append(f"{'-':>28s}")
                continue
            seen += 1
            agree += (a - b) > 0
            cells.append(f"{a - b:+27.2f}{'+' if a - b > 0 else 'x'}")
        a, b = value(today, key), value(p1, key)
        sanity = f"{a - b:+17.2f}{'+' if a - b > 0 else 'x'}" if a is not None and b is not None else f"{'-':>18s}"
        verdict = "trusted" if seen and agree == seen else "NOT trusted" if seen else "no data"
        if seen and agree == seen:
            trusted.append(key)
        print(f"{name:22s} " + " ".join(cells) + f" {sanity}  {verdict}")
    return trusted


def report(d):
    start, res, summ, refev = load(d)
    ok = [r for r in res if r.get("ok")]
    bad = [r for r in res if not r.get("ok")]
    if not ok:
        print(f"no configuration ran ({d}): " + "; ".join(f"{r['label']}: {r.get('error')}" for r in bad))
        return None
    t = summ.get("today") if isinstance(summ.get("today"), dict) else None
    today = next((r for r in ok if t and r["label"] == t["label"]), None) or \
        next((r for r in ok if r.get("preset") == 3 and r.get("tuning") == 2 and r.get("multipass") == 0 and r.get("aq") == 1), ok[0])
    motion = start.get("motion", "look")
    print(f"\n=== NVENC options, motion '{motion}', on {start.get('gpu', '?')}: eye {start.get('eye')}, {start.get('fps')} fps, "
          f"{start.get('bitrate_mbps')} Mbps, budget {summ.get('realtime_limit_ms', 0):.1f} ms; today = {short(today['label'])}  ({d.name})")
    meta = offline(d, ok, refev)
    if meta is None:
        print("  (no reference dump: the benchmark's own PSNR only; run with --ref-frames for the offline metrics)")
    t50 = today["encode_ms"]["p50"]
    f = lambda v, w=6: f"{v:{w}.2f}" if isinstance(v, (int, float)) else f"{'-':>{w}s}"
    print(f"{'configuration':44s} {'p50':>5s} {'p95':>5s} {'Mbps':>5s} {'bench':>6s} {'XPSNR':>6s} {'VMAF':>6s} {'SSIMdB':>6s} {'PSNR':>6s} "
          f"{'wst5%':>6s} {'tPSNR':>6s} {'det%':>6s} {'+det%':>6s} {'dp50':>6s} {'sl':>4s} rt")
    for r in sorted(ok, key=lambda r: r["encode_ms"]["p50"]):
        e, o = r["encode_ms"], r.get("off") or {}
        mark = " <- today" if r["label"] == today["label"] else ""
        print(f"{short(r['label'])[:44]:44s} {e['p50']:5.2f} {e['p95']:5.2f} {r['produced_mbps']:5.0f} {f(r['psnr']['weighted'])} {f(o.get('xpsnr'))} "
              f"{f(o.get('vmaf'))} {f(o.get('ssim'))} {f(o.get('psnr'))} {f(o.get('psnr_p5'))} {f(o.get('tpsnr'))} {f(o.get('detail'))} "
              f"{f(o.get('detail_added'))} {e['p50'] - t50:+6.2f} {r.get('slices_per_frame', 0):4.1f} {'yes' if r.get('realtime') else 'NO'}{mark}")
        if o.get("error"):
            print(f"    metric error: {o['error'][:200]}")
    for r in bad:
        print(f"{short(r['label'])[:44]:44s} FAILED: {r.get('error', '')[:120]}")

    trusted = calibration(ok, today) if meta else []
    key = next((k for k in PREFERRED if k in trusted), "bench")
    name = dict(METRICS)[key]
    curve = [r for r in ok if plain(r, today)]
    print(f"\n--- at equal encode time ({name}, the first trusted metric): each option against the one-pass preset nearest in p50")
    for r in sorted(ok, key=lambda r: r["encode_ms"]["p50"]):
        if plain(r, today) or not curve or value(r, key) is None:
            continue
        ref = min(curve, key=lambda c: abs(c["encode_ms"]["p50"] - r["encode_ms"]["p50"]))
        if value(ref, key) is None:
            continue
        dq, de = value(r, key) - value(ref, key), r["encode_ms"]["p50"] - ref["encode_ms"]["p50"]
        verdict = "better" if dq > 0.1 and de <= 0.3 else "worse" if dq < -0.1 else "same"
        print(f"{short(r['label'])[:40]:40s} vs {short(ref['label'])[:24]:24s} p50 {r['encode_ms']['p50']:5.2f} / {ref['encode_ms']['p50']:5.2f} "
              f"({de:+.2f} ms)  {name} {dq:+.2f}  {verdict}")
    clocks = summ.get("gpu_clocks") or {}
    if clocks and not clocks.get("stable", True):
        print(f"\nWARNING: {clocks.get('note')}")

    c = crops(d, start, ok)
    for kind, items in c.items():
        if items:
            cols = min(6, len(items))
            print(f"\nstills ({kind}): {d / 'crops'}; montage_{kind}.png reads left to right, {cols} per row: " +
                  "; ".join(f"{i // cols + 1}.{i % cols + 1} {short(l)}" for i, (l, _) in enumerate(items)))
    made = clips(d, ok, today, meta)
    if made:
        print(f"\nclips (left: today, right: the option; 00: the encoder's input left, today right): {d / 'clips'} ({len(made)} files, mpv or VLC)")
    json.dump({"motion": motion, "today": today["label"], "trusted": trusted, "results": ok, "failed": bad}, open(d / "nvenc_sweep.json", "w"), indent=1)
    return {"motion": motion, "today": today, "ok": ok, "trusted": trusted}


def across(runs):
    """the options against today in every motion, on the first metric trusted in all of them"""
    runs = [x for x in runs if x]
    if len(runs) < 2:
        return
    key = next((k for k in PREFERRED if all(k in x["trusted"] for x in runs)), "bench")
    name = dict(METRICS)[key]
    print(f"\n=== across motions: {name} (trusted in every motion) and encode p50, each option minus today")
    labels = []
    for x in runs:
        for r in x["ok"]:
            if r["label"] not in labels and r["label"] != x["today"]["label"]:
                labels.append(r["label"])
    print(f"{'configuration':44s} " + " ".join(f"{x['motion']:>15s}" for x in runs) + f" {'worst':>7s}")
    for l in labels:
        cells, worst = [], None
        for x in runs:
            r = next((r for r in x["ok"] if r["label"] == l), None)
            a, b = value(r, key), value(x["today"], key)
            if a is None or b is None:
                cells.append(f"{'-':>15s}")
                continue
            dq, de = a - b, r["encode_ms"]["p50"] - x["today"]["encode_ms"]["p50"]
            worst = dq if worst is None else min(worst, dq)
            cells.append(f"{dq:+6.2f} {de:+5.2f}ms")
        print(f"{short(l)[:44]:44s} " + " ".join(cells) + (f" {worst:+7.2f}" if worst is not None else f" {'-':>7s}"))
    print("Worth the 5090: better than today in every motion (worst > 0) at no more encode time, or as good and cheaper.")


def main(argv):
    if "--report" in argv:
        dirs = [Path(a) for a in argv[argv.index("--report") + 1:] if not a.startswith("--")]
        across([report(d) for d in dirs])
        return 0
    eye, mbps, motions, ref_frames, dump, i = None, None, NAMES, 45, True, 1
    while i < len(argv):
        a = argv[i]
        if a == "--motions":
            motions, i = argv[i + 1].split(","), i + 1
        elif a == "--ref-frames":
            ref_frames, i = int(argv[i + 1]), i + 1
        elif a == "--no-dump":
            dump = False
        elif "x" in a.lower():
            eye = a
        elif a.isdigit():
            mbps = a
        i += 1
    out = []
    for m in motions:
        cmd = [sys.executable, str(ROOT / "harness/run.py"), "bench-quality", "nvenc", "--motion", m] + (["--eye", eye] if eye else []) \
            + (["--mbps", mbps] if mbps else []) + (["--dump", str(ref_frames), "--ref-frames", str(ref_frames)] if dump else [])
        p = subprocess.run(cmd, capture_output=True, text=True)
        print(p.stdout.strip())
        pattern = "*_bench_quality_nvenc" + (f"_{eye}" if eye else "") + (f"_{mbps}mbps" if mbps else "") + f"_{m}"
        found = sorted((ROOT / "harness/results").glob(pattern))
        if not found:
            print(f"no results folder for '{m}': the run did not start (builder reachable? the host built from this branch?)")
            continue
        out.append(report(found[-1]))
    across(out)
    return 0 if out else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
