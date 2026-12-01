#!/usr/bin/env python3
"""The VR guard's stage 1 (tools/gui/VrGuard.cs VrGuardRules.Diagnose, docs/PLAN_VR_GUARD.md): run records -> findings in pipeline order, the first
stage past its threshold the cause, later ones its consequences (marked *), with the setting each streamer action would write and the level (alert or
warning).

Two real records from the lab (harness/fixtures/vr_guard/, the host's game_run events): the RTX 3080 Ti with the neural network at the owner's stream size
(64.6 of 90 fps streamed: frame generation the cause, the encoder's 32 ms p95 its consequence) and the RTX 5090 at the same size (nothing to report); then
variants of the clean record that each push one stage past its threshold. The runs' length is raised past the guard's minimum (lab runs last 40 s).
Builds uitest.exe on the builder (harness/uibuild.py) and runs its --vr-guard-selftest.

    python3 harness/vr_guard_check.py [--shots]     # --shots: the report window of four cases rendered to PNG (fetched to a temp folder)
"""
import copy, json, sys, tempfile, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uibuild

FIX = lib.ROOT / "harness" / "fixtures" / "vr_guard"


def load(name, seconds=None):
    """a fixture; `seconds` overrides the run's length (the lab's 40 s runs are below the guard's minimum)"""
    d = json.load(open(FIX / name))
    if seconds is not None:
        d["seconds"] = seconds
    return d


def variant(base, **changes):
    d = copy.deepcopy(base)
    for path, v in changes.items():
        node = d
        keys = path.split("__")
        for k in keys[:-1]:
            node = node.setdefault(k, {})
        node[keys[-1]] = v
    return d


