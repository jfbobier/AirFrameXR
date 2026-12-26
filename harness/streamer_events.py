#!/usr/bin/env python3
"""The streamer window against scripted host events (docs/permanent_record/PLAN_0.5.md, UI round 2). For each fixture in harness/fixtures/streamer_events/*.jsonl (host
events in the host's own {"event","data"} format, taken from real host_stdout.txt files or written for a case; {"dump":"label"} lines snapshot the window),
`uitest.exe --replay` builds the streamer, feeds the events to RuntimeForm.HostEvent (the function the live host drives) and writes the text of every
visible control per snapshot. The assertions below are on that text. Exit 0 = every check passes.

    python3 harness/streamer_events.py [fixture ...]
"""
import re, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uicheck

ROOT = lib.ROOT
FIX = ROOT / "harness/fixtures/streamer_events"

# fixture -> [(snapshot label, [text that must be shown], [text that must not be shown])]
EXPECT = {
    # 2.0.1 (the Streamer page redesigned, owner 2026-12-05): "Game:" and the game are two labels, the numbers' state is on the right of the streamed line
    # ("Live, updated every 10 s" / "Last session: ..."), the notes are capitalised
    "game90": [
        ("idle", [], ["label Game:\nlabel LiesOfP.exe"]),
        ("live", ["label Game:\nlabel LiesOfP.exe", "44.8 fps", "Live, updated every 10 s"], ["Last session:"]),
        ("ended", ["label Game:\nlabel none (last: LiesOfP.exe, 1.5 min)"], []),
        ("after_run", ["Last session: LiesOfP.exe, 1.5 min, Apple Vision Pro", "44.8 fps", "57 ms"], []),
        ("idle_status_after", ["Last session: LiesOfP.exe", "44.8 fps"], ["Live, updated every 10 s"]),   # a status with no game never replaces the last session's numbers
    ],
    "vr_guard": [   # the VR guard (2026-11-24): a red line after a game that ran with NVIDIA Smooth Motion; the next clean game clears it
        ("guard", ["NVIDIA frame generation (Smooth Motion) was active in ACBlackFlag.exe", "Turn it off", "Last game: ACBlackFlag.exe: 1 finding.", "button Open the report..."], []),   # since 2.0.1 the guard's own panel
        ("clean", ["nothing to change."], ["Smooth Motion", "button Open the report..."]),
    ],
    "absurd_latency": [
        ("live_absurd", ["n/a", "not measured"], ["4958802102", "137"]),
        ("run_absurd", ["n/a", "not measured"], ["4958802102", "29752812252"]),
        ("run_clean", ["57 ms", "P95 70 ms"], ["n/a"]),   # 2 outliers of 800 samples: still believable
    ],
    "controls_avp": [
        ("avp_auto", ["Headset reports 1.62 m", "Eye height", "label Debug logging:", "check[ ] PC", "check[ ] HMD", "Export logs…", "Open logs folder", "Frame generation", "Position", "Picture", "Desktop mirror", "button Statistics", "button Advanced", "x2", "x3"], ["Between games", "vectors", "1/3", "1/2", "2/3", "x1.5", "Uncapped"]),
        ("frame_gen_on", ["sent frame_gen on"], []),
        ("rate", ["sent frame_gen_rate third"], []),
        ("recenter", ["sent recenter"], []),
        ("manual", ["sent height 1.30"], ["Headset reports"]),
        ("height", ["sent height 1.55"], []),
        ("auto_again", ["sent height 0.00", "Headset reports 1.62 m"], []),
        ("gamma", ["sent gamma 1.50"], []),
        ("sharpening", ["sent color 0.00 0.00 0.00 0.40"], []),
        ("color", ["sent color 0.00 0.00 0.10 0.40"], []),
        ("debug_on", ["sent debug on", "check[x] PC", "check[ ] HMD", "button Export logs…"], ["sent hmd_debug"]),
        ("debug_both", ["sent hmd_debug on", "check[x] PC", "check[x] HMD"], ["sent debug "]),
        ("debug_hmd", ["sent debug off", "check[ ] PC", "check[x] HMD"], ["sent hmd_debug"]),
        ("debug_off", ["sent hmd_debug off", "check[ ] PC", "check[ ] HMD", "button Export logs…", "button Open logs folder"], ["sent debug "]),
        ("end", ["range height 0.5 2.2"], []),
    ],
    "controls_quest": [
        ("quest", ["Meta Quest 3"], ["Headset reports"]),
        ("quest_manual", ["sent height 0.00"], []),   # a Quest's floor is right: whatever the choice, the engine is told 0
    ],
    "audio_line": [   # the audio notes are in the log, not in the window (2026-11-10)
        ("quiet", [], ["Audio:"]),
        ("forced", [], ["Audio:", "set back to 100 %"]),
        ("failed", [], ["Audio:", "could not be set"]),
        ("channels", [], ["Audio:", "16 channels"]),
    ],
    "fov_forward": [   # E4 (docs/PLAN_1_4_FOUNDATION.md): the field of view is compiled per streamer start; a change is never sent live (the FOV card says "Needs streamer restart")
        ("fov_on", [], ["sent fov_override"]),
        ("fov_untouched", [], ["sent fov_override"]),
        ("fov_changed", [], ["sent fov_override"]),
        ("fov_quality", [], ["sent fov_override"]),
        ("fov_off", [], ["sent fov_override"]),
    ],
    "window_size": [],
    "short12": [
        ("ended", [], []),
        ("after_short_run", ["Last session: Short.exe, 0.2 min", "60.0 fps", "50 ms"], ["Live, updated every 10 s"]),   # a run under 20 s still updates the tiles
    ],
    "mirror_between": [
        ("mirror_before_game", ["label Game:\nlabel none"], ["mirrordesktop", "90.0 fps"]),
        ("after_game", ["Last session: Cyberpunk2077.exe, 5.0 min", "44.8 fps"], ["mirrordesktop"]),
        ("mirror_after_game", ["Last session: Cyberpunk2077.exe, 5.0 min", "44.8 fps", "label Game:\nlabel none (last: Cyberpunk2077.exe"], ["mirrordesktop", "90.0 fps"]),
    ],
}


