#!/usr/bin/env python3
"""Game history on the fixture records (harness/fixtures/ui_matrix/config/games), as text: the desktop mirror's record is not listed (U8), a record with an absurd
latency shows n/a (U7). `uitest.exe --dump-performance <game>`. Exit 0 = pass."""
import sys, time, subprocess
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uicheck

rid = uicheck.build("perf_check_" + time.strftime("%Y%m%d_%H%M%S"))
fails = 0
stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
def check(name, ok, detail=""):
    global fails
    fails += not ok
    print(f"CHECK {'PASS' if ok else 'FAIL'} {name}" + ("" if ok else f": {detail}"))
for game in ("Cyberpunk2077.exe", "LiesOfP-Win64-Shipping.exe", "mirrordesktop.exe", "DeadSpace.exe"):
    stem = game[:-4]
    lib.b_run(f"if not exist runs\\{rid}\\{stem} mkdir runs\\{rid}\\{stem}")
    proc = lib.start_limited(rid, "va_perf_check", f"perf_{stem}.bat", f"_tmp\\uitest\\run\\uitest.exe --dump-performance {game} --out runs\\{rid}\\{stem} > runs\\{rid}\\{stem}.txt 2>&1\r\n", f"rc_{stem}.txt")
    try:
        proc.wait(120)
    except subprocess.TimeoutExpired:
        print("BLOCKED: uitest.exe did not finish"); sys.exit(2)
    dest = lib.ROOT / "harness/results/performance_check" / stamp / stem
    lib.b_get(f"runs/{rid}/{stem}/performance.txt", dest / "performance.txt")
    f = dest / "performance.txt"
    txt = f.read_text(errors="replace") if f.exists() else ""
    check(f"{stem}: window dumped", bool(txt))
    check(f"{stem}: the mirror is not listed", "mirror" not in txt.lower() and "mirrordesktop" not in txt.lower(), "the mirror shows in the window")
    if stem == "LiesOfP-Win64-Shipping":
        check("absurd latency shows n/a", "n/a" in txt and "4958802102" not in txt and "4958802102" not in txt.replace(" ", ""), "no n/a or the number leaked")
    if stem == "DeadSpace":   # H4: 100 Hz display, 3 % of its ticks repeat, the host counted 86 unique timestamps per second: shown 97, reported 86
        check("headset shows 97 (display rate x fresh share), not the 86 reported by timestamp", "|98.0|97.0|3.0|" in txt, " | ".join(l for l in txt.splitlines() if l.startswith("  row"))[:300])
    if stem == "Cyberpunk2077":
        check("streamer latency column (encoder + transport + decoder = 6 + 12 + 15)", "|66|33" in txt, " | ".join(l for l in txt.splitlines() if l.startswith("  row"))[:300])
        check("list holds the real games", "item Lies of P" in txt, "games missing")
        # 3 of 3 strips on 3 engines: the green line; 3168 px over the record's box (atan 0.94 + atan 0.93 = 86.15 degrees) = 36.8 for the game and the stream, the
        # run folder has no profiles\ so no headset figure
        check("split encoding engaged (green line)", "label Split encoding engaged: each frame in 3 strips on the GPU's 3 NVENC engines." in txt, "line missing")
        check("sharpness line", "label Sharpness: 36.8 pixels per degree (PPD) across the view, set by the game and the stream (the game 36.8, the stream 36.8)." in txt,
              next((l for l in txt.splitlines() if "Sharpness" in l), "no line")[:300])
    if stem == "LiesOfP-Win64-Shipping":   # 1 strip seen of 3 on 3 engines: the red line
        check("split encoding did not engage (red line)", "label Split encoding did not engage: 1 strip(s) a frame although the GPU has 3 NVENC engines (3 expected). The streamer asked for it and the driver did not split." in txt,
              next((l for l in txt.splitlines() if "Split encoding" in l), "no line")[:300])

