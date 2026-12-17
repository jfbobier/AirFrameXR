"""analyse(scenario, result folder): the analysis dict (analysis.json) from a run's artifacts, and the analyse_* functions it is made of (pacing,
display, pipeline, frame generation, field of view, mirror, layers, QP map, the calibration tools, mod-loop mimic, frame identity). Part of harness/lib.py."""
import json, math, re, subprocess
from pathlib import Path
import mathutil
from lib_builder import (FFMPEG, sh)
from lib_artifacts import (jload, report_from_stdout, ffprobe_props, win, framemd5, source_md5, read_counters, fov_vars, stamp_points,
    read_stamps_at, PHASE_FRAMES, layer_expectations, idle_rgb, is_idle_px, lead_idle_frames, read_rgb_at, qp_map_expected, region_detail, stream_file)

# the tail of the shim's pacing line (ovrshim/driver.cpp, 2.0.1 code review); harness_selftest.py checks it still matches the shim's format string
SHIM_GPU_RE = re.compile(r"GPU completions over 50 ms (\d+), frames not sent: GPU unfinished (\d+), no free slot (\d+)")


def stream_built(outdir):
    """The host's `stream_built` event (2.0.3: the encoder is built once per streamer session, from the session's settings), or None (an older host)."""
    p = outdir / "host_stdout.txt"
    if p.exists():
        for line in open(p, errors="replace"):
            if '"stream_built"' in line:
                try:
                    return json.loads(line)["data"]
                except (ValueError, KeyError):
                    pass
    return None


def negotiated_cfg(outdir):
    """The stream the oracles expect, under openvr_config's key names (the oracles' own vocabulary): since 2.0.3 the host's `stream_built`
    event (a headset that negotiates another stream gets none, so the built stream is the one streamed); for an older host, what ALVR
    persisted after negotiating with the client, with the foveation geometry that ALVR zeroed (foveation off) filled from the session's
    foveation settings, as the host did."""
    b = stream_built(outdir)
    if b:
        return {"eye_resolution_width": b["eye_width"], "eye_resolution_height": b["eye_height"], "target_eye_resolution_width": b["eye_width"],
                "target_eye_resolution_height": b["eye_height"], "refresh_rate": b["fps"], "enable_foveated_encoding": b["foveated"],
                "codec": {"hevc": 1, "av1": 2}.get(str(b["codec"]).lower(), 1),
                **{"foveation_" + k: b[k] for k in ("center_size_x", "center_size_y", "center_shift_x", "center_shift_y", "edge_ratio_x", "edge_ratio_y")}}
    try:
        s = json.load(open(outdir / "host_session_final.json"))
    except (OSError, ValueError):
        s = json.load(open(outdir / "session.json"))
    cfg = dict(s["openvr_config"])
    fs = s.get("session_settings", {}).get("video", {}).get("foveated_encoding", {}).get("content", {})
    for k, sk in (("foveation_center_size_x", "center_size_x"), ("foveation_center_size_y", "center_size_y"), ("foveation_center_shift_x", "center_shift_x"),
                  ("foveation_center_shift_y", "center_shift_y"), ("foveation_edge_ratio_x", "edge_ratio_x"), ("foveation_edge_ratio_y", "edge_ratio_y")):
        if not cfg.get(k) and fs.get(sk):
            cfg[k] = fs[sk]
    return cfg


def analyse_dpad(outdir):
    """2.0.3 (docs/PLAN_CONTROLLER_DPAD.md): the d-pad, View and bumpers at every hop. The host's controller model (client_connected), the shim's answer to
    VDXR's HmdModel and its first extra bits (ovrshim.log), the interaction profile VDXR gave the probe (app.log), and the frames in which the probe read each
    of the seven inputs (app_input.csv's last seven columns, XR_PROBE_FRAME_PROFILE=1)."""
    out = {"host_model": None, "shim_models": [], "shim_bits_seen": False, "profiles": [], "seen": {}}
    p = outdir / "host_stdout.txt"
    if p.exists():
        for line in open(p, errors="replace"):
            if '"client_connected"' in line:
                try:
                    out["host_model"] = (json.loads(line).get("data") or {}).get("controller_model")
                except ValueError:
                    pass
    p = outdir / "ovrshim.log"
    if p.exists():
        t = p.read_text(errors="replace")
        out["shim_models"] = [int(m) for m in re.findall(r"VDXR asked HmdModel: (\d+)", t)]
        out["shim_bits_seen"] = "d-pad / View / bumper bits arrive" in t
    p = outdir / "app.log"
    if p.exists():
        out["profiles"] = re.findall(r"interaction profile, left hand: (\S+)", p.read_text(errors="replace"))
    p = outdir / "app_input.csv"
    if p.exists():
        hdr, rows = read_csv(p)
        names = ["dpad_up", "dpad_down", "dpad_left", "dpad_right", "view", "bumper_l", "bumper_r"]
        for n in names:
            if hdr and n in hdr:
                i = hdr.index(n)
                out["seen"][n] = sum(1 for r in rows if len(r) > i and r[i] == "1")
    return out


