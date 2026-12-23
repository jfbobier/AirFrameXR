#!/usr/bin/env python3
"""Compare modes CSVs against the ten-rule floor by case and seed, never pooling FG levels."""
import argparse
import csv
import math
from collections import defaultdict
from pathlib import Path
from statistics import fmean, stdev


# Provisional indifference bands. Time metrics in ms, tail and uneven in percentage points.
BANDS = dict(fps=0.3, real_fps=0.3, hitches_min=0.2, tail_pct=0.1,
             uneven_pct=1.0, judder_min=0.2, age=0.5)
STABILITY = ("hitches_min", "tail_pct", "uneven_pct")
BUDGETS = (0.0, 0.5, 1.0)
MEASURED = ("fps", "real_fps", "synth_fps", "repeat_pct", "tail_pct", "hitches_min",
            "longest_ms", "uneven_pct", "judder_min", "age", "p95", "p99", "onset")
DELTAS = (*BANDS, "p95")
DIAGNOSTICS = ("no_pick_pct", "wait50", "wait90", "host_lead")
# The main and follow-up panels share the ten-rule reference.
MAIN = {True: {"claude", "cap", "native", "direct", "buffer"},
        False: {"claude", "cap", "short", "shed", "real"}}
FOLLOW = {True: {"free", "due", "deep"}, False: {"trim", "due", "both"}}


FACTOR_NAMES = ("fixed", "game", "head", "gamehead", "trimcap", "gametrim", "headtrim", "static")
FACTORS = {p + "_close" for p in (*FACTOR_NAMES, "guarded")}
SELECTOR = {"reserve", "static_pair", "static_close",
            *(p + suffix for p in ("fixed", "guarded")
              for suffix in ("", "_close", "_ready", "_pair", "_current"))}
GUARDED = {"reserve_close", "bounded_close", "fixed_close", "guarded_close"}
CLOSE = {arm + suffix for arm in ("forecast", "reserve", "bounded", "fixed")
         for suffix in ("", "_close")}
HOST = {"reserve", "forecast", "clamp", "bounded", "fixed", "shortwait"}
LANES = {"reserve", "forecast", "reserve_select", "forecast_select", "reserve_remote", "forecast_remote"}
RECOVER = {"reserve", "forecast", "reserve_keep", "reserve_bypass", "reserve_remap",
           "reserve_shield", "reserve_drain", "reserve_repair", "reserve_local",
           *(f"{parent}_{arm}" for parent in ("reserve", "forecast")
             for arm in ("swap", "short", "select"))}


def metrics(row):
    t, p = int(row["ticks"]), float(row["period"])
    real, gen, rep = (int(row[k]) for k in ("real", "generated", "repeats"))
    if t <= 0 or not math.isfinite(p) or p <= 0 or min(real, gen, rep) < 0 or real + gen + rep != t or real + gen == 0:
        raise ValueError("invalid display accounting")
    if int(row["m"]) < 1 or not (0 <= int(row["tail"]) <= rep and 0 <= int(row["longest"]) <= rep):
        raise ValueError("invalid mode or repeat counters")
    if int(row["m"]) == 1 and gen:
        raise ValueError("synthesis while FG is off")
    seconds = t * p / 1000
    x = dict(fps=(real + gen) / seconds, real_fps=real / seconds, synth_fps=gen / seconds,
             repeat_pct=100 * rep / t, tail_pct=100 * int(row["tail"]) / t,
             hitches_min=60 * int(row["hitches"]) / seconds,
             longest_ms=p * int(row["longest"]), uneven_pct=100 * float(row["uneven"]))
    x.update({k: float(row[k]) for k in ("judder_min", "age", "p95", "p99", "onset")})
    if not all(math.isfinite(v) and v >= 0 for v in x.values()):
        raise ValueError("invalid measurement")
    if not real + gen <= int(row["picks"]) <= t:
        raise ValueError("invalid pick count")
    x["no_pick_pct"] = 100 * (1 - int(row["picks"]) / t)
    for key in DIAGNOSTICS[1:]:
        x[key] = float(row[key])
        if not math.isfinite(x[key]):
            raise ValueError("invalid diagnostic")
    if row.get("suite") == "trace":
        reports = int(row["reports"])
        if not 0 < reports <= int(row["picks"]):
            raise ValueError("invalid report count")
        x.update(no_report_pct=100 * (1 - reports / t), report50=float(row["report50"]),
                 report90=float(row["report90"]))
    return x


