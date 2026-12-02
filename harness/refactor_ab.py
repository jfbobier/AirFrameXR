#!/usr/bin/env python3
"""The lab A/B of the refactor's switches (docs/REFACTOR_TESTING_PLAN.md): each batch is one question, a few scenarios and two or three arms that
differ only by environment variables of the host or of the OpenXR app (the shim). The arms run interleaved (A B, B A, A B ...) so both see the
same machine state, every run is an ordinary `run.py run <scenario>` with AIRFRAMEXR_LAB_HOST_ENV / AIRFRAMEXR_LAB_APP_ENV set (harness/lib_run.py
lab_env), and each run adds a line "arm,scenario,results_dir" to harness/results/refactor_ab/<batch>.csv, the manifest harness/ab_report.py reads.

    python3 harness/refactor_ab.py list                         the batches, their scenarios and arms
    python3 harness/refactor_ab.py run <batch> [--repeat 3] [--dry-run] [--scenarios a,b]
    python3 harness/refactor_ab.py report <batch> [--idle 10]   ab_report.py on the batch's manifest

Needs the builder with the debug (telemetry) flavour built from this branch: `run.py build vdxr neural host client shim probe mirrordesktop`.
A run that is BLOCKED or leaves no result folder is not written to the manifest. The rule for reading a difference is ab_report.py's."""
import os, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "harness" / "results" / "refactor_ab"
OLD_HOST = {"AIRFRAMEXR_FG_TURN_SOURCE": "flow", "AIRFRAMEXR_FG_NEURAL_PREP_CACHE": "0", "AIRFRAMEXR_FG_DIRECT": "0", "AIRFRAMEXR_VIDEO_QUEUE_FRAMES": "1024"}
# batch: (the question, scenarios, {arm: (host environment, app environment)}); the first arm is the build's default
BATCHES = {
    "whole": ("everything that has a way back, new against old (the lab's version of the live test's scenarios 1 and 2)",
              ["e2e_openxr_probe", "e2e_fg_neural_small", "e2e_fg_edge", "e2e_fg_neural_13"],
              {"new": ({}, {}), "old": (OLD_HOST, {"OVRSHIM_PRECISE_RELEASE": "0"})}),
    "turn": ("the camera turn measured from the network's fields against the optical flow",
             ["e2e_fg_neural_small", "e2e_fg_cam_turn_on", "e2e_fg_stick_turn_on", "e2e_fg_stick_turn_off"],
             {"fields": ({}, {}), "flow": ({"AIRFRAMEXR_FG_TURN_SOURCE": "flow"}, {})}),
    "direct": ("the generated output drawn straight into the foveated encoder input against two passes",
               ["e2e_fg_neural_small", "e2e_fg_edge", "e2e_fg_neural_13"],
               {"direct": ({}, {}), "two_pass": ({"AIRFRAMEXR_FG_DIRECT": "0"}, {})}),
    "prep": ("the network's prep reused for the second output at x3",
             ["e2e_fg_neural_13", "e2e_fg_stick_turn_on"],
             {"reuse": ({}, {}), "redo": ({"AIRFRAMEXR_FG_NEURAL_PREP_CACHE": "0"}, {})}),
    "release": ("the shim's precise release (sleep + spin) against the millisecond-granular wait",
                ["e2e_openxr_probe", "pace_steady", "pace_fg_on", "pace_jitter30"],
                {"precise": ({}, {}), "coarse": ({}, {"OVRSHIM_PRECISE_RELEASE": "0"})}),
    "layers": ("the shim's layer rectangle (off by default) against the two full passes",
               ["e2e_layers"],
               {"two_pass": ({}, {}), "rect": ({}, {"OVRSHIM_LAYER_RECT": "1"}), "rect_100": ({}, {"OVRSHIM_LAYER_RECT": "100"})}),
    "pace": ("packet pacing (off by default): a frame's packets spread over 1 or 2 ms",
             ["e2e_openxr_probe", "e2e_baseline"],
             {"off": ({}, {}), "pace_1ms": ({"AIRFRAMEXR_PACKET_PACE_MS": "1"}, {}), "pace_2ms": ({"AIRFRAMEXR_PACKET_PACE_MS": "2"}, {})}),
    "intra": ("intra refresh (off by default) instead of key frames on request",
              ["e2e_openxr_probe", "e2e_fg_neural_small"],
              {"off": ({}, {}), "refresh_90": ({"AIRFRAMEXR_INTRA_REFRESH": "90"}, {})}),
    "queue": ("ALVR's video queue at 6 frames against 1024 (no stall: must change nothing; the stall cases are harness/stability)",
              ["e2e_openxr_probe", "e2e_fg_neural_small"],
              {"q6": ({}, {}), "q1024": ({"AIRFRAMEXR_VIDEO_QUEUE_FRAMES": "1024"}, {})}),
}


