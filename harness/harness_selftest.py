#!/usr/bin/env python3
"""The harness's own analysis and verdicts on made-up inputs, locally, no builder: a check of the checks.

    python3 harness/harness_selftest.py          # PASS / FAIL lines, exit 0 / 1

A scenario passes when the analyser (lib_analyse.py) reads the right figure and the evaluator (lib_evaluate.py) judges it right; a bug in either
passes or fails runs for the wrong reason, and a lab run cannot tell. The 12 cases come from the 2.0.1 code review (Codex, 2026-12-09), each one
a bug found there or a check added for it:
- frame generation's neural GPU time per second is counted per network run, not per rendered pair (x3 runs twice per pair: the figure was half
  the real cost), with the runs per pair;
- the negative control (`client_no_host`) passes only on the client's own report that it never connected (it passed on an empty result folder);
- the shim's GPU-completion counters: the analyser's pattern still matches the shim's format string (ovrshim/driver.cpp), and the verdicts.
The 2.0.1 pre-release's harness fails 9 of the 12. Add a case here when a harness bug is found.
"""
import json, re, sys
from pathlib import Path
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from lib_analyse import analyse_fg, SHIM_GPU_RE
from lib_evaluate import evaluate

fails = 0


def check(name, ok, got):
    global fails
    fails += 0 if ok else 1
    print(("PASS " if ok else "FAIL ") + name + ": " + str(got))


def fg_event(t_ms, pairs, runs, synths):
    """One host fg_perf event (cumulative counters), the neural synthesis at 2 ms a run."""
    g = {"pairs": pairs, "synths": synths, "reals": 0, "flow_ms_avg": 0.0, "synth_ms_avg": 0.0, "info": "frame 3840x2368",
         "neural": {"on": 1, "size": [960, 1184], "runs": runs, "outputs": synths, "failures": 0, "ms_avg": 2.0, "cpu_ms": 0.1}}
    return json.dumps({"event": "fg_perf", "t_ms": t_ms, "data": {"app_fps": 30, "stream_fps": 90, "outputs": 90, "rate": "third", "gen": g}},
                      separators=(",", ":"))   # the host writes compact JSON; the analyser looks for "event":"fg_perf"


def verdict(sc, a, name):
    return [c for c in evaluate(sc, a) if c["name"] == name]


# 1. neural GPU time: one second, 30 rendered pairs at 2 ms a run. x3 = 60 runs -> 120 ms/s, x2 = 30 runs -> 60, x3 with 6 corrected-turn reruns -> 132
for label, runs_per_pair, want in (("x3", 2, 120.0), ("x2", 1, 60.0), ("x3 + 6 turn reruns", 2.2, 132.0)):
    n = analyse_fg("\n".join([fg_event(1000, 0, 0, 0), fg_event(2000, 30, int(30 * runs_per_pair), 60)]))["neural"]
    check(f"neural {label}: gpu_ms_per_s {want}, runs_per_pair {runs_per_pair}",
          abs((n.get("gpu_ms_per_s") or 0) - want) < 1e-6 and abs((n.get("runs_per_pair") or 0) - runs_per_pair) < 1e-6, n)

# 2. the negative control, and a positive scenario unchanged
neg = {"expect": {"client_connected": False}, "checks": {}}
for label, a, want_ok in (("no client report", {}, False), ("report without the field", {"client": {"frames": 0}}, False),
                          ("explicit never connected", {"client": {"connected": False}}, True), ("connected", {"client": {"connected": True}}, False)):
    r = verdict(neg, a, "client_connected")
    check(f"client_no_host, {label}: {'pass' if want_ok else 'fail'}", len(r) == 1 and r[0]["ok"] is want_ok, r)
r = verdict({"expect": {"client_connected": True}, "checks": {}}, {"client": {"connected": True, "frames": 10}}, "client_connected")
check("connected scenario: pass", len(r) == 1 and r[0]["ok"] is True, r)

# 3. the shim's counters: its format string (the C literal pieces of the ShimLog call that holds them), filled in, read back by the analyser's pattern
src = (HERE.parent / "ovrshim" / "driver.cpp").read_text(errors="replace")
call = next((m.group(1) for m in re.finditer(r'ShimLog\(((?:\s*"(?:[^"\\]|\\.)*")+)', src) if "GPU completions over 50 ms" in m.group(1)), None)
fmt = "".join(re.findall(r'"((?:[^"\\]|\\.)*)"', call)) if call else ""
tail = fmt[fmt.find("; GPU completions"):] if "; GPU completions" in fmt else ""
vals = iter(("57", "0", "3"))
line = re.sub(r"%llu", lambda _m: next(vals), tail) if tail.count("%") == 3 else ""
got = SHIM_GPU_RE.findall("pacing: ... " + line)
check("shim_gpu pattern matches the shim's format string", got == [("57", "0", "3")], {"format": tail, "read": got})
ck = {"checks": {"shim_gpu": {"min_over_50ms": 50, "max_unfinished": 0}, "timestamps_monotonic": False}}   # the shim checks alone
for label, g, want in (("counters missing (an older shim)", None, {"shim_gpu_counters_present": False}),
                       ("over 50 ms reached, none unfinished", {"over_50ms": 57, "unfinished": 0, "no_slot": 3},
                        {"shim_gpu_counters_present": True, "shim_gpu_min_over_50ms": True, "shim_gpu_max_unfinished": True}),
                       ("too few slow frames, one unfinished", {"over_50ms": 12, "unfinished": 1, "no_slot": 0},
                        {"shim_gpu_counters_present": True, "shim_gpu_min_over_50ms": False, "shim_gpu_max_unfinished": False})):
    r = {c["name"]: c["ok"] for c in evaluate(ck, {"client": {"connected": True, "frames": 600}, "shim_gpu": g}) if c["name"].startswith("shim_gpu")}
    check(f"shim_gpu verdicts, {label}", r == want, r)

# 4. the stream the oracles expect (2.0.3): the host's stream_built event, under openvr_config's key names; ALVR's cache only for an older host
import tempfile, json as _json
from lib_analyse import negotiated_cfg
with tempfile.TemporaryDirectory() as td:
    td = Path(td)
    built = {"eye_width": 3552, "eye_height": 3200, "fps": 90.0, "foveated": True, "codec": "av1", "center_size_x": 0.45, "center_size_y": 0.4,
             "center_shift_x": 0.4, "center_shift_y": 0.1, "edge_ratio_x": 4.0, "edge_ratio_y": 5.0}
    (td / "host_stdout.txt").write_text('{"t_ms":1.0,"event":"game_audio","data":{}}\n' + _json.dumps({"t_ms": 2.0, "event": "stream_built", "data": built}) + "\n")
    (td / "session.json").write_text(_json.dumps({"openvr_config": {"eye_resolution_width": 1776, "eye_resolution_height": 1600}, "session_settings": {}}))   # stale on purpose
    cfg = negotiated_cfg(td)
    check("negotiated_cfg reads the host's stream_built, not ALVR's cache",
          (cfg["eye_resolution_width"], cfg["eye_resolution_height"], cfg["refresh_rate"], cfg["enable_foveated_encoding"], cfg["codec"], cfg["foveation_edge_ratio_y"])
          == (3552, 3200, 90.0, True, 2, 5.0), cfg)
    (td / "host_stdout.txt").write_text("")
    check("negotiated_cfg falls back to ALVR's cache for an older host", negotiated_cfg(td)["eye_resolution_width"] == 1776, negotiated_cfg(td))

print("harness_selftest:", "PASS" if fails == 0 else f"FAIL ({fails})")
sys.exit(1 if fails else 0)
