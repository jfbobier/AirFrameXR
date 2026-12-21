"""One scenario run (harness/lib.py run_scenario): the host, the mock headset and the OpenXR app on the builder, the stability harness' faults (audio
events, memory limit, stdin feed, reconnect storm), the GPU idle gate, then the artifacts fetched into the result folder."""
import json, os, re, shutil, subprocess, threading, time
from pathlib import Path
from lib_builder import (ROOT, ROOTNAME, CACHE, HOST_EXE, CLIENT_EXE, FFMPEG, CLIENT_FLAGS, Blocked, sh, b_run, b_popen, b_put, b_get, preflight,
    foreign_host, kill_stale, derive_session, argline, BUILDER_IP, LOCAL_BIN, builder_client_hostname, win_scratch, start_limited)
from lib_artifacts import (win, source_md5)


def _audio_ps(rid, n, args, timeout=120):
    """audio_route.ps1 <args> in the interactive session; returns its output lines."""
    body = f"powershell -NoProfile -ExecutionPolicy Bypass -File runs\\{rid}\\audio_route.ps1 {args} > runs\\{rid}\\audio{n}.txt 2>&1\r\n"
    start_limited(rid, f"va_stab_au{n % 4}", f"au{n}.bat", body, f"au{n}.rc").wait(timeout)
    dst = CACHE / f"stab_audio_{rid}_{n}.txt"
    dst.unlink(missing_ok=True)
    b_get(f"runs/{rid}/audio{n}.txt", dst)
    return dst.read_text(errors="replace").splitlines() if dst.exists() else []


def _audio_parse(lines):
    d = {"default": {}, "device": {}}
    for l in lines:
        m = re.match(r"default (\w+) (.*)", l)
        if m:
            d["default"][m.group(1)] = m.group(2).strip()
        m = re.match(r"device (.*) \| vol=([\d.]+) mute=(\d)", l)
        if m:
            d["device"][m.group(1).strip()] = (float(m.group(2)), m.group(3) == "1")
    return d


def _audio_start(events, rid, rd, log):
    """Takes the audio snapshot and starts the thread that plays `events`. Returns the state `_audio_restore` needs."""
    b_put(ROOT / "harness" / "audio_route.ps1", f"runs/{rid}/audio_route.ps1")
    snap = _audio_parse(_audio_ps(rid, 0, "snapshot"))
    default = snap["default"].get("console")
    others = [n for n in snap["device"] if n != default and "cable" not in n.lower()] or [n for n in snap["device"] if n != default and "16ch" not in n.lower()]   # no second real output: the stereo cable (a stolen default)
    st = {"default": default, "orig": snap["device"].get(default), "other": others[0] if others else None, "log": [], "switched": False}
    log(f"  audio events: default output '{default}' (volume/mute {st['orig']}), alternative '{st['other']}'")
    if not default:
        st["log"].append("no default output: audio events skipped")
        return st
    t0 = time.time()

    def play():
        n = 0
        for e in sorted(events, key=lambda e: e["t"]):
            w = e["t"] - (time.time() - t0)
            if w > 0:
                time.sleep(w)
            n += 1
            a, v = e["action"], e.get("value")
            try:
                if a in ("mute", "unmute"):
                    args = f'mute "{default}" {1 if a == "mute" else 0}'
                elif a == "volume":
                    args = f'set "{default}" {v}'
                elif a == "switch" and st["other"]:
                    args = f'setdefault "{st["other"]}"'
                    st["switched"] = True
                elif a == "switch_back":
                    args = f'setdefault "{default}"'
                    st["switched"] = False
                else:
                    st["log"].append(f"{e['t']:.0f}s {a}: skipped")
                    continue
                _audio_ps(rid, 100 + n, args)
                st["log"].append(f"{e['t']:.0f}s {a} {v if v is not None else ''} done at +{time.time() - t0:.0f}s")
            except Exception as ex:   # an audio helper failing must not end the run
                st["log"].append(f"{e['t']:.0f}s {a}: {ex}")
    st["thread"] = threading.Thread(target=play)
    st["thread"].start()
    return st


def _audio_restore(st, rid, log):
    if not st.get("default"):
        return
    try:
        _audio_ps(rid, 900, f'setdefault "{st["default"]}"')
        _audio_ps(rid, 901, f'mute "{st["default"]}" 0')
        if st.get("orig"):
            _audio_ps(rid, 902, f'set "{st["default"]}" {st["orig"][0]}')
        if st["orig"] and st["orig"][1]:
            _audio_ps(rid, 903, f'mute "{st["default"]}" 1')
        st["log"].append("restored the original default output, mute and volume")
        log("  audio restored")
    except Exception as ex:
        st["log"].append(f"RESTORE FAILED: {ex}")
        log(f"  AUDIO RESTORE FAILED: {ex} (set the default output, unmute and the volume by hand)")


