#!/usr/bin/env python3
"""Settings that change between streamer starts (2.0.5; audit 2026-12-17 Q1 and the owner: "harness testing related to setting change to avoid the issue
in the future"). On this PC (WSL interop, no builder): builds the GUIs (tools/wsl/check_gui.sh), lays out a package folder under the Windows temp directory
(the golden master, the Vision Pro profile) and runs two uitest.exe self-tests in it.

    python3 harness/settings_change_check.py        exit 0 when every case passes

1. --settings-change-selftest (tools/gui/UiTest.cs SettingsChangeSelfTest): sequences of settings changes and headset connections through the real compiler
   (SessionCompiler.Compile, as the streamer's start runs it); the views file is written between steps as the host writes it after a connection. Checked here
   against numbers worked out by hand from the presets (StreamDensity: Balanced = the golden resolution's density over the box the AirFrameXR app declares at
   FoV sliders 1, so that box gives exactly the golden size; the owner's tradeoff restriction gives his field log's 1920 x 2368):
     restriction_then_vendor      the restriction, its box declared by the app, then Vendor: the golden size at once, the box no longer sent, and the same at
                                  the start after (2.0.4: 1920 x 2368 for one start, the stream sized for the restriction's box)
     old_views_file               the same with a views file from a 2.0.4 host (only the last views: the restriction's box)
     own_box_not_seen_yet         a 2.0.5 views file that says its last views were the box sent, no own views known: the app's box at FoV sliders 1
     vendor_sliders               the headset's own box smaller (its app's FoV sliders at 0.8): the stream follows it; through a restriction and back, it is kept
     old_views_genuine            a 2.0.4 views file that is the headset's own box (no restriction ever): still used
     manual_foveation_stale_box   foveation numbers set by hand, no mask, the restriction off and a box left from an earlier compile: the box is removed (2.0.4:
                                  kept, and the host still sent it to the headset app)
2. --settings-unsaved-selftest (SettingsUnsavedSelfTest): the Settings page's unsaved values and the window's notice bar (Save / Discard on every page).
"""
import json, shutil, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck
from density_check import build_gui
from settings_save_check import local_root, run_selftest
from session_compile_check import golden