def analyse_mirror(sc, outdir):
    """The desktop mirror (tools/mirrordesktop, an OpenXR app): in the decoded stream everything outside the screen is 00FF00 (the headset's alpha), the screen
    straight ahead of the head shows the desktop (not green), and the host did not record the app as a game."""
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    pts = [(30, 30), (ew - 30, eh - 30), (ew + 30, 30), (2 * ew - 30, eh - 30), (ew // 2, eh // 2)]
    frames = read_rgb_at(stream_file(outdir), pts)[20:]
    def green(px): return abs(px[0]) < 45 and px[1] > 205 and abs(px[2]) < 45
    ok = sum(1 for fr in frames if all(green(fr[i]) for i in range(4)) and not green(fr[4]))
    recorded = False
    for line in open(outdir / "host_stdout.txt", errors="replace"):
        if '"game_started"' in line and "mirrordesktop" in line.lower():
            recorded = True
    res = {"frames": len(frames), "ok": ok, "samples": [[list(p) for p in fr] for fr in frames[:2]], "recorded_as_game": recorded}
    if sc["checks"]["mirror"].get("beam"):
        # the controller's beam: the left eye scaled to 160 x 144 (area), a 3 px orange line blends with the green or the desktop into pixels with red > 35 over a strong green
        W, H = 160, 144
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(stream_file(outdir)), "-vf", f"crop={ew}:{eh}:0:0,scale={W}:{H}:flags=area,format=rgb24", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                           capture_output=True, timeout=3600)
        d, n = p.stdout, W * H * 3
        counts = []
        for o in range(0, len(d) - n + 1, n):
            f = d[o:o + n]
            counts.append(sum(1 for i in range(0, n, 3) if f[i] > 35 and f[i + 1] > 100 and f[i + 2] < 70 and f[i] < 200))
        counts = counts[20:]
        res["beam_frames"] = len(counts); res["beam_ok"] = sum(1 for c in counts if c >= 6); res["beam_pixels_median"] = sorted(counts)[len(counts) // 2] if counts else 0
        log = (outdir / "app.log").read_text(errors="replace") if (outdir / "app.log").exists() else ""
        res["left_takes_beam"] = "the left controller takes the beam" in log and "the right controller takes the beam" not in log
        res["aim_left"] = "aim: left hand" in log
        res["tracked_logged"] = "is tracked" in log; res["pointer_logged"] = "the pointer is on the screen" in log
        res["perf"] = [(float(m.group(1)), float(m.group(2)), float(m.group(3))) for m in re.finditer(r"perf: ([0-9.]+) fps over \d+ frames, the slowest frame's work ([0-9.]+) ms, picture \(capture \+ draw\) ([0-9.]+) ms", log)]
        res["clicks"] = analyse_mirror_clicks(outdir)
    return res


def analyse_fov_restrict(sc, outdir):
    """The field of view the game is told (the launcher's FOV restriction card, shim `fovScale`): what the OpenXR app received at startup (xr_probe's log: the four
    tangents per eye from xrLocateViews and the recommended size from xrEnumerateViewConfigurationViews) against the headset's views (the host's views_config event)
    and the restriction, and the decoded stream: the margin the game does not render is black, the stream still covers the headset's whole view."""
    cfgk = sc["checks"]["fov_restrict"]
    out = {}
    last_decl = "declared" in cfgk   # 1.4 (the box sent to the headset app): the headset declares it after its first declaration; take the last one
    headset = host_views_fov(outdir, last=last_decl)
    if last_decl and headset:
        d = cfgk["declared"]   # outer, inner, upper, lower; the right eye mirrored
        want = [d[0], d[1], d[2], d[3], d[1], d[0], d[2], d[3]]
        out["declared_err"] = round(max(abs(a - b) for a, b in zip(headset, want)), 4)
    if "override" in cfgk and headset:   # the streamer's override, tangents: per edge a fraction of the headset's (averaged over the two eyes), at most 1, at least a fifth
        cl = [(headset[0] + headset[5]) / 2, (headset[1] + headset[4]) / 2, (headset[2] + headset[6]) / 2, (headset[3] + headset[7]) / 2]
        s = [1.0 if v + 0.005 >= c else max(0.2, v / c) for v, c in zip(cfgk["override"], cl)]
    else:
        s = [p / 100.0 for p in cfgk.get("scale", [100, 100, 100, 100])]   # outer, inner, upper, lower
    out["scale"] = s
    log = (outdir / "app.log").read_text(errors="replace") if (outdir / "app.log").exists() else ""
    got = {}
    pos = {}
    for m in re.finditer(r"view fov tan eye (\d): L ([0-9.]+) R ([0-9.]+) U ([0-9.]+) D ([0-9.]+)(?: pos ([-0-9.]+) ([-0-9.]+) ([-0-9.]+))?", log):
        got[int(m.group(1))] = [float(m.group(k)) for k in range(2, 6)]
        if m.group(6) is not None:
            pos[int(m.group(1))] = [float(m.group(k)) for k in range(6, 9)]
    if len(pos) == 2:   # the eye distance the app got (xr_probe logs the view positions with the first view fov line)
        out["app_ipd_m"] = round(sum((a - b) ** 2 for a, b in zip(pos[0], pos[1])) ** 0.5, 4)
    rec = re.search(r"views: \d+, recommended (\d+)x(\d+)", log)
    out["host_events"] = sum(1 for line in open(outdir / "host_stdout.txt", errors="replace") if '"event":"fov_restrict"' in line.replace(' ', ''))
    out["headset_fov"], out["app_fov"], out["recommended"] = headset, got, (int(rec.group(1)), int(rec.group(2))) if rec else None
    if not headset or len(got) < 2 or not rec:
        out["error"] = "no views_config / views_placeholder event / no view fov line / no recommended size in the app log"
        return out
    exp = []
    for e in range(2):
        L, R, U, D = headset[4 * e:4 * e + 4]
        l, r = (s[0], s[1]) if e == 0 else (s[1], s[0])
        exp.append([L * l, R * r, U * s[2], D * s[3]])
    out["expected_fov"] = exp
    out["fov_max_err"] = max(abs(g - x) for e in range(2) for g, x in zip(got[e], exp[e]))
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    wr = sum((exp[e][0] + exp[e][1]) / (headset[4 * e] + headset[4 * e + 1]) for e in range(2)) / 2
    hr = sum((exp[e][2] + exp[e][3]) / (headset[4 * e + 2] + headset[4 * e + 3]) for e in range(2)) / 2
    even = lambda v: max(64, (int(v + 0.5) + 1) // 2 * 2)   # std::lround: half away from zero
    q = min(1.0, max(0.0, float(cfgk.get("quality", 0.0))))   # render quality: from the floor (the stream's density over the smaller view) to the ceiling
    # the ceiling: the stream's eye size, or the panel reference the host passes (`--fov-ceiling`, ipc renderCeiling: the stream fitted to the headset's window), never below the floor (render_size.h)
    cw, ch = (cfgk.get("ceiling") or (ew, eh))
    fw, fh = ew * wr, eh * hr
    cw, ch = max(fw, cw), max(fh, ch)
    out["ceiling"] = (cw, ch)
    out["expected_recommended"] = (even(fw + (cw - fw) * q), even(fh + (ch - fh) * q))
    out["stream_eye"] = (ew, eh)
    # the stream frame: side by side, each eye covers the headset's view; the game's view sits inside it, the rest is black
    pts, want = [], []
    cuts = []
    for e in range(2):
        L, R, U, D = headset[4 * e:4 * e + 4]
        l, r = (s[0], s[1]) if e == 0 else (s[1], s[0])
        cuts.append(((1 - l) * L / (L + R), (1 - r) * R / (L + R)))
    # a column along the top and bottom that is inside both eyes' views and clear of the probe's counter bar (16 blocks of 64 px along the top of its view)
    lo, hi = max(c[0] for c in cuts) + 16 * 64 / ew + 0.02, 1 - max(c[1] for c in cuts) - 0.02
    col = (lo + hi) / 2 if lo < hi else 0.5
    for e in range(2):
        L, R, U, D = headset[4 * e:4 * e + 4]
        l, r = (s[0], s[1]) if e == 0 else (s[1], s[0])
        cut = [(1 - l) * L / (L + R), (1 - r) * R / (L + R), (1 - s[2]) * U / (U + D), (1 - s[3]) * D / (U + D)]   # left, right, top, bottom shares of the eye
        x0 = e * ew
        for side, c in enumerate(cut):
            if c < 0.03:
                continue
            # the middle of the margin (black), and two depths just inside the game's view (content: the probe's picture is not bright everywhere at its very edge,
            # an asymmetric rectangle read 93 % with one depth at 2 %, so a point counts as content when either depth is lit)
            m_, i_, j_ = c / 2, c + 0.02, c + 0.05
            if side == 0: pts += [(x0 + int(m_ * ew), eh // 2), (x0 + int(i_ * ew), eh // 2), (x0 + int(j_ * ew), eh // 2)]
            elif side == 1: pts += [(x0 + ew - 1 - int(m_ * ew), eh // 2), (x0 + ew - 1 - int(i_ * ew), eh // 2), (x0 + ew - 1 - int(j_ * ew), eh // 2)]
            elif side == 2: pts += [(x0 + int(col * ew), int(m_ * eh)), (x0 + int(col * ew), int(i_ * eh)), (x0 + int(col * ew), int(j_ * eh))]
            else: pts += [(x0 + int(col * ew), eh - 1 - int(m_ * eh)), (x0 + int(col * ew), eh - 1 - int(i_ * eh)), (x0 + int(col * ew), eh - 1 - int(j_ * eh))]
            want.append((e, side, round(c, 3)))
    out["margins"] = want
    # the probe's one-pixel checkerboard (64 x 64 at game pixel 1152,0 of the left eye) mapped into the stream through the restriction: its contrast tells
    # whether the composition averaged a denser game render (render quality above 0) or passed a 1:1 render through (ovrshim ReprojectPS.hlsl)
    if rec and "checker:" in log and "drawn" in log.split("checker:")[1][:40]:
        gw, gh = out["recommended"]
        L0, R0, U0, D0 = headset[0:4]
        cutL, cutR, cutT, cutB = (1 - s[0]) * L0 / (L0 + R0), (1 - s[1]) * R0 / (L0 + R0), (1 - s[2]) * U0 / (U0 + D0), (1 - s[3]) * D0 / (U0 + D0)
        sx, sy = (1 - cutL - cutR) * ew / gw, (1 - cutT - cutB) * eh / gh     # stream pixels per game pixel
        x0, y0 = cutL * ew + 1152 * sx, cutT * eh                           # the block's top-left in the stream
        cpts = [(int(x0 + (8 + 11 * i) * sx), int(y0 + (8 + 11 * j) * sy)) for i in range(5) for j in range(5)]   # a 5 x 5 grid well inside the block; an ODD step: at 1:1 the points alternate between the checkerboard's two colours (an even step reads one colour only: std 0 on a perfect checkerboard)
        cfr = read_rgb_at(stream_file(outdir), cpts, win=1)
        vals = [0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2] for fr in cfr[max(30, lead_idle_frames(cfr, idle_rgb(sc))):] for px in fr]
        if vals:
            m = sum(vals) / len(vals)
            out["checker"] = {"mean": round(m, 1), "std": round((sum((v - m) ** 2 for v in vals) / len(vals)) ** 0.5, 1), "stream_px_per_game_px": (round(sx, 3), round(sy, 3)), "samples": len(vals)}
    if pts:
        frames = read_rgb_at(stream_file(outdir), pts)
        # past the waiting picture (green, before the app's first frame: its margins are not black and are not the app's) and the first 30 frames
        out["idle_frames"] = lead_idle_frames(frames, idle_rgb(sc))
        frames = frames[max(30, out["idle_frames"]):]
        lum = lambda px: 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
        black_ok = content_ok = 0
        for fr in frames:
            black_ok += sum(1 for k in range(0, len(pts), 3) if lum(fr[k]) < 16)
            content_ok += sum(1 for k in range(1, len(pts), 3) if lum(fr[k]) >= 16 or lum(fr[k + 1]) >= 16)
        n = max(1, len(frames) * len(want))
        out["margin_black_frac"], out["inside_content_frac"], out["frames"] = round(black_ok / n, 3), round(content_ok / n, 3), len(frames)
    return out


def analyse_handover(sc, outdir):
    """The desktop mirror holding the headset when a game starts (checks.handover): the mirror must see the shim's signal and leave within a couple of seconds, the engine must
    end the mirror's run and start the game's (not count the game as the mirror), and the game must keep the headset after the mirror is gone."""
    import datetime
    def stamp(line):
        m = re.match(r"(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+)", line)
        return datetime.datetime.strptime(m.group(1), "%Y-%m-%d %H:%M:%S.%f").timestamp() if m else None
    res = {}
    mlog = (outdir / "app.log").read_text(errors="replace").splitlines() if (outdir / "app.log").exists() else []
    sig = next((stamp(l) for l in mlog if "a game is starting" in l), None)
    end = next((stamp(l) for l in mlog if "ending after" in l), None)
    res["signal_seen"] = sig is not None
    res["forced_out"] = any("leaving anyway" in l for l in mlog)
    res["leave_s"] = round(end - sig, 2) if sig is not None and end is not None else None
    res["mirror_rc"] = (outdir / "app.rc").read_text().strip() if (outdir / "app.rc").exists() else None
    res["game_rc"] = (outdir / "app2.rc").read_text().strip() if (outdir / "app2.rc").exists() else None
    sl = (outdir / "ovrshim2.log").read_text(errors="replace") if (outdir / "ovrshim2.log").exists() else ""
    res["shim_told_mirror"] = "told the desktop mirror to leave" in sl
    res["shim_access_denied"] = "refused access" in sl
    order = []
    for line in open(outdir / "host_stdout.txt", errors="replace"):
        for ev in ("game_started", "game_ended"):
            if f'"{ev}"' in line:
                m = re.search(r'"exe":\s*"([^"]+)"', line)
                if m: order.append((ev, m.group(1).lower()))
    res["events"] = order
    mi = [i for i, (e, x) in enumerate(order) if x.startswith("mirrordesktop") and e == "game_ended"]
    gi = [i for i, (e, x) in enumerate(order) if x.startswith("xr_probe") and e == "game_started"]
    res["mirror_run_ended_before_game_started"] = bool(mi and gi and mi[0] < gi[0])
    gl = (outdir / "app2.log").read_text(errors="replace") if (outdir / "app2.log").exists() else ""
    res["game_ran"] = "PASS" in gl or res["game_rc"] == "0"
    return res


def analyse_handover_chain(sc, outdir):
    """The mirror comes back between games (the streamer restarts it a moment after a game ends) and a game starts again while it runs (checks.handover_chain), the report from
    the field where the second game never took the headset from the mirror. Every mirror instance (app.log for the first, appN.log for the later ones) must see the signal of the
    app that starts after it and leave within max_leave_s without the fallback; the engine must end each mirror's run before it starts the next app's, in order; the last app must run."""
    import datetime
    def stamp(line):
        m = re.match(r"(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+)", line)
        return datetime.datetime.strptime(m.group(1), "%Y-%m-%d %H:%M:%S.%f").timestamp() if m else None
    chain = [("app", "app.log", "mirrordesktop")] + [(f"app{i + 2}", f"app{i + 2}.log", t.get("exe", "xr_probe")) for i, t in enumerate([sc["app"]["then"]] if isinstance(sc["app"]["then"], dict) else sc["app"]["then"])]
    res = {"mirrors": [], "apps": [c[2] for c in chain]}
    for i, (n, logf, exe) in enumerate(chain):
        if exe != "mirrordesktop" or i == len(chain) - 1:
            continue
        mlog = (outdir / logf).read_text(errors="replace").splitlines() if (outdir / logf).exists() else []
        sig = next((stamp(l) for l in mlog if "a game is starting" in l), None)
        end = next((stamp(l) for l in mlog if "ending after" in l), None)
        told = (outdir / f"ovrshim{i + 2}.log").read_text(errors="replace") if (outdir / f"ovrshim{i + 2}.log").exists() else ""   # the shim of the app that started right after this mirror
        res.setdefault("waits", []).append({"app": n, "waited_s": next((float(m.group(1)) for l in mlog for m in [re.search(r"the other app left after ([\d.]+) s", l)] if m), None)})
        res["mirrors"].append({"app": n, "via_scan": any("a game is starting (" in l for l in mlog), "signal_seen": sig is not None, "forced_out": any("leaving anyway" in l for l in mlog), "leave_s": round(end - sig, 2) if sig and end else None,
                               "rc": (outdir / f"{n}.rc").read_text().strip() if (outdir / f"{n}.rc").exists() else None, "shim_told_mirror": "told the desktop mirror to leave" in told,
                               "shim_access_denied": "refused access" in told, "perf_slowest_ms_max": max([float(m.group(1)) for l in mlog for m in [re.search(r"slowest frame's work ([\d.]+) ms", l)] if m] or [0.0])})
    order = []
    for line in open(outdir / "host_stdout.txt", errors="replace"):
        for ev in ("game_started", "game_ended"):
            if f'"{ev}"' in line:
                m = re.search(r'"exe":\s*"([^"]+)"', line)
                if m: order.append((ev, m.group(1).lower()))
    res["events"] = order
    # every mirror run must be recorded as ended before the next different app is recorded as started (a mirror that stays is "ended" only when the harness kills the run)
    ok, seen_mirror_end, pending_mirror = True, 0, False
    for e, x in order:
        if x.startswith("mirrordesktop"):
            pending_mirror = (e == "game_started")
            seen_mirror_end += (e == "game_ended")
        elif e == "game_started" and pending_mirror:
            ok = False   # an app started while a mirror's run was still open: the engine did not switch
    res["engine_switched_every_time"] = ok
    res["mirror_runs_ended"] = seen_mirror_end
    last = chain[-1]
    gl = (outdir / f"{last[0]}.log").read_text(errors="replace") if (outdir / f"{last[0]}.log").exists() else ""
    rc = (outdir / f"{last[0]}.rc").read_text().strip() if (outdir / f"{last[0]}.rc").exists() else None
    res["last_app_ran"] = "PASS" in gl or rc == "0"
    res["last_app_rc"] = rc
    return res


def analyse_eye_colors(sc, outdir):
    """checks.eye_colors (single-pass stereo / MSAA probes, XR_PROBE_ARRAY / XR_PROBE_MSAA): xr_probe clears the left eye to linear 0.02 grey and the
    right eye with 0.1 more blue, and draws its counter only in the left eye's top rows. A background point low in each eye tells a right eye
    that shows its own slice (bluer than the left) from a black, swapped or duplicated eye."""
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    pts = [(ew // 2, (eh * 3) // 4), (ew + ew // 2, (eh * 3) // 4)]
    frames = read_rgb_at(stream_file(outdir), pts)[20:]
    ck = sc["checks"]["eye_colors"]
    need_db, max_drg = ck.get("min_blue_diff", 15), ck.get("max_rg_diff", 12)

    def ok(fr):
        (lr, lg, lb), (rr, rg, rb) = fr
        return rb - lb >= need_db and abs(rr - lr) <= max_drg and abs(rg - lg) <= max_drg

    def med(k, c):
        return sorted(fr[k][c] for fr in frames)[len(frames) // 2] if frames else None

    return {"frames": len(frames), "ok": sum(1 for fr in frames if ok(fr)), "left_median_rgb": [med(0, c) for c in range(3)],
            "right_median_rgb": [med(1, c) for c in range(3)], "points": [list(p) for p in pts]}


def analyse_vdxr_trace(outdir):
    """The shim's `app frames (VDXR)` line (ovrshim_Trace from the AirFrameXR fork of VDXR, docs/ARCHITECTURE.md): the last one carries the
    cumulative counters. None when the line is absent (a VDXR build without the channel, or no debug log)."""
    sl = Path(outdir) / "ovrshim.log"
    if not sl.exists():
        return None
    last = None
    for line in sl.read_text(errors="replace").splitlines():
        m = re.search(r"app frames \(VDXR\): (\d+), resubmitted with no new picture (\d+), discarded (\d+); swapchain slices (\d+) "
                      r"\(newly released (\d+), copied into a second swapchain (\d+), copy skipped as unchanged (\d+)\); "
                      r"xrWaitFrame return -> xrEndFrame ms p50 ([0-9.]+) p95 ([0-9.]+), xrBeginFrame -> xrEndFrame ms p50 ([0-9.]+) p95 ([0-9.]+)", line)
        if m:
            last = m
    if not last:
        return None
    g = [last.group(i) for i in range(1, 12)]
    r = dict(zip(("frames", "resubmits", "discarded", "slices", "released", "copied", "unchanged"), map(int, g[:7])))
    r.update(dict(zip(("wait_to_end_p50", "wait_to_end_p95", "begin_to_end_p50", "begin_to_end_p95"), map(float, g[7:]))))
    f = max(r["frames"], 1)
    r.update({"copied_per_frame": round(r["copied"] / f, 3), "unchanged_per_frame": round(r["unchanged"] / f, 3),
              "released_per_frame": round(r["released"] / f, 3), "slices_per_frame": round(r["slices"] / f, 3), "resubmit_frac": round(r["resubmits"] / f, 3)})
    return r


def analyse_mirror_clicks(outdir):
    """The mock client's scripted controller (controllers.csv: trigger, grip, A, B per sample with the wall-clock time it was sent) against what the app decided
    (mirror_events.csv: left/right button edges, double clicks, with the wall-clock time of the decision). Per kind: the expected edges (the same hysteresis the app
    uses), how many the app reported, and the delay from the sample to the event."""
    import csv, bisect
    cf, ef = outdir / "controllers.csv", outdir / "mirror_events.csv"
    if not cf.exists() or not ef.exists():
        return {"error": "no controllers.csv / mirror_events.csv"}
    rows = list(csv.DictReader(open(cf)))
    ev = {}
    for r in csv.DictReader(open(ef)):
        ev.setdefault(r["event"], []).append(int(r["wall_ns"]))
    exp = {"left_down": [], "left_up": [], "double_click": [], "recentre": []}
    left = grip = False; prev = {"r": False, "x": False}   # per hand: the app's rule (mirrordesktop prim[h] = primary || secondary of that hand): A and B alike on the right, X (and Y) on the left
    for r in rows:
        w = int(r["wall_ns"]); trig = float(r["trigger_r"]); sq = float(r["squeeze_r"])
        l = trig > (0.15 if left else 0.3)
        g = sq > (0.3 if grip else 0.7)   # a grip: down at 0.7, up under 0.3; the press recentres the screen
        if l != left: exp["left_down" if l else "left_up"].append(w)
        if g and not grip: exp["recentre"].append(w)
        for k, now in (("r", r["a_r"] == "1" or r["b_r"] == "1"), ("x", r["x_l"] == "1")):   # one double click per hand, on the press: A and B together are one, B taking over from A (no gap) is none
            if now and not prev[k]: exp["double_click"].append(w)
            prev[k] = now
        left, grip = l, g
    t0 = int(rows[0]["wall_ns"]) if rows else 0; t1 = int(rows[-1]["wall_ns"]) if rows else 0
    out = {}
    for k, xs in exp.items():
        xs = [x for x in xs if t0 + 1.0e9 < x < t1 - 1.0e9]   # not the first or last second (the stream and the app start and end)
        obs = sorted(ev.get(k, []))
        lat = []
        for x in xs:
            i = bisect.bisect_left(obs, x - 20_000_000)
            lat.append((obs[i] - x) / 1e6 if i < len(obs) else None)
        got = [l for l in lat if l is not None and l <= 400]
        out[k] = {"expected": len(xs), "matched": len(got), "latency_ms": sorted(got), "observed": len(obs)}
    return out


def analyse_views_file(outdir):
    """2.0.5 (audit 2026-12-17 Q1): the views file the host left for the next start (host_cfg/airframexr_views.json, fetched as host_views_final.json):
    its last views, its own views (own_fov_tan: declared with no box sent) and the box sent when the last ones were declared (sent_box), each as one box
    (outer, inner, upper, lower: the eyes averaged, the right eye mirrored)."""
    f = outdir / "host_views_final.json"
    if not f.exists():
        return {"error": "the host left no views file (host_cfg/airframexr_views.json)"}
    try:
        v = json.loads(f.read_text(encoding="utf-8-sig"))
    except Exception as e:
        return {"error": f"views file unreadable: {e}"}
    def box(k):
        x = v.get(k)
        return [round((x[0] + x[5]) / 2, 4), round((x[1] + x[4]) / 2, 4), round((x[2] + x[6]) / 2, 4), round((x[3] + x[7]) / 2, 4)] if isinstance(x, list) and len(x) == 8 else None
    return {"last": box("fov_tan"), "own": box("own_fov_tan"), "sent_box": v.get("sent_box")}


def analyse_trace_gaps(outdir):
    """2.0.5 (audit 2026-12-17 L2): the host's measurement rows that did not reach their files (encoder_stats `trace_gaps`, present only when some did not:
    dropped = the writer's queue full or no writer, lost = a file not created or not written), the largest over the run's windows."""
    windows, worst = 0, {"dropped": 0, "lost": 0}
    for line in open(outdir / "host_stdout.txt", errors="replace"):
        if '"encoder_stats"' not in line:
            continue
        try:
            d = json.loads(line)["data"]
        except Exception:
            continue
        windows += 1
        g = d.get("trace_gaps") or {}
        for k in worst:
            worst[k] = max(worst[k], int(g.get(k, 0) or 0))
    return {"windows": windows, **worst, "gaps": worst["dropped"] + worst["lost"]}


def host_views_fov(outdir, last=False):
    """The views the host published to the shim (host_stdout.txt): its views_config events (the headset's real views); without any, its views_placeholder ones
    (1.4.0-pre.2: views with both eyes at one point, as the mock client's default +-45 degrees; the host uses them as is when no box was sent to the headset app
    and no real views came before). The first event's fov_tan, or the last one with `last`; None without either."""
    real, stand_in = [], []
    for line in open(outdir / "host_stdout.txt", errors="replace"):
        for key, acc in (('"views_config"', real), ('"views_placeholder"', stand_in)):
            if key in line:
                try:
                    acc.append(json.loads(line)["data"]["fov_tan"])
                except Exception:
                    pass
    got = real or stand_in
    return (got[-1] if last else got[0]) if got else None


def analyse_fg(hs, host_fps=None):
    """Frame generation: what it cost and what it delivered, from the host's fg_perf events (one per window of about 10 s; `gen` is nvh_fg_stats: counters
    and the generator's GPU times as averages over the run: flow = the motion search per rendered frame (prep + optical-flow engine, at the flow size),
    synth = one output pass per displayed frame at the full side-by-side frame). The steady windows are those where the app ran and outputs went out,
    after the first one (the start). gpu_ms_per_s = flow_ms x pairs/s + synth_ms x outputs/s: the GPU time the generator takes from the game each second
    (the passes run on the shaders; only the flow engine itself is separate hardware). Per-Mpx costs compare sizes: a preset's cost should follow its
    pixels (1.4's Balanced is about 2x 1.3's sizing, Sharp about 3.6x)."""
    ev = []
    for l in hs.splitlines():
        if '"event":"fg_perf"' in l:
            try:
                e = json.loads(l)
                ev.append((float(e.get("t_ms", 0)), e["data"]))
            except Exception:
                pass
    if not ev:
        return None
    idx = [k for k, (_, d) in enumerate(ev) if k > 0 and d.get("app_fps", 0) > 1 and d.get("outputs", 0) > 0]
    if not idx:
        idx = [k for k, (_, d) in enumerate(ev) if d.get("outputs", 0) > 0]
    out = {"windows": len(ev), "steady_windows": len(idx)}
    if not idx:
        out["error"] = "no fg_perf window with outputs"
        return out
    g1 = ev[idx[-1]][1].get("gen") or {}
    g0 = (ev[idx[0] - 1][1].get("gen") or {}) if idx[0] > 0 else {}
    dt = (ev[idx[-1]][0] - (ev[idx[0] - 1][0] if idx[0] > 0 else 0.0)) / 1000.0
    m = re.search(r"frame (\d+)x(\d+)", g1.get("info", ""))
    frame = [int(m.group(1)), int(m.group(2))] if m else None
    flow = g1.get("flow_size") or None
    d = lambda k: (g1.get(k, 0) or 0) - (g0.get(k, 0) or 0)
    pairs_s = d("pairs") / dt if dt > 0 else 0.0
    outs_s = (d("synths") + d("reals")) / dt if dt > 0 else 0.0
    fm, sm = float(g1.get("flow_ms_avg", 0) or 0), float(g1.get("synth_ms_avg", 0) or 0)
    med = lambda k: (sorted(ev[i][1].get(k, 0) for i in idx)[len(idx) // 2])
    out.update({
        "ready": g1.get("ready") == 1, "info": g1.get("info"), "rate": ev[idx[-1]][1].get("rate"),
        "mask_pts": g1.get("mask_pts"), "mask_visible": g1.get("mask_visible"),   # the mask polygon the output pass draws per eye (none: [0, 0], visible [1, 1])
        "frame": frame, "frame_mpx": round(frame[0] * frame[1] / 1e6, 3) if frame else None,
        "flow_size": flow, "flow_mpx": round(flow[0] * flow[1] / 1e6, 3) if flow else None,
        "flow_ms_avg": fm, "synth_ms_avg": sm, "flow_errors": g1.get("flow_errors", 0), "render_errors": g1.get("render_errors", 0),
        "pairs_per_s": round(pairs_s, 2), "outputs_per_s": round(outs_s, 2),
        "synth_share": round(d("synths") / max(1, d("synths") + d("reals")), 3),
        "gpu_ms_per_s": round(fm * pairs_s + sm * outs_s, 2),
        "app_fps_p50": round(med("app_fps"), 2), "stream_fps_p50": round(med("stream_fps"), 2), "stream_fps_min": round(min(ev[i][1].get("stream_fps", 0) for i in idx), 2),
    })
    out["gpu_share"] = round(out["gpu_ms_per_s"] / 1000.0, 4)
    nr = g1.get("neural")
    if isinstance(nr, dict):   # the neural fields' counters (synthesis "neural"); their GPU time is CUDA's, outside flow_ms / synth_ms (gpu_ms_per_s above is D3D11's only)
        # runs over the window, not pairs: x3 runs the network twice per pair (1/3 and 2/3), a corrected camera turn once more (until 2.0.1 this was
        # ms_avg x pairs/s: half the work at x3, code review 2026-12-09)
        n0 = g0.get("neural") if isinstance(g0.get("neural"), dict) else {}
        runs_d = (nr.get("runs", 0) or 0) - (n0.get("runs", 0) or 0)
        runs_s = runs_d / dt if dt > 0 else 0.0
        out["neural"] = {"on": nr.get("on") == 1, "size": nr.get("size"), "runs": nr.get("runs"), "outputs": nr.get("outputs"), "failures": nr.get("failures"),
                         "gpu_ms_avg": nr.get("ms_avg"), "cpu_ms": nr.get("cpu_ms"), "info": nr.get("info"), "synths_total": g1.get("synths"),
                         "runs_per_s": round(runs_s, 2), "runs_per_pair": round(runs_d / d("pairs"), 3) if d("pairs") > 0 else None,
                         "gpu_ms_per_s": round(float(nr.get("ms_avg") or 0) * runs_s, 2)}
    if frame:
        out["synth_ms_per_mpx"] = round(sm / out["frame_mpx"], 4)
    if flow:
        out["flow_ms_per_mpx"] = round(fm / out["flow_mpx"], 4)
    if host_fps:
        out["stream_fps_frac"] = round(out["stream_fps_p50"] / host_fps, 4)
    return out


def analyse_layers(sc, outdir):
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    fov = host_views_fov(outdir)
    if not fov:
        return {"error": "no views_config / views_placeholder event with the field of view in host_stdout.txt"}
    tl, tr, tu, td = fov[0], fov[1], fov[2], fov[3]
    exps = layer_expectations(ew, eh, tl, tr, tu, td, cube=int(sc.get("app", {}).get("layer_test", 0)) == 2)
    stamp_pts = [(64 * i + 32, 32) for i in range(16)]
    pts = stamp_pts + [e[2] for e in exps]
    frames = read_rgb_at(stream_file(outdir), pts)
    results = {}
    for fr in frames:
        stamp = sum((1 << b) for b in range(16) if fr[b][1] > 127)
        if stamp < 1 or stamp > 6 * PHASE_FRAMES:
            continue
        phase, k = (stamp - 1) // PHASE_FRAMES, (stamp - 1) % PHASE_FRAMES
        if not (20 <= k <= 70):
            continue                                      # skip transitions between phases
        for j, (ph, name, pt, exp) in enumerate(exps):
            if ph != phase:
                continue
            r, g, b = fr[16 + j]
            if exp[0] == "rgb":
                ok = all(abs(c - e) <= exp[2] for c, e in zip((r, g, b), exp[1]))
            elif exp[0] == "dark":
                ok = max(r, g, b) < 110
            else:   # notred
                ok = r < 120
            res = results.setdefault(name, {"phase": ph, "n": 0, "ok": 0, "expected": exp, "samples": []})
            res["n"] += 1
            res["ok"] += 1 if ok else 0
            if len(res["samples"]) < 3:
                res["samples"].append((r, g, b))
    return {"decoded_frames": len(frames), "tangents": fov, "points": {n: r for n, r in results.items()}}


def read_frame_classes(path):
    """Classifies every decoded frame by its center pixel: 'G' = pure green (nothing running), 'A' = anything else."""
    vf = "crop=16:16:(iw-16)/2:(ih-16)/2,scale=1:1:flags=area,format=rgb24"
    p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(path), "-vf", vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, timeout=1800)
    d = p.stdout
    out = []
    for i in range(0, len(d) - 2, 3):
        r, g, b = d[i], d[i + 1], d[i + 2]
        out.append("G" if g > 200 and r < 60 and b < 60 else "A")
    return out


def rle(seq, min_run=3):
    """Run-length encode, dropping runs shorter than min_run (stray/transition frames) and merging neighbors."""
    runs = []
    for c in seq:
        if runs and runs[-1][0] == c:
            runs[-1][1] += 1
        else:
            runs.append([c, 1])
    stray = sum(n for c, n in runs if n < min_run)
    kept = [[c, n] for c, n in runs if n >= min_run]
    merged = []
    for c, n in kept:
        if merged and merged[-1][0] == c:
            merged[-1][1] += n
        else:
            merged.append([c, n])
    return merged, stray


def read_csv(path):
    try:
        rows = [l.strip().split(",") for l in open(path).read().splitlines() if l.strip()]
        return rows[0], rows[1:]
    except Exception:
        return None, []


def pct(v, p, empty=0.0):
    """mathutil.pct (nearest rank, p in 0..1) with the value the checks expect for no values: 0.0"""
    return mathutil.pct(v, p, empty)


def analyse_pacing(sc, outdir, period_ms):
    """Client-side arrival spacing of the app's frames (green idle frames and the first `warmup_frames` app frames excluded)."""
    warm = sc["checks"]["pacing"].get("warmup_frames", 30)
    _, hrows = read_csv(outdir / "host_frames.csv")        # frame,ts_ns,bytes,idr,encode_ms
    _, crows = read_csv(outdir / "frames.csv")             # ts_ns,arrival_ns,len,yaw
    app_ts = [r[1] for r in hrows if int(r[0]) >= 0]
    if not app_ts or not crows:
        return None
    first = next((i for i, c in enumerate(crows) if c[0] == app_ts[0]), None)
    if first is None:
        return None
    last = max((i for i, c in enumerate(crows) if c[0] == app_ts[-1]), default=len(crows) - 1)
    arr = [int(c[1]) for c in crows[first:last + 1]]
    d = [(y - x) / 1e6 for x, y in zip(arr, arr[1:])][warm:]
    if len(d) < 30:
        return None
    late = [x > 1.5 * period_ms for x in d]
    run = best = 0
    for v in late:                                   # the longest stretch of consecutive late frames: one skipped slot is a flicker, three in a row is a hitch
        run = run + 1 if v else 0
        best = max(best, run)
    # queue creep: the pipeline latency (arrival minus the pose timestamp the frame was rendered with) of the first and the last third of the run; a standing queue only grows
    lat = [(int(c[1]) - int(c[0])) / 1e6 for c in crows[first + warm:last + 1]]
    third = max(1, len(lat) // 3)
    drift = round(pct(lat[-third:], .5) - pct(lat[:third], .5), 2) if len(lat) >= 30 else None
    # The latency against the pose timestamp is not a queue measure in the lab: it flips between two values about one display period apart,
    # for seconds at a time, in passing and failing runs alike (2026-11-24, 3080 Ti: per-second medians 25 / 35 ms), with the host's phase
    # lock on or off (A/B, 3 pairs each of e2e_openxr_probe and e2e_baseline). What flips is the tracking sample a frame is stamped with,
    # not its transit; the cause is not established. The thirds then differ by up to a period in either direction (saved runs: -8 to +9.6 ms,
    # the old check failed 55 of 197). A queue sits after the host's boundary pick (encoder, network, client): the drift that decides the
    # check is measured on that transit, the host's boundary to the client's arrival, paired by the frame's timestamp (same PC: one constant
    # clock offset, removed by the difference). Saved runs: -2.0 to +1.4 ms (132 with host_pipeline.csv; a synthetic queue growing 12 ms
    # over the run reads 7.0 ms). The latency against the pose timestamp stays in the report (latency_drift_pose_ms).
    drift_pose, transit = drift, None
    try:
        hdr_, prow2 = read_csv(outdir / "host_pipeline.csv")    # frame,ts_ns,slot,t_boundary,...
        ib = hdr_.index("t_boundary")
        bnd = {int(r[1]): float(r[ib]) for r in prow2 if int(r[0]) >= 0}
        tr = [int(c[1]) / 1e6 - bnd[int(c[0])] * 1000.0 for c in crows[first + warm:last + 1] if int(c[0]) in bnd]
        if len(tr) >= 90:
            th = max(1, len(tr) // 3)
            transit = round(pct(tr[-th:], .5) - pct(tr[:th], .5), 2)
            drift = transit
    except (OSError, ValueError, KeyError, AttributeError, TypeError):
        pass
    # where the skipped slots are made: the same count on the host's own send times means the slot was already empty when the host picked a frame for it (the app or the stage before
    # the encoder had nothing ready); more at the client means the network or the client added them
    host_late = None
    _, prow = read_csv(outdir / "host_pipeline.csv")   # frame,ts_ns,slot,t_boundary,t_arrival,t_encode_start,encode_ms,t_send,...
    try:
        ts_ = [float(r[7]) for r in prow if int(r[0]) >= 0][warm:]
        sd = [(y - x) * 1000.0 for x, y in zip(ts_, ts_[1:])]
        host_late = round(sum(x > 1.5 * period_ms for x in sd) / len(sd), 4) if sd else None
    except Exception:
        pass
    return {"period_ms": period_ms, "n": len(d), "p50": round(pct(d, .5), 2), "p95": round(pct(d, .95), 2), "p99": round(pct(d, .99), 2),
            "max": round(max(d), 2), "max_gap_periods": round(max(d) / period_ms, 2), "late": sum(late), "late_frac": round(sum(late) / len(d), 4),
            "longest_late_run": best, "latency_drift_ms": drift, "latency_drift_transit_ms": transit, "latency_drift_pose_ms": drift_pose, "late_frac_at_host_send": host_late}


def analyse_display(sc, outdir, client, period_ms):
    """The emulated Vision Pro display (mock client --display-sim): repeats, skips, dwell. The same numbers the real headset's
    statistics give (client_frames.csv), so a loopback run and a headset run read alike."""
    d = (client or {}).get("display")
    if not d:
        return None
    out = dict(d)
    out["period_ms"] = period_ms
    out["dwell_spread_ms"] = round((d.get("dwell_ms") or {}).get("p95", 0) - (d.get("dwell_ms") or {}).get("p05", 0), 2)
    _, rows = read_csv(outdir / "display.csv")   # tick_ns,shown_ts_ns,repeat,dwell_ms,queue_len
    if rows:
        # Warm-up (the green idle frames at 30 fps before the app's first frame) and the tail (the app has exited, the host is
        # back to idle frames) are not the stream under test: they made every run read ~20 % repeats. Score the steady window:
        # the longest stretch of 90-tick blocks that each repeat less than 30 %. The whole-run numbers stay under whole_run.
        allreps = [int(r[2]) for r in rows]
        blocks = [sum(allreps[i:i + 90]) / max(1, len(allreps[i:i + 90])) for i in range(0, len(allreps) - 89, 90)]
        best, cur0, bs = (0, 0), None, None
        for bi, v in enumerate(blocks + [1.0]):
            if v < 0.30:
                cur0 = bi if cur0 is None else cur0
            elif cur0 is not None:
                if bi - cur0 > best[1] - best[0]:
                    best = (cur0, bi)
                cur0 = None
        if best[1] - best[0] >= 3:
            lo, hi = best[0] * 90, best[1] * 90
            win = rows[lo:hi]
            reps_w = [int(r[2]) for r in win]
            shown = [int(r[1]) for r in win if not int(r[2])]
            per_ns = period_ms * 1e6
            skips = sum(1 for a, b in zip(shown, shown[1:]) if b - a > 1.5 * per_ns)
            dw = sorted(float(r[3]) for r in win if not int(r[2]))
            q = lambda f: dw[min(len(dw) - 1, int(f * len(dw)))] if dw else 0.0
            out["whole_run"] = {k: out.get(k) for k in ("repeat_pct", "skip_pct", "dwell_ms", "ticks")}
            out.update(repeat_pct=100.0 * sum(reps_w) / len(reps_w), skip_pct=100.0 * skips / max(1, len(shown) - 1),
                       dwell_ms={"p05": round(q(0.05), 3), "p50": round(q(0.5), 3), "p95": round(q(0.95), 3)}, ticks=len(win),
                       steady_window_ticks=[lo, hi])
            out["dwell_spread_ms"] = round(q(0.95) - q(0.05), 2)
            # pose age of what the display shows: the tick's own tracking target (tick + period) minus the shown frame's timestamp;
            # a repeat keeps ageing. The ideal is the stream's latency; the tail is "frames from the past".
            per_ns2 = period_ms * 1e6
            ages = sorted((int(r[0]) + per_ns2 - int(r[1])) / 1e6 for r in win if int(r[1]) != 0)
            qa = lambda f: ages[min(len(ages) - 1, int(f * len(ages)))] if ages else 0.0
            same = sum(1 for a, b in zip(win, win[1:]) if not int(a[2]) and not int(b[2]) and int(a[1]) == int(b[1]))
            out["pose_age_ms"] = {"p50": round(qa(0.5), 1), "p95": round(qa(0.95), 1), "p99": round(qa(0.99), 1), "max": round(qa(1.0), 1)}
            out["same_ts_shown"] = same
        reps = [int(r[2]) for r in (rows[lo:hi] if best[1] - best[0] >= 3 else rows[90:])]
        runs, cur = [], 0     # runs of consecutive repeats (a stall) vs isolated ones (a missed slot)
        for x in reps:
            if x:
                cur += 1
            elif cur:
                runs.append(cur)
                cur = 0
        if cur:
            runs.append(cur)
        out["repeat_runs"] = {"n": len(runs), "max": max(runs) if runs else 0, "over_2": sum(1 for r in runs if r > 2)}
    return out


def analyse_pipeline(outdir):
    """The host's staged pipeline counters (the last encoder_stats window carries the totals)."""
    last = None
    p = outdir / "host_stdout.txt"
    for line in (open(p, errors="replace").read().splitlines() if p.exists() else []):
        if '"encoder_stats"' in line:
            try:
                e = json.loads(line)
                if e["data"].get("pipeline"):
                    last = e["data"]["pipeline"]
            except (ValueError, KeyError):
                pass
    if not last:
        return None
    out = {k: last.get(k) for k in ("arrived", "superseded", "slots_filled", "slots_empty", "encoder_overruns")}
    out["shim"] = last.get("shim")
    out["gpu_scheduling"] = last.get("gpu_scheduling")
    filled = out.get("slots_filled") or 0
    out["superseded_frac"] = round((out.get("superseded") or 0) / max(1, (out.get("arrived") or 1)), 4)
    out["empty_frac"] = round((out.get("slots_empty") or 0) / max(1, filled + (out.get("slots_empty") or 0)), 4)
    return out


def analyse_ts(outdir):
    """H5: repeated timestamps on the frames the host sent, summed over every encoder_stats window: same_ts_frames, frames, and how the shim stamped them (pose match vs fallback)."""
    tot = {"frames": 0, "same_ts_frames": 0, "ts_matched": 0, "ts_fallback": 0, "windows": 0}
    p = outdir / "host_stdout.txt"
    for line in (open(p, errors="replace").read().splitlines() if p.exists() else []):
        if '"encoder_stats"' in line:
            try:
                d = json.loads(line)["data"]
            except (ValueError, KeyError):
                continue
            tot["windows"] += 1
            tot["frames"] += int(d.get("frames") or 0)
            tot["same_ts_frames"] += int(d.get("same_ts_frames") or 0)
            sh = d.get("shim") or (d.get("pipeline") or {}).get("shim") or {}
            tot["ts_matched"] += int(sh.get("ts_matched") or 0)
            tot["ts_fallback"] += int(sh.get("ts_fallback") or 0)
    tot["same_ts_pct"] = round(100.0 * tot["same_ts_frames"] / tot["frames"], 2) if tot["frames"] else None
    return tot


def analyse_app_timing(outdir, period_ms):
    """The game side (xr_probe XR_PROBE_TIMING_CSV): frame time = xrWaitFrame return to xrEndFrame return, and the release cadence."""
    _, rows = read_csv(outdir / "app_timing.csv")   # frame,display_time_ns,t_wait_return_ms,t_end_ms,load_factor
    if len(rows) < 60:
        return None
    rows = rows[30:]
    ft = [float(r[3]) - float(r[2]) for r in rows]
    rel = [float(b[2]) - float(a[2]) for a, b in zip(rows, rows[1:])]
    return {"n": len(ft), "frame_ms": {"p50": round(pct(ft, .5), 2), "p95": round(pct(ft, .95), 2), "max": round(max(ft), 2)},
            "release_interval_ms": {"p50": round(pct(rel, .5), 2), "p95": round(pct(rel, .95), 2), "max": round(max(rel), 2),
                                    "over_1p5_period": sum(1 for x in rel if x > 1.5 * period_ms)},
            "fps": round(1000.0 / max(1e-6, sum(rel) / max(1, len(rel))), 1)}


def analyse_qpmap(sc, outdir, host):
    out = {}
    qk = sc["checks"]["qpmap"]
    dump = jload(outdir / "qpmap.json")
    out["dump"] = bool(dump)
    cfgh = (host.get("nvenc_config") or {})
    out["nvenc_qp_map_mode"] = (cfgh.get("nvenc") if "nvenc" in cfgh else cfgh).get("qp_map_mode")
    out["qp"] = cfgh.get("qp_map")
    fr = cfgh.get("frame")
    if not fr:
        return out
    w, h, fov = fr[0], fr[1], bool(cfgh.get("foveated"))
    cfg = negotiated_cfg(outdir)
    mask = (sc.get("host") or {}).get("encode_mask")
    band = float((out["qp"] or {}).get("mask_band") or 0.0)   # the band the host used (absent before the band: 0, the cliff)
    out["band"] = band
    hid_flags = []
    enc = cfgh.get("nvenc") if "nvenc" in cfgh else cfgh   # the encoder's description: the codec's map block and top value (absent before 2.0.3: HEVC's)
    block, qmax = int(enc.get("qp_block") or 32), int(enc.get("qp_max") or 51)
    out["qp_block"], out["qp_max"] = block, qmax
    cols, rows, exp = qp_map_expected(cfg, w, h, fov, qk["center"], qk["edge"], qk["transition"], mask=mask, ramp=qk.get("ramp", True), band=band,
                                      hidden_out=hid_flags, block=block, qmax=qmax)
    out["expected_hist"] = {str(v): exp.count(v) for v in sorted(set(exp))}
    if dump:
        got = dump["data"]
        out["dims_ok"] = (cols, rows) == (dump["cols"], dump["rows"]) and len(got) == len(exp)
        out["mismatch"] = sum(1 for x, y in zip(exp, got) if x != y)
        out["ctbs"] = len(got)
        out["hist"] = {str(v): got.count(v) for v in sorted(set(got))}
        out["mask_hidden"], out["mask_blocks"], out["mask_rects"] = dump.get("mask_hidden"), dump.get("mask_blocks"), dump.get("mask_rects")
        out["mask_top"] = dump.get("mask_top")
    if mask:
        out["expected_hidden"] = sum(hid_flags)
        out["expected_top"] = sum(1 for f, v in zip(hid_flags, exp) if f and v >= qmax)
        out["expected_band_blocks"] = sum(1 for f, v in zip(hid_flags, exp) if f and v < 51)   # hidden blocks below the highest QP (the band)
        for line in open(outdir / "host_stdout.txt", errors="replace") if (outdir / "host_stdout.txt").exists() else []:
            if '"encode_mask"' in line and line.lstrip().startswith("{"):
                try:
                    out["mask_event"] = json.loads(line).get("data")
                except ValueError:
                    pass
    if qk.get("mask_luma") and (stream_file(outdir)).exists():
        # the decoded picture in the hidden blocks at the highest QP (fill on: black) and in the visible ones (the scene's lines), frame `frame`;
        # the band's blocks (hidden, below the highest) are in neither: the fill leaves them, they carry the picture
        n = qk["mask_luma"].get("frame", 120)
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(stream_file(outdir)), "-vf", f"select=eq(n\\,{n})", "-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"], capture_output=True, timeout=600)
        if len(p.stdout) == w * h:
            import numpy as np
            img = np.frombuffer(p.stdout, dtype=np.uint8).reshape(h, w)
            hid, vis = [], []
            for j in range(rows):
                for i in range(cols):
                    blk = img[j * 32:min((j + 1) * 32, h), i * 32:min((i + 1) * 32, w)]
                    k = j * cols + i
                    if not hid_flags[k]:
                        vis.append(blk)
                    elif exp[k] >= 51:
                        hid.append(blk)
            if hid and vis:
                hv = np.concatenate([b.ravel() for b in hid]); vv = np.concatenate([b.ravel() for b in vis])
                out["mask_luma"] = {"hidden_mean": round(float(hv.mean()), 2), "hidden_p99": int(np.percentile(hv, 99)), "hidden_max": int(hv.max()),
                                    "visible_mean": round(float(vv.mean()), 2), "visible_max": int(vv.max()), "hidden_blocks": len(hid)}
        else:
            out["mask_luma_error"] = f"decoded {len(p.stdout)} bytes, expected {w * h}"
    if qk.get("effect") and (stream_file(outdir)).exists():
        n = qk["effect"].get("frame", 60)
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(stream_file(outdir)), "-vf", f"select=eq(n\\,{n})", "-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"], capture_output=True, timeout=600)
        if len(p.stdout) == w * h:
            import numpy as np
            det = region_detail(np.frombuffer(p.stdout, dtype=np.uint8), w, h, cols, rows, exp, qk["center"], qk["edge"])
            out["detail"] = det
            if det.get("center") and det.get("edge"):
                out["detail_ratio"] = round(det["center"] / det["edge"], 3)
        else:
            out["detail_error"] = f"decoded {len(p.stdout)} bytes, expected {w * h}"
    return out


def analyse_tool(sc, outdir):
    """The calibration scene (xr_probe XR_PROBE_TOOL=fit, tools/probe/xr_tool.h on fit_model.h, a scripted mouse in XR_PROBE_KEYS): the probe's JSON lines
    (app_stdout.txt: the box, the corners, the line lit or held after every change) for the checks on the result, and, when the scenario asks for samples, the
    decoded stream at those app frames: which eye is black, the pointer ring at the view axis, green pixels (a held line and the ring while it is held),
    where the in-headset text is (white pixels, inside 12 degrees of the view axis). tool = {"samples": [{"app_frame", "what", ...}...]}."""
    import numpy as np
    ck = sc["checks"]["tool"]
    out = {"events": [], "samples": []}
    for line in open(outdir / "app_stdout.txt", errors="replace"):
        line = line.strip()
        if line.startswith("{") and '"tool"' in line:
            try:
                out["events"].append(json.loads(line))
            except ValueError:
                pass
    if not out["events"]:
        out["error"] = "no tool event in app_stdout.txt"
        return out
    if not ck.get("samples"):   # the result only (the JSON lines): no picture to read
        return out
    headset = host_views_fov(outdir)
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    out["headset_fov"], out["stream_eye"] = headset, (ew, eh)
    if not headset or not (stream_file(outdir)).exists():
        out["error"] = "no views_config / views_placeholder event / no client.hevc"
        return out
    hevc = str(stream_file(outdir))

    def decode(n):
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", hevc, "-vf", f"select=eq(n\\,{n})", "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"], capture_output=True, timeout=600)
        if len(p.stdout) != 2 * ew * eh * 3:
            return None
        return np.frombuffer(p.stdout, dtype=np.uint8).reshape(eh, 2 * ew, 3).astype(np.int16)

    # the stream frame that carries the app's first frame: the first one with the pointer's crosshair at the left eye's view axis (white; the scene opens on the
    # left eye with the ring there), not the streamer's waiting picture before it (green, idle_rgb)
    L, R, U, D = headset[0:4]
    cx0, cy0 = int(L / (L + R) * ew), int((1 - D / (U + D)) * eh)   # the view axis in the stream (left eye)
    irgb = idle_rgb(sc)
    first = next((i for i, fr in enumerate(read_rgb_at(stream_file(outdir), [(cx0, cy0), (cx0 + 3, cy0), (cx0, cy0 + 3)]))
                  if any(min(px) > 150 and not is_idle_px(px, irgb) for px in fr)), None)
    out["first_frame"] = first
    if first is None:
        out["error"] = "no frame with the pointer at the left eye's view axis in the decoded stream"
        return out
    for smp in ck.get("samples", []):
        f = smp["app_frame"]
        img = decode(first + f)
        res = {"app_frame": f, "what": smp.get("what", ""), "decoded": img is not None}
        out["samples"].append(res)
        if img is None:
            continue
        for e in range(2):
            l, r, u, d = headset[4 * e:4 * e + 4]
            ppt = ew / (l + r)
            ax, ay = int(l / (l + r) * ew), int((1 - d / (u + d)) * eh)
            eye = img[:, e * ew:(e + 1) * ew]
            lum = eye.mean(axis=2)
            white = (eye.min(axis=2) > 215)
            green = (eye[:, :, 1] > 150) & (eye[:, :, 1] - eye[:, :, 0] > 70) & (eye[:, :, 1] - eye[:, :, 2] > 50)
            rr = int(np.tan(np.radians(4)) * ppt)   # the ring (2.4 degrees) and its crosshair, around the axis
            info = {"black_frac": round(float((lum < 16).mean()), 4), "white_px": int(white.sum()), "green_px": int(green.sum()),
                    "pointer_px": int(white[max(0, ay - rr):ay + rr, max(0, ax - rr):ax + rr].sum())}
            if white.any():
                ys, xs = np.nonzero(white)
                info["text_extent_deg"] = {"x": [round(float(np.degrees(np.arctan((xs.min() - ax) / ppt))), 1), round(float(np.degrees(np.arctan((xs.max() - ax) / ppt))), 1)],
                                           "y": [round(float(np.degrees(np.arctan((ay - ys.max()) / ppt))), 1), round(float(np.degrees(np.arctan((ay - ys.min()) / ppt))), 1)]}
            res[f"eye{e}"] = info
    return out

def analyse(sc, outdir: Path):
    a = {}
    a["host"] = jload(outdir / "host_report.json") or report_from_stdout(outdir / "host_stdout.txt")
    a["stream_built"] = stream_built(outdir)
    a["client"] = jload(outdir / "client_report.json")
    a["rig"] = (outdir / "rig.txt").read_text(errors="replace").strip() if (outdir / "rig.txt").exists() else ""
    # Frames sent before the first tracking sample arrived carry the host's own clock (like ALVR's driver: time since connect), which is not the client's: only the frames from the
    # first one that matches a pose the client sent are comparable, so monotonic is judged from there (frames.csv: ts_ns, arrival_ns, len, yaw, yaw_near).
    if isinstance(a["client"], dict) and (outdir / "frames.csv").exists():
        import csv
        fr = list(csv.DictReader(open(outdir / "frames.csv")))
        first = next((i for i, r in enumerate(fr) if r.get("yaw_near")), 0)
        ts_ = [int(r["ts_ns"]) for r in fr[first:]]
        a["client"]["timestamps_monotonic_tracked"] = all(y >= x for x, y in zip(ts_, ts_[1:]))
        # how many times the timestamp went back: one frame out of place is one step (the check allows one, the owner 2026-12-05: a green idle frame the host sent
        # once after the game's first frame, stamped on its own clock when the first tracking sample came with that frame, 1 run in 3 of e2e_baseline)
        a["client"]["backward_steps_tracked"] = sum(1 for x, y in zip(ts_, ts_[1:]) if y < x)
        a["client"]["frames_before_tracking"] = first
        # duplicates likewise: the frames before the first tracking sample carry the host's own clock, so consecutive ones are identical whatever the pipeline does, and how many there are
        # is the rig's start (about 5 frames, or 22 to 28 in the slow start the mock client shows on every build, bimodal for weeks): only the duplicates among the tracked frames count
        a["client"]["duplicate_timestamps_tracked"] = sum(1 for x, y in zip(ts_, ts_[1:]) if x == y)
    hs = (outdir / "host_stdout.txt").read_text(errors="replace") if (outdir / "host_stdout.txt").exists() else ""
    a["host_event_names"] = sorted(set(re.findall(r'"event":"([a-z_]+)"', hs)))
    a["host_event_counts"] = {}
    for name_ in re.findall(r'"event":\s*"([a-z_]+)"', hs):
        a["host_event_counts"][name_] = a["host_event_counts"].get(name_, 0) + 1
    # the shim could not reach this host (its IPC version differs: a host built without its shim after an IPC change, 2026-11-20) and the app ran standalone; the
    # host still streams its idle frames, so nothing else fails clearly
    sl = (outdir / "ovrshim.log").read_text(errors="replace") if (outdir / "ovrshim.log").exists() else ""
    a["shim_standalone"] = "host IPC not available" in sl
    # the shim's GPU-completion counters (2.0.1 code review, the pacing line's tail; the last line holds the run's totals): completions that took over
    # 50 ms, frames not sent because the GPU had not finished them, frames not sent because no ring slot was free. None from a shim before them
    gm = SHIM_GPU_RE.findall(sl)
    a["shim_gpu"] = dict(zip(("over_50ms", "unfinished", "no_slot"), (int(x) for x in gm[-1]))) if gm else None
    a["bench_steps"] = [json.loads(l)["data"] for l in hs.splitlines() if '"event":"bench_step"' in l]
    mem = [json.loads(l)["data"] for l in hs.splitlines() if '"event":"memory"' in l]   # every 30 s while a headset is connected (watchdog.rs): the last one
    a["host_memory"] = mem[-1] if mem else None
    a["height_calibrated"] = next((json.loads(l)["data"] for l in hs.splitlines() if '"event":"height_calibrated"' in l), None)
    a["game_runs"] = [json.loads(l)["data"] for l in hs.splitlines() if '"event":"game_run"' in l]   # the run summary the streamer shows (net block: latency medians, outliers)
    if '"event":"fg_perf"' in hs:
        a["fg"] = analyse_fg(hs, (sc.get("host") or {}).get("fps"))
    lg = outdir / "logs"
    if lg.exists():
        dbg = sorted((lg / "debug").glob("*")) if (lg / "debug").exists() else []
        a["install_logs"] = {"general": (lg / "AirFrameXR.log").read_text(errors="replace") if (lg / "AirFrameXR.log").exists() else "",
                             "debug_files": sorted(p.name for p in dbg[-1].iterdir()) if dbg else [],
                             # logs\games\<exe>\<yyyymmdd-hhmmss>.log: one file per run (the writer thread, tools/host/src/logsink.rs)
                             "game_logs": {d.name: {f.name: f.read_text(errors="replace") for f in sorted(d.glob("*.log"))} for d in sorted((lg / "games").glob("*"))} if (lg / "games").exists() else {},
                             "log_files": sorted(p.name for p in lg.glob("AirFrameXR*.log")),
                             "alvr_log_at_root": (lg / "alvr.log").exists()}
    if sc.get("reconnect"):
        a["client2"] = jload(outdir / "client2_report.json")
    if sc.get("app"):
        log = (outdir / "app.log").read_text(errors="replace") if (outdir / "app.log").exists() else ""
        rc = (outdir / "app.rc").read_text().strip() if (outdir / "app.rc").exists() else None
        _, prow = read_csv(outdir / "app_pose.csv")            # frame,yaw,x,y,z,display_time_ns
        _, hrow2 = read_csv(outdir / "host_frames.csv")        # shim_frame,ts_ns,bytes,idr,encode_ms
        _, crow2 = read_csv(outdir / "frames.csv")             # ts_ns,arrival_ns,len,yaw
        host_ts2 = {int(r[0]): r[1] for r in hrow2}
        client_yaw = {c[0]: float(c[3]) for c in crow2 if len(c) > 3 and c[3]}
        # the host numbers frames with the shim's counter, one per xrEndFrame; the app counts its own frames. They are the same number unless the app
        # resubmits (XR_PROBE_RESUBMIT: a second wait / begin / end per frame, so app frame N is shim frame 2N-1), so the app's frame is found by its
        # display time in the shim's per-frame file when the run has one (the first shim frame with that time: the real one, not its resubmit)
        _, srow = read_csv(outdir / "shim_frames.csv")   # counter,slot,client_ts,display_time (s, 6 decimals),...
        shim_at = {}
        for s_ in srow:
            if len(s_) > 3 and s_[0] and s_[3]:
                shim_at.setdefault(round(float(s_[3]) * 1e6), int(s_[0]))
        devs = []
        for r in prow:
            f = int(r[0])
            if shim_at and len(r) > 5 and r[5]:
                f = shim_at.get(round(int(r[5]) / 1e3), -1)
            if f in host_ts2 and host_ts2[f] in client_yaw:
                devs.append(float(r[1]) - client_yaw[host_ts2[f]])
        med = sorted(devs)[len(devs) // 2] if devs else 0.0
        resid = sorted(abs(d - med) for d in devs)
        yaws = [float(r[1]) for r in prow]
        a["app"] = {"rc": rc, "passed": "PASS (rc=0)" in log, "frames_logged": len(prow), "pose_pairs": len(devs),
                    "yaw_offset": med, "yaw_resid_max": resid[-1] if resid else None,
                    "yaw_resid_p95": resid[int(0.95 * (len(resid) - 1))] if resid else None,
                    "yaw_range": (max(yaws) - min(yaws)) if yaws else 0.0,
                    "fps": next((float(m.group(1)) for m in [re.search(r"app fps ([0-9.]+)", log)] if m), None)}
    if sc.get("checks", {}).get("dpad") is not None:
        a["dpad"] = analyse_dpad(outdir)
    if sc.get("checks", {}).get("game_gpu"):   # 2.0.3: the game's GPU time from VDXR (fork 6364782, ovrshim_Trace kind 10) in the host's windows
        vals = []
        p = outdir / "host_stdout.txt"
        if p.exists():
            for line in open(p, errors="replace"):
                if '"encoder_stats"' in line and '"game_gpu_ms"' in line:
                    try:
                        vals.append(float(json.loads(line)["data"]["game_gpu_ms"]))
                    except (ValueError, KeyError, TypeError):
                        pass
        a["game_gpu"] = {"windows": len(vals), "median_ms": sorted(vals)[len(vals) // 2] if vals else None}
    if sc.get("checks", {}).get("slots_returned") and (outdir / "ovrshim.log").exists():
        # 2.0.4: the host stops while the game goes on. The shim's periodic lines (every 900 frames: "frames N: ... (host H events, ...)" and
        # "pacing: ... host busy mask 0x..") say what the host left in slotBusyMask: the lines of an interval without a single host clock
        # event (H unchanged) were written with the host gone.
        t = (outdir / "ovrshim.log").read_text(errors="replace")
        hs = [int(x) for x in re.findall(r"frames \d+: [^\n]*?\(host (\d+) events, \d+ local timeouts\)", t)]
        ms = [int(x, 16) for x in re.findall(r"host busy mask 0x([0-9a-fA-F]+)", t)]
        n = min(len(hs), len(ms))
        a["slots_returned"] = {"lines": n, "masks": ms[:n], "host_events": hs[:n],
                               "masks_with_the_host_gone": [ms[i] for i in range(1, n) if hs[i] == hs[i - 1]]}
    if sc.get("checks", {}).get("input_released") and (outdir / "app_input.csv").exists():
        # 2.0.4 (audit R3): the headset left before the app ended. What the app read from the controllers over its last frames: the six inputs
        # (trigger_r, squeeze_l, a_r, x_l, stick_lx, stick_ly) must all be at rest; until 2.0.4 they stayed at what was held when the link went.
        _, irows = read_csv(outdir / "app_input.csv")
        vals = [[float(x) for x in r[2:8]] for r in irows if len(r) >= 8]
        tail = vals[-int(sc["checks"]["input_released"].get("tail_frames", 90)):]
        a["input_released"] = {"frames": len(vals), "active_frames": sum(1 for v in vals if any(abs(x) > 0.05 for x in v)), "tail_frames": len(tail),
                               "tail_frames_with_input": sum(1 for v in tail if any(abs(x) > 1e-6 for x in v)), "last": tail[-1] if tail else None}
    if sc.get("checks", {}).get("controllers") and (outdir / "app_input.csv").exists():
        _, irows = read_csv(outdir / "app_input.csv")      # frame,display_ns,trigger_r,squeeze_l,a_r,x_l,stick_lx,stick_ly,rx,ry,rz,lx,ly,lz,vl,vr,haptics
        _, srows = read_csv(outdir / "controllers.csv")    # ts_ns,trigger_r,squeeze_l,a_r,stick_lx,stick_ly,x_l,rx,ry,rz,lx,ly,lz
        _, hrows = read_csv(outdir / "host_frames.csv")
        host_ts3 = {int(r[0]): int(r[1]) for r in hrows}
        sent = [[float(x) for x in r] for r in srows]
        sent_ts = [r[0] for r in sent]
        import bisect
        # (app column, sent column, tolerance, positional)
        fields = {"trigger_r": (2, 1, 0.03), "squeeze_l": (3, 2, 0.03), "a_r": (4, 3, 0.0), "x_l": (5, 6, 0.0),
                  "stick_lx": (6, 4, 0.03), "stick_ly": (7, 5, 0.03),
                  "rx": (8, 7, None), "ry": (9, 8, None), "rz": (10, 9, None), "lx": (11, 10, None), "ly": (12, 11, None), "lz": (13, 12, None)}
        res = {}
        window = 100_000_000
        # The app's space is the host's recentred one (the origin turned to the head's forward at game start, then a constant yaw): the controllers' horizontal path is the
        # scripted one turned by a constant angle and shifted. Fit that angle per hand (2-D least squares over the pairs matched in time), then compare what is left.
        rot = {}
        for hand, (xn, zn) in {"r": ("rx", "rz"), "l": ("lx", "lz")}.items():
            (axc, sxc), (azc, szc) = fields[xn][:2], fields[zn][:2]
            prs = []
            for r in irows:
                f = int(r[0])
                if f not in host_ts3:
                    continue
                ts = host_ts3[f]
                lo, hi = bisect.bisect_left(sent_ts, ts - window), bisect.bisect_right(sent_ts, ts + window)
                if lo >= hi:
                    continue
                k = min(range(lo, hi), key=lambda k: abs(sent_ts[k] - ts))
                prs.append((float(r[axc]), float(r[azc]), sent[k][sxc], sent[k][szc]))
            if len(prs) < 20:
                rot[hand] = 0.0
                continue
            mx = [sum(p[i] for p in prs) / len(prs) for i in range(4)]
            num = sum((p[2] - mx[2]) * (p[1] - mx[1]) - (p[3] - mx[3]) * (p[0] - mx[0]) for p in prs)
            den = sum((p[2] - mx[2]) * (p[0] - mx[0]) + (p[3] - mx[3]) * (p[1] - mx[1]) for p in prs)
            rot[hand] = math.atan2(num, den)
        def turned(name, k):
            """the scripted sample's component in the app's frame: x and z turned by the hand's fitted angle, y as it is"""
            hand = name[0]
            if name[1] == "y" or hand not in rot:
                return sent[k][fields[name][1]]
            th = rot[hand]; xn, zn = hand + "x", hand + "z"
            sx, sz = sent[k][fields[xn][1]], sent[k][fields[zn][1]]
            return math.cos(th) * sx - math.sin(th) * sz if name[1] == "x" else math.sin(th) * sx + math.cos(th) * sz
        for name, (ac, sc_, tol) in fields.items():
            diffs, oks, n = [], 0, 0
            for r in irows:
                f = int(r[0])
                if f not in host_ts3:
                    continue
                ts = host_ts3[f]
                lo, hi = bisect.bisect_left(sent_ts, ts - window), bisect.bisect_right(sent_ts, ts + window)
                if lo >= hi:
                    continue
                v = float(r[ac])
                cand = [abs(v - sent[k][sc_]) for k in range(lo, hi)]
                n += 1
                if tol is not None:
                    oks += 1 if min(cand) <= tol else 0
                else:      # position: compare against the sample closest in time (offset removed below)
                    k = min(range(lo, hi), key=lambda k: abs(sent_ts[k] - ts))
                    diffs.append(v - turned(name, k))
            if tol is None:
                med = sorted(diffs)[len(diffs) // 2] if diffs else 0.0
                resid = sorted(abs(d - med) for d in diffs)
                res[name] = {"n": n, "offset": med, "turn_deg": round(math.degrees(rot.get(name[0], 0.0)), 2) if name[1] != "y" else 0.0, "resid_p95": resid[int(0.95 * (len(resid) - 1))] if resid else None}
            else:
                res[name] = {"n": n, "frac_ok": oks / n if n else 0.0}
        res["pose_valid_frac"] = (sum(1 for r in irows if r[14] == "1" and r[15] == "1") / len(irows)) if irows else 0.0
        res["app_haptics_sent"] = int(irows[-1][16]) if irows else 0
        a["controllers"] = res
    cl = stream_file(outdir)
    if sc.get("checks", {}).get("layers") and cl.exists() and cl.stat().st_size > 0:
        a["layers"] = analyse_layers(sc, outdir)
    if sc.get("checks", {}).get("mirror") and cl.exists() and cl.stat().st_size > 0:
        a["mirror"] = analyse_mirror(sc, outdir)
    if sc.get("checks", {}).get("eye_colors") and cl.exists() and cl.stat().st_size > 0:
        a["eye_colors"] = analyse_eye_colors(sc, outdir)
    if sc.get("checks", {}).get("vdxr_trace"):
        a["vdxr_trace"] = analyse_vdxr_trace(outdir)
    if sc.get("checks", {}).get("handover"):
        a["handover"] = analyse_handover(sc, outdir)
    if sc.get("checks", {}).get("handover_chain"):
        a["handover_chain"] = analyse_handover_chain(sc, outdir)
    if sc.get("checks", {}).get("tool"):
        a["tool"] = analyse_tool(sc, outdir)
    if "vr_guard" in sc.get("checks", {}):   # the last game_ended event's VR guard findings (host stdout)
        a["vr_guard"] = None
        for line in open(outdir / "host_stdout.txt", errors="replace"):
            if '"event":"game_ended"' in line.replace(" ", ""):
                try:
                    a["vr_guard"] = (json.loads(line[line.index("{"):]).get("data") or {}).get("vr_guard", [])
                except Exception:
                    pass
    if sc.get("checks", {}).get("fov_restrict"):
        a["fov_restrict"] = analyse_fov_restrict(sc, outdir)
    if sc.get("checks", {}).get("qpmap"):
        a["qpmap"] = analyse_qpmap(sc, outdir, a.get("host") or {})
    if sc.get("checks", {}).get("modsim") and sc.get("app"):
        a["modsim"] = analyse_modsim(sc, outdir)
    if sc.get("checks", {}).get("identity") and sc.get("app"):
        a["identity"] = analyse_identity(sc, outdir)
        if (sc["checks"]["identity"] or {}).get("stamp") is not None:
            a["identity_stamp"] = analyse_stamp_truth(sc, outdir)
    if sc.get("checks", {}).get("pacing") and sc.get("app"):
        a["pacing"] = analyse_pacing(sc, outdir, 1000.0 / ((a.get("host") or {}).get("fps_target") or 90.0))
    period = 1000.0 / ((a.get("host") or {}).get("fps_target") or 90.0)
    if sc.get("client", {}).get("display_sim"):
        a["display"] = analyse_display(sc, outdir, a.get("client"), period)
    if (outdir / "host_stdout.txt").exists():
        a["pipeline"] = analyse_pipeline(outdir)
        a["ts"] = analyse_ts(outdir)
        if sc.get("checks", {}).get("trace_complete"):
            a["trace_gaps"] = analyse_trace_gaps(outdir)
    if sc.get("checks", {}).get("views_file") is not None:
        a["views_file"] = analyse_views_file(outdir)
    if (outdir / "app_timing.csv").exists():
        a["app_timing"] = analyse_app_timing(outdir, period)
    if sc.get("checks", {}).get("frame_classes") and cl.exists() and cl.stat().st_size > 0:
        classes = read_frame_classes(cl)
        runs, stray = rle(classes)
        a["classes"] = {"frames": len(classes), "runs": runs, "stray_frames": stray}
    if sc.get("checks", {}).get("counter_readback") and cl.exists() and cl.stat().st_size > 0:
        if sc["checks"].get("foveation") is not None:
            cfgs = negotiated_cfg(outdir)
            fov_on = bool(cfgs.get("enable_foveated_encoding"))
            pts = stamp_points(cfgs, sc["checks"].get("counter_block_px", 64), fov_on)
            vals, patch = read_stamps_at(cl, pts)
            mode = "software"
            v = fov_vars(cfgs["eye_resolution_width"], cfgs["eye_resolution_height"], cfgs) if fov_on else None
            a["fov"] = {"enabled": fov_on, "expected_w": (v["opt_w"] * 2) if v else cfgs["eye_resolution_width"] * 2,
                        "expected_h": v["opt_h"] if v else cfgs["eye_resolution_height"], "stamp_points": pts[:3] + pts[-2:]}
        else:
            vals, patch, mode = read_counters(cl, sc["checks"].get("counter_block_px", 128))
        _, crow = read_csv(outdir / "frames.csv")           # ts_ns,arrival_ns,len,yaw  (client side, per received frame)
        _, hrow = read_csv(outdir / "host_frames.csv")      # frame,ts_ns,bytes,idr,encode_ms
        # Pair each client-received frame with the host row that sent it, in order (timestamps are not unique), then require that
        # (decoded app counter - host frame number) is the same constant for every frame. The host may skip frame numbers (it encodes
        # the newest frame when two are ready), so the counters cannot be compared by value.
        host_rows = [(int(r[0]), r[1]) for r in hrow]
        pairs, j = [], 0
        for ci, c_ in enumerate(crow):
            while j < len(host_rows) and host_rows[j][1] != c_[0]:
                j += 1
            if j < len(host_rows):
                pairs.append((ci, host_rows[j][0]))
                j += 1
        shift = len(crow) - len(vals)                          # frames the decoder could not output are at the start
        app_vals = [v for v in vals if v not in (0, 65535)]   # green frames read all-ones, an app's first empty-layer frame reads 0: neither is stamped
        offs = [vals[ci - shift] - lab for ci, lab in pairs if lab > 0 and 0 <= ci - shift < len(vals) and vals[ci - shift] not in (0, 65535)]
        mode_off = max(set(offs), key=offs.count) if offs else None
        mapped = len(offs)
        mism = sum(1 for o in offs if o != mode_off)
        inc = all(b > a for a, b in zip(app_vals, app_vals[1:]))
        a["counter"] = {"decoder": mode, "decoded": len(vals), "client_rows": len(crow), "aligned": abs(len(vals) - len(crow)) <= max(2, int(0.02 * len(crow))),   # frames whose reference was lost cannot decode
                        "mapped_to_host_rows": mapped, "mismatches": mism, "strictly_increasing": inc,
                        "first": app_vals[:3], "last": app_vals[-3:], "green_frames": len(vals) - len(app_vals),
                        "gray_patch_median": (lambda ps: sorted(ps)[len(ps) // 2] if ps else None)([p for v, p in zip(vals, patch) if v not in (0, 65535)])}
    if cl.exists() and cl.stat().st_size > 0:
        a["props"] = ffprobe_props(cl)
        if sc.get("checks", {}).get("content_integrity") or sc.get("checks", {}).get("decode"):
            sums, mode, err = framemd5(cl)
            a["decode"] = {"frames": len(sums), "mode": mode, "stderr": err}
            if sc.get("checks", {}).get("content_integrity") and sc.get("source"):
                src = source_md5(sc["source"])
                known = set(src["sums"])
                bad = [i for i, s in enumerate(sums) if s not in known]
                a["integrity"] = {"client_frames": len(sums), "source_frames": len(src["sums"]), "unknown_frames": len(bad),
                                  "decoder": mode, "source_decoder": src["mode"]}
    return a



def analyse_modsim(sc, outdir):
    """The mod-loop mimic (tools/probe/xr_modsim.cpp, scenarios e2e_modsim_*): from the app's own event CSV (modsim.csv) the real frames and their duplicates,
    how long the second wait of a real frame blocks against the real wait, the spacing of the real frames before and after the app's thread switch; from the
    shim log the pacing line's duplicate / free-wait counters (docs/EXPERIMENTAL_SWITCHES.md, Game frame pacing fix)."""
    res = {}
    f = Path(outdir) / "modsim.csv"
    rows = []
    if f.exists() and f.stat().st_size > 0:
        for line in f.read_text(errors="replace").splitlines()[1:]:
            q = line.split(",")
            if len(q) >= 5:
                try:
                    rows.append((float(q[0]) / 1000.0, int(q[1]), q[2], int(q[3]), int(q[4])))
                except ValueError:
                    pass
    res["events"] = len(rows)
    ends = [r for r in rows if r[2] == "END"]
    real_ends, last_id = [], None
    kind = {}    # index of an END in `ends` -> real | dup
    for i, r in enumerate(ends):
        kind[i] = "dup" if r[4] == last_id else "real"
        if kind[i] == "real":
            real_ends.append(r[0])
        last_id = r[4]
    res["ends"] = len(ends); res["real_frames"] = len(real_ends); res["dup_ends"] = len(ends) - len(real_ends)
    t_first = rows[0][0] if rows else 0.0
    t_last = rows[-1][0] if rows else 0.0
    res["seconds"] = round(t_last - t_first, 1)
    def pct(v, q):
        return mathutil.pct(v, q, None)
    def spacing(t0, t1):
        r = [x for x in real_ends if t0 <= x < t1]
        g = [(r[i] - r[i - 1]) * 1000.0 for i in range(1, len(r))]
        if not g:
            return None
        m = sum(g) / len(g)
        med = pct(g, .5)
        return {"frames": len(r), "fps": round(len(r) / max(t1 - t0, 1e-6), 2), "p5": round(pct(g, .05), 1), "p50": round(med, 1), "p95": round(pct(g, .95), 1),
                "max": round(max(g), 1), "hitches_per_s": round(sum(1 for x in g if x > 1.5 * med) / max(t1 - t0, 1e-6), 2),
                "stdev": round((sum((x - m) ** 2 for x in g) / len(g)) ** 0.5, 2)}
    skip = 3.0     # the first seconds include the session start
    sw = float(sc.get("app", {}).get("env", {}).get("MODSIM_SWITCH_S", 0) or 0)
    if sw > 0:
        res["before_switch"] = spacing(t_first + skip, t_first + sw)
        res["after_switch"] = spacing(t_first + sw + 2.0, t_last - 1.0)
    else:
        res["steady"] = spacing(t_first + skip, t_last - 1.0)
    stop = float(sc.get("app", {}).get("env", {}).get("MODSIM_DUP_STOP_S", 0) or 0)
    if stop > 0:
        res["before_stop"] = spacing(t_first + skip, t_first + stop)
        res["after_stop"] = spacing(t_first + stop + 3.0, t_last - 1.0)
    # the waits: block time by what the last END before the wait was (real: the mod's second wait of a frame; dup: the real frame's wait)
    end_t = [r[0] for r in ends]
    import bisect
    open_in, blocks = {}, {"after_real": [], "after_dup": []}
    for r in rows:
        if r[2] == "WAIT_IN":
            open_in[r[1]] = r[0]
        elif r[2] == "WAIT_OUT" and r[1] in open_in:
            t0 = open_in.pop(r[1])
            j = bisect.bisect_left(end_t, t0) - 1
            if j >= 0 and t0 >= t_first + skip:
                blocks["after_real" if kind[j] == "real" else "after_dup"].append((r[0] - t0) * 1000.0)
    for k, v in blocks.items():
        res["wait_" + k] = {"n": len(v), "p50_ms": round(pct(v, .5), 2) if v else None, "p95_ms": round(pct(v, .95), 2) if v else None}
    threads = {}
    for r in ends:
        threads.setdefault(int(r[0] // 10), set()).add(r[1])
    res["end_threads_per_10s"] = [len(v) for _, v in sorted(threads.items())]
    # the shim's own counters (last pacing line of the app's shim log)
    sl = Path(outdir) / "ovrshim.log"
    if sl.exists():
        last = None
        for line in sl.read_text(errors="replace").splitlines():
            m = re.search(r"releases (\d+) \(late (\d+)\).*duplicate frames seen (\d+) dropped (\d+) \(pacing fix (on|off), (\d+) duplicates per real frame, free waits (\d+)\)", line)
            if m:
                last = m
        if last:
            res["shim"] = {"releases": int(last.group(1)), "late": int(last.group(2)), "dups_seen": int(last.group(3)), "dups_dropped": int(last.group(4)),
                           "fix": last.group(5), "dup_per_real": int(last.group(6)), "free_waits": int(last.group(7))}
    return res

def analyse_identity(sc, outdir):
    """The frame-identity matrix (docs/PLAN_UNIVERSAL_OPENXR.md): what each submit really was, from the app (xr_modsim's CSV END rows: rel = images
    released since the previous submit, new_pic = a picture never submitted before, same_pose = the previous submit's exact poses), against what
    VDXR reports (the shim's `app frames (VDXR)` line: frames whose swapchains released nothing) and what the shim dropped (pacing line).
    Classes: a true duplicate = same poses and a repeated picture (safe to drop); OFXR-like = same poses, new picture (must be kept);
    re-released = an image released whose picture repeats (a release-based identity calls it new). The comparisons use the app's first N submits,
    N = the frames of the VDXR line (both lines come from the same 900-frame block), or the whole run without that line.
    None when the CSV has no truth columns (an xr_modsim older than the identity matrix)."""
    f = Path(outdir) / "modsim.csv"
    if not f.exists():
        return None
    ends, waits = [], []
    for line in f.read_text(errors="replace").splitlines()[1:]:
        q = line.split(",")
        if len(q) >= 8 and q[2] == "END":
            try:   # the 9th column (eyes: projection eye images released) came with the late shapes; older CSVs have none
                ends.append((float(q[0]) / 1000.0, int(q[5]), int(q[6]), int(q[7]), int(q[8]) if len(q) >= 9 else -1))
            except ValueError:
                pass
        elif len(q) >= 3 and q[2] == "WAIT_OUT":
            try:
                waits.append(float(q[0]) / 1000.0)
            except ValueError:
                pass
    if not ends or ends[0][1] < 0:
        return None

    def classes(rows):
        c = {"submits": len(rows), "no_release": 0, "repeat_pic": 0, "same_pose": 0, "true_dup": 0, "same_pose_new_pic": 0, "re_released": 0,
             "stale_pose": 0, "one_eye": 0}
        for _, rel, newp, same, eyes in rows:
            c["no_release"] += rel == 0
            c["repeat_pic"] += newp == 0
            c["same_pose"] += same == 1
            c["true_dup"] += same == 1 and newp == 0
            c["same_pose_new_pic"] += same == 1 and newp == 1
            c["re_released"] += rel > 0 and newp == 0
            c["stale_pose"] += rel == 0 and same == 0   # the old picture under a new pose (Black Flag after its change, plan 5b)
            c["one_eye"] += eyes == 1                    # one eye's picture new, the other's from the frame before
        return c
    res = {"all": classes(ends)}
    V = analyse_vdxr_trace(outdir)
    n = V["frames"] if V else len(ends)
    res["window"] = classes(ends[:n])
    res["window_from"] = "vdxr line" if V else "whole run (no VDXR line)"
    if V:
        res["vdxr"] = {"frames": V["frames"], "resubmits": V["resubmits"]}
    sl = Path(outdir) / "ovrshim.log"
    if sl.exists():
        last = None
        for line in sl.read_text(errors="replace").splitlines():
            m = re.search(r"duplicate frames seen (\d+) dropped (\d+) \(pacing fix (on|off), (\d+) duplicates per real frame, free waits (\d+)\)", line)
            if m:
                last = m
        if last:
            res["shim"] = {"dups_seen": int(last.group(1)), "dups_dropped": int(last.group(2)), "fix": last.group(3), "free_waits": int(last.group(5))}
        idl = None
        for line in sl.read_text(errors="replace").splitlines():
            m = re.search(r"identity: arm (\d+), submits (\d+), same poses with an image released (\d+), new poses with nothing released (\d+), "
                          r"re-stamped (\d+), without runtime facts (\d+), with several (\d+)", line)
            if m:
                idl = m
        if idl:   # the frame-identity arm in force and its cumulative counters (Phase B; absent before IPC 39)
            res["shim_identity"] = dict(zip(("arm", "submits", "same_pose_released", "stale_pose", "restamped", "no_facts", "multi_facts"), map(int, idl.groups())))
    # the app's wait rate: steady part, and inside MODSIM_PAUSE_S when set (a paused app must stay paced, not spin)
    t0 = ends[0][0]
    def rate(a, b):
        k = [w for w in waits if a <= w < b]
        return round(len(k) / (b - a), 1) if b > a else None
    res["wait_rate_hz"] = rate(t0 + 3.0, ends[-1][0] - 1.0)
    ps = str(sc.get("app", {}).get("env", {}).get("MODSIM_PAUSE_S", ""))
    if ":" in ps:
        lo, hi = (float(x) for x in ps.split(":", 1))
        # the app's pause clock starts at its loop start (about the first submit); keep 1 s off both edges
        res["pause_wait_rate_hz"] = rate(t0 + lo + 1.0, t0 + hi - 1.0)
        res["pause"] = classes([e for e in ends if t0 + lo + 1.0 <= e[0] < t0 + hi - 1.0])
    return res


def analyse_stamp_truth(sc, outdir):
    """Does each picture reach the client under the pose it was rendered with? (docs/PLAN_UNIVERSAL_OPENXR.md 5b: the shaking.) The client
    reprojects a frame from the pose of its timestamp, so a picture shown under another pose moves by the difference: the stamping error.
    Per received frame: the picture's id decoded from its 16 stamp blocks (left eye), the yaw xr_modsim rendered that picture with (its DRAW
    rows), and the yaw the mock client sent for the frame's timestamp (frames.csv `yaw`, else `yaw_near`). A constant offset between the
    app's and the client's yaw is removed (the median, from the frames before MODSIM_CHANGE_AT when there are enough). A frame is a mismatch
    when |error - offset| > checks.identity.stamp.max_rad (default 0.002 rad: one frame of the rows' head motion is about 0.009). Pictures
    with an id below the CHANGE row's are "before" (the control), from it on and the extra pictures (ids from 40000) "after". The frames of
    the stream's first checks.identity.stamp.warmup_s (default 2 s, from the first decoded one) are left out: the ALVR server turns the
    tracking space once when the client's PlayspaceSync arrives (server_core connection.rs, rotation_recentering_mode Yaw), so the
    pictures that reach the client before it carry another offset (2026-11-23 Phase B arm 0: 25 frames 0 mrad, then 174 mrad for the
    whole run; whether any picture beats it is a race). None without the inputs (an xr_modsim without DRAW rows, no recorded stream)."""
    import csv
    outdir = Path(outdir)
    f, cl, fc = outdir / "modsim.csv", stream_file(outdir), outdir / "frames.csv"
    if not (f.exists() and fc.exists() and cl.exists() and cl.stat().st_size > 0):
        return None
    draws, change_id, extra = {}, None, set()
    for line in f.read_text(errors="replace").splitlines()[1:]:
        q = line.split(",")
        try:
            if len(q) >= 5 and q[2] == "DRAW":
                draws[int(q[3]) & 0xFFFF] = int(q[4]) / 1e6   # the stamp holds 16 bits (OFXR's generated ids are id + 100000)
                if 40000 <= int(q[3]) < 60000:
                    extra.add(int(q[3]))   # MODSIM_SAMEPOSE_NEW's own pictures: new, under the previous poses (must reach the client)
            elif len(q) >= 5 and q[2] == "CHANGE" and change_id is None:
                change_id = int(q[4])
        except ValueError:
            pass
    if not draws:
        return None
    scfg = ((sc.get("checks", {}).get("identity") or {}).get("stamp") or {})
    thr, warm_ns = scfg.get("max_rad", 0.002), int(1e9 * scfg.get("warmup_s", 2.0))
    cfg = negotiated_cfg(outdir)
    vals, _ = read_stamps_at(cl, stamp_points(cfg, 64, bool(cfg.get("enable_foveated_encoding"))))
    rows = list(csv.DictReader(open(fc)))
    shift = len(rows) - len(vals)   # frames the decoder could not output are at the start
    errs, unknown, no_yaw, warm, t0 = [], 0, 0, 0, None
    for i, v in enumerate(vals):
        ci = i + shift
        if not 0 <= ci < len(rows) or v in (0, 65535):   # green / idle frames read all-ones, an empty first frame reads 0
            continue
        try:
            ts = int(rows[ci].get("ts_ns") or 0)
        except ValueError:
            ts = 0
        t0 = ts if t0 is None else t0
        if ts and ts - t0 < warm_ns:   # before the server's PlayspaceSync recenter (see above)
            warm += 1
            continue
        y = rows[ci].get("yaw") or rows[ci].get("yaw_near")
        if not y:
            no_yaw += 1
            continue
        if v not in draws:
            unknown += 1
            continue
        late = v >= 40000 or (change_id is not None and v >= change_id)
        errs.append((late, draws[v] - float(y)))
    shown = {v for v in vals if v in extra}   # the extra pictures any received frame showed (a dropped one never reaches the client)
    if not errs:
        return {"frames": 0, "unknown_ids": unknown, "no_client_yaw": no_yaw, "decoded": len(vals), "received": len(rows),
                "warmup_skipped": warm, "extra_drawn": len(extra), "extra_shown": len(shown)}
    base = [e for late, e in errs if not late]
    ref = base if len(base) >= 20 else [e for _, e in errs]
    off = sorted(ref)[len(ref) // 2]

    def part(sel):
        r = sorted(abs(e - off) for late, e in errs if late == sel)
        if not r:
            return {"frames": 0}
        mis = sum(1 for x in r if x > thr)
        return {"frames": len(r), "mismatches": mis, "share": round(mis / len(r), 4), "p50_mrad": round(1000 * r[len(r) // 2], 2),
                "p95_mrad": round(1000 * r[int(0.95 * (len(r) - 1))], 2), "max_mrad": round(1000 * r[-1], 2)}
    return {"frames": len(errs), "decoded": len(vals), "received": len(rows), "unknown_ids": unknown, "no_client_yaw": no_yaw,
            "warmup_skipped": warm, "offset_rad": round(off, 5), "threshold_rad": thr, "change_id": change_id, "before": part(False), "after": part(True),
            "extra_drawn": len(extra), "extra_shown": len(shown)}
