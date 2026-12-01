#!/usr/bin/env python3
"""The VR guard end to end (docs/PLAN_VR_GUARD.md, measurements M2 and M3): lab runs that provoke one problem each, or none, through the real streamer, shim and
mock headset; each run's `game_run` record (the one the streamer window diagnoses after a game) goes through the real rules (tools/gui/VrGuard.cs, by
uitest.exe --vr-guard-selftest), and the verdict is checked against the scenario's `vr_guard_expect`: it triggers when it should, with the right advice, and
stays silent when it should.

Scenarios: harness/scenarios/e2e_vrg_*.json. `vr_guard_expect` is a list; each entry is checked when its `gpu` (a part of the record's GPU name) matches or is
absent (the lab's records carry no GPU name: the run's rig is used), so one scenario can expect a finding on the RTX 3080 Ti and silence on the RTX 5090;
a run that no entry covers fails. An entry holds:
    ctx       what the window passes besides the record (synthesis, density, kind, bitrate, manual); Smooth Motion comes from the run itself (the shim's report)
    ids       the exact finding list ("" = nothing to report; consequences marked *)
    cause     the first finding that is not a consequence
    include / exclude   findings that must / must not be there
    keys      settings the actions must write ("key=value"; "key=" accepts any value, for a computed one); keys_absent: settings they must not write
    alert     "yes" / "no"

    python3 harness/vr_guard_e2e.py [scenario ...]        # runs them (all e2e_vrg_* by default, about 2 minutes each), then judges
    python3 harness/vr_guard_e2e.py --from-results [...]  # judges the latest saved run of each instead (no lab run; the builder still builds uitest.exe)
"""
import json, re, subprocess, sys, tempfile, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uibuild

SC = lib.ROOT / "harness" / "scenarios"


def latest_result(name):
    runs = sorted(p for p in lib.RESULTS.glob(f"*_{name}") if (p / "analysis.json").exists())
    return runs[-1] if runs else None


def run_scenario(name):
    p = subprocess.run([sys.executable, "-u", str(lib.ROOT / "harness" / "run.py"), "run", name], capture_output=True, text=True)
    m = re.findall(r"-> (\w+).*\[(.+?)\]", p.stdout)
    status, out = (m[-1][0], Path(m[-1][1])) if m else ("NO RESULT", None)
    print(f"  ran {name}: {status}")
    return out


def numbers(r):
    """the record's figures the rules read, for the table (calibration)"""
    n, nv = r.get("net") or {}, ((r.get("pipeline") or {}).get("nvenc") or {})
    f = lambda v, fmt="{:.1f}": "-" if v is None else fmt.format(v)
    return (f"{f(r.get('seconds'), '{:.0f}')} s, game {f(r.get('rendered_fps'))} (low {f(r.get('rendered_fps_low'))}), stream {f(r.get('streamed_fps'))} fps, "
            f"enc p95 {f(nv.get('encode_p95_ms'))}, latency {f(n.get('latency_ms'), '{:.0f}')}/{f(n.get('latency_p95_ms'), '{:.0f}')}, "
            f"net {f(n.get('network_ms'))}, dec {f(n.get('decode_ms'))}, rep {f((r.get('headset_repeated_typ') or 0) * 100)}/{f((r.get('headset_repeated_p90') or 0) * 100)} %, "
            f"skip {f((r.get('skipped') or 0) * 100)} %, {r.get('windows')} windows")


