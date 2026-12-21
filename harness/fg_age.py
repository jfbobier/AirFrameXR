"""Report OpenXR content age, queue waits and hitch recovery from a telemetry run.

Use only same-machine loopback for display estimates. Each G/R/Q is a separate
output. 'Age' starts at the release of the newest game frame contributing to it.
"""
import argparse
import csv
import json
import math
import statistics as st
from collections import defaultdict, deque
from pathlib import Path


def read(folder, file):
    with (folder / file).open(newline="", encoding="utf-8-sig") as f:
        return list(csv.DictReader(f))


def stats(values):
    v = sorted(x for x in values if x is not None and math.isfinite(x))
    return {"n": len(v), **{f"p{p}": round(v[math.ceil(p * len(v) / 100) - 1], 4) if v else None
                            for p in (50, 95, 99)}}


def join_sent(shim, fates, sent):
    releases = {int(r["counter"]): r for r in shim if float(r["t_release"]) > 0}
    arrivals = {int(r["counter"]): r for r in fates if r["kind"] == "A"}
    stamps = {(int(r["counter"]), r["kind"], int(r["b"])) for r in fates if r["kind"] in ("G", "R", "Q")}
    out = []
    for h in sent:
        if h["kind"] not in ("G", "R", "Q", "A"):
            continue
        n, ts, k = int(h["frame"]), int(h["ts_ns"]), h["kind"]
        sh, a = releases.get(n), arrivals.get(n)
        valid = (sh is not None and a is not None and int(sh["client_ts"]) == int(a["b"])
                 and (k == "A" or (n, k, ts) in stamps))
        label = f"G{float(h['t_pos']):.4f}" if k == "G" else k
        send, boundary = float(h["t_send"]), float(h["t_boundary"])
        rel = float(sh["t_release"]) if valid else None
        out.append(dict(frame=n, ts=ts, kind=label, bidx=int(h["bidx"]), boundary=boundary,
                        release=rel, arrival=float(a["t"]) if valid else None, send=send,
                        send_age_ms=(send - rel) * 1000 if valid else None,
                        send_after_tick_ms=(send - boundary) * 1000, display_age_ms=None,
                        send_to_display_ms=None, displayed=None))
    return out