def sections(text):
    out, cur = {}, None
    for line in text.splitlines():
        if line.startswith("== "):
            cur = line[3:]; out[cur] = []
        elif cur is not None:
            out[cur].append(line.strip())
    return {k: "\n".join(v) for k, v in out.items()}


def main():
    only = sys.argv[1:] or sorted(EXPECT)
    rid = uicheck.build("streamer_events_" + time.strftime("%Y%m%d_%H%M%S"))
    rc, home = lib.b_run("echo %USERPROFILE%")
    base = f"{home.strip().splitlines()[-1].strip()}\\{lib.ROOTNAME}"
    body = ""
    for name in only:
        lib.b_put(FIX / f"{name}.jsonl", f"runs/{rid}/{name}.jsonl")
        body += f"_tmp\\uitest\\run\\uitest.exe --replay runs\\{rid}\\{name}.jsonl --out runs\\{rid}\\{name} >> runs\\{rid}\\uitest.txt 2>&1\r\n"
        lib.b_run(f"if not exist runs\\{rid}\\{name} mkdir runs\\{rid}\\{name}")
    proc = lib.start_limited(rid, "va_streamer_events", "events.bat", body, "rc.txt")
    try:
        proc.wait(300)
    except subprocess.TimeoutExpired:
        print("BLOCKED: uitest.exe --replay did not finish in 5 minutes"); return 2
    dest = ROOT / "harness/results/streamer_events" / time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    fails = 0
    for name in only:
        lib.b_get(f"runs/{rid}/{name}", dest / name)
        txt = dest / name / "replay.txt"
        if not txt.exists():
            print(f"CHECK FAIL {name}: no replay.txt"); fails += 1; continue
        snaps = sections(txt.read_text(errors="replace"))
        if name == "window_size":   # the window never sizes itself: connect, play, notices, disconnect leave it as it is (2.0: the streamer is a page that scrolls;
            # the picture expander that grew the 1.x window moved to the Advanced page, so its snapshots must not differ either)
            sizes = {k: re.search(r"clientsize (\d+x\d+)", v).group(1) for k, v in snaps.items() if re.search(r"clientsize (\d+x\d+)", v)}
            ok = len(set(sizes.values())) == 1
            print(f"CHECK {'PASS' if ok else 'FAIL'} window_size/fixed: {sorted(set(sizes.values()))}")
            fails += not ok
        for label, must, mustnt in EXPECT[name]:
            s = snaps.get(label)
            if s is None:
                print(f"CHECK FAIL {name}/{label}: no such snapshot"); fails += 1; continue
            bad = [m for m in must if m not in s] + [f"(must not) {m}" for m in mustnt if m in s]
            print(f"CHECK {'FAIL' if bad else 'PASS'} {name}/{label}" + (": " + "; ".join(bad) if bad else ""))
            fails += bool(bad)
    print(f"streamer_events: {fails} failing check(s); dumps in {dest}")
    return 1 if fails else 0


sys.exit(main())