def cases():
    neural, clean = load("run_3080ti_neural.json", 600), load("run_5090_clean.json", 600)
    c = []
    def add(name, run, want_ids, want_keys="", alert="no", **ctx):
        c.append({"name": name, "run": run, "ctx": ctx, "want_ids": want_ids, "want_keys": want_keys, "want_alert": alert})
    # the real records
    add("real_3080ti_neural", neural, "framegen,encoder*", "video.frame_gen_synthesis=edge,video.stream_density=performance", alert="yes")
    add("real_3080ti_edge_setting", neural, "framegen,encoder*", "video.stream_density=performance,video.stream_density=performance", alert="yes", synthesis="edge")
    add("real_5090_clean", clean, "")
    add("short_run", variant(clean, seconds=40, streamed_fps=50.0), "")
    add("smooth_motion_only", clean, "smooth_motion", alert="yes", smooth="true")
    # one stage at a time on the clean record (90 Hz: a 11.1 ms period)
    add("game_fg_off", variant(clean, level="off", rendered_fps=60.0, streamed_fps=60.0), "game", "video.frame_gen=True")
    add("game_fg_half_to_third", variant(clean, rendered_fps=33.0, streamed_fps=66.0), "game", "video.frame_gen_rate=third")
    add("encoder_balanced", variant(clean, pipeline__nvenc__encode_p95_ms=15.0), "encoder", "video.stream_density=performance")
    add("encoder_sharp", variant(clean, pipeline__nvenc__encode_p95_ms=15.0), "encoder", "video.stream_density=balanced", density="sharp")
    add("encoder_quest", variant(clean, pipeline__nvenc__encode_p95_ms=15.0), "encoder", "", kind="quest")
    # the network part over its limit: the bitrate is the lever (set in Mbps: a smaller stream or a lower refresh rate sends about as much), lowered so the part
    # would land near 15 ms (25 ms: x0.6, 300 -> 180; 35 ms: x0.43, 300 -> 120); without a known constant bitrate, advice only
    add("network_warning", variant(clean, net__network_ms=25.0, net__packets_lost=120), "latency", "session.bitrate_mbps=180", bitrate=300)
    add("network_alert", variant(clean, net__network_ms=35.0), "latency", "session.bitrate_mbps=120", alert="yes", bitrate=300)
    add("network_warning_bitrate_unknown", variant(clean, net__network_ms=25.0), "latency", "")
    add("network_unusable_samples", variant(clean, net__network_ms=25.0, net__latency_outliers=900, net__latency_samples=3000), "")
    add("headset_decoder", variant(clean, net__decode_ms=12.0), "latency", "video.stream_density=performance")
    add("headset_decoder_quest_normal", variant(clean, net__decode_ms=14.0), "", kind="quest")   # 12-15 ms is a Quest's usual decode (Virtual Desktop users)
    add("headset_repeats_full_stream", variant(clean, headset_repeated_typ=0.2), "headset", "video.stream_density=performance")
    add("tracking", variant(clean, skipped=0.2), "tracking", alert="yes")
    add("encoder_then_network", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, net__network_ms=25.0), "encoder,latency", "video.stream_density=performance")
    # latency (2026-12-01, owner: alert above 75 ms, its parts encode / network / decode with their own limits): spikes alone, a high total with the
    # streamer's parts normal, the encode part over 10 ms as the display wait (a note) or as a slow encoder (a lighter stream)
    add("latency_spikes", variant(clean, net__latency_ms=60.0, net__latency_p95_ms=90.0), "latency", "session.bitrate_mbps=240", bitrate=300)
    add("latency_spikes_alert", variant(clean, net__latency_ms=60.0, net__latency_p95_ms=130.0), "latency", "", alert="yes")
    add("latency_high", variant(clean, net__latency_ms=95.0, net__latency_p95_ms=98.0), "latency")
    add("latency_74ms_quiet", variant(clean, net__latency_ms=74.0, net__latency_p95_ms=80.0), "")
    add("network_15ms_steady_quiet", variant(clean, net__network_ms=15.0), "")   # a high bitrate on a healthy link: no alert below 20 ms without spikes
    add("encode_part_wait", variant(clean, net__encode_ms=13.0, pipeline__nvenc__encode_p50_ms=3.0), "latency")
    add("encode_part_slow_encoder", variant(clean, net__encode_ms=12.0, pipeline__nvenc__encode_p50_ms=9.0), "latency", "video.stream_density=performance")
    # the Wi-Fi link's load (2026-12-01): the stream's bitrate over the rate the link carried its frames at = the network time over the frame interval (ALVR's
    # throughput is a frame's bits over its network time); a warning above 0.9, an alert above 1; the bitrate proposed at 0.8 of the link's rate (300 Mbps at a
    # load of 0.933 -> 250, at 1.067 -> 220). Its own chain: never the consequence of a slow stage above, the cause of the headset's symptoms below
    link = dict(net__bitrate_mbps=280.0, net__throughput_mbps=300.0, net__network_ms=10.3)
    add("link_warning", variant(clean, **link), "network", "session.bitrate_mbps=250", bitrate=300)
    add("link_warning_bitrate_unknown", variant(clean, **link), "network", "")
    add("link_alert", variant(clean, net__bitrate_mbps=320.0, net__throughput_mbps=300.0, net__network_ms=11.8), "network", "session.bitrate_mbps=220", alert="yes", bitrate=300)
    add("link_unusable_samples", variant(clean, **link, net__latency_outliers=900, net__latency_samples=3000), "")
    add("encoder_and_link", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **link), "encoder,network", "video.stream_density=performance,session.bitrate_mbps=250", bitrate=300)
    add("link_then_headset", variant(clean, **link, headset_repeated_typ=0.2), "network,headset*", "session.bitrate_mbps=250,video.stream_density=performance", bitrate=300)
    add("link_and_latency_network_once", variant(clean, net__bitrate_mbps=280.0, net__throughput_mbps=300.0, net__network_ms=22.0), "network,latency", "session.bitrate_mbps=250", bitrate=300)
    # stutter in the heavy parts (2026-12-01): the worst tenth of the 10-second windows above 10 % repeats while the typical one is fine, over 10 windows or more;
    # the game when its own slowest tenth is below its target (the clean record: x2 at 90 Hz, a 45 fps target), else the stream
    add("stutter_stream", variant(clean, windows=20, headset_repeated_p90=0.25, headset_repeated_typ=0.03, rendered_fps_low=44.0), "stutter", "session.bitrate_mbps=240", bitrate=300)
    add("stutter_game", variant(clean, windows=20, headset_repeated_p90=0.25, headset_repeated_typ=0.03, rendered_fps_low=35.0), "stutter", "video.frame_gen_rate=third")
    add("stutter_few_windows_quiet", variant(clean, headset_repeated_p90=0.25, rendered_fps_low=44.0), "")
    add("stutter_typical_high_is_headset", variant(clean, windows=20, headset_repeated_p90=0.3, headset_repeated_typ=0.2, rendered_fps_low=44.0), "headset", "video.stream_density=performance")
    add("stutter_after_link", variant(clean, **link, windows=20, headset_repeated_p90=0.25, headset_repeated_typ=0.03, rendered_fps_low=44.0), "network,stutter*", "session.bitrate_mbps=250,session.bitrate_mbps=240", bitrate=300)
    # the owner's field sessions (Vision Pro, 100 Hz, 2026-11-20..22, private/logs config/games records): the healthy ones must stay silent
    add("field_gow_x3_clean", load("field_gow_x3_clean.json"), "")
    add("field_loneecho2_clean", load("field_loneecho2_clean.json"), "")
    add("field_deadspace_latency", load("field_deadspace_latency.json"), "latency")
    add("field_silas_latency", load("field_silas_latency.json"), "stutter,latency", "session.bitrate_mbps=240", bitrate=300)   # 30.7 % repeats in its worst tenth, the game at 96.8 fps there
    add("field_swgr_game_spikes", load("field_swgr_game_spikes.json"), "game,stutter*,latency", "video.frame_gen=True,video.frame_gen=True")
    add("field_hellraiser_x15_tracking", load("field_hellraiser_x15_tracking.json"), "game,latency,tracking", "", alert="yes")
    add("field_gow_off_slow", load("field_gow_off_slow.json"), "game,latency", "video.frame_gen=True")
    return c


