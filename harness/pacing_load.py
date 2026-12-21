"""Prepare repeatable OpenXR workloads, shared by all synthesis methods. Stdlib only.

Generate one numeric trace per arm. Two rig-specific GPU units: a 4096x4096 RGBA16F copy (memory traffic) and one dispatch
of NVIDIA's NRI Samples compute workload (arithmetic, tools/probe/trace_load.h). --unit picks the one a generated profile uses.
The game frame index starts at one. Never use capped inter-frame times as CPU work.
"""
import argparse
import csv
import json
import math
import random
import statistics
from pathlib import Path

HEADER = ["frame", "cpu_us", "block_ms", "gpu_copies", "gpu_alu", "post_us"]
LIMITS = (250000, 250, 256, 1024, 250000)
OLD_HEADER = ["frame", "cpu_us", "block_ms", "gpu_copies", "post_us"]   # before the compute unit: read with gpu_alu 0
PORTABLE = ["frame", "cpu_us", "block_ms", "gpu_us", "post_us"]
UNITS = ("copies", "alu")
GPU = {"copies": 2, "alu": 3}   # each unit's place in a row (cpu, block, copies, alu, post)
CALIBRATION = (0, 2, 4, 8, 16, 24, 32, 48)


def read(path, frames=None, *, portable=False):
    with Path(path).open(encoding="utf-8-sig", newline="") as f:
        reader = csv.reader(f)
        head = next(reader, None)
        if portable:
            if head != PORTABLE:
                raise ValueError("expected " + ",".join(PORTABLE))
            limits = (250000, 250, 250000, 250000)
        elif head == HEADER:
            limits = LIMITS
        elif head == OLD_HEADER:
            limits = (250000, 250, 256, 250000)
        else:
            raise ValueError("expected " + ",".join(HEADER))
        rows = []
        for i, row in enumerate(reader, 1):
            if len(row) != len(head) or not all(x.isascii() and x.isdigit() for x in row):
                raise ValueError(f"bad workload row {i}")
            n, *work = map(int, row)
            if n != i or any(v > cap for v, cap in zip(work, limits)):
                raise ValueError(f"invalid frame number or out-of-range work at row {i}")
            if head == OLD_HEADER:
                work.insert(GPU["alu"], 0)
            rows.append(tuple(work))
    if not rows or (frames is not None and len(rows) != frames):
        raise ValueError(f"expected {frames or 'nonzero'} workload frames, got {len(rows)}")
    return rows


def convert(rows, calibration, unit="copies"):
    """Map GPU microseconds to this rig's sweep of one unit. Never extrapolate above the measured range."""
    table = calibration.get(unit) or {}
    points = sorted((int(k), float(v["median_ms"]) * 1000)
                    for k, v in table.items() if int(k) > 0 and int(v["n"]) >= 10)
    points.insert(0, (0, 0.0))
    if len(points) < 3 or any(not math.isfinite(b) or a >= b for (_, a), (_, b) in zip(points, points[1:])):
        raise ValueError(f"need at least two increasing, well-sampled {unit} points: run calibrate --unit {unit} on this rig")
    result = []
    for i, (cpu, block, gpu_us, post) in enumerate(rows, 1):
        for (lo, left), (hi, right) in zip(points, points[1:]):
            if gpu_us <= right:
                row = [cpu, block, 0, 0, post]
                row[GPU[unit]] = round(lo + (hi - lo) * (gpu_us - left) / (right - left))
                result.append(tuple(row))
                break
        else:
            raise ValueError(f"frame {i} exceeds calibrated GPU range ({points[-1][1]:.0f} us)")
    return result


def write(path, rows):
    if not rows or any(len(r) != len(LIMITS) or any(v < 0 or v > cap for v, cap in zip(r, LIMITS)) for r in rows):
        raise ValueError("invalid CPU, block, GPU or post cost")
    with Path(path).open("w", newline="", encoding="ascii") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(HEADER)
        for i, row in enumerate(rows, 1):
            w.writerow((i, *row))


