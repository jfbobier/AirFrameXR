#!/usr/bin/env python3
"""Where a late output's time goes (lab plan step 1, docs/PERFORMANCE_FINDINGS.md "Still open"; branch perf-lab-201, telemetry build).

    python3 harness/out_trace.py <result folder> [...] [--period-ms 10] [--json]

Reads host_pipeline.csv, whose rows carry the lab trace (tools/host/src/pipeline.rs `out_tr`): per output its kind (A a game frame without
generation, G generated, R the rendered frame, Q re-sent (until 2.1.0; since 2026-12-25 nothing is sent there, Q is a fate row only), N green), its position in the pair (t_pos), the boundary it was made for, when the
encoder thread took the job, and on the encoder thread the arrival wait, the ingest, the pose wait, the generator's render and the foveation +
NVENC transmit. An output is late when it is handed to ALVR more than one display period after its boundary (the host's
`send_after_tick_ms`). Per position: the share late, the age's p50 / p95 / p99, and the mean of each station over all outputs and over the
late ones, so the station that grows in the late ones is the one to work on. Stations:
  queue      boundary -> the encoder thread takes the job (the thread was busy with the previous output, or the mailbox lock)
  arrival    the wait for the rendered frame at a boundary with nothing due (AIRFRAMEXR_FG_ARRIVAL_WAIT_MS)
  ingest     the pair's ingest (copy of the rendered frame into the generator's history)
  pose       the wait for a fresh tracking sample (AIRFRAMEXR_FG_SAMPLE_WAIT_MS)
  render     the generator's Render (camera-turn wait and readback, the network, the synthesis), generated and rendered outputs
  transmit   the foveation pass and NVENC (submit to packets out)
  rest       the remainder up to the hand-over to ALVR (locks, the send)
Stdlib only.
"""
import csv, json, statistics as st, sys
from pathlib import Path

STATIONS = ["queue", "arrival", "ingest", "pose", "render", "transmit", "rest"]


def pct(v, q):
    if not v:
        return float("nan")
    s = sorted(v)
    return s[min(len(s) - 1, max(0, int(round(q * len(s) + 0.5)) - 1))]


def rows(d):
    p = Path(d) / "host_pipeline.csv"
    if not p.exists():
        return []
    out = []
    with open(p, newline="") as f:
        for r in csv.DictReader(f):
            if r.get("kind") in (None, ""):
                continue
            try:
                tb, tp, ts = float(r["t_boundary"]), float(r["t_pickup"]), float(r["t_send"])
                aw, ig, pw = float(r["arrival_wait_ms"]), float(r["ingest_ms"]), float(r["pose_wait_ms"])
                rd, tx, enc = float(r["render_ms"]), float(r["transmit_ms"]), float(r["encode_ms"])
            except (KeyError, ValueError):
                continue
            if tb <= 0 or ts <= 0:
                continue
            age = (ts - tb) * 1000.0
            queue = (tp - tb) * 1000.0
            work = (ts - tp) * 1000.0
            out.append({"kind": r["kind"], "t_pos": float(r["t_pos"]), "age": age, "queue": queue, "arrival": aw, "ingest": ig, "pose": pw,
                        "render": rd, "transmit": tx, "encode": enc, "rest": work - aw - ig - pw - enc,
                        "frame": int(r["frame"]), "bidx": int(r["bidx"]), "tb": tb})
    return out


def label(r):
    k = r["kind"]
    if k == "G":
        return f"G {r['t_pos']:.2f}"
    return k


def summary(rs, period):
    groups = {}
    for r in rs:
        groups.setdefault(label(r), []).append(r)
    res = {}
    for g in sorted(groups):
        v = groups[g]
        late = [r for r in v if r["age"] > period]
        ages = [r["age"] for r in v]
        res[g] = {"n": len(v), "late": len(late), "late_pct": 100.0 * len(late) / len(v),
                  "age_p50": pct(ages, 0.5), "age_p95": pct(ages, 0.95), "age_p99": pct(ages, 0.99), "age_max": max(ages),
                  "all": {s: st.fmean(r[s] for r in v) for s in STATIONS},
                  "late_mean": {s: st.fmean(r[s] for r in late) for s in STATIONS} if late else None,
                  "late_p95": {s: pct([r[s] for r in late], 0.95) for s in STATIONS} if late else None}
    return res


def main(argv):
    as_json = "--json" in argv
    period = None
    if "--period-ms" in argv:
        period = float(argv[argv.index("--period-ms") + 1])
    dirs = [a for i, a in enumerate(argv) if not a.startswith("--") and (i == 0 or argv[i - 1] != "--period-ms")]
    if not dirs:
        print(__doc__)
        return 3
    allres = {}
    for d in dirs:
        rs = rows(d)
        if not rs:
            print(f"{d}: no trace rows (not a perf-lab-201 telemetry run?)")
            continue
        per = period
        if per is None:
            # the display period from the boundaries themselves: their time over their index, the median of consecutive pairs
            bt = sorted({(r["bidx"], r["tb"]) for r in rs})
            gaps = [(t2 - t1) / (i2 - i1) * 1000.0 for (i1, t1), (i2, t2) in zip(bt, bt[1:]) if i2 > i1]
            per = st.median(gaps) if gaps else 1000.0 / 90
        res = summary(rs, per)
        allres[d] = {"period_ms": per, "groups": res}
        if as_json:
            continue
        print(f"\n== {d}  (period {per:.2f} ms, {len(rs)} outputs)")
        print(f"{'output':8s} {'n':>5s} {'late%':>6s} {'p50':>6s} {'p95':>6s} {'p99':>6s} {'max':>6s}   " + "  ".join(f"{s:>8s}" for s in STATIONS))
        for g, x in res.items():
            print(f"{g:8s} {x['n']:5d} {x['late_pct']:6.1f} {x['age_p50']:6.2f} {x['age_p95']:6.2f} {x['age_p99']:6.2f} {x['age_max']:6.1f}   all  "
                  + "  ".join(f"{x['all'][s]:8.2f}" for s in STATIONS))
            if x["late_mean"]:
                print(f"{'':8s} {'':5s} {'':6s} {'':6s} {'':6s} {'':6s} {'':6s}   late "
                      + "  ".join(f"{x['late_mean'][s]:8.2f}" for s in STATIONS))
                print(f"{'':8s} {'':5s} {'':6s} {'':6s} {'':6s} {'':6s} {'':6s}   l.p95"
                      + "  ".join(f"{x['late_p95'][s]:8.2f}" for s in STATIONS))
    if as_json:
        print(json.dumps(allres, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
