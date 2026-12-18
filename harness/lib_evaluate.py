"""evaluate(scenario, analysis): the scenario's `checks` block against the analysis, as a list of {name, ok, value, expected} (the PASS / FAIL lines of
harness/run.py). Part of harness/lib.py."""
import math, re
from lib_builder import (ROOT, Blocked, sh)
from lib_artifacts import (jload)


def known_checks():
    """The names a scenario may put under `checks`: every one this module or the analyser reads (found in their own source, so a new check is
    known as soon as it is read). 2.0.4: a name outside this set fails the scenario; until then a misspelled check ("max_encdoe_ms_p95") was
    never evaluated and the scenario passed without it. harness_selftest.py checks every scenario file against it."""
    from pathlib import Path
    here = Path(__file__).resolve().parent
    ev = (here / "lib_evaluate.py").read_text(encoding="utf-8")
    an = (here / "lib_analyse.py").read_text(encoding="utf-8")
    q = r"""["']([A-Za-z0-9_]+)["']"""
    names = set(re.findall(r"\bck\[\s*" + q + r"\s*\]", ev)) | set(re.findall(r"\bck\.get\(\s*" + q, ev)) | set(re.findall(q + r"\s+in\s+ck\b", ev))
    for src in (ev, an):
        names |= set(re.findall(r"""checks["']\]\[""" + q + r"\]", src)) | set(re.findall(r"""checks["']\]\.get\(""" + q, src))
        names |= set(re.findall(r"""checks["'],\s*\{\}\)\.get\(""" + q, src)) | set(re.findall(q + r"""\s+in\s+sc\.get\(["']checks""", src))
    return names


def known_nested_checks():
    """2.0.5 (audit 2026-12-17 H1): the names a scenario may put inside a check that is a block ({"pipeline": {"max_encoder_overruns": 0}}): per block, every key
    this module or the analyser reads from it, found in their own source as known_checks() finds the first level. A block is read through an alias
    (`x = ck["pipeline"]`, `x, y = ck["display"], a.get("display")`, `x = dict(ck["fg"])`, `x = sc["checks"]["qpmap"]`; the alias holds until it is assigned
    again) or directly (`ck["layers"].get("min_frames")`); its keys are x["k"], x.get("k"), "k" in x, x.pop("k"). A block read in a loop (`for k in x`,
    `x.items()`, `x.keys()`) or with a key held in a variable (`x[key]`, `key in x`, `x.get(key)`) is left out: any key goes there. Until 2.0.5 only the first
    level was checked, and `pipeline.max_encoder_overuns` (misspelled) passed without being evaluated."""
    from pathlib import Path
    here = Path(__file__).resolve().parent
    q = r"""["']([A-Za-z0-9_]+)["']"""
    block_expr = re.compile(r"""^\(?\s*(?:dict\(\s*)?(?:ck|sc\[["']checks["']\])\[""" + q + r"""\]\s*\)?\s*$""")
    direct = [re.compile(r"""(?:\bck|sc\[["']checks["']\]|\.get\(["']checks["'],\s*\{\}\))(?:\[""" + q + r"""\]|\.get\(""" + q + r"""\))(?:\[""" + q + r"""\]|\.get\(""" + q + r""")""")]
    names, generic = {}, set()

    def split_top(s):
        parts, depth, cur = [], 0, ""
        for ch in s:
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                depth -= 1
            if ch == "," and depth == 0:
                parts.append(cur)
                cur = ""
            else:
                cur += ch
        parts.append(cur)
        return [x.strip() for x in parts]

    for f in ("lib_evaluate.py", "lib_analyse.py"):
        alias = {}
        for code in (s for line in (here / f).read_text(encoding="utf-8").splitlines() for s in line.split("#", 1)[0].split(";")):
            m = re.match(r"^\s*([A-Za-z_][A-Za-z0-9_]*(?:\s*,\s*[A-Za-z_][A-Za-z0-9_]*)*)\s*=(?!=)\s*(.+)$", code)
            if m:
                lhs = [x.strip() for x in m.group(1).split(",")]
                rhs = split_top(m.group(2)) if len(lhs) > 1 else [m.group(2).strip()]
                for i, v in enumerate(lhs):
                    b = block_expr.match(rhs[i]) if i < len(rhs) else None
                    if b:
                        alias[v] = b.group(1)
                        names.setdefault(b.group(1), set())
                    else:
                        alias.pop(v, None)
            for x in direct:
                for g in x.findall(code):
                    blk, key = (g[0] or g[1]), (g[2] or g[3])
                    names.setdefault(blk, set()).add(key)
            for v, blk in alias.items():
                e = re.escape(v)
                for k in re.findall(r"\b" + e + r"\[" + q + r"\]", code) + re.findall(r"\b" + e + r"\.(?:get|pop)\(" + q, code) + re.findall(q + r"\s+(?:not\s+)?in\s+" + e + r"\b", code):
                    names[blk].add(k)
                if (re.search(r"\bfor\s+[^:]*\bin\s+" + e + r"\b(?!\s*\[)", code) or re.search(r"\b" + e + r"\.(?:items|keys|values)\(", code)
                        or re.search(r"\b" + e + r"(?:\[|\.(?:get|pop)\()\s*[A-Za-z_]", code) or re.search(r"\b[A-Za-z_][A-Za-z0-9_]*\s+(?:not\s+)?in\s+" + e + r"\b", code)):
                    generic.add(blk)
    return {b: k for b, k in names.items() if b not in generic}


_KNOWN_CHECKS = None
_KNOWN_NESTED = None