def join_display(out, frames, ticks):
    # Match in stream order. Never replace a repeated timestamp by the last frame with that stamp.
    by_ts = defaultdict(deque)
    pending = defaultdict(deque)
    offsets = []
    for r in out:
        if r["ts"]:
            by_ts[r["ts"]].append(r)
    for f in frames:
        ts = int(f["ts_ns"])
        r = by_ts[ts].popleft() if by_ts[ts] else None
        if r is not None:
            offsets.append(int(f["arrival_ns"]) * 1e-9 - r["send"])
        if int(f.get("queue_dropped") or 0) == 0:
            pending[ts].append(r)
    if not offsets:
        raise ValueError("no matching client arrivals, cannot estimate display times")
    off = st.median(offsets)
    fifth = max(1, len(offsets) // 5)
    drift = st.median(offsets[-fifth:]) - st.median(offsets[:fifth])
    shown, held = None, []
    for tick in ticks:
        ts = int(tick["shown_ts_ns"])
        when = int(tick["tick_ns"]) * 1e-9 - off
        repeat = int(tick["repeat"])
        if not repeat:
            shown = pending[ts].popleft() if ts and pending[ts] else None
        if shown is None or shown["ts"] != ts or shown["release"] is None:
            held.append((when, repeat, None))
            continue
        age = (when - shown["release"]) * 1000
        held.append((when, repeat, age))
        if not repeat:
            shown.update(displayed=when, display_age_ms=age, send_to_display_ms=(when - shown["send"]) * 1000)
    return held, dict(matched_arrivals=len(offsets), offset_ms=round(off * 1000, 4),
                      first_last_drift_ms=round(drift * 1000, 4), check_drift=abs(drift) >= .001)


def throttle(shim, outputs, period):
    first = {}
    for r in outputs:
        if r["kind"] != "Q" and r["release"] is not None:
            first.setdefault(r["frame"], r)
    waits = []
    for sh in shim:
        enter = float(sh.get("t_throttle_enter") or 0)
        if enter <= 0:
            continue
        lock, end, release = (float(sh[k]) for k in ("t_queue_lock", "t_throttle_exit", "t_release"))
        if not enter <= lock <= end <= release:
            raise ValueError("invalid throttle QPC order")
        n, target = int(sh["counter"]), float(sh["t_target"])
        r = first.get(n)
        budget = target - float(sh["app_cost_s"])
        delta = (r["boundary"] - target) * 1000 if r and target > 0 else None
        # Tick counters are local to the host and shim. Compare QPC times, never subtract tick IDs.
        waits.append(dict(frame=n, pending=int(sh["gpu_pending"]), timed_out=int(sh["throttle_timeout"]),
                          lock_ms=(lock - enter) * 1000, wait_ms=(end - lock) * 1000,
                          reacquire_ms=(release - end) * 1000, gated=int(sh["gated"]), capped=int(sh["cap_limited"]),
                          slack_before_ms=(budget - lock) * 1000 if target else None,
                          slack_after_ms=(budget - end) * 1000 if target else None,
                          crossed=bool(target and lock <= budget < end), first_output_delta_ms=delta,
                          slipped=delta > period / 2 if delta is not None else None))
    if not waits:
        return None
    groups = {}
    for name, sub in (("all", waits), ("queued", [r for r in waits if r["pending"] > 1]),
                      ("clear", [r for r in waits if r["pending"] <= 1])):
        groups[name] = {k: stats(r[k] for r in sub) for k in
                        ("wait_ms", "lock_ms", "reacquire_ms", "slack_before_ms", "slack_after_ms")}
        groups[name].update(timeouts=sum(r["timed_out"] for r in sub), crossed=sum(r["crossed"] for r in sub),
                            comparable=sum(r["slipped"] is not None for r in sub),
                            crossed_and_slipped=sum(r["crossed"] and r["slipped"] is True for r in sub))
    return groups


def slip(shim, outputs, period):
    """Whole periods between the shim's target boundary and each game frame's first output, warm-up included: a run's phase is set in its
    first frames. Uses t_target when the trace has it. Older traces fall back to the 2.0.7 shim's prediction, display_time - photons (one period)
    - (outputs per frame - 1) periods. A re-send (Q) is never a frame's first output."""
    t = period / 1000
    first, count = {}, defaultdict(int)
    for r in outputs:
        if r["kind"] != "Q" and r["release"] is not None:
            first.setdefault(r["frame"], r["boundary"])
            count[r["frame"]] += 1
    if not first or not shim:
        return None
    step = st.mode(count.values())
    traced = "t_target" in shim[0]
    if not traced and "display_time" not in shim[0]:
        return None
    seq = []
    for sh in shim:
        n = int(sh["counter"])
        if n not in first or float(sh["t_release"]) <= 0:
            continue
        target = float(sh["t_target"]) if traced else float(sh["display_time"]) - step * t
        if target > 0:   # 0: released without running start, no target
            seq.append((n, round((first[n] - target) / t), (first[n] - target) / t))
    if not seq:
        return None
    # a target off the boundary grid (a misplaced prediction, not a slip) is rounded and listed, never hidden
    off_grid = [n for n, s, x in seq if abs(x - s) > .25]
    seq = [(n, s) for n, s, _ in seq]
    seq.sort()
    runs = []
    for n, s in seq:
        if runs and runs[-1][2] == s:
            runs[-1][1] = n
        else:
            runs.append([n, n, s])
    hist = defaultdict(int)
    for _, s in seq:
        hist[s] += 1
    return dict(source="t_target" if traced else "display_time (2.0.7 shim, photons = one period)", outputs_per_frame=step,
                frames=len(seq), mean_periods=round(sum(s for _, s in seq) / len(seq), 3),
                periods={str(k): v for k, v in sorted(hist.items())}, run_count=len(runs), runs=runs[:20],
                off_grid=len(off_grid), off_grid_frames=off_grid[:20])


def recovery(outputs, event, period):
    """Find the first 20 consecutive complete pairs back at their pre-hitch phase and age."""
    groups = defaultdict(list)
    for r in outputs:
        groups[r["frame"]].append(r)
    before = [g for n, g in groups.items() if n < event and g[-1]["kind"] == "R"
              and all(r["display_age_ms"] is not None and r["kind"] != "Q" for r in g)][-50:]
    if len(before) < 20 or event not in groups:
        return {"status": "insufficient baseline or unmatched event"}
    keys = st.mode([tuple(r["kind"] for r in g) for g in before])
    reference = [g for g in before if tuple(r["kind"] for r in g) == keys]
    if len(reference) < 20 or len(keys) < 2:
        return {"status": "unstable baseline"}
    centers = [st.median(r["display_age_ms"] for r in col) for col in zip(*reference)]
    ref = reference[-1][0]
    first = groups[event][0]
    offset = first["bidx"] - ref["bidx"] - (event - ref["frame"]) * len(keys)
    streak, start, last = 0, None, event
    for n, group in groups.items():
        if n <= event:
            continue
        r = group[0]
        if n != last + 1:
            streak = 0
        last = n
        correct = (tuple(row["kind"] for row in group) == keys and
                   r["bidx"] - ref["bidx"] == (n - ref["frame"]) * len(keys) and
                   all(row["display_age_ms"] is not None and abs(row["display_age_ms"] - center) < period / 2
                       for row, center in zip(group, centers)))
        if not correct:
            streak = 0
            continue
        if streak == 0:
            start = r
        streak += 1
        if streak == 20:
            return {"status": "back at baseline", "first_frame": start["frame"], "event_offset_ticks": offset,
                    "from_event_ms": round((start["boundary"] - first["boundary"]) * 1000, 3)}
    return {"status": "no confirmed recovery before end of trace", "event_offset_ticks": offset}


def analyse(folder, period, warmup=.2, hitch=None):
    if not (period > 0 and math.isfinite(period) and 0 <= warmup < 1):
        raise ValueError("invalid display period or warmup")
    shim = read(folder, "shim_frames.csv")
    fates = read(folder, "host_pipeline_fates.csv")
    out = join_sent(shim, fates, read(folder, "host_pipeline.csv"))
    if not out or not any(r["release"] is not None for r in out):
        raise ValueError("no matched releases. Check host and shim telemetry builds")
    held, clock = join_display(out, read(folder, "frames.csv"), read(folder, "display.csv"))
    steady = out[int(len(out) * warmup):]
    t0, t1 = steady[0]["boundary"], steady[-1]["boundary"] + period / 1000
    # Trim by first/last actual display. Stop before the mock keeps repeating after the app quits.
    displayed = [r["displayed"] for r in steady if r["displayed"] is not None]
    ticks = ([(repeat, age) for t, repeat, age in held if displayed[0] <= t <= displayed[-1]]
             if displayed else [])
    if not ticks or not any(age is not None for _, age in ticks):
        raise ValueError("no matched displays in the measurement window")
    groups = {}
    for kind in sorted({r["kind"] for r in steady}):
        sub = [r for r in steady if r["kind"] == kind]
        groups[kind] = {k: stats(r[k] for r in sub) for k in
                        ("send_age_ms", "send_to_display_ms", "display_age_ms", "send_after_tick_ms")}
        groups[kind].update(sent=len(sub), late=sum(r["send_after_tick_ms"] > period for r in sub),
                            arrival_to_boundary_ms=stats((r["boundary"] - r["arrival"]) * 1000
                                                         for r in sub if r["arrival"] is not None),
                            release_to_arrival_ms=stats((r["arrival"] - r["release"]) * 1000
                                                        for r in sub if r["release"] is not None))
    releases = [s for s in shim if t0 <= float(s["t_release"]) < t1]
    summary = dict(period_ms=period, warmup=warmup, loopback_clock=clock, by_position=groups,
                   unmatched_releases=sum(r["release"] is None for r in steady),
                   counts={k: sum(r["kind"] == k and t0 <= float(r["t"]) < t1 for r in fates)
                           for k in ("A", "S", "O")},
                   sent=len(steady), host_resends=sum(r["kind"] == "Q" for r in steady),
                   ticks=len(ticks), repeated_ticks=sum(rep for rep, _ in ticks),
                   tick_age_ms=stats(age for _, age in ticks), throttle=throttle(releases, out, period),
                   slip=slip(shim, out, period))
    report = folder / "host_report.json"
    if summary["slip"] and report.exists():
        fg = (json.loads(report.read_text(encoding="utf-8-sig")).get("pipeline") or {}).get("frame_gen") or {}
        if fg.get("reals"):
            # the host's own count of periods a rendered frame waited for the previous pair, per rendered frame: a cross-check of mean_periods
            summary["slip"]["host_queued_per_real"] = round(fg.get("queued", 0) / fg["reals"], 3)
    if (folder / "workload.csv").exists():
        from pacing_load import verify
        summary["gpu_copy_times"] = verify(folder)
    if hitch is not None:
        app = read(folder, "app_timing.csv")
        t = next((float(r["t_wait_return_ms"]) / 1000 for r in app if int(r["frame"]) == hitch), None)
        if t is None:
            raise ValueError("hitch frame outside the probe recording")
        # Probe's t_wait_return_ms is sampled after xrBeginFrame, in QPC ms.
        hits = [int(r["counter"]) for r in shim if -.00001 <= t - float(r["t_release"]) < period / 2000]
        if len(hits) != 1:
            raise ValueError("ambiguous probe release for hitch")
        summary["recovery"] = {"app_frame": hitch, "counter": hits[0], **recovery(out, hits[0], period)}
    return summary, out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, nargs="+")
    parser.add_argument("--period-ms", type=float, required=True)
    parser.add_argument("--warmup", type=float, default=.2)
    parser.add_argument("--hitch-frame", type=int)
    parser.add_argument("--save", action="store_true", help="write fg_age.json and fg_age.csv in each run")
    args = parser.parse_args()
    for folder in args.run:
        summary, outputs = analyse(folder, args.period_ms, args.warmup, args.hitch_frame)
        result = json.dumps(dict(run=folder.name, **summary), indent=2, allow_nan=False)
        print(result)
        if args.save:
            (folder / "fg_age.json").write_text(result + "\n")
            with (folder / "fg_age.csv").open("w", newline="") as f:
                w = csv.DictWriter(f, fieldnames=list(outputs[0]))
                w.writeheader()
                w.writerows(outputs)


if __name__ == "__main__":
    main()
