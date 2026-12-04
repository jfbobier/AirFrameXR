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
import lib, uicheck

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
    slow_encoder = dict(level="off", rendered_fps=89.0, streamed_fps=80.0)   # the game at the rate without frame generation, the stream short of it
    # the encoder is a cause only when the stream does not hold the rate (the lab's clean 100 Hz run: p95 14 ms, the stream at 98.6 %)
    add("encoder_full_stream_quiet", variant(clean, pipeline__nvenc__encode_p95_ms=15.0), "")
    add("encoder_balanced", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "video.stream_density=performance")
    add("encoder_sharp", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "video.stream_density=balanced", density="sharp")
    # a smaller stream as one action the window applies: a Quest or a typed size gets the size the linear rule asks for (plan 9.3 / 10.4: pixels x 0.9 P / p95,
    # so 0.816 per side for a 15 ms p95 at 90 Hz, down to 16: 1920 x 2368 -> 1552 x 1920);
    # a Vision Pro already at Performance gets a lower bitrate (its stream size follows the bitrate); advice only without the session's bitrate
    add("encoder_quest", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "session.stream_eye=1552x1920", kind="quest")
    add("encoder_typed_size", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "session.stream_eye=1552x1920", manual="true")
    add("encoder_performance", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "", density="performance", bitrate=300)   # the bitrate is no lever for the encoder (10.1): advice only at the smallest preset
    add("encoder_performance_bitrate_unknown", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "", density="performance")
    # the network part over its limit: the bitrate is the lever (set in Mbps: a smaller stream or a lower refresh rate sends about as much), lowered so the part
    # would land near 15 ms (25 ms: x0.6, 300 -> 180; 35 ms: x0.43, 300 -> 120); without a known constant bitrate, advice only
    add("network_warning", variant(clean, net__network_ms=25.0, net__packets_lost=120), "latency", "session.bitrate_mbps=180", bitrate=300)
    add("network_alert", variant(clean, net__network_ms=35.0), "latency", "session.bitrate_mbps=120", alert="yes", bitrate=300)
    add("network_warning_bitrate_unknown", variant(clean, net__network_ms=25.0), "latency", "")
    add("network_unusable_samples", variant(clean, net__network_ms=25.0, net__latency_outliers=900, net__latency_samples=3000), "")
    add("headset_decoder", variant(clean, net__decode_ms=12.0), "latency", "session.bitrate_mbps=240", bitrate=300)   # the decode's measured lever is the bitrate (plan 10.3)
    add("headset_decoder_quest_normal", variant(clean, net__decode_ms=14.0), "", kind="quest")   # 12-15 ms is a Quest's usual decode (Virtual Desktop users)
    add("headset_repeats_full_stream", variant(clean, headset_repeated_typ=0.2), "headset", "session.bitrate_mbps=240", bitrate=300)
    add("tracking", variant(clean, skipped=0.2), "tracking", alert="yes")
    # split encoding not in effect on a GPU with the engines (owner 2026-12-04): 3 engines, 3 strips expected, one slice seen; a one-engine GPU or the user's split-off is quiet
    add("split_not_in_effect", variant(clean, pipeline__nvenc__engines=3, pipeline__nvenc__expected_strips=3, pipeline__nvenc__slices_seen=1.0, pipeline__nvenc__split_mode=3), "split")
    add("split_in_effect_quiet", variant(clean, pipeline__nvenc__engines=3, pipeline__nvenc__expected_strips=3, pipeline__nvenc__slices_seen=3.0, pipeline__nvenc__split_mode=3), "")
    add("split_one_engine_quiet", variant(clean, pipeline__nvenc__engines=1, pipeline__nvenc__expected_strips=1, pipeline__nvenc__slices_seen=1.0, pipeline__nvenc__split_mode=3), "")
    add("split_off_by_choice_quiet", variant(clean, pipeline__nvenc__engines=3, pipeline__nvenc__expected_strips=1, pipeline__nvenc__slices_seen=1.0, pipeline__nvenc__split_mode=15), "")
    # the frames tracking took away are not frame generation's or the encoder's: the lab's e2e_vrg_tracking record (x2, 12.6 % skipped, the stream at 78.5 of 90)
    add("tracking_explains_the_stream", variant(clean, skipped=0.126, streamed_fps=78.5, pipeline__nvenc__encode_p95_ms=14.2), "tracking", alert="yes")
    add("encoder_then_network", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder, net__network_ms=25.0), "encoder,latency", "video.stream_density=performance")
    # latency (2026-12-01, owner: alert above 75 ms, its parts encode / network / decode with their own limits): spikes alone, a high total with the
    # streamer's parts normal, the encode part over 10 ms as the display wait (a note) or as a slow encoder (a lighter stream)
    add("latency_spikes", variant(clean, net__latency_ms=60.0, net__latency_p95_ms=90.0), "latency", "session.bitrate_mbps=240", bitrate=300)
    add("latency_spikes_alert", variant(clean, net__latency_ms=60.0, net__latency_p95_ms=130.0), "latency", "", alert="yes")
    add("latency_high", variant(clean, net__latency_ms=95.0, net__latency_p95_ms=98.0), "latency~")   # the total alone: no lever, a line of the log only (10.3)
    add("latency_74ms_quiet", variant(clean, net__latency_ms=74.0, net__latency_p95_ms=80.0), "")
    add("latency_77ms_quiet", variant(clean, net__latency_ms=77.0, net__latency_p95_ms=85.0), "")   # owner 2026-12-01 (Mortal Shell 2): 85 is the limit
    # Mortal Shell 2 (owner, 2026-12-01): 100 Hz, no frame generation, game 95.7 fps, slowest tenth 92.1, 13.6 % repeats worst: the game, no Wi-Fi advice
    add("stutter_game_explains_repeats", variant(clean, level="off", windows=20, headset_repeated_p90=0.136, headset_repeated_typ=0.025, rendered_fps_low=92.1, rendered_fps=95.7, streamed_fps=95.4, display_hz=100), "stutter", "video.frame_gen=True")
    add("network_15ms_steady_quiet", variant(clean, net__network_ms=15.0), "")   # a high bitrate on a healthy link: no alert below 20 ms without spikes
    # an encode part that is mostly the wait for the display slot is not a finding of its own (no setting changes it; the lab's clean runs read 23 ms with NVENC
    # at 7.8), only a line of the report when something else is over
    add("encode_part_wait_quiet", variant(clean, net__encode_ms=13.0, pipeline__nvenc__encode_p50_ms=3.0), "")
    add("encode_part_wait_total_over", variant(clean, net__encode_ms=13.0, pipeline__nvenc__encode_p50_ms=3.0, net__latency_ms=90.0, net__latency_p95_ms=94.0), "latency~")
    # the encode part is the encoder's own finding only when NVENC's median is above 10 ms (12 ms with NVENC at 9: the rest is the wait, quiet)
    add("encode_part_slow_encoder", variant(clean, net__encode_ms=12.5, pipeline__nvenc__encode_p50_ms=11.0), "latency", "video.stream_density=performance")
    add("encode_part_mostly_encoder_quiet", variant(clean, net__encode_ms=12.0, pipeline__nvenc__encode_p50_ms=9.0), "")
    # stutter in the heavy parts (2026-12-01): the worst tenth of the 10-second windows above 10 % repeats while the typical one is fine, over 10 windows or more;
    # the game when its own slowest tenth is below its target (the clean record: x2 at 90 Hz, a 45 fps target), else the stream
    add("stutter_stream", variant(clean, windows=20, headset_repeated_p90=0.25, headset_repeated_typ=0.03, rendered_fps_low=44.0), "stutter", "session.bitrate_mbps=240", bitrate=300)
    add("stutter_game", variant(clean, windows=20, headset_repeated_p90=0.25, headset_repeated_typ=0.03, rendered_fps_low=35.0), "stutter", "video.frame_gen_rate=third")
    add("stutter_few_windows_quiet", variant(clean, headset_repeated_p90=0.25, rendered_fps_low=44.0), "")
    add("stutter_typical_high_is_headset", variant(clean, windows=20, headset_repeated_p90=0.3, headset_repeated_typ=0.2, rendered_fps_low=44.0), "headset", "")
    add("stutter_after_encoder", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder, windows=20, headset_repeated_p90=0.25, headset_repeated_typ=0.03, rendered_fps_low=89.0), "encoder,stutter*", "video.stream_density=performance,session.bitrate_mbps=240", bitrate=300)
    # the owner's field sessions (Vision Pro, 100 Hz, 2026-11-20..22, private/logs config/games records): the healthy ones must stay silent
    add("field_gow_x3_clean", load("field_gow_x3_clean.json"), "")
    add("field_loneecho2_clean", load("field_loneecho2_clean.json"), "")
    add("field_deadspace_latency", load("field_deadspace_latency.json"), "latency~")   # the total alone (107 ms, every part inside its limit): the log only
    add("field_silas_latency", load("field_silas_latency.json"), "stutter", "session.bitrate_mbps=240", bitrate=300)   # 85 ms total is at the limit now; 30.7 % repeats in its worst tenth, the game at 96.8 fps there
    add("field_swgr_game_spikes", load("field_swgr_game_spikes.json"), "stutter,latency", "video.frame_gen=True")   # above 70 fps without generation: no game finding (10.0)
    add("field_hellraiser_x15_tracking", load("field_hellraiser_x15_tracking.json"), "game,latency,tracking", "", alert="yes")
    add("field_gow_off_slow", load("field_gow_off_slow.json"), "game,latency~", "video.frame_gen=True")
    # the amendment of 2026-12-03 (plan section 10). A game without frame generation is a finding only below 70 fps on the average (0.9 x the rate where that is lower)
    add("game_nogen_80_of_100_quiet", variant(clean, level="off", rendered_fps=80.0, streamed_fps=80.0, display_hz=100), "")
    add("game_nogen_65_of_100", variant(clean, level="off", rendered_fps=65.0, streamed_fps=65.0, display_hz=100), "game", "video.frame_gen=True")
    add("game_nogen_66_of_72_quiet", variant(clean, level="off", rendered_fps=66.0, streamed_fps=66.0, display_hz=72), "", kind="quest")
    add("game_hags_off", variant(clean, level="off", rendered_fps=60.0, streamed_fps=60.0), "game", "video.frame_gen=True", hags=0)
    # x3 already and the game below a third: on a Quest the next lower offered rate (never on a Vision Pro)
    add("game_x3_quest_lower_rate", variant(clean, level="third", rendered_fps=25.0, streamed_fps=75.0), "game", "session.refresh_hz=80", kind="quest", rates="72,80,90,120")
    add("game_x3_vision_no_rate", variant(clean, level="third", rendered_fps=25.0, streamed_fps=75.0), "game", "")
    # the encoder's actions in order: the foveated profile when the whole frame is encoded; a typed size above the headset's own back to it first
    add("encoder_full_frame_to_foveated", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "video.encode_profile=foveated", profile="qp-map")
    add("encoder_above_headset_size", variant(clean, pipeline__nvenc__encode_p95_ms=15.0, **slow_encoder), "encoder", "session.stream_eye=1600x2000", manual="true", headset_eye="1600x2000")
    # the frame ledger (records since 2.0): pictures lost at the encoder's mailbox make the encoder the cause, frame generation its consequence (9.1)
    lost = dict(streamed_fps=70.0, pipeline__nvenc__encode_p95_ms=15.0)
    add("ledger_encoder_loses", variant(clean, **lost, pipeline__ledger__boundaries=54000, pipeline__ledger__encoder_overruns=13500), "encoder,framegen*", "video.stream_density=performance,video.frame_gen_synthesis=edge", alert="yes")
    add("ledger_no_loss_framegen_first", variant(clean, **lost, pipeline__ledger__boundaries=54000, pipeline__ledger__encoder_overruns=300), "framegen,encoder*", "video.frame_gen_synthesis=edge,video.stream_density=performance", alert="yes")
    # category 9: the repeat pattern seen with the compatibility mode off
    add("compat_repeat_pattern", clean, "compat", "video.drop_duplicate_frames=True", repeat="true")
    return c