def evaluate(sc, a):
    """Returns list of checks: {name, ok, value, expected}."""
    out = []

    def chk(name, ok, value, expected):
        out.append({"name": name, "ok": bool(ok), "value": value, "expected": expected})

    ck = sc.get("checks", {})
    h, c = a.get("host"), a.get("client")
    global _KNOWN_CHECKS, _KNOWN_NESTED
    if _KNOWN_CHECKS is None:
        _KNOWN_CHECKS = known_checks()
        _KNOWN_NESTED = known_nested_checks()
    unknown = sorted(k for k in ck if k not in _KNOWN_CHECKS)
    unknown += sorted(f"{b}.{k}" for b, v in ck.items() if isinstance(v, dict) and b in _KNOWN_NESTED for k in v if k not in _KNOWN_NESTED[b])   # 2.0.5: inside a block too
    if unknown:   # (a line only when there is something to say: the reports of the scenarios in order are unchanged)
        chk("checks_known", False, unknown, "every name under `checks` is one the harness evaluates (a misspelled or retired check was skipped in silence until 2.0.4, inside a block until 2.0.5)")
    # 2.0.4: a check the scenario asks for gets a verdict. The host's report is expected unless the scenario has no host of its own (a daemon
    # host writes none): with it expected, a figure missing from it fails the check that needs it instead of dropping the check.
    host_expected = sc.get("host") is not None and not (sc.get("host") or {}).get("daemon")

    def missing(name, what):
        chk(name, False, None, f"evidence missing: {what} (2.0.4: a requested check without its measurement fails; it was skipped)")
    exp = sc.get("expect", {})
    if "client_connected" in exp:
        # evidence either way: the client's report with its "connected" field. A missing report or field is no proof of "never connected" (until 2.0.1 the
        # negative control passed on an empty results folder, code review 2026-12-09)
        got = c.get("connected") if isinstance(c, dict) else None
        chk("client_connected", got is exp["client_connected"], got, exp["client_connected"])
    if exp.get("client_connected", True) is False:
        return out
    chk("client_report_present", c is not None, c is not None, True)
    if c is None:
        return out
    if sc.get("reconnect"):
        c2 = a.get("client2") or {}
        need = sc["reconnect"].get("min_frames", 100)
        chk("reconnect_second_session_streams", bool(c2.get("connected")) and c2.get("frames", 0) >= need,
            {"connected": c2.get("connected"), "frames": c2.get("frames")}, f"the daemon host serves a second client session: connected and >= {need} frames")
        chk("reconnect_first_session_streamed", c.get("frames", 0) >= need, c.get("frames"), f">= {need} frames before the disconnect")
    if sc.get("host") is not None and not (sc.get("host") or {}).get("daemon"):
        chk("host_report_present", h is not None, h is not None, True)
        if (sc.get("host") or {}).get("shim") and a.get("shim_standalone"):
            chk("shim_reached_host", False, "the shim ran standalone", "the app's shim connects to this host (a different IPC version: build the host and the shim together)")
        if h:
            chk("host_connected", h.get("connected"), h.get("connected"), True)
            if "host_min_frames" in ck:
                chk("host_frames_sent", h["frames_sent"] >= ck["host_min_frames"], h["frames_sent"], f">={ck['host_min_frames']}")
            if "host_max_stream_refusals" in ck:   # 2.0.3: the stream is built once per streamer session; a headset that negotiates another gets none
                chk("host_stream_refusals", h.get("stream_refusals", 0) <= ck["host_max_stream_refusals"], h.get("stream_refusals"), f"<={ck['host_max_stream_refusals']}")
    if "stream_built" in ck:   # what the host built its encoder with, at its start (its stream_built event)
        b = a.get("stream_built") or {}
        for k, v in ck["stream_built"].items():
            chk(f"stream_built.{k}", b.get(k) == v, b.get(k), v)
    if "nvenc_config" in ck:   # 2.0.3: values in the encoder's own report (the host report's nvenc_config), by dotted path, e.g. "nvenc.caps.unidir_b_on"
        cfg = (h or {}).get("nvenc_config") or {}
        for path, want in ck["nvenc_config"].items():
            v = cfg
            for p in path.split("."):
                v = v.get(p) if isinstance(v, dict) else None
            chk(f"nvenc_config.{path}", v == want, v, want)
    chk("client_streaming", c.get("connected"), c.get("connected"), True)
    if "client_min_frames" in ck:
        chk("client_frames", c["frames"] >= ck["client_min_frames"], c["frames"], f">={ck['client_min_frames']}")
    if "client_max_frames" in ck:   # a refused headset (2.0.3: the stream is built once per streamer start) gets no video
        if c.get("frames") is None:   # "no frame" is a count of 0 in the client's report, not a report without the count
            missing("client_frames_at_most", "the client report has no frame count")
        else:
            chk("client_frames_at_most", c["frames"] <= ck["client_max_frames"], c.get("frames"), f"<={ck['client_max_frames']}")
    if ck.get("timestamps_monotonic", True):
        mono = c.get("timestamps_monotonic_tracked", c.get("timestamps_monotonic"))
        back = c.get("backward_steps_tracked")   # analyses before 2026-12-05 have only the yes / no
        allowed = ck.get("max_backward_steps", 1)   # one frame out of place is no fault (owner 2026-12-05)
        chk("timestamps_monotonic", mono if back is None else back <= allowed,
            {"all": c.get("timestamps_monotonic"), "from_first_tracked_frame": mono, "backward_steps": back, "frames_before_tracking": c.get("frames_before_tracking")},
            f"non-decreasing from the first frame that carries a pose the client sent, at most {allowed} step back (one frame out of place); frames stamped before the first tracking sample use the host's clock")
    dups = c.get("duplicate_timestamps_tracked", c.get("duplicate_timestamps", 0))   # from the first frame that carries a client pose (see analyse)
    chk("duplicate_timestamps", dups <= ck.get("max_duplicate_timestamps", 0), {"tracked": dups, "all": c.get("duplicate_timestamps"), "frames_before_tracking": c.get("frames_before_tracking")},
        f"<={ck.get('max_duplicate_timestamps', 0)} among the frames from the first tracked one")
    if "min_delivery_ratio" in ck and h and h.get("frames_sent") and c.get("frames") is not None:
        r = c["frames"] / h["frames_sent"]
        chk("delivery_ratio", r >= ck["min_delivery_ratio"], round(r, 3), f">={ck['min_delivery_ratio']} (client frames / host frames sent; UDP loss)")
    elif "min_delivery_ratio" in ck and host_expected:
        missing("delivery_ratio", "the host's count of frames sent (absent or 0) or the client's frame count")
    if "min_pose_match_ratio" in ck and c["frames"]:
        r = c["frames_with_matching_sent_pose"] / c["frames"]
        chk("pose_match_ratio", r >= ck["min_pose_match_ratio"], round(r, 4), f">={ck['min_pose_match_ratio']}")
    if "max_latency_p95_ms" in ck:
        v = c["arrival_minus_timestamp_ms"]["p95"]
        chk("arrival_minus_timestamp_p95_ms", v <= ck["max_latency_p95_ms"], round(v, 2), f"<={ck['max_latency_p95_ms']}")
    if "fps" in ck:
        lo, hi = ck["fps"]
        chk("fps_measured", lo <= c["fps_measured"] <= hi, round(c["fps_measured"], 2), f"[{lo},{hi}]")
    if "negotiated" in ck:
        for k, v in ck["negotiated"].items():
            got = (c.get("negotiated_config") or {}).get(k)
            chk(f"negotiated.{k}", got == v, got, v)
    if "codec" in ck:
        chk("codec", c.get("codec") == ck["codec"], c.get("codec"), ck["codec"])
    p = a.get("props")
    if "stream" in ck:
        chk("stream_probe_ok", p is not None, p is not None, True)
        for k, v in ck["stream"].items():
            chk(f"stream.{k}", p is not None and str(p.get(k)) == str(v), p.get(k) if p else None, v)
    if ck.get("decode"):
        d = a.get("decode", {})
        chk("decode_no_errors", d.get("frames", 0) > 0 and not d.get("stderr"), f"{d.get('frames')} frames via {d.get('mode')} {d.get('stderr', '')[:80]}", ">0 frames, no errors")
        if c and d.get("frames"):
            chk("decoded_frames_match_received", abs(d["frames"] - c["frames"]) <= ck.get("decode_frame_slack", 0), d["frames"], f"{c['frames']}±{ck.get('decode_frame_slack', 0)}")
    if ck.get("game_gpu"):   # 2.0.3: VDXR's measure of the game's GPU time reaches the host
        g = a.get("game_gpu") or {}
        chk("game_gpu_time_reaches_host", (g.get("windows") or 0) >= ck["game_gpu"].get("min_windows", 3) and 0 < (g.get("median_ms") or 0) < 100, g,
            "the host's statistics windows carry the game's GPU time (VDXR's timer queries via the shim), a plausible value")
    if ck.get("dpad") is not None:   # 2.0.3 (docs/PLAN_CONTROLLER_DPAD.md): the d-pad, View and bumpers at every hop
        dk, da = ck["dpad"], a.get("dpad") or {}
        chk("dpad.host_controller_model", da.get("host_model") == dk["model"], da.get("host_model"), f"the host's controller table gives model {dk['model']} for this client")
        chk("dpad.shim_answered_vdxr", dk["model"] in (da.get("shim_models") or []), da.get("shim_models"), f"VDXR asked HmdModel and the shim answered {dk['model']}")
        chk("dpad.bits_reach_the_shim", da.get("shim_bits_seen") is True, da.get("shim_bits_seen"), "the d-pad / View / bumper bits arrive in the shim (for any client)")
        if "profile" in dk:
            last = (da.get("profiles") or [None])[-1]
            chk("dpad.interaction_profile", last == dk["profile"], da.get("profiles"), f"VDXR gives the game {dk['profile']}")
        seen = da.get("seen") or {}
        if "min_frames_each" in dk:
            chk("dpad.game_reads_each_input", len(seen) == 7 and all(v >= dk["min_frames_each"] for v in seen.values()), seen,
                f"the game reads each of the seven inputs pressed in >= {dk['min_frames_each']} frames")
        if "max_frames_each" in dk:
            chk("dpad.touch_game_reads_none", all(v <= dk["max_frames_each"] for v in seen.values()), seen,
                "a Touch profile has no d-pad: the Frame bindings stay unpressed")
    if "slots_returned" in ck:   # 2.0.4: a host that stops gives its ring slots back to a game that goes on
        sr = a.get("slots_returned")
        if not sr or not sr["masks_with_the_host_gone"]:
            missing("slots_returned_at_host_stop", "no line of the shim written with the host gone (the app must outlive the host by 900 frames: ovrshim.log)")
        else:
            gone = sr["masks_with_the_host_gone"]
            chk("slots_returned_at_host_stop", all(m == 0 for m in gone), {"masks_with_the_host_gone": [hex(m) for m in gone], "all": [hex(m) for m in sr["masks"]]},
                "slotBusyMask is 0 once the host has gone: no slot of the game's ring is left held (until 2.0.4 the slots the host had in hand at its exit stayed marked)")
    if "input_released" in ck:   # 2.0.4: the controllers' inputs are released in the game when the headset disconnects
        ir, want = a.get("input_released"), ck["input_released"]
        if not ir:
            missing("input_released_on_disconnect", "the app's input log (app_input.csv)")
        else:
            gone = (a.get("host_event_counts") or {}).get("client_disconnected", 0)
            chk("input_was_live", ir["active_frames"] >= want.get("min_active_frames", 100), ir["active_frames"], f">= {want.get('min_active_frames', 100)} app frames with a controller input away from rest (the scripted controllers reached the app)")
            chk("headset_left_before_the_app_ended", gone >= 1, gone, "the host's client_disconnected event")
            chk("input_released_on_disconnect", ir["tail_frames"] >= want.get("tail_frames", 90) and ir["tail_frames_with_input"] == 0,
                {"tail_frames": ir["tail_frames"], "with_input": ir["tail_frames_with_input"], "last": ir["last"]},
                f"the app's last {want.get('tail_frames', 90)} frames read trigger, squeeze, buttons and stick at rest (until 2.0.4 what was held when the link went stayed held)")
    if "controllers" in a:
        c3 = a["controllers"]
        tolf = ck["controllers"]
        for name in ("trigger_r", "squeeze_l", "a_r", "x_l", "stick_lx", "stick_ly"):
            chk(f"input.{name}", c3[name]["n"] > 50 and c3[name]["frac_ok"] >= tolf["min_frac_ok"], {"frames": c3[name]["n"], "frac_ok": round(c3[name]["frac_ok"], 3)}, f"app value equals a value the client sent (+-100 ms) in >= {tolf['min_frac_ok']} of frames")
        for name in ("rx", "ry", "rz", "lx", "ly", "lz"):
            chk(f"controller_pose.{name}", c3[name]["n"] > 50 and c3[name]["resid_p95"] is not None and c3[name]["resid_p95"] <= tolf["max_pose_resid_m"],
                {"offset_m": round(c3[name]["offset"], 4), "turn_deg": c3[name].get("turn_deg"), "resid_p95_m": c3[name]["resid_p95"]}, f"p95 residual (constant grip offset and the recentre's constant yaw removed) <= {tolf['max_pose_resid_m']} m")
        chk("controller_pose.valid", c3["pose_valid_frac"] >= 0.95, round(c3["pose_valid_frac"], 3), ">=0.95 of frames have both hand poses valid")
        hap = (c or {}).get("haptics", {})
        chk("haptics_received_by_client", hap.get("count", 0) >= tolf["min_haptic_events"] and len(hap.get("devices", [])) >= 2 and hap.get("max_amplitude", 0) >= tolf["min_haptic_amplitude"],
            {"events": hap.get("count"), "devices": hap.get("devices"), "max_amp": hap.get("max_amplitude"), "app_requested": c3["app_haptics_sent"]},
            f">= {tolf['min_haptic_events']} events on both hands, max amplitude >= {tolf['min_haptic_amplitude']}")
    if ck.get("foveation") is not None and "fov" in a:
        f = a["fov"]
        pr = a.get("props") or {}
        chk("encoded_size_matches_alvr_layout", f["enabled"] == ck["foveation"] and str(pr.get("width")) == str(f["expected_w"]) and str(pr.get("height")) == str(f["expected_h"]),
            {"foveation_enabled": f["enabled"], "decoded": f"{pr.get('width')}x{pr.get('height')}", "expected": f"{f['expected_w']}x{f['expected_h']}"},
            "stream size == 2 x optimized eye width x optimized eye height computed from the session (independent port of ALVR's FFR math)")
    if "layers" in a:
        L_ = a["layers"]
        if "error" in L_:
            chk("layers_analysis", False, L_["error"], "layer oracle ran")
        else:
            need = ck["layers"].get("min_frames", 20)
            for name, r in sorted(L_["points"].items(), key=lambda kv: (kv[1]["phase"], kv[0])):
                frac = r["ok"] / r["n"] if r["n"] else 0.0
                chk(f"layer.p{r['phase']}.{name}", r["n"] >= need and frac >= ck["layers"].get("min_ok_frac", 0.9),
                    {"frames": r["n"], "ok_frac": round(frac, 2), "samples": r["samples"][:2]}, f"expected {r['expected']} at the projected point in >= {ck['layers'].get('min_ok_frac', 0.9)} of {need}+ frames")
    if "eye_colors" in a:
        E_ = a["eye_colors"]; ek = ck["eye_colors"]
        frac = E_["ok"] / E_["frames"] if E_["frames"] else 0.0
        chk("eye_colors_each_eye_its_own", E_["frames"] >= ek.get("min_frames", 100) and frac >= ek.get("min_ok_frac", 0.95),
            {"frames": E_["frames"], "ok_frac": round(frac, 3), "left": E_["left_median_rgb"], "right": E_["right_median_rgb"]},
            f"the right eye's background bluer than the left's by >= {ek.get('min_blue_diff', 15)} (same red and green) in >= {ek.get('min_ok_frac', 0.95)} "
            "of the frames: each eye shows its own image (not black, not swapped, not the other eye's)")
    if "vdxr_trace" in a:
        V_ = a["vdxr_trace"]; vk = ck["vdxr_trace"]
        chk("vdxr_trace_present", V_ is not None and V_["frames"] >= vk.get("min_frames", 100), V_ and {"frames": V_["frames"]},
            "the shim logged the fork's per-frame facts (app frames (VDXR) line) for enough frames")
        if V_ is not None:
            for key in ("copied_per_frame", "unchanged_per_frame", "released_per_frame", "slices_per_frame", "resubmit_frac"):
                if key in vk:   # [lo, hi]
                    lo, hi = vk[key]
                    chk(f"vdxr_trace.{key}", lo <= V_[key] <= hi, V_[key], f"{lo} <= {key} <= {hi}")
    if "mirror" in a:
        M_ = a["mirror"]; mk = ck["mirror"]
        frac = M_["ok"] / M_["frames"] if M_["frames"] else 0.0
        chk("mirror_picture", M_["frames"] >= mk.get("min_frames", 20) and frac >= mk.get("min_ok_frac", 0.9), {"frames": M_["frames"], "ok_frac": round(frac, 2), "samples": M_["samples"]},
            "00FF00 in the corners of both eyes and the desktop (not green) straight ahead, in >= 90 % of the decoded frames")
        if mk.get("clicks"):
            C_ = M_.get("clicks") or {}
            if "error" in C_:
                chk("mirror_clicks", False, C_["error"], "the click log and the scripted controller are there")
            else:
                for kind, minimum in (("left_down", 2), ("left_up", 2), ("double_click", 2), ("recentre", 2)):
                    c = C_.get(kind, {"expected": 0, "matched": 0, "latency_ms": []})
                    lat = c["latency_ms"]; p95 = lat[int(0.95 * (len(lat) - 1))] if lat else None
                    chk(f"mirror_click.{kind}", c["expected"] >= minimum and c["matched"] == c["expected"] and p95 is not None and p95 <= mk.get("max_latency_ms", 150),
                        {"expected": c["expected"], "matched": c["matched"], "observed": c.get("observed"), "latency_ms_p95": p95, "latency_ms_median": lat[len(lat) // 2] if lat else None},
                        f"every scripted edge the app should see arrives, at least {minimum} of them, within {mk.get('max_latency_ms', 150)} ms of being sent (client -> host -> shim -> app)")
        if mk.get("perf"):
            P_ = M_.get("perf") or []
            fps = sorted(p[0] for p in P_[:3]); draw = max((p[2] for p in P_[:3]), default=99)
            chk("mirror_app_rate", len(P_) >= 2 and fps[len(fps) // 2] >= mk["perf"].get("min_fps", 80) and draw < mk["perf"].get("max_picture_ms", 4.0),
                {"windows": P_[:3]}, f"while streaming the app renders at >= {mk['perf'].get('min_fps', 80)} fps and its picture work (capture + draw) stays under {mk['perf'].get('max_picture_ms', 4.0)} ms")
        if mk.get("perf") and mk["perf"].get("max_slowest_ms"):
            # the field's mirror log (stillhappens2): 37-39 ms frames in 3 of 12 five-second windows (around clicks, double clicks and a hand switch) while the rest stay under 1 ms
            P_ = M_.get("perf") or []
            worst = max((p[1] for p in P_), default=None)
            chk("mirror_no_stalls", worst is not None and worst <= mk["perf"]["max_slowest_ms"], {"slowest_ms_per_window": [p[1] for p in P_]},
                f"no frame of the app's loop (poll, input, picture, submit) takes more than {mk['perf']['max_slowest_ms']} ms in any 5 s window")
        if mk.get("left_hand"):
            chk("mirror_left_hand", M_.get("left_takes_beam") and M_.get("aim_left"), {"takes_beam_logged": M_.get("left_takes_beam"), "aim_from_left": M_.get("aim_left")},
                "the left trigger's press handed the beam to the left controller (logged once, the right one never took it back) and the aim was then the left hand's")
        if mk.get("beam"):
            bf = M_["beam_ok"] / M_["beam_frames"] if M_.get("beam_frames") else 0.0
            chk("mirror_beam", M_.get("beam_frames", 0) >= mk.get("min_frames", 20) and bf >= mk.get("min_ok_frac", 0.9), {"frames": M_.get("beam_frames"), "ok_frac": round(bf, 2), "median_pixels": M_.get("beam_pixels_median")},
                "the controller's orange beam is in the left eye (>= 6 beam-coloured pixels at 160x144) in >= 90 % of the frames")
            chk("mirror_controller_seen", M_.get("tracked_logged") and M_.get("pointer_logged"), {"tracked": M_.get("tracked_logged"), "pointer_on_screen": M_.get("pointer_logged")}, "the app tracked the controller through OpenXR and its ray met the screen")
        chk("mirror_is_a_game_to_the_engine", M_["recorded_as_game"], M_["recorded_as_game"], "the engine saw mirrordesktop.exe as an app like any game (game_started in its events): nothing special in the engine")
    if "handover_chain" in a:
        C_ = a["handover_chain"]; ck_ = ck["handover_chain"]
        mx = ck_.get("max_leave_s", 2.0)
        if ck_.get("via_scan"):   # the shim's event is ignored (--ignore-signal): the mirror must notice the other app from its loaded runtime alone
            chk("chain_mirrors_leave_by_scan", bool(C_["mirrors"]) and all(m["signal_seen"] and m["via_scan"] for m in C_["mirrors"]), C_["mirrors"], "every mirror left because the next app had the runtime loaded (no event involved)")
        else:
            chk("chain_mirrors_seen_signal", bool(C_["mirrors"]) and all(m["signal_seen"] and m["shim_told_mirror"] and not m["shim_access_denied"] for m in C_["mirrors"]), C_["mirrors"], "every mirror instance (the first, and the ones started between games) saw the next app's signal")
        if ck_.get("min_wait_s"):   # a mirror started while an app runs stays out of the headset until that app is gone
            wt = [w for w in C_.get("waits", []) if w["waited_s"] is not None]
            chk("chain_mirror_waits_for_app", bool(wt) and all(w["waited_s"] >= ck_["min_wait_s"] for w in wt), C_.get("waits"), f"a mirror started over a running app waited at least {ck_['min_wait_s']} s for it to leave before taking the headset")
        chk("chain_mirrors_leave", bool(C_["mirrors"]) and all(m["leave_s"] is not None and m["leave_s"] <= mx and not m["forced_out"] and m["rc"] == "0" for m in C_["mirrors"]), [(m["app"], m["leave_s"], m["forced_out"], m["rc"]) for m in C_["mirrors"]], f"every mirror ends by itself within {mx} s of the signal, without the fallback")
        chk("chain_engine_switches", C_["engine_switched_every_time"] and C_["mirror_runs_ended"] >= len(C_["mirrors"]), C_["events"], "the engine ends each mirror's run before it records the next app (the second game is not counted as the mirror)")
        chk("chain_last_app_ran", C_["last_app_ran"], C_["last_app_rc"], "the last app ran to its end with the headset to itself")
    if "handover" in a:
        H_ = a["handover"]; hk = ck["handover"]
        chk("handover_signal", H_["signal_seen"] and H_["shim_told_mirror"] and not H_["shim_access_denied"], {k: H_[k] for k in ("signal_seen", "shim_told_mirror", "shim_access_denied")}, "the game's shim opened the mirror's event and the mirror saw it (no access denied)")
        chk("handover_mirror_leaves", H_["leave_s"] is not None and H_["leave_s"] <= hk.get("max_leave_s", 2.0) and not H_["forced_out"] and H_["mirror_rc"] == "0", {"leave_s": H_["leave_s"], "forced_out": H_["forced_out"], "rc": H_["mirror_rc"]}, f"the mirror ends by itself within {hk.get('max_leave_s', 2.0)} s of the signal, without the 1.5 s fallback")
        chk("handover_engine_switches", H_["mirror_run_ended_before_game_started"], H_["events"], "the engine ends the mirror's run, then starts the game's (the game is not recorded as the mirror)")
        chk("handover_game_ran", H_["game_ran"], H_["game_rc"], "the game ran to its end after the mirror left")
    if isinstance(ck.get("host_events"), dict):   # {"event name": minimum count}: the host printed that event at least that often (a list: host_events_present below)
        counts = a.get("host_event_counts") or {}   # (counted by analyse: evaluate has the analysis only, not the folder)
        for name, n in ck["host_events"].items():
            got = counts.get(name, 0)
            chk(f"host_event_{name}", got >= n, got, f"the host printed the {name} event at least {n} time(s)")
    if "fov_restrict" in ck:
        fa = a.get("fov_restrict") or {}
        if fa.get("error"):
            chk("fov_restrict_seen", False, fa["error"], "the app logged its field of view and recommended size")
        else:
            if ck.get("fov_restrict_event"):
                chk("fov_restrict_published_once", fa.get("host_events") == 1, fa.get("host_events"), "the host logged one fov_restrict event: the command was taken once and published, not repeated")
            tol = ck["fov_restrict"].get("tol", 0.01)
            if "declared" in ck["fov_restrict"]:
                chk("fov_box_declared_by_headset", fa.get("declared_err", 9) <= tol, {"err": fa.get("declared_err"), "last_declared": fa.get("headset_fov"), "want": ck["fov_restrict"]["declared"]},
                    "the headset (the mock with the client patch) declared the box the host sent over ServerControlPacket::Reserved (video.client_box), the right eye mirrored")
            chk("fov_restrict_app_fov", fa["fov_max_err"] <= tol, {"max_err": round(fa["fov_max_err"], 4), "got": fa["app_fov"], "expected": fa["expected_fov"]},
                f"the four tangents per eye the app got from xrLocateViews are the headset's scaled per edge (outer, inner, upper, lower = {[round(x, 3) for x in fa['scale']]} of it), within {tol}")
            if "app_ipd_min_m" in ck["fov_restrict"]:
                chk("fov_app_stereo", fa.get("app_ipd_m", 0) >= ck["fov_restrict"]["app_ipd_min_m"], {"app_ipd_m": fa.get("app_ipd_m")},
                    f"the app's two eyes are at least {ck['fov_restrict']['app_ipd_min_m']} m apart (a game started on the headset app's stand-in views would get both eyes at one point)")
            er, rr = fa["expected_recommended"], fa["recommended"]
            chk("fov_restrict_recommended_size", abs(er[0] - rr[0]) <= 2 and abs(er[1] - rr[1]) <= 2, {"app": rr, "expected": er, "stream_eye": fa["stream_eye"], "ceiling": fa.get("ceiling")},
                "the recommended image size follows the area of the restricted view and the render quality between the floor and the ceiling (the stream's eye size, or the panel reference when the stream is fitted to the headset's window)")
            if "checker" in ck:
                cb = fa.get("checker") or {}  # not "c": the client report below (pipeline latency) is read from c
                if "max_std" in ck["checker"]:
                    chk("checker_averaged_by_composition", bool(cb) and cb["std"] <= ck["checker"]["max_std"], cb, f"std <= {ck['checker']['max_std']}: the denser game render's one-pixel checkerboard comes out flat (the compose pass averages it before the encoder)")
                if "min_std" in ck["checker"]:
                    chk("checker_passes_at_1_to_1", bool(cb) and cb["std"] >= ck["checker"]["min_std"], cb, f"std >= {ck['checker']['min_std']}: at 1:1 the checkerboard reaches the stream as a checkerboard")
            if fa.get("margins"):
                chk("fov_restrict_margin_black", fa.get("margin_black_frac", 0) >= 0.95, {"margin_black": fa.get("margin_black_frac"), "margins": fa["margins"]},
                    ">= 95 % of the samples in the middle of each trimmed margin of the decoded stream are black: the stream still covers the headset's view")
                chk("fov_restrict_content_inside", fa.get("inside_content_frac", 0) >= 0.95, {"content": fa.get("inside_content_frac")},
                    ">= 95 % of the samples just inside the game's view carry its picture (the restricted view is placed where it belongs)")
    if "views_file" in ck:   # 2.0.5 (audit 2026-12-17 Q1): what the host keeps for the next start, the headset's own views apart from a box it sent
        vk, vf = ck["views_file"], a.get("views_file") or {}
        chk("views_file_present", bool(vf) and not vf.get("error"), vf.get("error") or "present", "the host left config\\airframexr_views.json")
        if vf and not vf.get("error"):
            tol = vk.get("tol", 0.002)
            def near(x, y):
                return (x is None and y is None) or (x is not None and y is not None and len(x) == len(y) and all(abs(float(p) - float(q)) <= tol for p, q in zip(x, y)))
            if "own" in vk:
                chk("views_file_own", near(vf.get("own"), vk["own"]), vf.get("own"), f"own_fov_tan = {vk['own']} (outer, inner, upper, lower; null = none): the views the headset declared with no box sent, kept through a start that sent one")
            if "sent_box" in vk:
                chk("views_file_sent_box", near(vf.get("sent_box"), vk["sent_box"]), vf.get("sent_box"), f"sent_box = {vk['sent_box']}: the box in force when the last views were declared (null = none)")
            if "last" in vk:
                chk("views_file_last", near(vf.get("last"), vk["last"]), vf.get("last"), f"fov_tan = {vk['last']}: the last views the headset declared")
    if ck.get("trace_complete"):   # 2.0.5 (audit 2026-12-17 L2): a run that needs its traces has them whole
        tg = a.get("trace_gaps") or {}
        chk("trace_complete", tg.get("windows", 0) > 0 and tg.get("gaps", 1) == 0, tg, "no measurement row lost by the host's trace writer (encoder_stats has no trace_gaps), over >= 1 statistics window")
    if "qpmap" in ck:
        qk, qa = ck["qpmap"], a.get("qpmap") or {}
        chk("qpmap_enabled_in_nvenc", qa.get("nvenc_qp_map_mode") == (2 if qk.get("on", True) else 0), qa.get("nvenc_qp_map_mode"), "NVENC reports qpMapMode 2 (delta) when the map is on, 0 when off")
        if qk.get("on", True):
            chk("qpmap_matches_oracle", qa.get("dump") and qa.get("dims_ok") and qa.get("mismatch", 99) <= max(1, int(0.005 * qa.get("ctbs", 0))),
                {"mismatch": qa.get("mismatch"), "ctbs": qa.get("ctbs"), "hist": qa.get("hist")}, "the C++ map equals the independent Python port (<= 0.5% CTBs differing by rounding)")
        if "min_detail_ratio" in qk:
            chk("qpmap_center_keeps_more_detail", (qa.get("detail_ratio") or 0) >= qk["min_detail_ratio"], qa.get("detail") or qa.get("detail_error"), f"decoded detail center/edge >= {qk['min_detail_ratio']} (ratio {qa.get('detail_ratio')})")
        if "max_detail_ratio" in qk:
            chk("qpmap_off_is_flat", (qa.get("detail_ratio") or 99) <= qk["max_detail_ratio"], qa.get("detail"), f"decoded detail center/edge <= {qk['max_detail_ratio']} with the map off (ratio {qa.get('detail_ratio')})")
        if "mask_min_hidden_share" in qk:   # docs/PLAN_1_4_FOUNDATION.md F1
            eh, ctbs = qa.get("expected_hidden") or 0, qa.get("ctbs") or 0
            chk("mask_hidden_blocks", qa.get("mask_hidden") is not None and abs((qa.get("mask_hidden") or 0) - eh) <= max(1, int(0.005 * ctbs)) and ctbs and eh / ctbs >= qk["mask_min_hidden_share"],
                {"engine": qa.get("mask_hidden"), "oracle": eh, "ctbs": ctbs, "event": qa.get("mask_event")},
                f"the engine's hidden block count equals the oracle's and is at least {qk['mask_min_hidden_share']:.0%} of the frame")
            if "mask_min_band_share" in qk:   # 2026-11-21: past the outline the QP climbs across a band instead of +51 at once
                et, eb = qa.get("expected_top") or 0, qa.get("expected_band_blocks") or 0
                chk("mask_band_ramp", (qa.get("band") or 0) > 0 and qa.get("mask_top") is not None and abs((qa.get("mask_top") or 0) - et) <= max(1, int(0.005 * ctbs))
                    and eh and eb / eh >= qk["mask_min_band_share"] and et > 0,
                    {"band": qa.get("band"), "engine_top": qa.get("mask_top"), "oracle_top": et, "band_blocks": eb, "hidden": eh},
                    f"the host reports a band, at least {qk['mask_min_band_share']:.0%} of the hidden blocks climb below the highest QP, and the engine's count at the highest equals the oracle's")
        if "mask_luma" in qk:
            ml, want = qa.get("mask_luma") or {}, qk["mask_luma"]
            if want.get("fill"):
                chk("mask_fill_black", ml.get("hidden_blocks") and ml.get("hidden_p99", 255) <= want.get("max_hidden_p99", 4) and ml.get("visible_max", 0) >= 100,
                    ml or qa.get("mask_luma_error"), f"fill on: the hidden blocks decode black (p99 <= {want.get('max_hidden_p99', 4)}), the visible ones keep the scene (max >= 100)")
            else:
                chk("mask_hidden_keep_picture", ml.get("hidden_blocks") and ml.get("hidden_max", 0) >= want.get("min_hidden_max", 40),
                    ml or qa.get("mask_luma_error"), f"fill off: the hidden blocks at the highest QP still carry the picture (max >= {want.get('min_hidden_max', 40)}): the fill is off by default")
    if "tool" in ck:   # the calibration scene (xr_probe XR_PROBE_TOOL=fit, a scripted mouse): analyse_tool
        tk, ta = ck["tool"], a.get("tool") or {}
        if ta.get("error"):
            chk("tool_seen", False, ta["error"], "the probe's tool lines and, with samples, the tool's picture in the decoded stream")
        else:
            evs = ta["events"]
            enter = [e for e in evs if e["event"] == "enter"]
            chk("tool_start_and_enter", any(e["event"] == "start" for e in evs) and bool(enter), [e["event"] for e in evs][:3] + ["..."], "the scene opened (start) and the second eye's Enter saved (enter)")
            if "events" in tk:   # every kind of step the script makes happened (grab, drop, a click's hold, a right click's reset, the second eye)
                seen = sorted({e["event"] for e in evs})
                chk("tool_events", all(k in seen for k in tk["events"]), {"seen": seen, "want": tk["events"]}, "each scripted gesture produced its event")
            if "box" in tk and enter:   # the box the save reports, against fit_model_test --script's for the same keys
                got = enter[-1]["box"]
                err = max(abs(got[e][k] - tk["box"][e][k]) for e in range(2) for k in range(4))
                chk("tool_box", err <= tk.get("box_tol", 0.002), {"got": got, "want": tk["box"], "max_err": round(err, 5)}, "the edges of both eyes end where the scripted mouse put them")
            if "corners" in tk:   # the corner fractions the tool reports with its last event, per eye
                last = next((e_["corners"] for e_ in reversed(evs) if "corners" in e_), None)
                err = max(abs(g - w) for e in range(2) for g, w in zip(last[e], tk["corners"][e])) if last else 9
                chk("tool_corners", err <= tk.get("corners_tol", 0.006), {"got": last, "want": tk["corners"]}, "the corner lines end where the scripted mouse put them (and keep their place when an edge moves), per eye")
            for smp in ta["samples"]:
                want = next((w for w in tk.get("samples", []) if w["app_frame"] == smp["app_frame"]), {})
                tag = f"{smp['what']}@{smp['app_frame']}"
                if not smp["decoded"]:
                    chk(f"tool_{tag}_decoded", False, None, "the stream frame decodes"); continue
                for e in want.get("black_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    bm = tk.get("black_min", 0.97)   # thin lines on black leave the fitted eye 99.3 % black: the scenario sets a stricter floor
                    chk(f"tool_{tag}_eye{e}_black", i.get("black_frac", 0) >= bm, i.get("black_frac"), f"the eye that is not being fitted is black (>= {bm:.1%} of it)")
                for e in want.get("pointer_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_pointer", i.get("pointer_px", 0) >= tk.get("min_pointer_px", 150), i.get("pointer_px"), "the pointer ring is at the view axis when the eye opens")
                for e in want.get("green_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_held_green", i.get("green_px", 0) >= tk.get("min_green_px", 300), i.get("green_px"), "a held line (and the ring) is green")
                for e in want.get("no_green_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_no_green", i.get("green_px", 999) <= 40, i.get("green_px"), "nothing is held: nothing green")
                for e in want.get("text_eyes", []):
                    i = smp.get(f"eye{e}", {}); x = (i.get("text_extent_deg") or {})
                    lim = tk.get("text_deg", 12.5)
                    inside = bool(x) and all(abs(v) <= lim for v in x["x"] + x["y"])
                    chk(f"tool_{tag}_eye{e}_text", i.get("white_px", 0) >= tk.get("min_text_px", 150) and inside, {"white_px": i.get("white_px"), "extent_deg": x},
                        f"the in-headset text ('Saved') is there (>= {tk.get('min_text_px', 150)} white pixels) and inside {lim} degrees of the view axis")
    if "display" in ck:
        dc, dk = ck["display"], a.get("display")
        chk("display_measured", dk is not None and dk.get("ticks", 0) > 200, dk and dk.get("ticks"), "> 200 emulated display ticks")
        if dk:
            if "max_repeat_pct" in dc:
                chk("display_repeat_pct", dk["repeat_pct"] <= dc["max_repeat_pct"], round(dk["repeat_pct"], 2), f"<= {dc['max_repeat_pct']} % of ticks re-presented the last frame (SteamVR+ALVR on the headset: 3.4)")
            if "max_skip_pct" in dc:
                chk("display_skip_pct", dk["skip_pct"] <= dc["max_skip_pct"], round(dk["skip_pct"], 2), f"<= {dc['max_skip_pct']} % of shown frames jumped a frame")
            if "max_dwell_spread_ms" in dc:
                chk("display_dwell_spread_ms", dk["dwell_spread_ms"] <= dc["max_dwell_spread_ms"], dk["dwell_spread_ms"], f"<= {dc['max_dwell_spread_ms']} (dwell p95 - p05: a flat queue means regular arrival)")
            if "min_fps" in dc:
                chk("display_fps", dk["display_fps"] >= dc["min_fps"], round(dk["display_fps"], 1), f">= {dc['min_fps']}")
            if "max_repeat_run" in dc and dk.get("repeat_runs"):
                chk("display_max_repeat_run", dk["repeat_runs"]["max"] <= dc["max_repeat_run"], dk["repeat_runs"]["max"], f"<= {dc['max_repeat_run']} consecutive repeats (no stalls)")
    if "pipeline" in ck:
        pc2, pp = ck["pipeline"], a.get("pipeline")
        # 2.0.5 (audit 2026-12-17 H1): an empty block is no measurement (it passed, with its checks skipped), and a counter a check needs that the block lacks fails
        chk("pipeline_measured", bool(pp), pp is not None and len(pp), "staged pipeline counters in encoder_stats")
        if pp:
            if "max_superseded_frac" in pc2:
                if pp.get("superseded_frac") is None:
                    missing("pipeline_superseded_frac", "the pipeline counters have no superseded_frac")
                else:
                    chk("pipeline_superseded_frac", pp["superseded_frac"] <= pc2["max_superseded_frac"], pp["superseded_frac"], f"<= {pc2['max_superseded_frac']} of arrived frames replaced before a boundary (app faster than the display)")
            if "max_encoder_overruns" in pc2:
                if pp.get("encoder_overruns") is None:
                    missing("pipeline_encoder_overruns", "the pipeline counters have no encoder_overruns")
                else:
                    chk("pipeline_encoder_overruns", pp["encoder_overruns"] <= pc2["max_encoder_overruns"], pp.get("encoder_overruns"), f"<= {pc2['max_encoder_overruns']} (encode longer than a period)")
            if "max_empty_frac" in pc2:
                if pp.get("empty_frac") is None:
                    missing("pipeline_empty_frac", "the pipeline counters have no empty_frac")
                else:
                    chk("pipeline_empty_frac", pp["empty_frac"] <= pc2["max_empty_frac"], pp["empty_frac"], f"<= {pc2['max_empty_frac']} boundaries without a new frame")
            if pc2.get("gpu_sched_class") is not None:
                g = pp.get("gpu_scheduling") or {}
                chk("pipeline_gpu_sched_class", g.get("class") == pc2["gpu_sched_class"] and g.get("status") == 0, g, f"class {pc2['gpu_sched_class']} granted")
    if "height_calibrated" in ck:   # U5b: Auto (host height 0) anchors on the head's own height, Manual on the typed value
        hc, want = a.get("height_calibrated"), ck["height_calibrated"]
        chk("height_calibrated_reported", hc is not None, hc is not None, True)
        if hc:
            chk("height_calibrated_eye_height", abs(hc.get("eye_height_m", -9) - want["eye_height_m"]) <= want.get("tol", 0.02), hc.get("eye_height_m"), f"{want['eye_height_m']} +- {want.get('tol', 0.02)}")
            chk("height_calibrated_headset_y", abs(hc.get("headset_y", -9) - want["headset_y"]) <= want.get("tol", 0.02), hc.get("headset_y"), f"{want['headset_y']} +- {want.get('tol', 0.02)}")
    if "fg" in ck:   # frame generation: the generator ran clean, generated its share, held the display rate, and what it cost (analyse_fg)
        want, f = dict(ck["fg"]), a.get("fg") or {}
        rig_fg = None
        for rig in (jload(ROOT / "harness" / "rigs.json") or {}).get("rigs", []):   # a slower GPU's own frame generation baseline, per scenario (harness/rigs.json)
            if a.get("rig") and rig["match"].lower() in a["rig"].lower() and sc.get("name") in (rig.get("fg") or {}):
                rig_fg = rig["name"]
                want.update(rig["fg"][sc["name"]])   # a rig's null turns the scenario's check off (a GPU without the neural network: no run to count or time)
        on_rig = f" ({rig_fg}'s baseline, harness/rigs.json)" if rig_fg else ""
        chk("fg_reported", bool(f) and not f.get("error"), f.get("error") or f.get("steady_windows"), "fg_perf windows with outputs (the host's frame generation statistics)")
        if f and not f.get("error"):
            chk("fg_cost", True, {k: f.get(k) for k in ("frame", "flow_size", "flow_ms_avg", "synth_ms_avg", "gpu_ms_per_s", "synth_ms_per_mpx", "flow_ms_per_mpx", "app_fps_p50", "stream_fps_p50")},
                "information: the generator's GPU time per motion search and per output pass, per second, and per Mpx")
            chk("fg_clean", f.get("ready") and f.get("flow_errors", 1) == 0 and f.get("render_errors", 1) == 0,
                {k: f.get(k) for k in ("ready", "flow_errors", "render_errors")}, "flow engine ready, no flow or render error")
            if "frame" in want:
                chk("fg_frame", f.get("frame") == want["frame"], f.get("frame"), f"{want['frame']} (the side-by-side frame the generator works on: 2 x the stream eye)")
            if "mask_visible" in want:   # masked generation: the output pass draws each eye's visible polygon (the share of the eye it covers), or the whole eye
                mv = f.get("mask_visible") or [1.0, 1.0]
                chk("fg_mask", all(want["mask_visible"][e][0] - 1e-6 <= mv[e] <= want["mask_visible"][e][1] + 1e-6 for e in range(2)), {"mask_pts": f.get("mask_pts"), "mask_visible": mv},
                    f"the output pass covers {want['mask_visible']} of each eye (1 = the whole eye)")
            if "mask_pts" in want:   # the output pass's polygon per eye (vertices; [0, 0] = no mask)
                chk("fg_mask_pts", f.get("mask_pts") == want["mask_pts"], f.get("mask_pts"), f"{want['mask_pts']} vertices per eye")
            if want.get("neural_runs_per_pair") is not None:   # what RIFE actually ran: x2 once per rendered pair, x3 twice (1/3 and 2/3), a corrected turn once more
                lo, hi = want["neural_runs_per_pair"]
                v = (f.get("neural") or {}).get("runs_per_pair")
                chk("fg_neural_runs_per_pair", v is not None and lo <= v <= hi, v, f"[{lo}, {hi}] network runs per rendered pair over the steady windows")
            if "synth_share" in want:
                lo, hi = want["synth_share"]
                chk("fg_synth_share", lo <= f.get("synth_share", -1) <= hi, f.get("synth_share"), f"[{lo}, {hi}] of the outputs generated (the rest the newest real frame)")
            if "min_stream_fps_frac" in want:
                chk("fg_holds_display_rate", f.get("stream_fps_frac", 0) >= want["min_stream_fps_frac"], f.get("stream_fps_p50"),
                    f">= {want['min_stream_fps_frac']} x the display rate (median of the steady windows; min {f.get('stream_fps_min')}){on_rig}")
            if want.get("max_neural_ms") is not None:   # the neural run's GPU time (a rig's baseline: a slower network or a slower path fails)
                nm = (f.get("neural") or {}).get("gpu_ms_avg") or 0
                chk("fg_neural_ms", 0 < nm <= want["max_neural_ms"], nm, f"(0, {want['max_neural_ms']}] ms per neural run{on_rig}")
            for k, label in (("max_flow_ms", "flow_ms_avg"), ("max_synth_ms", "synth_ms_avg"), ("max_gpu_ms_per_s", "gpu_ms_per_s")):
                if k in want:
                    chk(f"fg_{label}", 0 < f.get(label, 0) <= want[k], f.get(label), f"(0, {want[k]}]")
            if want.get("neural") == "fallback":   # a GPU that cannot run the network (2.0.7: FP8 RIFE needs an RTX 40 or newer, harness/rigs.json): it refused it and edge drew every output
                n = f.get("neural") or {}
                chk("fg_neural_fallback", not n.get("on") and not n.get("runs") and (n.get("failures") or 0) == 0, {k: n.get(k) for k in ("on", "runs", "failures", "info")},
                    f"neural off (this GPU cannot run the network), no run, no failure: edge drew every output{on_rig}")
            elif want.get("neural"):   # fg-neural: the fields ran and composed (nearly) every generated output, without a failure
                n = f.get("neural") or {}
                share = (n.get("outputs") or 0) / max(1, n.get("synths_total") or 0)
                chk("fg_neural", n.get("on") and (n.get("failures") or 0) == 0 and share >= 0.9, {k: n.get(k) for k in ("on", "size", "runs", "outputs", "failures", "gpu_ms_avg", "gpu_ms_per_s", "cpu_ms", "info")},
                    "neural fields on, 0 failures, >= 90 % of the generated outputs composed from them")
            for k in ("synth_ms_per_mpx", "flow_ms_per_mpx"):
                if k in want:   # the cost of one Mpx, whatever the preset: a regression in the passes shows here, a bigger preset does not
                    lo, hi = want[k]
                    chk(f"fg_{k}", lo <= f.get(k, -1) <= hi, f.get(k), f"[{lo}, {hi}] ms per Mpx")
    if "game_run" in ck:   # U7: the run's latency is believable on a clean run (no garbage samples, medians of the windows)
        g = ck["game_run"]
        runs = a.get("game_runs") or []
        net = (runs[-1].get("net") or {}) if runs else {}
        chk("game_run_reported", bool(runs), len(runs), ">= 1")
        if runs:
            chk("game_run_latency_ms", 0 < net.get("latency_ms", 0) < g.get("max_latency_ms", 200), net.get("latency_ms"), f"0 < x < {g.get('max_latency_ms', 200)}")
            chk("game_run_latency_outliers", net.get("latency_outliers", 99) <= g.get("max_latency_outliers", 0), net.get("latency_outliers"), f"<= {g.get('max_latency_outliers', 0)}")
            if g.get("pipeline"):   # the frame pipeline block the Statistics page draws (docs/FOV_PIPELINE_OPTIM.md S8): every stage present and plausible
                pb = runs[-1].get("pipeline") or {}
                want = g["pipeline"] if isinstance(g["pipeline"], dict) else {}
                nv = pb.get("nvenc") or {}
                ok_fields = all(isinstance(pb.get(k), list) and len(pb[k]) == 2 and all(v > 0 for v in pb[k]) for k in ("game_render", "stream_eye", "encoded")) and isinstance(pb.get("declared_fov"), list) and len(pb["declared_fov"]) == 8
                chk("game_run_pipeline_block", ok_fields, {k: pb.get(k) for k in ("game_render", "stream_eye", "encoded", "foveated")}, "game render, stream eye, encoded sizes and the declared box recorded")
                chk("game_run_pipeline_nvenc", nv.get("encode_p50_ms", 0) > 0 and nv.get("encode_p95_ms", 0) >= nv.get("encode_p50_ms", 0) and nv.get("expected_strips", 0) >= 1 and nv.get("slices_seen", 0) >= 0.9,
                    nv, "encode p50 / p95 recorded, strips expected >= 1, slices seen >= 0.9 per frame")
                for k, v in want.items():
                    got = pb.get(k) if k != "nvenc" else None
                    if k == "nvenc":
                        for k2, v2 in v.items():
                            chk(f"game_run_pipeline_nvenc_{k2}", nv.get(k2) == v2, nv.get(k2), v2)
                    else:
                        chk(f"game_run_pipeline_{k}", got == v, got, v)
    if "app_timing" in ck:
        at, ak = ck["app_timing"], a.get("app_timing")
        chk("app_timing_measured", ak is not None, ak is not None, "xr_probe per-frame timing")
        if ak and "min_fps" in at:
            chk("app_timing_fps", ak["fps"] >= at["min_fps"], ak["fps"], f">= {at['min_fps']} (the shim's running start must not starve the app)")
        if ak and "max_release_p95_ms" in at:
            chk("app_timing_release_p95_ms", ak["release_interval_ms"]["p95"] <= at["max_release_p95_ms"], ak["release_interval_ms"]["p95"], f"<= {at['max_release_p95_ms']} (one release per display period)")
    if "pacing" in ck:
        pc, pk = dict(ck["pacing"]), a.get("pacing")
        for rig in (jload(ROOT / "harness" / "rigs.json") or {}).get("rigs", []):   # a laptop GPU's own ceilings (harness/rigs.json)
            if a.get("rig") and rig["match"].lower() in a["rig"].lower():
                pc.update({k: v for k, v in rig["pacing"].items() if k in pc})
        chk("pacing_measured", pk is not None, pk, "client arrival spacing of the app's frames (after warm-up)")
        if pk:
            if "client_p99_ms" in pc:
                chk("pacing_client_p99_ms", pk["p99"] <= pc["client_p99_ms"], pk["p99"], f"<= {pc['client_p99_ms']} (p50 {pk['p50']}, p95 {pk['p95']}, max {pk['max']})")
            if "max_late_frac" in pc:
                chk("pacing_late_frac", pk["late_frac"] <= pc["max_late_frac"], pk["late_frac"], f"<= {pc['max_late_frac']} of frames later than 1.5 periods ({pk['late']}/{pk['n']})")
        if pk:
            # hard guards, the same on every rig: what a person sees as a hitch, a wrong rate or a growing delay (no machine-dependent number in them)
            if "max_gap_periods" in pc:
                chk("pacing_no_stall", pk["max_gap_periods"] <= pc["max_gap_periods"], pk["max_gap_periods"], f"no gap between two frames longer than {pc['max_gap_periods']} periods (max {pk['max']} ms of {pk['period_ms']:.1f}): at most one skipped slot, never a stall")
            if "p50_tolerance" in pc:
                chk("pacing_cadence", abs(pk["p50"] / pk["period_ms"] - 1) <= pc["p50_tolerance"], pk["p50"], f"the typical gap is the display period ({pk['period_ms']:.2f} ms) within {100 * pc['p50_tolerance']:.0f} %")
            if "max_late_run" in pc:
                chk("pacing_no_hitch", pk["longest_late_run"] <= pc["max_late_run"], pk["longest_late_run"], f"at most {pc['max_late_run']} late frames in a row (three in a row is a visible hitch)")
            if "max_drift_ms" in pc and pk.get("latency_drift_ms") is not None:
                on_transit = pk.get("latency_drift_transit_ms") is not None
                chk("pacing_latency_steady", abs(pk["latency_drift_ms"]) <= pc["max_drift_ms"], {"drift_ms": pk["latency_drift_ms"], "measured_on": "transit" if on_transit else "pose", "pose_drift_ms": pk.get("latency_drift_pose_ms")},
                    f"the pipeline latency of the last third of the run is within {pc['max_drift_ms']} ms of the first third's (a queue that only grows), measured on the host-to-client transit "
                    "(the host's boundary pick to the client's arrival); the latency against the pose timestamp (pose_drift_ms) is information: in the lab it flips by a display period")
            if pk.get("late_frac_at_host_send") is not None:
                chk("pacing_late_attribution", True, {"late_frac_at_client": pk["late_frac"], "late_frac_at_host_send": pk["late_frac_at_host_send"]}, "information: the skipped slots counted at the host's send (made before the encoder: the app or the pick had no frame) and at the client (the same = none added by the network or the client)")
        pj = (h or {}).get("pacing") or {}
        vs, it = pj.get("vsync_interval_ms"), pj.get("frame_intake_ms")
        if "vsync_p99_ms" in pc:
            chk("pacing_vsync_p99_ms", bool(vs) and vs["p99"] <= pc["vsync_p99_ms"], vs and vs["p99"], f"<= {pc['vsync_p99_ms']} (host display clock tick-to-tick; max {vs and vs['max']})")
        if "vsync_max_ms" in pc:
            chk("pacing_vsync_max_ms", bool(vs) and vs["max"] <= pc["vsync_max_ms"], vs and vs["max"], f"<= {pc['vsync_max_ms']}")
        # never faster than the display: no short ticks (a double-tick bug once hid behind p50/p99), app fps <= refresh
        if vs:
            per = 1000.0 / ck.get("refresh_hz", 90)
            chk("pacing_vsync_no_short_ticks", vs.get("min", 0) >= 0.5 * per and vs.get("under_0p5_period", 1) == 0,
                {"min": vs.get("min"), "p01": vs.get("p01"), "under_0p5_period": vs.get("under_0p5_period")}, f"every tick >= {0.5 * per:.1f} ms apart (shorter = a double tick; a late tick is followed by a shorter one that keeps ALVR's grid)")
        if a.get("app", {}).get("fps") is not None:
            v = a["app"]["fps"]
            chk("pacing_app_not_faster_than_display", v <= ck.get("refresh_hz", 90) * 1.03, v, f"<= {ck.get('refresh_hz', 90) * 1.03:.1f} fps")
        if "intake_p99_ms" in pc:
            chk("pacing_intake_p99_ms", bool(it) and it["p99"] <= pc["intake_p99_ms"], it and it["p99"], f"<= {pc['intake_p99_ms']} (host frame intake spacing; p50 {it and it['p50']})")
    if "frame_classes" in ck:
        fc = ck["frame_classes"]
        k = a.get("classes") or {}
        runs = k.get("runs", [])
        seq = [r[0] for r in runs]
        lens_ok = len(runs) == len(fc["expect"]) and all(r[1] >= m for r, m in zip(runs, fc["min_len"]))
        chk("frame_sequence", seq == fc["expect"] and lens_ok and k.get("stray_frames", 99) <= fc.get("max_stray", 5),
            {"runs": runs, "stray": k.get("stray_frames")}, f"{'->'.join(fc['expect'])} with run lengths >= {fc['min_len']} (G = pure green, A = app) and <= {fc.get('max_stray', 5)} stray frames")
    if ck.get("needs_av1_encoder") and str((a.get("stream_built") or {}).get("codec", "")).upper() != "AV1":   # 2.0.3: the host falls back to HEVC on a GPU without AV1
        said = (a.get("host_event_counts") or {}).get("codec_fallback", 0)
        raise Blocked("this GPU encodes no AV1 (the host fell back to HEVC" + (", and said so: codec_fallback" if said else ", WITHOUT its codec_fallback event") + "): the scenario needs an RTX 40 or newer (the 5090)")
    if "min_nvenc_engines" in ck and h and h.get("encoder") and (h["encoder"].get("nvenc_engines") or 0) < ck["min_nvenc_engines"]:
        raise Blocked(f"this GPU has {h['encoder'].get('nvenc_engines')} NVENC engine(s); the scenario needs {ck['min_nvenc_engines']} (the 5090)")
    for k in ("max_slices_per_frame", "min_slices_per_frame", "max_encode_ms_p95"):
        if k in ck and host_expected and not (h and h.get("encoder")):
            missing({"max_slices_per_frame": "split_encode_slices_at_most", "min_slices_per_frame": "split_encode_slices_per_frame", "max_encode_ms_p95": "encode_ms_p95"}[k],
                    "the host report has no encoder block")
    for k in ("shim_ts_matched_min_frac", "shim_submit_mode"):
        if k in ck and host_expected and not (h and h.get("shim")):
            missing({"shim_ts_matched_min_frac": "shim_frame_ts_from_pose_match", "shim_submit_mode": "shim_submit_mode"}[k], "the host report has no shim block")
    if "max_slices_per_frame" in ck and h and h.get("encoder"):
        v = h["encoder"].get("slices_per_frame") or 0
        chk("split_encode_slices_at_most", v <= ck["max_slices_per_frame"] + 0.05, {"slices_per_frame": round(v, 2), "nvenc_engines": h["encoder"].get("nvenc_engines")}, f"<= {ck['max_slices_per_frame']} (the split rule says the driver does not split here)")
    if "min_slices_per_frame" in ck and h and h.get("encoder"):
        v = h["encoder"].get("slices_per_frame") or 0
        chk("split_encode_slices_per_frame", v >= ck["min_slices_per_frame"],
            {"slices_per_frame": round(v, 2), "nvenc_engines": h["encoder"].get("nvenc_engines")}, f">= {ck['min_slices_per_frame']} (NVENC split-frame encoding needs a GPU with >= 2 NVENC engines)")
    if "max_pipeline_latency_ms" in ck:
        v = c.get("total_pipeline_latency_ms", 0.0)
        chk("pipeline_latency_ms", 0.0 < v <= ck["max_pipeline_latency_ms"], round(v, 1), f"(0, {ck['max_pipeline_latency_ms']}] (client's ALVR statistic: tracking sent -> frame displayed; mock decode/compositor are emulated)")
    if "refresh_hz" in ck and h:
        chk("host_refresh_hz", abs(h.get("refresh_hz", 0) - ck["refresh_hz"]) < 0.5, h.get("refresh_hz"), ck["refresh_hz"])
    if "app" in a:
        ap = a["app"]
        if ck.get("app_killed"):   # the harness killed the game: it must NOT have ended by itself
            chk("app_was_killed", ap["rc"] != "0" and not ap["passed"], {"rc": ap["rc"], "log_pass": ap["passed"]}, "the game did not exit cleanly (it was killed)")
        else:
            chk("app_exit_ok", ap["rc"] == "0" and ap["passed"], {"rc": ap["rc"], "log_pass": ap["passed"]}, "rc 0 and PASS in app.log")
        if "app_min_frames" in ck:
            chk("app_frames", ap["frames_logged"] >= ck["app_min_frames"], ap["frames_logged"], f">={ck['app_min_frames']}")
        if "pose_roundtrip_max_rad" in ck:
            chk("pose_roundtrip", ap["pose_pairs"] > 10 and ap["yaw_resid_p95"] is not None and ap["yaw_resid_p95"] <= ck["pose_roundtrip_max_rad"],
                {"pairs": ap["pose_pairs"], "p95_rad": ap["yaw_resid_p95"], "max_rad": ap["yaw_resid_max"], "yaw_range_rad": round(ap["yaw_range"], 3)},
                f"p95 |app yaw - yaw the client sent for that frame's timestamp| (offset removed) <= {ck['pose_roundtrip_max_rad']}")
        if "min_yaw_range_rad" in ck:
            chk("pose_varies", ap["yaw_range"] >= ck["min_yaw_range_rad"], round(ap["yaw_range"], 3), f">={ck['min_yaw_range_rad']}")
    if ck.get("install_logs"):
        il = a.get("install_logs") or {}
        want = ["[host] INFO  AirFrameXR", "headset connected", "stream: ", "game started: xr_probe.exe", "[shim:xr_probe.exe] INFO  game start", "game ended: xr_probe.exe", "host stop"]
        gen = il.get("general", "")
        chk("general_log_key_lines", all(w in gen for w in want), [w for w in want if w not in gen] or "all present", "general log has: " + ", ".join(want))
        files, need = il.get("debug_files", []), ["host_events.jsonl", "alvr.log", "gpu.csv"]
        chk("debug_session_files", bool(files) and all(n in files for n in need) and any(n.startswith("shim_xr_probe_") for n in files), files,
            "logs\\debug\\<time>\\ has " + ", ".join(need) + ", shim_xr_probe_<pid>.log")
    if ck.get("game_log"):
        # the run's own log: logs\games\xr_probe.exe\<yyyymmdd-hhmmss>.log with the start line, the run's timeline lines and the end line; none of those lines in the main log
        il = a.get("install_logs") or {}
        runs = (il.get("game_logs") or {}).get("xr_probe.exe", {})
        names_ok = bool(runs) and all(re.fullmatch(r"\d{8}-\d{6}\.log", n) for n in runs)
        txt = next(iter(runs.values()), "")
        chk("game_log_file", names_ok and "run log started" in txt and "game ended: xr_probe.exe" in txt, list(runs) or "none",
            "logs\\games\\xr_probe.exe\\<yyyymmdd-hhmmss>.log with 'run log started' and 'game ended: xr_probe.exe'")
        main = il.get("general", "")
        chk("timeline_lines_only_in_game_log", "frame generation perf" not in main and "memory: host" not in main and "phase lock:" not in main,
            [k for k in ("frame generation perf", "memory: host", "phase lock:") if k in main] or "none in the main log", "the run's periodic lines are in the game log, not in AirFrameXR.log")
        if "game_log_min_lines" in ck:
            n = len(txt.splitlines())
            chk("game_log_lines", n >= ck["game_log_min_lines"], n, f">= {ck['game_log_min_lines']} lines in the run's log")
    if "log_level_main" in ck:
        il = a.get("install_logs") or {}
        want, forbid = ck["log_level_main"].get("present", []), ck["log_level_main"].get("absent", [])
        gen = il.get("general", "") + "\n".join(t for r in (il.get("game_logs") or {}).values() for t in r.values())
        chk("log_level_lines", all(w in gen for w in want) and not any(w in gen for w in forbid), {"missing": [w for w in want if w not in gen], "unexpected": [w for w in forbid if w in gen]},
            f"present {want}, absent {forbid}")
    if ck.get("ts_report"):   # informational (H5): no threshold, the numbers go in the release notes
        t = a.get("ts")
        chk("ts_report", bool(t and t["frames"]), t, "informational: share of sent frames that repeat the previous timestamp, and how the shim stamped them")
    if ck.get("log_noise") or ck.get("log_routing"):
        import log_hygiene_check as lh
        il = a.get("install_logs") or {}
        if ck.get("log_noise"):
            ok, d = lh.noise(il.get("general", ""))
            chk("log_noise", ok, d, "no one message shape is more than 25 % of the main log's lines (once it has 100)")
        if ck.get("log_routing"):
            runs = (il.get("game_logs") or {}).get("xr_probe.exe", {})
            ok, d = lh.routing(il.get("general", ""), next(iter(runs.values()), ""))
            chk("log_routing", ok, d, "every WARN/ERROR and [shim: line of the main log inside the run's window is in the run's log too")
    if "log_level_live" in ck:   # H6: after a live `log_level` line on stdin, the run log has the periodic lines and none of them is older than the change
        il = a.get("install_logs") or {}
        tag, what = ck["log_level_live"]["announce"], ck["log_level_live"]["line"]
        stamp = lambda l: l[:23]
        ann = [stamp(l) for l in il.get("general", "").splitlines() if l.endswith(tag)]
        runs = "\n".join(t for r in (il.get("game_logs") or {}).values() for t in r.values())
        lines = [stamp(l) for l in runs.splitlines() if what in l]
        chk("log_level_live", bool(ann) and bool(lines) and min(lines) >= ann[0], {"announced": ann[:1], "lines": len(lines), "first_line": min(lines) if lines else None},
            f"'{tag}' in the main log, then '{what}' lines in the run log, none older than the announcement")
    if ck.get("killed_game_logs"):   # H6: the game died with no exit path: the shim lines it had written are still in the run log (the host read them from the ring), and the host ended the run
        il = a.get("install_logs") or {}
        runs = "\n".join((il.get("game_logs") or {}).get("xr_probe.exe", {}).values())
        shim = [l for l in runs.splitlines() if "[shim:xr_probe.exe]" in l]
        chk("killed_game_logs", len(shim) >= 1 and "game exit" not in runs and "game ended: xr_probe.exe" in il.get("general", "") + runs,
            {"shim_lines": len(shim), "shim_game_exit": "game exit" in runs, "game_ended": "game ended: xr_probe.exe" in il.get("general", "") + runs},
            "the run log holds the shim's lines from before the kill, no 'game exit' (it never ran), and the host's 'game ended' line")
    if "vr_guard" in ck:   # the VR guard (shim VrGuardCheck): the game_ended event lists exactly the findings expected ([] = quiet)
        found = a.get("vr_guard")
        chk("vr_guard", found is not None and sorted(found) == sorted(ck["vr_guard"]), found, f"game_ended vr_guard == {ck['vr_guard']}")
    if ck.get("alvr_in_unified_log"):
        # 1.3.10: ALVR's own lines are in AirFrameXR.log as [alvr]; the raw stream (alvr.log) exists only in the debug session folder
        il = a.get("install_logs") or {}
        chk("alvr_lines_in_unified_log", "[alvr] INFO" in il.get("general", "") and not il.get("alvr_log_at_root"),
            {"alvr_lines": "[alvr] INFO" in il.get("general", ""), "alvr.log at the logs root": il.get("alvr_log_at_root")}, "'[alvr] INFO' lines in AirFrameXR.log and no logs\\alvr.log (it is in logs\\debug\\<time>\\ at the debug level only)")
    if ck.get("log_line_format"):
        gen = (a.get("install_logs") or {}).get("general", "")
        bad = [l for l in gen.splitlines() if l.strip() and not re.match(r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3} \[[^\]]+\] (ERROR|WARN |INFO |VERB |DEBUG) ", l)]
        lost = [k for k in ("log lines dropped", "lines lost in the ring buffer") if k in gen]
        chk("no_log_lines_lost", not lost, lost or "none", "no 'log lines dropped' (the writer's queue) and no shim ring buffer losses in a normal run")
        chk("log_line_format", not bad and gen.strip() != "", bad[:3] or "all lines match", "every line: 'yyyy-mm-dd hh:mm:ss.mmm [component] LEVEL message'")
    if ck.get("bench_tracks_target"):
        st = a.get("bench_steps") or []
        ok = bool(st) and all(abs(x["actual_mbps"] - x["target_mbps"]) <= 0.2 * x["target_mbps"] and x.get("client_fps", 0) >= 80 for x in st)
        chk("bench_steps_hit_target", ok, [(x["target_mbps"], round(x["actual_mbps"]), x.get("client_fps")) for x in st], "each step within 20% of its target, headset at >= 80 fps (keep-alive on)")
    if ck.get("host_events"):
        names = set(a.get("host_event_names", []))
        missing = [e for e in ck["host_events"] if e not in names]
        chk("host_events_present", not missing, missing or "all present", ck["host_events"])
    if "app" in a and "app_min_fps" in ck:
        v = a["app"].get("fps")
        chk("app_fps", v is not None and v >= ck["app_min_fps"], v, f">= {ck['app_min_fps']} (frames the app completed per second, xr_probe)")
    if "audio_min_device_events" in ck and h:
        v = (h.get("audio") or {}).get("device_events", 0)
        chk("game_audio_capture_started", v >= ck["audio_min_device_events"], {"device_events": v, "config": (h.get("audio") or {}).get("config")},
            f">= {ck['audio_min_device_events']} (server_core's game-audio thread opened its loopback device)")
    if "shim_ts_matched_min_frac" in ck and h and h.get("shim"):
        m, f = h["shim"].get("ts_matched", 0), h["shim"].get("ts_fallback", 0)
        v = m / max(1, m + f)
        chk("shim_frame_ts_from_pose_match", v >= ck["shim_ts_matched_min_frac"], {"matched": m, "fallback": f}, f">= {ck['shim_ts_matched_min_frac']} of frames")
    if ck.get("modsim") and a.get("modsim") is not None:
        M = a["modsim"]; mk = ck["modsim"]
        chk("modsim_ran", M["real_frames"] >= mk.get("min_real_frames", 200), M["real_frames"], f">= {mk.get('min_real_frames', 200)} real frames")
        dn = int(mk.get("dup_count", 1))
        generic = not mk.get("dups_stop")    # a scenario whose duplicates stop halfway: the whole-run duplicate checks do not apply
        if not generic:
            pass
        elif mk.get("dup", True) and dn != 1:
            chk("modsim_submits_%dx" % (dn + 1), abs(M["dup_ends"] - dn * M["real_frames"]) <= max(3 * dn, 0.03 * dn * M["real_frames"]), {"real": M["real_frames"], "dup": M["dup_ends"]}, "the mimic submits every real frame %d times" % (dn + 1))
        elif mk.get("dup", True):
            chk("modsim_submits_twice", abs(M["dup_ends"] - M["real_frames"]) <= max(3, 0.03 * M["real_frames"]), {"real": M["real_frames"], "dup": M["dup_ends"]}, "the mimic submits every real frame twice")
        else:
            chk("modsim_submits_once", M["dup_ends"] == 0, {"real": M["real_frames"], "dup": M["dup_ends"]}, "the mimic submits each frame once (a normal game)")
        sh = M.get("shim")
        if mk.get("fix") == "off":
            chk("fix_off_nothing_changes", sh is not None and sh["dups_dropped"] == 0 and sh["free_waits"] == 0 and sh["fix"] == "off", sh, "knob off: no frame dropped, no free wait")
            wr = (M.get("wait_after_real") or {}).get("p50_ms")
            chk("fix_off_second_wait_paced", wr is not None and wr >= mk.get("min_second_wait_ms", 1.0), wr, f"second wait still blocks (>= {mk.get('min_second_wait_ms', 1.0)} ms p50): the behavior of before")
        if mk.get("fix") == "on_idle":    # a client the pattern does not describe: the fix must not act
            chk("fix_on_idle_nothing_dropped", sh is not None and sh["fix"] == "on" and sh["dups_dropped"] == 0 and sh["free_waits"] == 0 and sh["dup_per_real"] == 0, sh, "knob ON, no duplicate pattern (stationary pose): nothing dropped, no free wait")
        if "expect_dup_per_real_at_end" in mk:
            chk("shim_dup_per_real_at_end", sh is not None and sh["dup_per_real"] == mk["expect_dup_per_real_at_end"], sh and sh["dup_per_real"], f"the shim ends with {mk['expect_dup_per_real_at_end']} duplicates per real frame")
        if "min_drop_ratio" in mk:   # legacy key (the mode dropped repeats until 2026-11-24): now nothing may be dropped
            chk("fix_on_nothing_dropped", sh is not None and sh["dups_seen"] > 0 and sh["dups_dropped"] == 0, sh, "repeats are seen and none is dropped (the mode only frees waits)")
        if "min_free_per_release" in mk:
            chk("fix_on_free_per_release", sh is not None and sh["free_waits"] >= mk["min_free_per_release"] * max(sh["releases"], 1), sh, f"free waits >= {mk['min_free_per_release']} x paced releases")
        if mk.get("expect_nothing_dropped"):
            chk("fix_on_nothing_dropped", sh is not None and sh["dups_seen"] > 0 and sh["dups_dropped"] == 0, sh, "repeats are seen and none is dropped (the mode only frees waits)")
        if mk.get("fix") == "on_untouched":   # knob ON, a client whose every submit releases an image (OFXR's generated pictures): by the runtime's facts no repeat, the mode stays out
            chk("fix_on_untouched", sh is not None and sh["fix"] == "on" and sh["dups_dropped"] == 0 and sh["free_waits"] == 0, sh, "knob ON, every submit released an image: nothing dropped, no free wait (as with the knob off)")
            wr = (M.get("wait_after_real") or {}).get("p50_ms")
            chk("fix_on_second_wait_paced", wr is not None and wr >= mk.get("min_second_wait_ms", 1.0), wr, f"second wait still blocks (>= {mk.get('min_second_wait_ms', 1.0)} ms p50), as with the knob off")
        if mk.get("fix") == "on_nodup":
            chk("fix_on_normal_game_untouched", sh is not None and sh["fix"] == "on" and sh["dups_dropped"] == 0 and sh["free_waits"] == 0, sh, "knob ON with a game that does not resubmit: nothing dropped, no free wait (the fix does not act)")
        if mk.get("fix") == "on" and generic:
            chk("fix_on_nothing_dropped", sh is not None and sh["fix"] == "on" and sh["dups_seen"] > 0 and sh["dups_dropped"] == 0, sh, "knob on: the repeats are seen and every one is published (the mode only frees waits, since 2026-11-24)")
            chk("fix_on_free_waits", sh is not None and sh["free_waits"] >= mk.get("min_free_wait_ratio", 0.8) * max(sh["releases"], 1), sh, f"knob on: free waits >= {mk.get('min_free_wait_ratio', 0.8)} x paced releases")
            wr = (M.get("wait_after_real") or {}).get("p50_ms")
            chk("fix_on_second_wait_free", wr is not None and wr <= mk.get("max_second_wait_ms", 1.0), wr, f"second wait returns at once (<= {mk.get('max_second_wait_ms', 1.0)} ms p50)")
        if "min_real_fps" in mk:
            part = M.get("steady") or M.get("before_switch") or {}
            chk("modsim_real_fps", (part.get("fps") or 0) >= mk["min_real_fps"], part.get("fps"), f">= {mk['min_real_fps']} real fps")
        if "max_gap_ms" in mk:
            for nm in ("steady", "before_switch", "after_switch", "before_stop", "after_stop"):
                part = M.get(nm)
                if part:
                    chk("modsim_gap_" + nm, part["max"] <= mk["max_gap_ms"], part["max"], f"longest real-frame gap <= {mk['max_gap_ms']} ms")
        if "min_fps_after_stop" in mk:
            part = M.get("after_stop") or {}
            chk("modsim_fps_after_stop", (part.get("fps") or 0) >= mk["min_fps_after_stop"], part.get("fps"), f">= {mk['min_fps_after_stop']} real fps once the duplicates stopped")
        if "max_spacing_stdev_ms" in mk:
            for nm in ("steady", "before_switch", "after_switch"):
                part = M.get(nm)
                if part:
                    chk("modsim_spacing_" + nm, part["stdev"] <= mk["max_spacing_stdev_ms"], part["stdev"], f"real-frame spacing stdev <= {mk['max_spacing_stdev_ms']} ms")
    if "shim_gpu" in ck:   # the shim's GPU-completion counters (lib_analyse a["shim_gpu"]); min_over_50ms proves the run reached the case it tests
        g, gk = a.get("shim_gpu"), ck["shim_gpu"]
        chk("shim_gpu_counters_present", g is not None, g, "the shim's pacing line with its GPU-completion counters (a shim from 2.0.1's code review on)")
        if g:
            for key, name, cmp in (("min_over_50ms", "over_50ms", ">="), ("max_over_50ms", "over_50ms", "<="), ("max_unfinished", "unfinished", "<="), ("max_no_slot", "no_slot", "<=")):
                if key in gk:
                    v = g[name]
                    chk(f"shim_gpu_{key}", v >= gk[key] if cmp == ">=" else v <= gk[key], v, f"{cmp} {gk[key]}")
    if ck.get("identity") and "identity" in a:
        I = a["identity"]; ik = ck["identity"]
        chk("identity_truth_present", I is not None and I["all"]["submits"] >= ik.get("min_submits", 300), I and I["all"]["submits"],
            f">= {ik.get('min_submits', 300)} submits with the app's truth columns (xr_modsim with the identity matrix)")
        if I is not None:
            W = I["window"]; w = max(W["submits"], 1)
            for key, (lo, hi) in ik.get("shape", {}).items():   # the run produced the shape it is named after: fraction of submits per class
                v = round(W.get(key, 0) / w, 3)
                chk(f"identity_shape.{key}", lo <= v <= hi, v, f"{lo} <= {key} / submits <= {hi}")
            if ik.get("signal", True):   # H1a: VDXR's "released nothing" equals the app's truth, frame for frame in count
                Vx = I.get("vdxr")
                tol = max(ik.get("signal_tol", 3), 0.005 * w)
                chk("identity_signal_matches_app", Vx is not None and abs(Vx["resubmits"] - W["no_release"]) <= tol,
                    Vx and {"vdxr_resubmits": Vx["resubmits"], "app_no_release": W["no_release"], "frames": Vx["frames"]},
                    f"VDXR's frames with no image released == the app's submits with no release (+- {tol:.0f}) over the same {w} frames")
            S = I.get("shim")
            if "max_dropped_new_pictures_frac" in ik:   # never drop a new picture: dropped share of same-pose submits <= their true-duplicate share
                allowed = (W["true_dup"] / max(W["same_pose"], 1)) + ik["max_dropped_new_pictures_frac"]
                v = round(S["dups_dropped"] / max(S["dups_seen"], 1), 3) if S is not None else None
                chk("identity_no_new_picture_dropped", S is not None and (S["dups_dropped"] == 0 or v <= allowed), S and {"seen": S["dups_seen"], "dropped": S["dups_dropped"], "true_dup_share": round(W["true_dup"] / max(W["same_pose"], 1), 3)},
                    f"dropped / seen <= true duplicates / same-pose submits + {ik['max_dropped_new_pictures_frac']} (a same-pose submit with a new picture is kept)")
            if "min_true_dups_freed_frac" in ik:   # the compatibility mode (since 2026-11-24): every true duplicate published, the wait before it freed
                share = W["true_dup"] / max(W["same_pose"], 1)
                ok = S is not None and S["dups_seen"] > 0 and S["dups_dropped"] == 0 and S["free_waits"] >= ik["min_true_dups_freed_frac"] * share * S["dups_seen"]
                chk("identity_true_dups_freed", ok, S and {"seen": S["dups_seen"], "dropped": S["dups_dropped"], "free_waits": S["free_waits"], "true_dup_share": round(share, 3)},
                    f"nothing dropped, free waits >= {ik['min_true_dups_freed_frac']} x the true duplicates among the same-pose submits")
            if "max_wait_rate_hz" in ik:   # no spin: the app's xrWaitFrame returns stay at the display rate (inside the pause when there is one)
                v = I.get("pause_wait_rate_hz", I.get("wait_rate_hz"))
                chk("identity_waits_paced", v is not None and v <= ik["max_wait_rate_hz"], v, f"<= {ik['max_wait_rate_hz']} xrWaitFrame returns per second"
                    + (" inside the pause" if "pause_wait_rate_hz" in I else ""))
            if "max_free_waits" in ik:
                chk("identity_free_waits", S is not None and S["free_waits"] <= ik["max_free_waits"], S and S["free_waits"], f"<= {ik['max_free_waits']} free waits")
            if ik.get("stamp") is not None:   # plan 5b: each picture reaches the client under the pose it was rendered with
                st, sk = a.get("identity_stamp") or {}, ik["stamp"]
                b, af = st.get("before") or {}, st.get("after") or {}
                chk("identity_stamp_decoded", st.get("frames", 0) >= sk.get("min_frames", 300), st and {k: st.get(k) for k in ("frames", "decoded", "received", "unknown_ids", "no_client_yaw")},
                    f">= {sk.get('min_frames', 300)} received frames with a decoded picture id and the client's yaw for their timestamp")
                chk("identity_stamp_clean_before_change", b.get("frames", 0) > 0 and b.get("share", 1) <= sk.get("max_before_share", 0.005), b,
                    f"before the late shapes: <= {sk.get('max_before_share', 0.005)} of the frames show a picture under another pose (> {st.get('threshold_rad', 0.002)} rad)")
                if "max_after_share" in sk:   # rows whose shape no arm can fix (one eye released) leave it out: the numbers are in the analysis
                    chk("identity_stamp_matches_picture", af.get("frames", 0) > 0 and af.get("share", 1) <= sk["max_after_share"], af,
                        f"after the late shapes: <= {sk['max_after_share']} of the frames show a picture under another pose")
                if "min_extra_shown_frac" in sk:   # exact where identity_no_new_picture_dropped is aggregate: each new same-pose picture by its id
                    dr, sh = st.get("extra_drawn", 0), st.get("extra_shown", 0)
                    chk("identity_new_pictures_shown", dr > 0 and sh >= sk["min_extra_shown_frac"] * dr, {"drawn": dr, "reached_client": sh},
                        f">= {sk['min_extra_shown_frac']} of the new pictures drawn under the previous poses reach the client (decoded ids)")
    if "shim_submit_mode" in ck and h and h.get("shim"):
        chk("shim_submit_mode", h["shim"].get("submit_mode") == ck["shim_submit_mode"], h["shim"].get("submit_mode"), ck["shim_submit_mode"])
    if "gray_patch" in ck:
        k = a.get("counter") or {}
        v = k.get("gray_patch_median")
        lo, hi = ck["gray_patch"]
        chk("gray_patch", v is not None and lo <= v <= hi, v, f"[{lo},{hi}] (linear 0.5 -> sRGB 188 -> decoded gray)")
    if ck.get("counter_readback"):
        k = a.get("counter") or {}
        chk("counter_decoded_all", bool(k) and k.get("aligned"), f"{k.get('decoded')} decoded vs {k.get('client_rows')} received", "equal, >0")
        chk("counter_matches_host_frame_for_timestamp", bool(k) and k.get("mapped_to_host_rows", 0) > 0 and k.get("mismatches", 1) == 0,
            f"{k.get('mismatches')} mismatches / {k.get('mapped_to_host_rows')} mapped", "0 mismatches: decoded frame number == host frame sent with that timestamp")
        chk("counter_strictly_increasing", bool(k) and k.get("strictly_increasing"), {"first": k.get("first"), "last": k.get("last")}, True)
    if "max_encode_ms_p95" in ck and h and h.get("encoder"):
        em = h["encoder"].get("encode_ms") or {}
        v = em.get("p95")
        if v is None or not em.get("n", 1):   # no encode was timed: a p95 of 0 over no sample is no measurement
            missing("encode_ms_p95", "the host timed no encode (encode_ms absent, or over 0 frames)")
        else:
            chk("encode_ms_p95", v <= ck["max_encode_ms_p95"], round(v, 2), f"<={ck['max_encode_ms_p95']}")
    if ck.get("content_integrity"):
        i = a.get("integrity")
        tol = ck.get("max_unknown_frame_ratio", 0.0)
        ratio = (i["unknown_frames"] / i["client_frames"]) if i and i["client_frames"] else 1.0
        chk("content_integrity", i is not None and i["client_frames"] > 0 and ratio <= tol, {**(i or {}), "unknown_ratio": round(ratio, 4)},
            f"unknown (not bit-identical to a source frame) ratio <= {tol}")
    return out
