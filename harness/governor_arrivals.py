#!/usr/bin/env python3
"""Estimate changes in client report delay from adjacent raw ALVR reports.

This is an interval measurement. Neither an absolute one-way delay nor an RTT
can be recovered without additional signal. Do not feed this into a ping estimator.
"""
import argparse
import csv
import hashlib
import math
from pathlib import Path


def report(row):
    return (1000 * float(row["t_recv"]), float(row["frame_interval_ms"]),
            float(row["vsync_queue_ms"]), float(row["client_comp_ms"]))


def difference(prev, cur):
    # Client interval measures estimated vsync time, including remaining queue.
    elapsed = cur[1] - cur[2] + prev[2]
    gap = cur[0] - prev[0]
    if not (all(map(math.isfinite, (*prev, *cur))) and 0 < cur[1] <= 50
            and 0 <= prev[2] < 100 and 0 <= cur[2] < 100
            and 0 < elapsed <= 50 and 0 < gap <= 50 and 0 <= cur[3] <= 50):
        return None
    return gap - elapsed


def summarize(name, values, total):
    change = sorted(d for d, _ in values)
    absolute = sorted(abs(d) for d in change)
    comp = sorted(c for _, c in values)
    def pct(arr, q):
        return round(arr[math.ceil(len(arr) * q) - 1], 4)
    out = dict(series=name, pairs=total, used=len(values), excluded=total-len(values))
    for k, a in (("change", change), ("abs_change", absolute), ("client_comp", comp)):
        for q in (50, 95, 99):
            out[f"{k}_p{q}_ms"] = pct(a, q/100)
    for limit in (1, 2, 4):
        out[f"rise_over_{limit}ms_pct"] = round(100*sum(d > limit+1e-7 for d in change)/len(change), 4)
    return out


def analyze(root):
    seen, result, pooled = set(), [], []
    total = 0
    for path in sorted(root.rglob("client_frames.csv")):
        digest = hashlib.sha256(path.read_bytes()).digest()
        if digest in seen:
            continue
        seen.add(digest)
        prev, n, data = None, 0, []
        with path.open(newline="", encoding="utf-8-sig") as stream:
            for row in csv.DictReader(stream):
                try:
                    current = report(row)
                except (ValueError, TypeError, KeyError):
                    prev = None
                    continue
                if prev is not None:
                    n += 1
                    d = difference(prev, current)
                    if d is not None:
                        data.append((d, current[3]))
                prev = current
        if data:
            result.append(summarize(f"capture_{len(result)+1:02}", data, n))
            pooled.extend(data)
            total += n
    if not result:
        raise ValueError("no usable report intervals")
    result.append(summarize("pooled", pooled, total))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    rows = analyze(args.root)
    with args.out.open("x", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)
    print(len(rows)-1, "captures", rows[-1])