def paired(arm, floor):
    if arm.keys() != floor.keys() or len(arm) < 2:
        raise ValueError("need at least two matching seeds for each pair")
    diff = {}
    for k in DELTAS:
        # Positive is harmful for every metric in this dictionary.
        sign = -1 if k in ("fps", "real_fps") else 1
        values = [sign * (arm[i][k] - floor[i][k]) for i in sorted(arm)]
        diff[k] = fmean(values), stdev(values) / math.sqrt(len(values))
    return diff


def judge(diff, m, period, budget, width=0.0):
    """Point screen or conservative sensitivity screen (width in paired standard errors)."""
    harm = {k: avg + width * se for k, (avg, se) in diff.items()}
    limits = dict(BANDS, p95=period)
    if m == 1:
        limits["age"] = budget * period
    fails = [k for k in limits if harm[k] > limits[k] + 1e-9]
    if fails:
        return "tradeoff", "|".join(fails)
    if m > 1:
        # Preserve useful picture throughput and its real component, then reduce age.
        if harm["age"] < -BANDS["age"]:
            return "gain", "younger"
        if harm["fps"] < -BANDS["fps"]:
            return "secondary", "more pictures"
        if harm["real_fps"] < -BANDS["real_fps"]:
            return "secondary", "more real"
        return "flat", ""
    if harm["fps"] < -BANDS["fps"]:
        return "gain", "more pictures"
    improved = [k for k in STABILITY if harm[k] < -BANDS[k]]
    if improved:
        return "gain", "|".join(improved)
    # This mixes swings in onset spacing and tracking age. Re-stamping alone
    # can improve it, even with exactly the same sequence of displayed content.
    if harm["judder_min"] < -BANDS["judder_min"]:
        return "secondary", "judder only"
    return "flat", ""


def load(path):
    groups = defaultdict(lambda: defaultdict(dict))
    ticks = {}
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            key = r["case"], int(r["m"]), float(r["period"])
            seed = int(r["seed"])
            if int(r["ticks"]) != ticks.setdefault((key, seed), int(r["ticks"])):
                raise ValueError("unequal display exposure")
            arm = groups[key][r["arm"]]
            if seed in arm:
                raise ValueError("duplicate row")
            arm[seed] = metrics(r)
    if not groups:
        raise ValueError(f"empty experiment {path}")
    reference = None
    for (case, m, _), arms in groups.items():
        off = m == 1
        extra = set(arms) - {"floor"}
        loop = {"cap", "direct" if off else "trim", "client", "joint", "buffer" if off else "guard", "elastic", "host"}
        predict = ({"elastic", "direct", "cap", "phase", "latch", "sync", "center"} if off else
                   {"elastic", "trim", "guard", "shadow", "admit", "forecast", "reserve", "margin", "window", "overlay"})
        panels = (MAIN[off], FOLLOW[off], MAIN[off] | FOLLOW[off], loop, predict)
        if m == 2:
            panels += (RECOVER, LANES, HOST, CLOSE, GUARDED, SELECTOR, FACTORS)
        if "floor" not in arms or extra not in panels:
            raise ValueError(f"incomplete panel for {case}")
        signature = panels.index(extra), set(arms["floor"])
        if reference is None:
            reference = signature
        if signature != reference:
            raise ValueError(f"mixed panels or incomplete seeds for {case}")
    return groups


def mean_rows(rows):
    return {k: fmean(x[k] for x in rows) for k in rows[0]}


