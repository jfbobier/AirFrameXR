"""Prepare repeatable OpenXR workloads, shared by all synthesis methods. Stdlib only.

Generate one numeric trace per arm. The rig-specific unit is a 4096x4096 RGBA16F copy.
The game frame index starts at one. Never use capped inter-frame times as CPU work.
"""
import argparse
import csv
import json
import math
import random
import statistics
from pathlib import Path

HEADER = ["frame", "cpu_us", "block_ms", "gpu_copies", "post_us"]
LIMITS = (250000, 250, 256, 250000)
CALIBRATION = (0, 2, 4, 8, 16, 24, 32, 48)


def read(path, frames=None, *, portable=False):
    header = ["frame", "cpu_us", "block_ms", "gpu_us", "post_us"] if portable else HEADER
    limits = (250000, 250, 250000, 250000) if portable else LIMITS
    with Path(path).open(encoding="utf-8-sig", newline="") as f:
        reader = csv.reader(f)
        if next(reader, None) != header:
            raise ValueError("expected " + ",".join(header))
        rows = []
        for i, row in enumerate(reader, 1):
            if len(row) != 5 or not all(x.isascii() and x.isdigit() for x in row):
                raise ValueError(f"bad workload row {i}")
            n, *work = map(int, row)
            if n != i or any(v > cap for v, cap in zip(work, limits)):
                raise ValueError(f"invalid frame number or out-of-range work at row {i}")
            rows.append(tuple(work))
    if not rows or (frames is not None and len(rows) != frames):
        raise ValueError(f"expected {frames or 'nonzero'} workload frames, got {len(rows)}")
    return rows


def convert(rows, calibration):
    """Map GPU microseconds to the local copy sweep. Never extrapolate above the measured range."""
    points = sorted((int(k), float(v["median_ms"]) * 1000)
                    for k, v in calibration.items() if int(k) > 0 and int(v["n"]) >= 10)
    points.insert(0, (0, 0.0))
    if len(points) < 3 or any(not math.isfinite(b) or a >= b for (_, a), (_, b) in zip(points, points[1:])):
        raise ValueError("need at least two increasing, well-sampled GPU calibration points")
    result = []
    for i, (cpu, block, gpu_us, post) in enumerate(rows, 1):
        for (lo, left), (hi, right) in zip(points, points[1:]):
            if gpu_us <= right:
                copies = round(lo + (hi - lo) * (gpu_us - left) / (right - left))
                result.append((cpu, block, copies, post))
                break
        else:
            raise ValueError(f"frame {i} exceeds calibrated GPU range ({points[-1][1]:.0f} us)")
    return result


def write(path, rows):
    if not rows or any(len(r) != 4 or any(v < 0 or v > cap for v, cap in zip(r, LIMITS)) for r in rows):
        raise ValueError("invalid CPU, block, GPU or post cost")
    with Path(path).open("w", newline="", encoding="ascii") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(HEADER)
        for i, row in enumerate(rows, 1):
            w.writerow((i, *row))


def make(case, frames, cpu_ms, copies, at, extra_ms, seed, levels=CALIBRATION):
    """Clustered costs are synthetic until validated with a held-out game session."""
    rng = random.Random(seed)
    if case in ("cpu", "gpu", "stall") and not 1 <= at <= frames:
        raise ValueError("hitch frame outside workload")
    if case == "gpu" and copies <= 0:
        raise ValueError("choose the extra GPU copies from this rig's calibration")
    rows = []
    for i in range(1, frames + 1):
        cpu, block, gpu, post = round(cpu_ms * 1000), 0, copies, 0
        if case == "calibrate":
            gpu = levels[((i - 1) // 40) % len(levels)]
        elif case == "cpu" and i == at:
            cpu += round(extra_ms * 1000)
        elif case == "stall" and i == at:
            block = round(extra_ms)
        elif case == "gpu":
            gpu = copies if i == at else 0
        elif case == "mixed":
            # CPU bursts lead GPU bursts. Preserve entire rows when shuffling.
            phase = i % 247
            cpu += rng.randint(-900, 900) + (4300 if 50 <= phase < 66 else 0)
            post = rng.randint(100, 900)
            gpu = copies * (2 if 54 <= phase < 72 else 1)
            block = 11 if phase in (132, 133) else 0
        rows.append((cpu, block, gpu, post))
    return rows


def verify(folder):
    """Reject a stale probe, truncated playback or a mismatch in commanded copies."""
    workload = read(folder / "workload.csv")
    with (folder / "app_timing.csv").open(newline="") as f:
        rows = list(csv.DictReader(f))
    if len(rows) != len(workload) or "gpu_sample_frame" not in rows[0]:
        raise ValueError("incomplete workload or old probe, rebuild the lab probe")
    samples = {}
    for i, row in enumerate(rows, 1):
        if int(row["frame"]) != i or int(row["gpu_copies"]) != workload[i - 1][2]:
            raise ValueError(f"wrong workload at frame {i}")
        n = int(row["gpu_sample_frame"])
        if n:
            if not 0 < n < i or n in samples or float(row["gpu_copy_ms"]) < 0:
                raise ValueError(f"invalid delayed GPU sample at frame {i}")
            samples[n] = float(row["gpu_copy_ms"])
    by_count = {}
    for n, ms in samples.items():
        if n > len(rows) // 5:
            by_count.setdefault(workload[n - 1][2], []).append(ms)
    return {str(k): {"n": len(v), "median_ms": round(statistics.median(v), 4)}
            for k, v in sorted(by_count.items())}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("case", choices=["steady", "cpu", "gpu", "stall", "mixed", "calibrate", "shuffle", "convert"])
    p.add_argument("output", type=Path)
    p.add_argument("--source", type=Path, help="ordered CSV to shuffle or convert")
    p.add_argument("--calibration", type=Path, help="gpu_copy_times.json from this rig's sweep")
    p.add_argument("--frames", type=int, default=2000)
    p.add_argument("--cpu-ms", type=float, default=14)
    p.add_argument("--copies", type=int, default=0, help="GPU copies per frame, or extra at --at for gpu")
    p.add_argument("--at", type=int, default=800)
    p.add_argument("--extra-ms", type=float, default=8, help="CPU or stall hitch")
    p.add_argument("--seed", type=int, default=208)
    p.add_argument("--levels", default=",".join(map(str, CALIBRATION)),
                   help="calibrate: copy counts, 40 frames each, in turn. On this rig the top count should cost a little more than the largest GPU frame to convert")
    args = p.parse_args()
    if args.case in ("shuffle", "convert"):
        if not args.source or args.output.resolve() == args.source.resolve():
            p.error("supply --source with a distinct output file")
        if args.case == "convert":
            if not args.calibration or args.output.resolve() == args.calibration.resolve():
                p.error("supply --calibration with a distinct output file")
            rows = convert(read(args.source, portable=True), json.loads(args.calibration.read_text()))
        else:
            rows = read(args.source)
            random.Random(args.seed).shuffle(rows)
    else:
        if args.source:
            p.error("--source is for shuffle or convert only")
        levels = tuple(int(x) for x in args.levels.split(","))
        if args.case == "calibrate" and (len(levels) < 3 or sorted(set(levels)) != sorted(levels) or levels[0] != 0):
            p.error("--levels needs 0 first and at least two distinct non-zero counts")
        rows = make(args.case, args.frames, args.cpu_ms, args.copies, args.at, args.extra_ms, args.seed, levels)
    write(args.output, rows)


if __name__ == "__main__":
    main()