def main():
    cs = cases()
    rid = uicheck.build(f"vg_{time.strftime('%H%M%S')}")
    loc = Path(tempfile.mkdtemp(prefix="vg_"))
    cases_file = uicheck.put_json(rid, "cases.json", {"cases": [{k: v for k, v in c.items() if not k.startswith("want")} for c in cs]})
    lines = uicheck.run(rid, f"--vr-guard-selftest {cases_file} --out runs\\{rid}", "vr_guard.txt") or []
    got = {}
    for line in lines:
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
                     "encoder_quest", "field_silas_latency", "field_swgr_game_spikes"):
            lib.b_run(f"_tmp\\uitest\\run\\uitest.exe --vr-guard-report runs\\{rid}\\cases.json --case {name} --screenshot runs\\{rid}\\report_{name}.png")
            lib.b_get(f"runs/{rid}/report_{name}.png", loc / f"report_{name}.png")
            print(f"  report window {name}: {loc / f'report_{name}.png'}" + ("" if (loc / f"report_{name}.png").exists() else " (missing)"))
    print(f"RESULT: {'PASS' if not fails else 'FAIL'} ({len(cs)} cases)" + "".join("\n  " + f for f in fails))
    return 0 if not fails else 1


if __name__ == "__main__":
    sys.exit(main())