def launch_app(app, rid, rd, log):
    """Runs the OpenXR app (xr_probe) against VDXR+OVRShim as a NON-elevated process: the SSH session is elevated and the
    OpenXR loader ignores XR_RUNTIME_JSON for elevated processes, so it goes through a temporary LIMITED scheduled task."""
    rc, home = b_run("echo %USERPROFILE%")
    home = home.strip().splitlines()[-1].strip()
    if app.get("image"):   # a picture for the mirror's synthetic desktop (harness/mirror_demo_desktop.py), as the 1920 x 1080 raw BGRA the app reads (the desktop capture's own order)
        CACHE.mkdir(parents=True, exist_ok=True)
        raw = CACHE / "desktop.rgba"
        sh([FFMPEG, "-hide_banner", "-v", "error", "-y", "-i", str(ROOT / app["image"]), "-vf", "scale=1920:1080", "-f", "rawvideo", "-pix_fmt", "bgra", str(raw)])
        b_put(raw, f"runs/{rid}/desktop.rgba")
    # AIRFRAMEXR_APP_RUNTIME=<folder under the root>: another runtime (VDXR + shim) for an A/B without editing scenarios (docs/PLAN_VDXR_FORK_LAB.md)
    rt = app.get("runtime", os.environ.get("AIRFRAMEXR_APP_RUNTIME") or r"out\vdxr-shim")
    if os.environ.get("AIRFRAMEXR_APP_RUNTIME"):
        log(f"  app runtime: {rt} (AIRFRAMEXR_APP_RUNTIME)")
    cmd = ("@echo off\r\n"
           f"set XR_RUNTIME_JSON={home}\\{ROOTNAME}\\{rt}\\virtualdesktop-openxr.json\r\n"
           + "".join(f"set {k}={v}\r\n" for k, v in {"OVRSHIM_LOG": f"{home}\\{ROOTNAME}\\{rd}\\ovrshim.log", "OVRSHIM_FRAME_CSV": f"{home}\\{ROOTNAME}\\{rd}\\shim_frames.csv", "XR_PROBE_MARKERS_CSV": f"{home}\\{ROOTNAME}\\{rd}\\app_markers.csv", "XR_PROBE_TIMING_CSV": f"{home}\\{ROOTNAME}\\{rd}\\app_timing.csv", "MODSIM_CSV": f"{home}\\{ROOTNAME}\\{rd}\\modsim.csv", **app.get("env", {})}.items()) +
           f"cd /d {home}\\{ROOTNAME}\r\n"
           + (f"out\\mirrordesktop\\mirrordesktop.exe --log {rd}\\app.log --seconds {app.get('seconds', 25)} --no-mouse --clear {app.get('clear', '00FF00')} --input-log {rd}\\mirror_events.csv{' --synthetic' if app.get('synthetic') else ''}{' --ignore-signal' if app.get('ignore_signal') else ''}{(' --image-rgba ' + rd + chr(92) + 'desktop.rgba') if app.get('image') else ''} > {rd}\\app_stdout.txt 2>&1\r\n" if app.get("exe") == "mirrordesktop" else
              (f"build\\probe\\xr_modsim.exe {rd}\\app.log {app.get('frames', 300)} {app.get('timeout_s', 60)} > {rd}\\app_stdout.txt 2>&1\r\n" if app.get("exe") == "xr_modsim" else
  f"build\\probe\\xr_probe.exe {rd}\\app.log {app.get('frames', 300)} {app.get('timeout_s', 60)} {rd}\\app_pose.csv {(rd + chr(92) + 'app_input.csv') if app.get('input') else '-'}{(' ' + str(int(app['layer_test'])) if app.get('layer_test') else '')} > {rd}\\app_stdout.txt 2>&1\r\n")) +
           f"echo %ERRORLEVEL% > {rd}\\app.rc\r\n")
    if app.get("exe") == "custom":   # any program (a game): `command` runs in `cwd`, bounded by the scenario's app timeout (the command itself ends it)
        lines = cmd.split("\r\n")
        k = next(i for i, l in enumerate(lines) if l.startswith(("build\\probe\\xr_probe.exe", "out\\mirrordesktop")))
        lines[k] = f'cd /d "{app["cwd"]}" & {app["command"]} > {home}\\{ROOTNAME}\\{rd}\\app_stdout.txt 2>&1'
        cmd = "\r\n".join(lines)
    if app.get("kill_after_s"):   # H6: the game is killed (taskkill /f, no exit path runs) this many seconds after the launch script starts
        lines = cmd.split("\r\n")
        k = next(i for i, l in enumerate(lines) if l.startswith("build\\probe\\xr_probe.exe"))
        lines.insert(k, f'start "" /b cmd /c "ping -n {int(app["kill_after_s"]) + 1} 127.0.0.1 >nul & taskkill /f /im xr_probe.exe >nul 2>&1"')
        cmd = "\r\n".join(lines)
    local = CACHE / "app.cmd"
    CACHE.mkdir(parents=True, exist_ok=True)
    local.write_text(cmd)
    b_put(local, f"runs/{rid}/app.cmd")
    task = "openxr_app_tmp"
    b_run(f'schtasks /create /tn {task} /tr "cmd /c {home}\\{ROOTNAME}\\runs\\{rid}\\app.cmd" /sc once /st 00:00 /rl LIMITED /it /f')
    b_run(f"schtasks /run /tn {task}")
    log("  started OpenXR app (limited integrity)")
    t0 = time.time()
    thens = app.get("then") or []
    thens = [thens] if isinstance(thens, dict) else thens   # one follow-up, or a chain (the mirror, a launcher stub, the mirror again, the game)
    names = [f"app{i + 2}" for i in range(len(thens))]       # app2, app3, ...: each with its own .cmd, .log, .rc and ovrshimN.log
    for i, second in enumerate(thens):
        # another app starts while the one before it runs (the desktop mirror, then a game): the first must leave at once and the second takes the headset
        time.sleep(second.get("after_s", 10))
        n = names[i]
        if second.get("exe") == "mirrordesktop":   # a new mirror instance, as the streamer starts one when no game runs
            run2 = (f"out\\mirrordesktop\\mirrordesktop.exe --log {rd}\\{n}.log --seconds {second.get('seconds', 25)} --no-mouse --clear {app.get('clear', '00FF00')} --input-log {rd}\\{n}_events.csv"
                    f"{' --synthetic' if app.get('synthetic') else ''}{' --ignore-signal' if app.get('ignore_signal') else ''} > {rd}\\{n}_stdout.txt 2>&1\r\n")
        else:
            run2 = f"build\\probe\\xr_probe.exe {rd}\\{n}.log {second.get('frames', 300)} {second.get('timeout_s', 60)} - - > {rd}\\{n}_stdout.txt 2>&1\r\n"
        cmd2 = ("@echo off\r\n"
                f"set XR_RUNTIME_JSON={home}\\{ROOTNAME}\\{rt}\\virtualdesktop-openxr.json\r\n"
                f"set OVRSHIM_LOG={home}\\{ROOTNAME}\\{rd}\\ovrshim{i + 2}.log\r\n"
                f"cd /d {home}\\{ROOTNAME}\r\n" + run2 +
                f"echo %ERRORLEVEL% > {rd}\\{n}.rc\r\n")
        local2 = CACHE / f"{n}.cmd"
        local2.write_text(cmd2)
        b_put(local2, f"runs/{rid}/{n}.cmd")
        b_run(f'schtasks /create /tn {task}{i + 2} /tr "cmd /c {home}\\{ROOTNAME}\\runs\\{rid}\\{n}.cmd" /sc once /st 00:00 /rl LIMITED /it /f')
        b_run(f"schtasks /run /tn {task}{i + 2}")
        log(f"  started the next OpenXR app ({n}: {second.get('exe', 'xr_probe')}, limited integrity)")
    done = False
    rcs = ["app.rc"] + [f"{n}.rc" for n in names]
    extra = sum(t.get("after_s", 10) + t.get("timeout_s", 60) for t in thens)
    while time.time() - t0 < app.get("timeout_s", 60) + 40 + extra:
        got = []
        for f in rcs:
            rc, out = b_run(f"if exist runs\\{rid}\\{f} (type runs\\{rid}\\{f})")
            got.append(bool(out.strip()) and out.strip().isdigit())
        if all(got):
            done = True
            break
        time.sleep(2)
    b_run(f"schtasks /delete /tn {task} /f")
    for i in range(len(thens)):
        b_run(f"schtasks /delete /tn {task}{i + 2} /f")
    return {"app_finished": done, "app_wall_s": round(time.time() - t0, 1)}