# The split encoding line and the sharpness line on made-up records, through the page's own functions (owner 2026-12-05: green where split encoding engaged on a GPU
# that has the engines, red where it has them and did not; a sharpness figure that works for a Quest and a Vision Pro). The expected sharpness is the formula written out:
# horizontal pixels over atan(outer) + atan(inner) in degrees, the box the headset declared (each eye's tangents: left eye outer, inner, upper, lower; right eye inner,
# outer, upper, lower), the two eyes averaged; the headset's own figure from its shipped profile.
import json, math
profs = ["apple-vision-pro", "meta-quest-3", "meta-quest-3s"]
for p in profs:
    lib.b_put(lib.ROOT / f"profiles/{p}.profile.json", f"runs/{rid}/{p}.profile.json")
def nv(engines, want, seen, mode=3, cond=1):
    return {"engines": engines, "expected_strips": want, "slices_seen": seen, "split_mode": mode, "conditions_met": cond}
split_cases = [("engaged3", nv(3, 3, 3.0), "Engaged"), ("engaged2", nv(2, 2, 2.0), "Engaged"), ("one_engine", nv(1, 1, 1.0), "OneEngine"),
               ("driver_refused", nv(3, 3, 1.0), "NotEngaged"), ("short_of_three", nv(3, 3, 2.5), "NotEngaged"), ("switched_off", nv(3, 1, 1.0, mode=15), "NotEngaged"),
               ("feature_in_use", nv(3, 1, 1.0, cond=0), "NotEngaged"), ("auto_split", nv(3, -1, 2.0, mode=0), "Engaged"), ("auto_whole", nv(3, -1, 1.0, mode=0), "NotEngaged"),
               ("no_block", None, "None")]
def deg_tan(d): return math.tan(math.radians(d))
q3 = [deg_tan(54), deg_tan(40), deg_tan(44), deg_tan(55)]          # the Quest 3 declares 54 / 40 / 44 / 55 degrees (outer, inner, upper, lower; profiles/meta-quest-3)
avp = [1.7823, 1.0186, 1.2169, 1.0186, 1.0249, 1.7995, 1.2253, 1.0249]   # the Vision Pro's pilot views (tools/host/src/fov.rs AVP_DEFAULT_FOV)
def fov8(eye): o, i, u, d = eye; return [o, i, u, d, i, o, u, d]
def ses(headset, f8, stream, game, scale=(1, 1, 1, 1)):
    return {"headset": headset, "pipeline": {"declared_fov": f8, "fov_scale": list(scale), "stream_eye": stream, "game_render": game}}
