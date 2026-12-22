#!/usr/bin/env python3
"""Profiles for the governor's minilab (tools/governor, docs/PLAN_2_1_FRAME_GOVERNOR.md 7.1) from the sessions we keep.

A debug session of a real headset has `client_graph.csv`: per displayed frame, ALVR's legs in ms (encode, network, decode, the
decoder queue, ...). This writes, per session, the encode times and the link's times (network + decode) in the order they
happened, so the minilab replays the real link with its bursts instead of a Gaussian. ALVR's network figure is a remainder, not a
measurement: it carries what the other legs miss.

    python3 harness/minilab_profile.py <folder with sessions> <output folder> [--min-frames 6000]

The profiles hold timings only, no name of a game or a person; they are still kept out of the repository (they come from
private sessions). Text, one value per line group:

    date 2026-11-21    the session's day, when its folder says it
    period_ms 10.0
    queue_p50 8.3      the real decoder queue (what the frames waited at the headset), for checking the floor's model
    queue_p90 14.2
    stale 0.0083       the real share of display intervals longer than 1.5 periods
    transit 28872      then that many values
    encode 28872
"""
import csv, hashlib, os, re, sys


def quantile(v, p):
    v = sorted(v)
    return v[min(len(v) - 1, int(p * (len(v) - 1)))]


def period_of(intervals):
    """The display period: the refresh rate whose multiple the median interval between new frames is closest to."""
    med = quantile(intervals, 0.5)
    best = min((abs(med / c - round(med / c)) * c, c) for c in (10.0, 1000 / 90, 1000 / 120, 1000 / 72) if round(med / c) >= 1)
    return best[1]


def profile(graph_csv):
    rows = list(csv.DictReader(open(graph_csv)))
    rows = rows[len(rows) // 5:]  # the start of a session is a loading screen
    transit = [float(r["network_ms"]) + float(r["decode_ms"]) for r in rows]
    encode = [float(r["encode_ms"]) for r in rows]
    queue = [float(r["decoder_queue_ms"]) for r in rows]
    frames = os.path.join(os.path.dirname(graph_csv), "client_frames.csv")
    intervals = [float(r["frame_interval_ms"]) for r in list(csv.DictReader(open(frames)))[len(rows) // 4:]] if os.path.exists(frames) else []
    intervals = [x for x in intervals if 0 < x < 1000]
    period = period_of(intervals) if intervals else 10.0
    stale = sum(1 for x in intervals if x > 1.5 * period) / max(1, len(intervals))
    return period, transit, encode, queue, stale


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 2:
        sys.exit(__doc__)
    src, out = args
    min_frames = int(sys.argv[sys.argv.index("--min-frames") + 1]) if "--min-frames" in sys.argv else 6000
    os.makedirs(out, exist_ok=True)
    seen, n = set(), 0
    for root, _, files in sorted(os.walk(src)):
        if "client_graph.csv" not in files:
            continue
        try:
            period, transit, encode, queue, stale = profile(os.path.join(root, "client_graph.csv"))
        except (KeyError, ValueError):
            continue
        if len(transit) < min_frames:
            continue
        key = hashlib.sha1(repr(transit[:2000]).encode()).hexdigest()[:10]
        if key in seen:  # the same session copied into another folder
            continue
        seen.add(key)
        n += 1
        with open(os.path.join(out, f"field_{n:03d}.profile"), "w") as f:
            day = re.search(r"20\d\d-?\d\d-?\d\d", root)
            f.write(f"date {day.group(0) if day else 'unknown'}\n")
            f.write(f"period_ms {period:.4f}\nqueue_p50 {quantile(queue, 0.5):.2f}\nqueue_p90 {quantile(queue, 0.9):.2f}\nstale {stale:.5f}\n")
            for name, v in (("transit", transit[:30000]), ("encode", encode[:30000])):
                f.write(f"{name} {len(v)}\n" + "\n".join(f"{x:.2f}" for x in v) + "\n")
        t50 = quantile(transit, 0.5)
        print(f"field_{n:03d}: {len(transit)} frames, period {period:.1f} ms, link p50 {t50:.1f} ms, p99 +{quantile(transit, 0.99) - t50:.1f}, "
              f"p99.9 +{quantile(transit, 0.999) - t50:.1f}, encode p50 {quantile(encode, 0.5):.1f}, queue p50 / p90 {quantile(queue, 0.5):.1f} / {quantile(queue, 0.9):.1f}, stale {100 * stale:.2f} %")
    print(f"{n} profiles in {out}")


if __name__ == "__main__":
    main()