def evaluate(path):
    for (name, m, p), arms in sorted(load(path).items()):
        for arm, samples in sorted(arms.items()):
            means = mean_rows(list(samples.values()))
            for k in ("no_report_pct", "report50", "report90"):
                means.setdefault(k, "")
            worst = max(x["longest_ms"] for x in samples.values())
            diff = paired(samples, arms["floor"])
            for budget in BUDGETS if m == 1 else (None,):
                result, reason = judge(diff, m, p, budget)
                robust, _ = judge(diff, m, p, budget, 2.0)
                if worst >= 1000.0 and arm != "floor":
                    result, reason, robust = "tradeoff", "starvation", "tradeoff"
                yield dict(suite=path.stem, mode="off" if m == 1 else f"x{m}",
                           budget_T=budget if m == 1 else "", case=name, period=p, seeds=len(samples),
                           arm=arm, verdict="baseline" if arm == "floor" else result,
                           reasons=reason, worst_freeze_ms=worst, supported=int(robust == "gain"), **means,
                           **{"delta_" + k: val * (-1 if k in ("fps", "real_fps") else 1)
                              for k, (val, _) in diff.items()})


def aggregate(rows):
    by = defaultdict(list)
    for row in rows:
        by[row["suite"], row["mode"], row["budget_T"], row["arm"]].append(row)
    for (suite, mode, budget, arm), group in sorted(by.items()):
        keys = [*MEASURED, *("delta_" + k for k in DELTAS), *DIAGNOSTICS]
        data = [{k: r[k] for k in keys} for r in group]
        yield dict(suite=suite, mode=mode, budget_T=budget, arm=arm, cases=len(group),
                   gains=sum(r["verdict"] == "gain" for r in group),
                   fps_gains=sum(r["verdict"] == "gain" and r["reasons"] == "more pictures" for r in group),
                   cadence_gains=sum(r["mode"] == "off" and r["verdict"] == "gain"
                                     and r["reasons"] != "more pictures" for r in group),
                   supported=sum(r["supported"] for r in group),
                   secondary=sum(r["verdict"] == "secondary" for r in group),
                   flat=sum(r["verdict"] == "flat" for r in group),
                   tradeoffs=sum(r["verdict"] == "tradeoff" for r in group),
                   worst_freeze_ms=max(r["worst_freeze_ms"] for r in group),
                   **mean_rows(data))


def calibrate(rows, folder):
    """Compare raw picks and timestamp-filtered reports against archived client intervals."""
    for row in rows:
        if row["arm"] != "floor" or row["budget_T"] not in ("", 0.5):
            continue
        name = row["case"]
        if Path(name).name != name or row["no_report_pct"] == "":
            continue
        reference = folder / (name + ".observed")
        if not reference.is_file():
            continue
        with reference.open(newline="") as f:
            observed = next(csv.DictReader(f))
        record = dict(suite=row["suite"], case=name, **observed)
        for k in ("no_pick_pct", "wait50", "wait90"):
            record["sim_" + k] = row[k]
            record["error_" + k] = row[k] - float(observed[k])
        for k, observed_key in (("no_report_pct", "no_pick_pct"), ("report50", "wait50"),
                                ("report90", "wait90")):
            record["sim_" + k] = row[k]
            record["error_" + k] = row[k] - float(observed[observed_key])
        record["observed_gap_pct"] = record.pop("no_pick_pct")
        yield record


def write(path, rows):
    with path.open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=rows[0].keys())
        w.writeheader()
        for r in rows:
            w.writerow({k: round(v, 6) if isinstance(v, float) else v for k, v in r.items()})


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--observed", type=Path, help="directory of matching .observed references")
    p.add_argument("inputs", type=Path, nargs="+")
    args = p.parse_args()
    if len(set(x.stem for x in args.inputs)) != len(args.inputs):
        p.error("use distinct filenames for different experiments")
    args.out.mkdir(exist_ok=True, parents=True)
    cases = [r for path in args.inputs for r in evaluate(path)]
    write(args.out / "cases.csv", cases)
    write(args.out / "comparison.csv", list(aggregate(cases)))

    if args.observed:
        validation = list(calibrate(cases, args.observed))
        if not validation:
            p.error("no matching .observed references")
        write(args.out / "calibration.csv", validation)