def main():
    cs = cases()
    rid = f"vg_{time.strftime('%H%M%S')}"
    errs = uibuild.build(rid)
    if errs:
        print("uitest.exe does not build:\n" + "\n".join(errs[:10]))
        return 2
    loc = Path(tempfile.mkdtemp(prefix="vg_"))
    (loc / "cases.json").write_text(json.dumps({"cases": [{k: v for k, v in c.items() if not k.startswith("want")} for c in cs]}))
    lib.b_put(loc / "cases.json", f"runs/{rid}/cases.json")
    lib.b_run(f"_tmp\\uitest\\run\\uitest.exe --vr-guard-selftest runs\\{rid}\\cases.json --out runs\\{rid}")
    lib.b_get(f"runs/{rid}/vr_guard.txt", loc / "vr_guard.txt")
    got = {}
    if (loc / "vr_guard.txt").exists():
        for line in (loc / "vr_guard.txt").read_text(errors="replace").splitlines():
            f = line.split("|")
            got[f[0]] = dict(x.split("=", 1) for x in f[1:])
    fails = []
    for c in cs:
        g = got.get(c["name"])
        if g is None:
            fails.append(f"{c['name']}: no line from uitest"); continue
        ok = g.get("ids") == c["want_ids"] and g.get("keys") == c["want_keys"] and g.get("alert") == c["want_alert"]
        print(f"  {'ok  ' if ok else 'FAIL'} {c['name']:28} ids [{g.get('ids')}] keys [{g.get('keys')}] alert {g.get('alert')}")
        if g.get("summary"):
            print(f"       {g['summary'][:200]}")
        if not ok:
            fails.append(f"{c['name']}: ids [{g.get('ids')}] keys [{g.get('keys')}] alert {g.get('alert')}, expected [{c['want_ids']}] [{c['want_keys']}] {c['want_alert']}")
    if "--shots" in sys.argv:   # the report window, rendered by uitest.exe (Ui.ScreenshotWhenShown)
        for name in ("real_3080ti_neural", "field_deadspace_latency", "field_hellraiser_x15_tracking", "network_warning", "network_alert", "smooth_motion_only",
                     "link_alert", "field_silas_latency", "field_swgr_game_spikes"):
            lib.b_run(f"_tmp\\uitest\\run\\uitest.exe --vr-guard-report runs\\{rid}\\cases.json --case {name} --screenshot runs\\{rid}\\report_{name}.png")
            lib.b_get(f"runs/{rid}/report_{name}.png", loc / f"report_{name}.png")
            print(f"  report window {name}: {loc / f'report_{name}.png'}" + ("" if (loc / f"report_{name}.png").exists() else " (missing)"))
    print(f"RESULT: {'PASS' if not fails else 'FAIL'} ({len(cs)} cases)" + "".join("\n  " + f for f in fails))
    return 0 if not fails else 1


if __name__ == "__main__":
    sys.exit(main())