def kill_local_stale():
    sh(["taskkill.exe", "/f", "/im", "alvr_host.exe"])


def topology(sc):
    t = sc.get("topology", {"host": "wsl", "client": "builder"})
    if t["host"] == t["client"] == "builder" and sc.get("host") is not None and not t.get("client_bind_ip"):
        raise Blocked("host and client cannot share a machine without topology.client_bind_ip (both bind UDP 9943/9944, os error 10048)")
    return t


def gpu_idle_gate(steps, log=print):
    """AIRFRAMEXR_LAB_IDLE_GPU=<percent>: before a run, wait (at most AIRFRAMEXR_LAB_IDLE_WAIT_S, 1800 s by default) until the builder's GPU is at most that busy in
    three samples 5 s apart. Another program's load on the builder (2026-11-20: 80-98 % and 88 W for an hour, the fork lab's R6 / D1 pairs) slows both arms of
    an A/B and fails the pacing checks; the wait and the load found are in result.json (steps.gpu_idle_gate). Off without the variable."""
    lim = os.environ.get("AIRFRAMEXR_LAB_IDLE_GPU")
    if not lim:
        return
    lim, deadline, t0, seen, calm = float(lim), time.time() + float(os.environ.get("AIRFRAMEXR_LAB_IDLE_WAIT_S", "1800")), time.time(), [], 0
    while True:
        rc, o = b_run("nvidia-smi --query-gpu=utilization.gpu --format=csv,noheader,nounits", timeout=60)
        try:
            u = float(o.strip().splitlines()[-1])
        except Exception:
            u = -1.0
        seen.append(u)
        calm = calm + 1 if 0 <= u <= lim else 0
        if calm >= 3 or time.time() > deadline or u < 0:
            break
        if u > lim and (sum(1 for x in seen if x > lim) == 1 or len(seen) % 12 == 0):
            log(f"  GPU busy on the builder ({u:.0f} %): waiting for <= {lim:.0f} % before the run")
        time.sleep(5)
    steps["gpu_idle_gate"] = {"limit_pct": lim, "waited_s": round(time.time() - t0, 1), "samples_pct": seen[-12:], "idle": calm >= 3}
    if calm < 3:
        log(f"  GPU still busy after {time.time() - t0:.0f} s ({seen[-1]:.0f} %): running anyway (steps.gpu_idle_gate in result.json)")


def fetch_run(rid, outdir: Path, want, whole=True):
    """Copies a run's artifacts from the builder into the result folder. `want` is [(path under runs\\<rid>, name in outdir)]; what the run did not
    produce is simply absent afterwards. whole: one recursive copy of runs\\<rid> (builder.sh get takes a folder), from which the wanted files are moved to
    their names; a file that copy did not bring when it reported an error is fetched by itself, as every file was until 1.5.4 (about 25 copies per scenario,
    many for files the scenario never writes)."""
    tmp, ok = outdir / "_run", False
    if whole:
        shutil.rmtree(tmp, ignore_errors=True)
        ok = b_get(f"runs/{rid}", tmp)
    for remote, local in want:
        src, dst = tmp / remote, outdir / local
        if whole and src.exists():
            dst.parent.mkdir(parents=True, exist_ok=True)
            if dst.is_dir():
                shutil.rmtree(dst)
            elif dst.exists():
                dst.unlink()
            shutil.move(str(src), str(dst))
        elif not ok:
            b_get(f"runs/{rid}/{remote}", dst)
    shutil.rmtree(tmp, ignore_errors=True)