ROOT = Path(__file__).resolve().parent.parent
AVP1 = [1.7909, 1.02175, 1.2211, 1.02175]           # StreamDensity.AvpBoxAtFov1: the AirFrameXR app's box at FoV sliders 1 (outer, inner, upper, lower)
TRADEOFF = [0.9215, 0.5775, 0.90, 0.77]             # the owner's restriction (std-apple-vision-pro-tradeoff)
GOLDEN = [3648, 3200]
OWNER_EYE = [1920, 2368]                            # the owner's field log with that restriction (session_compile_check.py neural_owner)
SLIDER = 0.8
SLIDER_EYE = [int(GOLDEN[0] * SLIDER) // 32 * 32, int(GOLDEN[1] * SLIDER) // 32 * 32]   # Balanced over the box at 0.8: 0.8 x the golden size, aligned down to 32


def fov8(b):
    """a box (outer, inner, upper, lower) as the host's fov_tan (left eye l r u d, right eye l r u d)"""
    return [b[0], b[1], b[2], b[3], b[1], b[0], b[2], b[3]]


def views(last, own=None, sent=None):
    """the views file as the host writes it: the last views, its own views (2.0.5), the box sent when the last ones were declared (2.0.5)"""
    v = {"fov_tan": fov8(last), "eye_offsets": [-0.031, 0.0, 0.0, 0.031, 0.0, 0.0]}
    if own is not None:
        v["own_fov_tan"] = fov8(own)
    if sent is not None:
        v["sent_box"] = sent
    return v


def vp(extra=None):
    v = {"stream_reference_eye": [3648.0, 3200.0], "render_reference_eye": [3648.0, 3200.0], "fov_render_quality": 0}
    v.update(extra or {})
    return {"headset": {"name": "Apple Vision Pro"}, "video": v}


RESTRICT = {"video.fov_override": True, "video.fov_outer": TRADEOFF[0], "video.fov_inner": TRADEOFF[1], "video.fov_upper": TRADEOFF[2], "video.fov_lower": TRADEOFF[3],
            "video.fov_profile": "std-apple-vision-pro-tradeoff"}
VENDOR = {"video.fov_override": False}
SMALL = [x * SLIDER for x in AVP1]

CASES = [
    {"name": "restriction_then_vendor", "settings": vp(), "steps": [
        {"set": RESTRICT, "views": views(AVP1, own=AVP1)},                       # an earlier start with no restriction left the headset's own views
        {"set": VENDOR, "views": views(TRADEOFF, own=AVP1, sent=TRADEOFF)},      # the restriction's start: the app declared its box; then Vendor is chosen
        {"views": views(AVP1, own=AVP1)}]},                                      # the Vendor start: the app declared its own box
    {"name": "old_views_file", "settings": vp(), "steps": [
        {"set": RESTRICT},
        {"set": VENDOR, "views": {"fov_tan": fov8(TRADEOFF), "eye_offsets": [-0.031, 0, 0, 0.031, 0, 0]}}]},
    {"name": "own_box_not_seen_yet", "settings": vp(), "steps": [
        {"set": RESTRICT},
        {"set": VENDOR, "views": views(TRADEOFF, sent=TRADEOFF)}]},
    {"name": "vendor_sliders", "settings": vp(), "steps": [
        {"views": views(SMALL, own=SMALL)},
        {"set": RESTRICT},
        {"set": VENDOR, "views": views(TRADEOFF, own=SMALL, sent=TRADEOFF)}]},
    {"name": "old_views_genuine", "settings": vp(), "steps": [
        {"views": {"fov_tan": fov8(SMALL), "eye_offsets": [-0.031, 0, 0, 0.031, 0, 0]}}]},
    {"name": "manual_foveation_stale_box", "settings": vp({"foveation_manual": True, "client_box": TRADEOFF}), "steps": [
        {"views": views(AVP1, own=AVP1)}]},
]

# case -> per step: (eye, the box sent to the headset app, words the compile line must have or None)
WANT = {
    "restriction_then_vendor": [(OWNER_EYE, TRADEOFF, None), (GOLDEN, None, "the box the headset declared at its last connection"), (GOLDEN, None, None)],
    "old_views_file": [(OWNER_EYE, TRADEOFF, None), (GOLDEN, None, "FoV sliders 1")],
    "own_box_not_seen_yet": [(OWNER_EYE, TRADEOFF, None), (GOLDEN, None, "FoV sliders 1")],
    "vendor_sliders": [(SLIDER_EYE, None, None), (OWNER_EYE, TRADEOFF, None), (SLIDER_EYE, None, None)],
    "old_views_genuine": [(SLIDER_EYE, None, None)],
    "manual_foveation_stale_box": [(None, None, None)],   # the eye is not the point (hand-set foveation: the compile writes no sizing); the box must be gone
}


def near(a, b):
    return (a is None and b is None) or (a is not None and b is not None and len(a) == len(b) and all(abs(float(x) - float(y)) < 1e-3 for x, y in zip(a, b)))


def main():
    build_gui()
    root = local_root("airframexr_settings_change_")
    (root / "config" / "session.base.json").write_text(json.dumps(golden(*GOLDEN), indent=1))
    for p in (ROOT / "profiles").glob("apple-vision-pro*.profile.json"):
        shutil.copy(p, root / "profiles" / p.name)
    (root / "cases.json").write_text(json.dumps({"cases": CASES}))
    from settings_save_check import winpath
    lines = run_selftest(root, ["--settings-change-selftest", winpath(root / "cases.json")], "settings_change.jsonl")
    if lines is None:
        print(f"BLOCKED: no output (uitest.exe --settings-change-selftest wrote no settings_change.jsonl in {root})"); return 2
    rows = {}
    for line in lines:
        if line.strip():
            r = json.loads(line)
            rows[(r["case"], r["step"])] = r
    fails = 0
    for c in CASES:
        for i, (eye, box, words) in enumerate(WANT[c["name"]], 1):
            r = rows.get((c["name"], i))
            if r is None:
                print(f"FAIL {c['name']} step {i}: no result"); fails += 1; continue
            got_eye = [int(x) for x in r["eye"]]
            bad = []
            if eye is not None and got_eye != eye:
                bad.append(f"stream {got_eye[0]} x {got_eye[1]}, wanted {eye[0]} x {eye[1]}")
            if not near(r["client_box"], box):
                bad.append(f"box sent to the headset app {r['client_box']}, wanted {box}")
            if words and words not in r["line"]:
                bad.append(f"the compile line does not say '{words}': {r['line'][:300]}")
            if r["line"].startswith("EXCEPTION"):
                bad.append(r["line"])
            print(f"{'PASS' if not bad else 'FAIL'} {c['name']} step {i}: {got_eye[0]} x {got_eye[1]}, box {r['client_box']}" + ("" if not bad else " -- " + "; ".join(bad)))
            fails += 1 if bad else 0
    # the save ribbon, on the same folder (its settings are the last case's; the bitrate is the golden master's)
    ul = run_selftest(root, ["--settings-unsaved-selftest"], "settings_unsaved.txt")
    if ul is None:
        print(f"BLOCKED: no output (uitest.exe --settings-unsaved-selftest wrote no settings_unsaved.txt in {root})"); return 2
    print("\n".join(ul).rstrip())
    fails += uicheck.fails(ul)
    ok = fails == 0
    print("settings_change_check:", "PASS" if ok else f"FAIL ({fails}) ({root})")
    if ok:
        shutil.rmtree(root, ignore_errors=True)   # a failed run's folder stays, to look at
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