def ppd(px, outer, inner): return px / math.degrees(math.atan(outer) + math.atan(inner))
def ppd_c(px, outer, inner): return px / (outer + inner) * math.pi / 180   # at the centre of the view: the Vision Pro (a profile with a rasterization map)
AVP_LIMIT = 6261 / (1.732 + 1.0) * math.pi / 180   # its map's full-rate density (profiles/apple-vision-pro.profile.json ratemap): about 40
avp_box = [(avp[0] + avp[5]) / 2, (avp[1] + avp[4]) / 2]
sc = (0.8, 0.9, 0.85, 0.85)
want_sharp = {
    # a Quest on its panel's scale (the owner's formula): width / panel width x the panel's PPD; at the panel's width the game, the stream and the display tie
    "quest3": "Sharpness: 21.5 pixels per degree (PPD) across the view, set by the game, the stream and the Quest 3's display (the game 21.5, the stream 21.5, the Quest 3's display 21.5).",
    "quest3_high": "Sharpness: 21.5 pixels per degree (PPD) across the view, set by the Quest 3's display (the game {s:.1f}, the stream {s:.1f}, the Quest 3's display 21.5).".format(s=2683 / 2064 * 21.5),
    "quest3_low": "Sharpness: {s:.1f} pixels per degree (PPD) across the view, set by the game and the stream (the game {s:.1f}, the stream {s:.1f}, the Quest 3's display 21.5).".format(s=1600 / 2064 * 21.5),
    "quest3s_name": "the Quest 3S's display 20.6",   # "Quest 3S" wins over "Quest 3": the most specific name
    # the Vision Pro: at the centre, against its map's limit; a maxer at NVENC's 4096 per eye over the whole box is still below it, over a box 0.6 wide above it
    "avp_restricted": (lambda g, s: "Sharpness at the centre of the view: {lo:.1f} pixels per degree (PPD) across, set by {by} (the game {g:.1f}, the stream {s:.1f}, the Vision Pro's limit {L:.1f}).".format(
        lo=min(g, s, AVP_LIMIT), by=min((g, "the game"), (s, "the stream"), (AVP_LIMIT, "the Vision Pro's limit"))[1], g=g, s=s, L=AVP_LIMIT))(
        ppd_c(2880, avp_box[0] * sc[0], avp_box[1] * sc[1]), ppd_c(3648, *avp_box)),
    "avp_maxer_full": "Sharpness at the centre of the view: {s:.1f} pixels per degree (PPD) across, set by the game and the stream (the game {s:.1f}, the stream {s:.1f}, the Vision Pro's limit {L:.1f}).".format(
        s=ppd_c(4096, *avp_box), L=AVP_LIMIT),
    "avp_maxer_small_box": "Sharpness at the centre of the view: {L:.1f} pixels per degree (PPD) across, set by the Vision Pro's limit (the game {s:.1f}, the stream {s:.1f}, the Vision Pro's limit {L:.1f}).".format(
        s=ppd_c(4096, avp_box[0] * 0.6, avp_box[1] * 0.6), L=AVP_LIMIT),
    "unknown_headset": "Sharpness: {s:.1f} pixels per degree (PPD) across the view, set by the game and the stream (the game {s:.1f}, the stream {s:.1f}).".format(s=ppd(2064, q3[0], q3[1])),
    "no_box": "-",
}
cases = {"profiles": [f"runs\\{rid}\\{p}.profile.json" for p in profs],
         "split": [{"name": n, "nvenc": v} for n, v, _ in split_cases],
         "sharp": [{"name": "quest3", "session": ses("Oculus Quest3", fov8(q3), [2064, 2208], [2064, 2208])},
                   {"name": "quest3_high", "session": ses("Oculus Quest3", fov8(q3), [2683, 2870], [2683, 2870])},
                   {"name": "quest3_low", "session": ses("Oculus Quest3", fov8(q3), [1600, 1712], [1600, 1712])},
                   {"name": "quest3s_name", "session": ses("Oculus Quest3S", fov8(q3), [2064, 2208], [2064, 2208])},
                   {"name": "avp_restricted", "session": ses("Apple Vision Pro", avp, [3648, 3200], [2880, 2560], sc)},
                   {"name": "avp_maxer_full", "session": ses("Apple Vision Pro", avp, [4096, 3200], [4096, 3200])},
                   {"name": "avp_maxer_small_box", "session": ses("Apple Vision Pro", [x * 0.6 for x in avp], [4096, 3200], [4096, 3200])},
                   {"name": "unknown_headset", "session": ses("Some Headset", fov8(q3), [2064, 2208], [2064, 2208])},
                   {"name": "no_box", "session": ses("Apple Vision Pro", [0] * 8, [3648, 3200], [3648, 3200])}]}
cases_path = uicheck.put_json(rid, "stats_cases.json", cases)
lib.b_run(f"if not exist runs\\{rid}\\stats mkdir runs\\{rid}\\stats")
proc = lib.start_limited(rid, "va_perf_check", "stats_lines.bat", f"_tmp\\uitest\\run\\uitest.exe --stats-lines {cases_path} --out runs\\{rid}\\stats > runs\\{rid}\\stats.txt 2>&1\r\n", "rc_stats.txt")
try:
    proc.wait(120)
except subprocess.TimeoutExpired:
    print("BLOCKED: uitest.exe did not finish"); sys.exit(2)
dest = lib.ROOT / "harness/results/performance_check" / stamp / "stats_lines.txt"
lib.b_get(f"runs/{rid}/stats/stats_lines.txt", dest)
got = {}
for line in (dest.read_text(errors="replace").splitlines() if dest.exists() else []):
    kind, name, rest = (line.split(" ", 2) + ["", ""])[:3]
    got[(kind, name)] = rest
check("stats lines dumped", bool(got), "no stats_lines.txt")
for n, _, state in split_cases:
    r = got.get(("split", n), "")
    check(f"split {n}: {state}", r.split(" ", 1)[0] == state, r[:200])
for n, want in want_sharp.items():
    r = got.get(("sharp", n), "")
    check(f"sharpness {n}", (want in r) if n == "quest3s_name" else r == want, f"got {r[:240]!r}, want {want[:240]!r}")
sys.exit(1 if fails else 0)