def lab_env(sc, outdir: Path, log=print):
    """An A/B arm without a scenario per arm: AIRFRAMEXR_LAB_HOST_ENV / AIRFRAMEXR_LAB_APP_ENV ("NAME=value;NAME=value") are added to the environment the
    scenario gives the host (`host.env`) and the OpenXR app (`app.env`: the shim's OVRSHIM_* variables live in the game's process), over the scenario's own
    values. What was added is logged and kept in the result folder (lab_env.json), so a result says which arm it was. harness/refactor_ab.py sets them."""
    added = {}
    for var, part in (("AIRFRAMEXR_LAB_HOST_ENV", "host"), ("AIRFRAMEXR_LAB_APP_ENV", "app")):
        extra = dict(kv.split("=", 1) for kv in os.environ.get(var, "").split(";") if "=" in kv)
        if extra and isinstance(sc.get(part), dict):
            sc[part] = {**sc[part], "env": {**(sc[part].get("env") or {}), **extra}}
            added[part] = extra
        elif extra:
            log(f"  {var} ignored: the scenario has no {part}")
    if added:
        log(f"  lab environment: {added}")
        (outdir / "lab_env.json").write_text(json.dumps(added, indent=1))


def run_scenario(sc, outdir: Path, log=print):
    outdir.mkdir(parents=True, exist_ok=True)
    lab_env(sc, outdir, log)
    rid = outdir.name
    rd = f"runs\\{rid}"
    workload = os.environ.get("AIRFRAMEXR_LAB_WORKLOAD")
    if workload:
        import pacing_load
        app = sc.get("app") or {}
        if not app or app.get("exe", "xr_probe") != "xr_probe" or app.get("then"):
            raise ValueError("workload replay requires a single xr_probe app")
        # Canonical numeric data only. Never interpolate the local path into a builder command.
        rows = pacing_load.read(workload, int(app.get("frames", 300)))
        pacing_load.write(outdir / "workload.csv", rows)
        sc["app"] = {**app, "env": {**app.get("env", {}), "XR_PROBE_WORKLOAD": rd + "\\workload.csv"}}
        log(f"  replaying {len(rows)} work rows in place of the app load pattern")
    steps = {}
    t0 = time.time()
    topo = topology(sc)

    steps["preflight"] = preflight(sc)
    try:   # the GPU the run happens on: rigs.json relaxes the pacing thresholds of a laptop GPU (analyse reads rig.txt)
        _rc, _g = b_run("nvidia-smi --query-gpu=name --format=csv,noheader")
        (outdir / "rig.txt").write_text(next((l.strip() for l in _g.splitlines() if "NVIDIA" in l or "GeForce" in l or "RTX" in l), ""))
    except Exception:
        pass
    foreign = foreign_host()
    if foreign:
        raise Blocked(f"an AirFrameXR streamer outside the harness is running on the builder ({foreign}): it holds the ALVR ports and the lab never stops it; close it, then run again")
    kill_stale()
    kill_local_stale()
    b_run(f"mkdir {rd}")
    if workload:
        b_put(outdir / "workload.csv", f"runs/{rid}/workload.csv")
    h, c = sc.get("host"), sc.get("client", {})

    pin = None
    if h is not None and topo["client"] == "builder":
        pin = (builder_client_hostname(), topo.get("client_bind_ip") or BUILDER_IP)
        steps["pinned_client"] = pin[0]
    derive_session(sc, outdir / "session.json", pin)
    b_put(outdir / "session.json", f"runs/{rid}/session.json")

    gpu_idle_gate(steps, log)
    gpu_p = None
    if sc.get("gpu_sample"):
        # sample the NVIDIA GPU on the builder during the run (state, clocks, engine utilization, power, throttle reasons)
        gpu_p = b_popen(f'nvidia-smi --query-gpu=timestamp,pstate,clocks.sm,clocks.video,clocks.mem,utilization.gpu,utilization.encoder,'
                        f'utilization.decoder,power.draw,temperature.gpu,clocks_throttle_reasons.active --format=csv -lms 500 > {rd}\\gpu.csv 2>&1')
    mem_p = None
    if sc.get("sample_memory"):
        # stability harness: per process RAM / handles / dedicated VRAM once a second (harness/stability/memsample.ps1) -> mem.csv
        b_put(ROOT / "harness" / "stability" / "memsample.ps1", f"runs/{rid}/memsample.ps1")
        mem_p = b_popen(f"powershell -NoProfile -ExecutionPolicy Bypass -File {rd}\\memsample.ps1 -Out {rd}\\mem.csv -StopFile {rd}\\mem.stop")
    cpu_p = None
    if sc.get("sample_cpu"):
        # lab: the host's CPU seconds once a second (harness/cpusample.ps1) -> cpu.csv
        b_put(ROOT / "harness" / "cpusample.ps1", f"runs/{rid}/cpusample.ps1")
        cpu_p = b_popen(f"powershell -NoProfile -ExecutionPolicy Bypass -File {rd}\\cpusample.ps1 -Out {rd}\\cpu.csv -StopFile {rd}\\cpu.stop")
    host_exe = HOST_EXE
    if sc.get("install"):
        # the portable folder exactly as a user unzips it (no registry: the app gets XR_RUNTIME_JSON); the host runs from it
        # with --install-dir, so config\ and logs\ are the folder's own
        inst = f"{rd}\\AirFrameXR"
        rc, out = b_run(f"xcopy /E /I /Q /Y out\\dist\\AirFrameXR {inst} && if exist {inst}\\bin\\alvr_host.exe echo COPIED")
        if "COPIED" not in out:
            raise Blocked("portable package missing (build it first: python3 harness/run.py build gui package): " + out[-300:])
        if not sc.get("keep_package_config"):   # a user's fresh unzip has no personal settings: the lab starts from the defaults whatever the builder's folder holds
            b_run(f"echo {{}}> {inst}\\config\\airframexr.json")   # emptied, not deleted (the builder wrapper refuses deletes): {} = every default
        if sc.get("airframexr_json"):   # the user's settings file as the host reads it at start (H6: log_level from airframexr.json)
            CACHE.mkdir(parents=True, exist_ok=True)
            (CACHE / "airframexr_scenario.json").write_text(json.dumps(sc["airframexr_json"]))
            b_put(CACHE / "airframexr_scenario.json", f"{inst}/config/airframexr.json".replace("\\", "/"))
        if sc.get("fov_settings_from_gui"):
            # the settings file a user's choice in the launcher's FOV card leaves (the GUI's own code, UserFovStore.Apply, through uitest.exe), not a lab flag: the host reads it at its start
            fg = sc["fov_settings_from_gui"]
            # a uitest.exe of this checkout, built once per harness process like the session compile's (it was used only if an earlier step had left
            # one on the builder: BLOCKED in a full suite run, or a stale one from another checkout, 2026-11-27)
            import sessioncompile
            sessioncompile.ensure_uitest()
            rc, out = b_run(f"if exist _tmp\\uitest\\run\\uitest.exe (_tmp\\uitest\\run\\uitest.exe --fov-apply-to {inst}\\config\\airframexr.json --tan {','.join(map(str, fg['tan']))} --client {','.join(map(str, fg['client']))} && echo APPLIED) else echo NOUITEST")
            if "APPLIED" not in out:
                raise Blocked("uitest.exe failed: " + out[-300:])
        host_exe = f"{inst}\\bin\\alvr_host.exe"
        h = sc["host"] = {**sc["host"], "install_dir": f"%USERPROFILE%\\{ROOTNAME}\\{inst}"}
        if sc.get("app"):
            sc["app"] = {**sc["app"], "runtime": inst + "\\bin"}
        steps["installed_from"] = "out\\dist\\AirFrameXR (portable folder)"
    host_p = host_log = None
    if h is not None:
        if topo["host"] == "wsl":
            LOCAL_BIN.mkdir(parents=True, exist_ok=True)
            b_get(HOST_EXE.replace("\\", "/"), LOCAL_BIN / "alvr_host.exe")
            src_local = CACHE / Path(sc["source"]).name
            if not src_local.exists():
                source_md5(sc["source"])
            # Windows Information Protection blocks Windows processes from writing to \\wsl.localhost, so the host
            # works in a Windows-local scratch dir and the harness copies the results back from the WSL side.
            wdir = win_scratch() / rid
            wdir.mkdir(parents=True, exist_ok=True)
            shutil.copy(outdir / "session.json", wdir / "session.json")
            shutil.copy(src_local, wdir / "source.hevc")
            hostcmd = [str(LOCAL_BIN / "alvr_host.exe"), "--config-dir", win(wdir / "host_cfg"), "--session", win(wdir / "session.json"),
                       "--file", win(wdir / "source.hevc"), "--report", win(wdir / "host_report.json")]
            for k, flag in {"fps": "--fps", "seconds": "--seconds", "min_frames": "--min-frames", "connect_timeout": "--connect-timeout",
                            "exit_after_frames": "--exit-after-frames"}.items():
                if k in h:
                    hostcmd += [flag, str(h[k])]
            log("  starting host (WSL/interop)")
            host_log = open(outdir / "host_stdout.txt", "w")
            host_p = subprocess.Popen(hostcmd, stdout=host_log, stderr=subprocess.STDOUT)
        else:      # host on the builder (loopback topology: the client binds topology.client_bind_ip)
            src_arg = "" if (h.get("live") or h.get("shim")) else f'--file {sc["source"].replace("/", chr(92))} '
            dump_arg = f"--dump-qpmap {rd}\\qpmap.json " if h.get("dump_qpmap") else ""
            if h.get("host_settings"):   # docs/PLAN_1_4_FOUNDATION.md E4: the host reads this airframexr.json as an installed host reads config\\airframexr.json (the restriction,
                # the render quality, ...); the lab flags --fov-override / --fov-scale / --fov-ceiling are gone
                sf = CACHE / "host_settings.json"
                CACHE.mkdir(parents=True, exist_ok=True)
                sf.write_text(json.dumps(h["host_settings"]))
                b_put(sf, f"runs/{rid}/host_settings.json")
                dump_arg += f"--settings {rd}\\host_settings.json "
            if sc.get("host_views"):   # 2.0.5 (audit 2026-12-17 Q1): the headset views file a previous start left (config\\airframexr_views.json), as the host finds it
                vf = CACHE / "host_views.json"
                CACHE.mkdir(parents=True, exist_ok=True)
                vf.write_text(json.dumps(sc["host_views"]))
                b_run(f"if not exist {rd}\\host_cfg mkdir {rd}\\host_cfg")
                b_put(vf, f"runs/{rid}/host_cfg/airframexr_views.json")
            if h.get("encode_mask"):   # docs/PLAN_1_4_FOUNDATION.md F1: the mask object (polygon_uv_v1) as the session compile writes it, handed over as a file
                mf = CACHE / "encode_mask.json"
                CACHE.mkdir(parents=True, exist_ok=True)
                mf.write_text(json.dumps(h["encode_mask"]))
                b_put(mf, f"runs/{rid}/encode_mask.json")
                dump_arg += f"--encode-mask {rd}\\encode_mask.json "
            henv = dict(h.get("env") or {})
            if any("{root}" in str(v) for v in henv.values()):   # a scenario names a folder of the lab root by "{root}" (absolute: e.g. AIRFRAMEXR_FG_NEURAL_DIR, the DLL loader needs it)
                _, rh = b_run("echo %USERPROFILE%")
                henv = {k: str(v).replace("{root}", f"{rh.strip().splitlines()[-1].strip()}\\{ROOTNAME}") for k, v in henv.items()}
            envpre = "".join(f"set {k}={v}&& " for k, v in {"AIRFRAMEXR_PIPELINE_CSV": f"{rd}\\host_pipeline.csv", "AIRFRAMEXR_HEAD_CSV": f"{rd}\\host_head.csv", **henv}.items())
            feedpre = ""
            if sc.get("stdin_feed"):
                # stability harness: host commands at given times (the GUI's stdin lines: frame_gen, recenter, height, gamma, ...), seconds after the host starts. The pipe is held open
                # until `hold_s` (the host quits on EOF).
                feed = sorted(sc["stdin_feed"]["events"], key=lambda e: e["t"])
                ps = ["$ErrorActionPreference = 'SilentlyContinue'", "$t0 = Get-Date",
                      "function At([double]$t, [string]$l) { $w = $t - ((Get-Date) - $t0).TotalSeconds; if ($w -gt 0) { Start-Sleep -Milliseconds ([int]($w * 1000)) }; [Console]::Out.WriteLine($l); [Console]::Out.Flush() }"]
                ps += [f"At {e['t']} '{e['line']}'" for e in feed]
                ps.append(f"Start-Sleep -Seconds {int(sc['stdin_feed'].get('hold_s', 600))}")
                fl = CACHE / "feed.ps1"
                CACHE.mkdir(parents=True, exist_ok=True)
                fl.write_text("\r\n".join(ps) + "\r\n")
                b_put(fl, f"runs/{rid}/feed.ps1")
                feedpre = f"powershell -NoProfile -ExecutionPolicy Bypass -File {rd}\\feed.ps1 | "
                steps["stdin_feed_events"] = len(feed)
            lab_knob = ' --drop-duplicate-frames' if os.environ.get('AIRFRAMEXR_LAB_DROP_DUP') and 'drop_duplicate_frames' not in h else ''   # AIRFRAMEXR_LAB_DROP_DUP=1: the game frame pacing fix ON in every scenario (a scenario that sets the key itself keeps its value)
            if os.environ.get('AIRFRAMEXR_LAB_IDENTITY') and 'lab_identity' not in h:   # the frame-identity arm (0 / 1 / 2, docs/PLAN_UNIVERSAL_OPENXR.md Phase B) in every scenario
                lab_knob += f" --lab-identity {int(os.environ['AIRFRAMEXR_LAB_IDENTITY'])}"
            hostcmd = (envpre + feedpre + f'{host_exe} --config-dir {rd}\\host_cfg --session {rd}\\session.json {src_arg}{dump_arg}'
                       f'--report {rd}\\host_report.json --frames-csv {rd}\\host_frames.csv ' + ('' if 'idle_rgb' in h else '--idle-rgb 00ff00 ') + lab_knob.lstrip()+' '
                       + argline(h, {"fps": "--fps", "seconds": "--seconds", "min_frames": "--min-frames", "live": "--live", "shim": "--shim", "daemon": "--daemon", "gui": "--gui", "split_encode": "--split-encode", "codec": "--codec", "gpu_keepalive": "--gpu-keepalive",
                                     "width": "--width", "height": "--height", "height_m": "--height-m", "noise": "--noise", "qp_map": "--qp-map",
                                     "idle_rgb": "--idle-rgb", "gpu_priority": "--gpu-priority", "encode_profile": "--encode-profile", "hevc_unidir_b": "--hevc-unidir-b",
                                     "install_dir": "--install-dir", "debug": "--debug", "log_level": "--log-level", "benchmark_network": "--benchmark-network", "bench_step_s": "--bench-step-s",
                                     "connect_timeout": "--connect-timeout", "exit_after_frames": "--exit-after-frames",
                                     "running_start_ms": "--running-start-ms",
                                     "frame_gen": "--frame-gen", "frame_gen_rate": "--frame-gen-rate", "frame_gen_cap": "--frame-gen-cap", "drop_duplicate_frames": "--drop-duplicate-frames", "lab_identity": "--lab-identity", "client_box": "--client-box", "fov_quality": "--fov-quality", "mask_fill": "--mask-fill"})
                       + (f' 2>&1 | findstr "^" > {rd}\\host_stdout.txt' if h.get("stdout_pipe") else f' > {rd}\\host_stdout.txt 2>&1'))   # stdout_pipe: through a reader that a fault can freeze (the GUI reads it like that)
            if topo.get("host_launch") == "interactive":
                log("  starting host (builder, interactive session, limited)")
                host_p = start_limited(rid, "openxr_host_tmp", "host.cmd", hostcmd + "\r\n", "host.rc")
            else:
                log("  starting host (builder)")
                host_p = b_popen(hostcmd)
        time.sleep(sc.get("host_head_start_s", 3))

    env = f'set ALVR_BIND_IP={topo["client_bind_ip"]}&& ' if topo.get("client_bind_ip") else ""
    for k, v in sc.get("client_env", {}).items():
        env += f"set {k}={v}&& "
    if c.get("replay"):
        b_put(ROOT / c["replay"], f"runs/{rid}/replay.csv")   # a recorded head trace (harness/fixtures/headtraces)
    def make_client_cmd(sfx="", over=None):
        return (env + f'{CLIENT_EXE} --report {rd}\\client{sfx}_report.json --frames-csv {rd}\\frames{sfx}.csv ' + ('' if c.get('no_stream_dump') else f'--out {rd}\\client{sfx}.hevc ')
                + argline({**c, **(over or {})}, CLIENT_FLAGS)
                + (f" --controllers-csv {rd}\\controllers.csv" if c.get("controllers") and not sfx else "")
                + (f" --display-csv {rd}\\display{sfx}.csv" if c.get("display_sim") else "")
                + (f" --poses-csv {rd}\\poses.csv" if not sfx else "")
                + (f" --replay {rd}\\replay.csv" if c.get("replay") and not sfx else "")
                + f' > {rd}\\client{sfx}_stdout.txt 2>&1')
    clientcmd = make_client_cmd()
    storm = sc.get("reconnect_storm")
    client_p = None if storm else b_popen(clientcmd)
    # stability harness memory limit: {"vram_cap_mb": 6000, "ram_cap_mb": 8000, "at_s": 20, "release_s": 90} makes the machine behave as if the chain (host, app, client)
    # had only that much VRAM / RAM: the ballast (tools/stability/vram_ballast.cpp) takes what is free now minus the cap, from `at_s` on (and gives it back at `release_s`)
    ballast_started = False
    ml = sc.get("memory_limit")
    if ml:
        rc, o = b_run("nvidia-smi --query-gpu=memory.total,memory.used --format=csv,noheader,nounits")
        tot, used = [int(x) for x in o.strip().splitlines()[-1].replace(" ", "").split(",")[:2]]
        rc, o = b_run('powershell -NoProfile -Command "[int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory/1024)"')
        free_ram = int(o.strip().splitlines()[-1])
        vb = max(0, (tot - used) - ml["vram_cap_mb"]) if ml.get("vram_cap_mb") else 0
        rb = max(0, free_ram - ml["ram_cap_mb"]) if ml.get("ram_cap_mb") else 0
        at, rel = ml.get("at_s", 0), ml.get("release_s")
        sched = lambda mb: f"{at}:{mb}" + (f",{rel}:0" if rel else "")
        steps["memory_limit"] = {"vram_ballast_mb": vb, "ram_ballast_mb": rb, "gpu_total_mb": tot, "gpu_used_mb": used, "ram_free_mb": free_ram}
        log(f"  memory limit: ballast {vb} MB VRAM, {rb} MB RAM (GPU {tot} MB, {used} used; RAM free {free_ram} MB)")
        body = (f'build\\stability\\vram_ballast.exe --vram "{sched(vb)}" --ram "{sched(rb)}" --seconds {sc.get("timeout_s", 300)} '
                f'--stop-file runs\\{rid}\\ballast.stop --log runs\\{rid}\\ballast.log\r\n')
        start_limited(rid, "openxr_ballast_tmp", "ballast.cmd", body, "ballast.rc")
        ballast_started = True
    # stability harness audio disturbances while the chain streams: [{"t": s, "action": "mute"|"unmute"|"volume"|"switch"|"switch_back", "value": 0.3}], seconds from the client start. They go through
    # harness/audio_route.ps1 in the interactive session (Core Audio is not reachable from the SSH session) on the DEFAULT output; the original default, mute and volume are restored at the end
    audio_thread = None
    audio_state = {}
    if sc.get("audio_events"):
        audio_state = _audio_start(sc["audio_events"], rid, rd, log)
        audio_thread = audio_state.get("thread")
    # stability harness faults on the builder's processes, timed from the client start: {"type": "suspend", "process": "alvr_host", "at_s": 40, "for_s": 30}
    fault_logs = []
    for i, f in enumerate(sc.get("faults", [])):
        if f["type"] == "suspend":
            b_put(ROOT / "harness" / "stability" / "suspend.ps1", f"runs/{rid}/suspend.ps1")
            b_popen(f"powershell -NoProfile -ExecutionPolicy Bypass -File {rd}\\suspend.ps1 -Name {f['process']} -After {f['at_s']} -For {f['for_s']} -Log {rd}\\fault{i}.txt")
            fault_logs.append(f"fault{i}.txt")
    app = sc.get("app")
    app_thread = None
    storm_sessions = 0
    if storm:
        # stability harness: the headset comes and goes many times while the app runs (sleep, Wi-Fi drop, the user taking it off): `count` client sessions of `on_s` seconds
        # (min, max) with `gap_s` between them, seeded, against the one daemon host
        import random
        rng = random.Random(storm.get("seed", 1))
        if app:
            def _app():
                steps["app"] = launch_app(app, rid, rd, log)
            app_thread = threading.Thread(target=_app)
            app_thread.start()
        for i in range(storm["count"]):
            on = round(rng.uniform(*storm["on_s"]), 1)
            log(f"  storm session {i}: {on} s")
            p = b_popen(make_client_cmd(f"_s{i}", {"seconds": on, "connect_timeout": storm.get("connect_timeout", 40)}))
            try:
                p.wait(timeout=on + storm.get("connect_timeout", 40) + 60)
            except subprocess.TimeoutExpired:
                steps["storm_timeout"] = i
                break
            storm_sessions = i + 1
            time.sleep(round(rng.uniform(*storm["gap_s"]), 1))
        steps["storm_sessions"] = storm_sessions
        if app_thread:
            app_thread.join(timeout=(app or {}).get("timeout_s", 60) + 60)
    elif app:
        if app.get("delay_s"):
            time.sleep(app["delay_s"])     # let the stream run green first
        steps["app"] = launch_app(app, rid, rd, log)
    budget = sc.get("timeout_s", 120)
    try:
        if client_p:
            client_p.wait(timeout=budget)
        if sc.get("reconnect"):
            # the headset went away and comes back (sleep, Wi-Fi drop, app restart): the daemon host must serve it again
            time.sleep(sc["reconnect"].get("gap_s", 3))
            log("  starting second client session (reconnect)")
            client2_p = b_popen(make_client_cmd("2"))
            client2_p.wait(timeout=budget)
        if host_p and not (h or {}).get("daemon"):
            host_p.wait(timeout=budget)
        elif host_p:
            kill_stale()       # a daemon never exits by itself
    except subprocess.TimeoutExpired:
        steps["timeout"] = True
        kill_stale()
        kill_local_stale()
    if host_log:
        host_log.close()
        wdir = win_scratch() / rid
        for f in ("host_report.json",):
            if (wdir / f).exists():
                shutil.copy(wdir / f, outdir / f)
        if (wdir / "host_cfg" / "session_log.txt").exists():
            shutil.copy(wdir / "host_cfg" / "session_log.txt", outdir / "host_session_log.txt")
        shutil.rmtree(wdir, ignore_errors=True)
    if gpu_p:
        b_run("taskkill /f /im nvidia-smi.exe >nul 2>&1")
    if audio_thread:
        audio_thread.join(timeout=120)
    if audio_state:
        _audio_restore(audio_state, rid, log)
    if mem_p:
        b_run(f"echo x > {rd}\\mem.stop")
    if cpu_p:
        b_run(f"echo x > {rd}\\cpu.stop")
        time.sleep(2)
    if ballast_started:
        b_run(f"echo x > {rd}\\ballast.stop")
        time.sleep(2)
        b_run("schtasks /delete /tn openxr_ballast_tmp /f")
    steps["wall_s"] = round(time.time() - t0, 1)
    log("  fetching artifacts")
    want = []   # (path under runs\<rid>, name in the result folder)
    if h is not None and topo["host"] == "builder":
        want += [(f, f) for f in ("host_report.json", "host_stdout.txt", "host_frames.csv", "host_pipeline.csv", "host_pipeline_fates.csv", "host_head.csv")]
        if sc.get("install"):
            want += [("AirFrameXR/config/session.json", "host_session_final.json"), ("AirFrameXR/logs", "logs")]      # logs: AirFrameXR.log, alvr.log, debug\<time>\...
        else:
            want += [("host_cfg/session_log.txt", "host_session_log.txt"), ("host_cfg/session.json", "host_session_final.json"),
                     ("host_cfg/airframexr_views.json", "host_views_final.json")]   # the views file the host leaves for the next start (checks.views_file)
        if h.get("dump_qpmap"):
            want.append(("qpmap.json", "qpmap.json"))   # the map the host built (its dump)
    if gpu_p:
        want.append(("gpu.csv", "gpu.csv"))
    if mem_p:
        want.append(("mem.csv", "mem.csv"))
    if cpu_p:
        want.append(("cpu.csv", "cpu.csv"))
    if ballast_started:
        want.append(("ballast.log", "ballast.log"))
    want += [(fl, fl) for fl in fault_logs]
    if audio_state:
        (outdir / "audio_events.log").write_text("\n".join(audio_state.get("log", [])) + "\n")
    if app:
        want += [(f, f) for f in ("app.log", "app_pose.csv", "app_input.csv", "app_timing.csv", "app_markers.csv", "shim_frames.csv", "app_stdout.txt", "app.rc", "ovrshim.log", "mirror_events.csv", "modsim.csv")]
        nthen = len([app["then"]] if isinstance(app.get("then"), dict) else (app.get("then") or []))
        for i in range(nthen):
            want += [(f, f) for f in (f"app{i + 2}.log", f"app{i + 2}_stdout.txt", f"app{i + 2}.rc", f"ovrshim{i + 2}.log", f"app{i + 2}_events.csv")]
    if storm:
        for i in range(storm_sessions):
            want += [(f, f) for f in (f"client_s{i}_report.json", f"client_s{i}_stdout.txt", f"frames_s{i}.csv", f"display_s{i}.csv")]
    else:
        want += [(f, f) for f in ("client_report.json", "client_stdout.txt", "frames.csv") + (() if sc.get("client", {}).get("no_stream_dump") else ("client.hevc", "client.ivf"))]
    if sc.get("reconnect"):
        want += [(f, f) for f in ("client2_report.json", "client2_stdout.txt", "frames2.csv", "client2.hevc", "client2.ivf")]
    if sc.get("client", {}).get("controllers"):
        want.append(("controllers.csv", "controllers.csv"))
    if sc.get("client", {}).get("display_sim") and not storm:
        want.append(("display.csv", "display.csv"))
    if not storm:
        want.append(("poses.csv", "poses.csv"))
    # one copy of the run folder instead of a copy per file, except where the folder holds much that is not wanted: the package of an `install` scenario,
    # the stream dumps of every session of a reconnect storm
    fetch_run(rid, outdir, want, whole=not sc.get("install") and not storm)
    if workload:
        steps["gpu_copy_times"] = pacing_load.verify(outdir)
        (outdir / "gpu_copy_times.json").write_text(json.dumps(steps["gpu_copy_times"], indent=2))
    return steps