def make(case, frames, cpu_ms, gpu, at, extra_ms, seed, levels=CALIBRATION, unit="copies"):
    """Clustered costs are synthetic until validated with a held-out game session. `gpu` counts units of `unit`."""
    rng = random.Random(seed)
    if case in ("cpu", "gpu", "stall") and not 1 <= at <= frames:
        raise ValueError("hitch frame outside workload")
    if case == "gpu" and gpu <= 0:
        raise ValueError("choose the extra GPU units from this rig's calibration")
    rows = []
    for i in range(1, frames + 1):
        cpu, block, count, post = round(cpu_ms * 1000), 0, gpu, 0
        if case == "calibrate":
            count = levels[((i - 1) // 40) % len(levels)]
        elif case == "cpu" and i == at:
            cpu += round(extra_ms * 1000)
        elif case == "stall" and i == at:
            block = round(extra_ms)
        elif case == "gpu":
            count = gpu if i == at else 0
        elif case == "mixed":
            # CPU bursts lead GPU bursts. Preserve entire rows when shuffling.
            phase = i % 247
            cpu += rng.randint(-900, 900) + (4300 if 50 <= phase < 66 else 0)
            post = rng.randint(100, 900)
            count = gpu * (2 if 54 <= phase < 72 else 1)
            block = 11 if phase in (132, 133) else 0
        row = [cpu, block, 0, 0, post]
        row[GPU[unit]] = count
        rows.append(tuple(row))
    return rows


def verify(folder):
    """Reject a stale probe, truncated playback or a mismatch in commanded work. Return each unit's measured GPU time
    by count, from the frames where the other unit is idle (frames with both are measured, not used for calibration)."""
    workload = read(folder / "workload.csv")
    with (folder / "app_timing.csv").open(newline="") as f:
        rows = list(csv.DictReader(f))
    if len(rows) != len(workload) or "gpu_alu" not in rows[0]:
        raise ValueError("incomplete workload or old probe, rebuild the lab probe")
    samples = {}
    for i, row in enumerate(rows, 1):
        w = workload[i - 1]
        if int(row["frame"]) != i or int(row["gpu_copies"]) != w[GPU["copies"]] or int(row["gpu_alu"]) != w[GPU["alu"]]:
            raise ValueError(f"wrong workload at frame {i}")
        n = int(row["gpu_sample_frame"])
        if n:
            ms = float(row["gpu_load_ms"])
            if not 0 < n < i or n in samples or ms < 0:
                raise ValueError(f"invalid delayed GPU sample at frame {i}")
            samples[n] = ms
    by = {unit: {} for unit in UNITS}
    for n, ms in samples.items():
        if n <= len(rows) // 5:
            continue
        copies, alu = workload[n - 1][GPU["copies"]], workload[n - 1][GPU["alu"]]
        if alu == 0:
            by["copies"].setdefault(copies, []).append(ms)
        if copies == 0:
            by["alu"].setdefault(alu, []).append(ms)
    return {unit: {str(k): {"n": len(v), "median_ms": round(statistics.median(v), 4)} for k, v in sorted(table.items())}
            for unit, table in by.items()}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("case", choices=["steady", "cpu", "gpu", "stall", "mixed", "calibrate", "shuffle", "convert"])
    p.add_argument("output", type=Path)
    p.add_argument("--source", type=Path, help="ordered CSV to shuffle or convert")
    p.add_argument("--calibration", type=Path, help="gpu_load_times.json from this rig's sweep")
    p.add_argument("--unit", choices=UNITS, default="copies",
                   help="GPU work of a generated or converted profile: copies (memory traffic) or alu (compute dispatches)")
    p.add_argument("--frames", type=int, default=2000)
    p.add_argument("--cpu-ms", type=float, default=14)
    p.add_argument("--gpu", "--copies", dest="gpu", type=int, default=0, help="GPU units per frame, or extra at --at for gpu")
    p.add_argument("--at", type=int, default=800)
    p.add_argument("--extra-ms", type=float, default=8, help="CPU or stall hitch")
    p.add_argument("--seed", type=int, default=208)
    p.add_argument("--levels", default=",".join(map(str, CALIBRATION)),
                   help="calibrate: unit counts, 40 frames each, in turn. On this rig the top count should cost a little more than the largest GPU frame to convert")
    args = p.parse_args()
    if args.case in ("shuffle", "convert"):
        if not args.source or args.output.resolve() == args.source.resolve():
            p.error("supply --source with a distinct output file")
        if args.case == "convert":
            if not args.calibration or args.output.resolve() == args.calibration.resolve():
                p.error("supply --calibration with a distinct output file")
            rows = convert(read(args.source, portable=True), json.loads(args.calibration.read_text()), args.unit)
        else:
            rows = read(args.source)
            random.Random(args.seed).shuffle(rows)
    else:
        if args.source:
            p.error("--source is for shuffle or convert only")
        levels = tuple(int(x) for x in args.levels.split(","))
        if args.case == "calibrate" and (len(levels) < 3 or sorted(set(levels)) != sorted(levels) or levels[0] != 0):
            p.error("--levels needs 0 first and at least two distinct non-zero counts")
        rows = make(args.case, args.frames, args.cpu_ms, args.gpu, args.at, args.extra_ms, args.seed, levels, args.unit)
    write(args.output, rows)


if __name__ == "__main__":
    main()