def judge(e, got):
    ids = [x for x in got.get("ids", "").split(",") if x]
    keys = [x for x in got.get("keys", "").split(",") if x]
    bad = []
    if "ids" in e and got.get("ids", "") != e["ids"]:
        bad.append(f"ids [{got.get('ids', '')}] != [{e['ids']}]")
    if "cause" in e:
        first = next((x for x in ids if not x.endswith("*")), None)
        if first != e["cause"]:
            bad.append(f"cause {first} != {e['cause']}")
    plain = [x.rstrip("*") for x in ids]
    bad += [f"{x} missing" for x in e.get("include", []) if x not in plain]
    bad += [f"{x} reported" for x in e.get("exclude", []) if x in plain]
    match = lambda k: any(x == k or (k.endswith("=") and x.startswith(k)) for x in keys)
    bad += [f"action {k} missing (keys [{','.join(keys)}])" for k in e.get("keys", []) if not match(k)]
    bad += [f"action {k} given (keys [{','.join(keys)}])" for k in e.get("keys_absent", []) if match(k)]
    if "alert" in e and got.get("alert") != e["alert"]:
        bad.append(f"alert {got.get('alert')} != {e['alert']}")
    return bad


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    names = args or sorted(p.stem for p in SC.glob("e2e_vrg_*.json"))
    records, problems = {}, []
    for name in names:
        out = latest_result(name) if "--from-results" in sys.argv else run_scenario(name)
        a = json.load(open(out / "analysis.json")) if out and (out / "analysis.json").exists() else {}
        runs = a.get("game_runs") or []
        if not runs:
            problems.append(f"{name}: no game_run record ({out})")
            continue
        records[name] = (runs[-1], "smooth_motion" in (a.get("vr_guard") or []), out, (runs[-1].get("gpu") or {}).get("name") or str(a.get("rig") or ""))
    cases = []
    for name, (rec, smooth, _, gpu) in records.items():
        applies = [(i, e) for i, e in enumerate(json.load(open(SC / f"{name}.json")).get("vr_guard_expect") or []) if "gpu" not in e or e["gpu"] in gpu]
        if not applies:
            problems.append(f"{name}: no vr_guard_expect entry for this GPU ({gpu or 'unknown'})")
        for i, e in applies:
            ctx = dict(e.get("ctx") or {}); ctx["smooth"] = "true" if smooth else "false"
            cases.append({"name": f"{name}#{i}", "run": rec, "ctx": ctx, "expect": e, "scenario": name})
    rid = f"vge_{time.strftime('%H%M%S')}"
    errs = uibuild.build(rid)
    if errs:
        print("uitest.exe does not build:\n" + "\n".join(errs[:10]))
        return 2
    loc = Path(tempfile.mkdtemp(prefix="vge_"))
    (loc / "cases.json").write_text(json.dumps({"cases": [{k: c[k] for k in ("name", "run", "ctx")} for c in cases]}))
    lib.b_put(loc / "cases.json", f"runs/{rid}/cases.json")
    lib.b_run(f"_tmp\\uitest\\run\\uitest.exe --vr-guard-selftest runs\\{rid}\\cases.json --out runs\\{rid}")
    lib.b_get(f"runs/{rid}/vr_guard.txt", loc / "vr_guard.txt")
    got = {}
    if (loc / "vr_guard.txt").exists():
        for line in (loc / "vr_guard.txt").read_text(errors="replace").splitlines():
            f = line.split("|")
            got[f[0]] = dict(x.split("=", 1) for x in f[1:])
    shown = set()
    for c in cases:
        g = got.get(c["name"])
        bad = ["no verdict from uitest"] if g is None else judge(c["expect"], g)
        if c["scenario"] not in shown:
            shown.add(c["scenario"])
            print(f"\n{c['scenario']}: {numbers(records[c['scenario']][0])}")
        ctx = {k: v for k, v in c["ctx"].items() if not (k == "smooth" and v == "false")}
        print(f"  {'ok  ' if not bad else 'FAIL'} ctx {ctx or '{}'}: ids [{(g or {}).get('ids', '')}] keys [{(g or {}).get('keys', '')}] alert {(g or {}).get('alert')}")
        if g and g.get("summary"):
            print(f"       {g['summary'][:220]}")
        problems += [f"{c['name']}: {b}" for b in bad]
    print(f"\nRESULT: {'PASS' if not problems else 'FAIL'} ({len(cases)} verdicts from {len(records)} runs)" + "".join("\n  " + p for p in problems))
    return 0 if not problems else 1


if __name__ == "__main__":
    sys.exit(main())
