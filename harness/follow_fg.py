#!/usr/bin/env python3
"""Frame generation's regimes from one lab run's host_pipeline_fates.csv (docs/FOLLOW_THE_FRAME_LAB.md, experiment 3, step 0; lab, perf-lab-201).

Per rendered frame c: its arrival A, the generated frame G and the frame itself R that the host sent for it. The two regimes of the plan: the
tight one (the generated frame leaves about 5 ms after the arrival) and the standing one (the rendered frame waited a whole display period for
the previous pair's: G leaves one period later). Read per run: the share of pairs in each regime, how long the regimes last, the moments they
change, the repeats (Q), the superseded frames, and the age of the game's content at the send (game release -> G / R sent, from shim_frames.csv's
t_release by client timestamp).

    python3 harness/follow_fg.py harness/results/<run> [<run> ...]

The display on the mock headset is on another clock: the age here ends at the host's send, which is where the two regimes differ.
The first fifth of a run is left out. Times in ms."""
import csv, os, statistics as st, sys


def q(v, p):
    v = sorted(v)
    return v[int(p * (len(v) - 1))] if v else float("nan")


def show(name, v):
    v = [x * 1000 for x in v if x == x]
    if not v:
        print(f"   {name:50} n/a")
        return
    print(f"   {name:50} p50 {q(v, .5):7.2f}  p95 {q(v, .95):7.2f}  max {max(v):7.2f} ms  (n {len(v)})")


def read(d):
    rows = list(csv.DictReader(open(d + "/host_pipeline_fates.csv")))
    A, G, R, P, Qs, S = {}, {}, {}, {}, 0, 0
    for r in rows:
        c, k, t = int(r["counter"]), r["kind"], float(r["t"])
        if k == "A":
            A[c] = (t, int(r["b"]))
        elif k == "G":
            G[c] = t
        elif k == "R":
            R[c] = t
        elif k == "P":
            P[c] = t
        elif k == "Q":
            Qs += 1
        elif k == "S":
            S += 1
    return A, G, R, P, Qs, S


def main(argv):
    out = {}
    for d in argv:
        A, G, R, P, Qs, S = read(d)
        rel = {}
        if os.path.exists(d + "/shim_frames.csv"):
            for r in csv.DictReader(open(d + "/shim_frames.csv")):
                if r["client_ts"] not in ("", "0") and float(r["t_release"]) > 0:
                    rel[int(r["client_ts"])] = float(r["t_release"])
        cs = sorted(c for c in G if c in A)
        cs = cs[len(cs) // 5:]
        outs = sorted(list(G.values()) + list(R.values()))   # the display period = the outputs' spacing (the pairs' is x2 / x3 of it)
        period = st.median([b - a for a, b in zip(outs, outs[1:]) if 0 < b - a < 0.05]) if len(outs) > 2 else 0.01
        ag = [G[c] - A[c][0] for c in cs]
        ar = [R[c] - A[c][0] for c in cs if c in R]
        stand = [x > period for x in ag]
        print(os.path.basename(d.rstrip("/")))
        if not cs:
            print("   no pairs (generation off or no fates)")
            continue
        runs, cur, n = [], stand[0], 0
        for s_ in stand:
            if s_ == cur:
                n += 1
            else:
                runs.append((cur, n)); cur, n = s_, 1
        runs.append((cur, n))
        print(f"   pairs {len(cs)}, period {period * 1000:.2f} ms, standing (G > 1 period after its arrival) {100 * sum(stand) / len(stand):.1f} %, "
              f"regime changes {len(runs) - 1}, longest tight run {max([n for s_, n in runs if not s_] or [0])} pairs, longest standing run {max([n for s_, n in runs if s_] or [0])} pairs")
        print(f"   repeats (Q) {Qs}, superseded (S) {S}")
        show("arrival -> generated frame sent", ag)
        show("arrival -> rendered frame sent", ar)
        a1 = [G[c] - rel[A[c][1]] for c in cs if A[c][1] in rel]
        a2 = [R[c] - rel[A[c][1]] for c in cs if c in R and A[c][1] in rel]
        show("content age at the send: game release -> G", a1)
        show("content age at the send: game release -> R", a2)
        out[d] = (100 * sum(stand) / len(stand), st.median(ag) * 1000)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
