#!/usr/bin/env python3
"""What the debug session costs the timed threads (lab plan step 1 "before it", branch perf-lab-201): x_debugcost_* runs split by arm.

    python3 harness/debugcost_report.py <result folder> [...]

The scenario switches the host's debug session on and off through its stdin every 10 s. The host's `user_settings` events say when each
switch took effect; its `encoder_stats` events are 2 s windows. A window counts for an arm when it lies wholly inside it (the window
straddling a switch is left out). Per arm and per run: the windows, encode p50 / p95 (medians over the windows), the share of sends later
than 11 ms after their boundary, and per 1000 outputs the generator's repeats, its boundaries without a sample and the encoder overruns
(the counters are cumulative: per-window deltas). The arms differ only when their spreads do not overlap in every run.
Stdlib only.
"""
import json, statistics as st, sys
from pathlib import Path


def events(d):
    p = Path(d) / "host_stdout.txt"
    out = []
    for line in (p.read_text(errors="replace").splitlines() if p.exists() else []):
        if not line.startswith("{"):
            continue
        try:
            out.append(json.loads(line))
        except ValueError:
            pass
    return out


def g(d, *path, default=0):
    for k in path:
        if not isinstance(d, dict) or k not in d:
            return default
        d = d[k]
    return d


def report(d):
    ev = events(d)
    switches = [(e["t_ms"], bool(e["data"].get("debug"))) for e in ev if e.get("event") == "user_settings"]
    if not switches:
        print(f"{d}: no debug switch seen")
        return None
    def arm(t0, t1):
        state = False
        for t, on in switches:
            if t0 < t < t1:
                return None       # a switch inside the window
            if t <= t0:
                state = on
        return "on" if state else "off"
    stats = [e for e in ev if e.get("event") == "encoder_stats" and g(e, "data", "frames") > 0]
    rows = {"on": [], "off": []}
    prev = None
    for e in stats:
        t1 = e["t_ms"]
        cur = {"rep": g(e, "data", "pipeline", "frame_gen", "repeats"), "nos": g(e, "data", "pipeline", "frame_gen", "no_sample"),
               "ovr": g(e, "data", "pipeline", "encoder_overruns")}
        if prev is not None:
            a = arm(prev["t"], t1)
            if a and prev["t"] >= 15000:   # the first 15 s: the game is starting
                sat = g(e, "data", "send_after_tick_ms", default={}) or {}
                n = max(1, g(e, "data", "frames"))
                rows[a].append({"p50": g(e, "data", "encode_ms_p50"), "p95": g(e, "data", "encode_ms_p95"), "fps": g(e, "data", "fps"),
                                "late": 100.0 * (sat.get("over_11ms") or 0) / max(1, sat.get("n") or n),
                                "sat_p95": sat.get("p95") or 0.0,
                                "rep": 1000.0 * (cur["rep"] - prev["rep"]) / n, "nos": 1000.0 * (cur["nos"] - prev["nos"]) / n,
                                "ovr": 1000.0 * (cur["ovr"] - prev["ovr"]) / n})
        prev = dict(cur, t=t1)
    print(f"\n== {d}")
    keys = [("fps", "fps"), ("p50", "enc p50"), ("p95", "enc p95"), ("late", "late %"), ("sat_p95", "send p95"), ("rep", "rep/1k"), ("nos", "nosmp/1k"), ("ovr", "ovr/1k")]
    print(f"{'arm':4s} {'win':>4s} " + " ".join(f"{h:>16s}" for _, h in keys))
    res = {}
    for a in ("off", "on"):
        r = rows[a]
        if not r:
            print(f"{a:4s}    0")
            continue
        res[a] = {k: (st.median(x[k] for x in r), min(x[k] for x in r), max(x[k] for x in r)) for k, _ in keys}
        print(f"{a:4s} {len(r):4d} " + " ".join(f"{res[a][k][0]:6.2f} [{res[a][k][1]:4.1f}-{res[a][k][2]:4.1f}]" for k, _ in keys))
    return res


def main(argv):
    if not argv:
        print(__doc__)
        return 3
    for d in argv:
        report(d)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