def envstr(d):
    return ";".join(f"{k}={v}" for k, v in d.items())


def result_dir(output):
    """The result folder `run.py run` prints for a scenario: '   -> PASS   [<dir>]' (the last such line)."""
    hits = re.findall(r"->\s+(\w+).*?\[([^\]]+)\]\s*$", output, re.M)
    return hits[-1] if hits else (None, None)


def main(argv):
    if len(argv) < 2 or argv[1] == "list":
        for name, (q, scen, arms) in BATCHES.items():
            print(f"{name}: {q}\n   scenarios: {', '.join(scen)}")
            for a, (h, app) in arms.items():
                print(f"   arm {a}: host [{envstr(h) or 'nothing set'}], app [{envstr(app) or 'nothing set'}]")
        return 0
    cmd, batch = argv[1], argv[2] if len(argv) > 2 else ""
    if batch not in BATCHES:
        print(f"unknown batch {batch!r}; one of: {', '.join(BATCHES)}")
        return 3
    manifest = OUT / f"{batch}.csv"
    if cmd == "report":
        return subprocess.run([sys.executable, str(ROOT / "harness" / "ab_report.py"), str(manifest), *argv[3:]]).returncode
    if cmd != "run":
        print(__doc__)
        return 3
    repeat = int(argv[argv.index("--repeat") + 1]) if "--repeat" in argv else 3
    dry = "--dry-run" in argv
    _q, scen, arms = BATCHES[batch]
    if "--scenarios" in argv:
        scen = argv[argv.index("--scenarios") + 1].split(",")
    OUT.mkdir(parents=True, exist_ok=True)
    names = list(arms)
    done = bad = 0
    for r in range(repeat):
        for s in scen:
            for a in (names if r % 2 == 0 else names[::-1]):   # A B, then B A: neither arm always runs on the warmer machine
                h, app = arms[a]
                env = dict(os.environ, AIRFRAMEXR_LAB_HOST_ENV=envstr(h), AIRFRAMEXR_LAB_APP_ENV=envstr(app))
                print(f"== {batch} round {r + 1}/{repeat}: {s}, arm {a} (host [{envstr(h)}], app [{envstr(app)}])", flush=True)
                if dry:
                    continue
                p = subprocess.run([sys.executable, str(ROOT / "harness" / "run.py"), "run", s], capture_output=True, text=True, env=env)
                status, d = result_dir(p.stdout)
                print("   " + (p.stdout.strip().splitlines()[-3] if len(p.stdout.strip().splitlines()) >= 3 else p.stdout.strip()[-300:]))
                if not d or status == "BLOCKED":
                    bad += 1
                    print(f"   not in the manifest ({status or 'no result folder'})")
                    continue
                with open(manifest, "a") as f:
                    f.write(f"{a},{s},{d}\n")
                done += 1
    print(f"{done} runs in {manifest}" + (f", {bad} left out" if bad else "") if not dry else "dry run: nothing started")
    return 0 if not bad else 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
