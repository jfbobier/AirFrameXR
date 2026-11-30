"""Harness library: builder access, process orchestration, analysis, checks. Stdlib only."""
import hashlib, json, math, os, re, shutil, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent          # the repository root
BUILDER = ROOT / "tools" / "builder.sh"


def _builder_root():
    """The builder's working folder under %USERPROFILE% (tools/builder.local AIRFRAMEXR_BUILDER_ROOT, default openxr; same as builder.sh)."""
    v = os.environ.get("AIRFRAMEXR_BUILDER_ROOT")
    loc = ROOT / "tools" / (f"builder.{os.environ['AIRFRAMEXR_PROFILE']}.local" if os.environ.get("AIRFRAMEXR_PROFILE") else "builder.local")
    if not v and loc.exists():
        v = next((l.split("=", 1)[1].strip() for l in loc.read_text().splitlines() if l.startswith("AIRFRAMEXR_BUILDER_ROOT=")), None)
    return v or "openxr"


ROOTNAME = _builder_root()
RESULTS = ROOT / "harness" / "results"
CACHE = ROOT / "harness" / "cache"
HOST_EXE = r"src\ALVR-v20.14.1\target\release\alvr_host.exe"
CLIENT_EXE = r"src\ALVR-v20.14.1\target\release\alvr_client_headless.exe"
FFMPEG_WIN = "ffmpeg.exe"        # Windows ffmpeg via WSL interop, D3D11VA on the AMD iGPU
FFMPEG = "ffmpeg"                 # native software fallback
FFPROBE = "ffprobe"


CLIENT_FLAGS = {"seconds": "--seconds", "connect_timeout": "--connect-timeout", "min_frames": "--min-frames",
                              "exit_after_frames": "--exit-after-frames", "yaw_amp": "--yaw-amp", "yaw_hz": "--yaw-hz",
                              "refresh": "--refresh", "res": "--res", "decode_ms": "--decode-ms",
                              "no_10bit": "--no-10bit", "no_foveation": "--no-foveation", "controllers": "--controllers",
                              "views_after_first_frame": "--views-after-first-frame", "encoding_gamma": "--encoding-gamma",
                              "display_sim": "--display-sim", "poll_ms": "--poll-ms", "queue_max": "--queue-max", "motion": "--motion",
                              "noise_mdeg": "--noise-mdeg", "bunch": "--bunch", "track_late": "--track-late", "track_blackout": "--track-blackout", "track_after_frame": "--track-after-frame", "track_frames_needed": "--track-frames-needed", "ts_jitter_ns": "--ts-jitter-ns", "display_hz": "--display-hz", "display_switch": "--display-switch", "net_ms": "--net-ms", "net_sd_ms": "--net-sd-ms", "net_spike": "--net-spike", "decode_sd_ms": "--decode-sd-ms", "draw_ms": "--draw-ms", "draw_sd_ms": "--draw-sd-ms", "real_views": "--real-views", "views_tan": "--views-tan", "height": "--height"}


class Blocked(Exception):
    """Infrastructure problem: the scenario could not be evaluated (not a product failure)."""


def sh(cmd, timeout=600, check=False, text=True):
    for i in range(6):     # the builder's sshd sometimes drops a fresh connection (255): retry
        p = subprocess.run(cmd, capture_output=True, text=text, errors="replace", timeout=timeout)
        if p.returncode != 255 or i == 5:
            break
        time.sleep(3 + 2 * i)
    if check and p.returncode:
        raise Blocked(f"{cmd[:3]} failed ({p.returncode}): {p.stdout[-300:]} {p.stderr[-300:]}")
    return p


_VS = []


def vs_install():
    """The builder's newest Visual Studio with the C++ tools (vswhere, the way tools/remote/vs.ps1 finds it): its install folder, for the harness scripts that
    call csc / vcvars64 themselves. Asked once per run."""
    if not _VS:
        rc, out = b_run('"C:\\Program Files (x86)\\Microsoft Visual Studio\\Installer\\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath')
        lines = [l.strip() for l in out.splitlines() if l.strip() and ":\\" in l]
        _VS.append(lines[-1] if lines else "C:\\Program Files\\Microsoft Visual Studio\\2022\\Community")
    return _VS[0]


def b_run(cmd, timeout=600):
    """Run a cmd.exe command in ~/openxr on the builder."""
    for i in range(6):
        p = subprocess.run(["bash", str(BUILDER), "run", cmd], capture_output=True, timeout=timeout)
        if p.returncode != 255 or i == 5:
            break
        time.sleep(3 + 2 * i)
    return p.returncode, p.stdout.decode(errors="replace").replace("\x00", "").replace("\r", "")


def b_popen(cmd):
    return subprocess.Popen(["bash", str(BUILDER), "run", cmd], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)


def b_put(local, remote_rel):
    sh(["bash", str(BUILDER), "put", str(local), remote_rel], check=True)


def b_get(remote_rel, local):
    Path(local).parent.mkdir(parents=True, exist_ok=True)
    p = sh(["bash", str(BUILDER), "get", remote_rel, str(local)])
    return p.returncode == 0


# ---------------------------------------------------------------------------------------------------------
def preflight(sc):
    notes = []
    rc, out = b_run("echo builder-ok")
    if "builder-ok" not in out:
        raise Blocked(f"builder unreachable (tools/builder.sh -> {out.strip()[:200]!r})")
    for exe in (HOST_EXE, CLIENT_EXE):
        rc, out = b_run(f"if exist {exe} (echo yes) else (echo no)")
        if "yes" not in out:
            raise Blocked(f"missing on builder: {exe} (run: python3 harness/run.py build)")
    if sc.get("source"):
        rc, out = b_run(f"if exist {sc['source'].replace('/', chr(92))} (echo yes) else (echo no)")
        if "yes" not in out:
            raise Blocked(f"missing source on builder: {sc['source']}")
    if shutil.which(FFPROBE) is None or shutil.which(FFMPEG) is None:
        raise Blocked("ffmpeg/ffprobe not installed in WSL")
    notes.append("builder ok")
    return notes


def foreign_host():
    """The path of an alvr_host.exe running on the builder from outside the harness's root (an installed AirFrameXR), or None."""
    rc, out = b_run('powershell -NoProfile -Command "Get-CimInstance Win32_Process -Filter \\"Name = \'alvr_host.exe\'\\" | Where-Object { $_.ExecutablePath -and $_.ExecutablePath -notlike (\'*\\' + ROOTNAME + '\\*\') } | ForEach-Object { $_.ExecutablePath }"')
    paths = [l.strip() for l in (out or "").splitlines() if l.strip().lower().endswith("alvr_host.exe")]
    return paths[0] if paths else None


def kill_stale():
    # the scheduled tasks first: `schtasks /run` does nothing while a task is still running (a feeder or a frozen host left by an aborted run kept the next run's
    # host from starting), and /end takes the task's whole process tree (cmd, feeder, host)
    for task in ("openxr_host_tmp", "openxr_app_tmp", "openxr_ballast_tmp", "openxr_dbg"):
        b_run(f"schtasks /end /tn {task} >nul 2>&1")
    # only processes started from the harness's own root: an AirFrameXR the user installed and started (its host, its line test's xr_probe) is never stopped
    # (until 2026-11-20 this was taskkill /im by name: the lab killed the owner's streamer host five times on the 5090, field log 2026-11-20 00:37-02:00)
    names = "|".join(n.replace(".", "\\.") for n in ("alvr_host.exe", "alvr_client_headless.exe", "xr_probe.exe", "vram_ballast.exe", "findstr.exe"))
    b_run('powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { $_.Name -match \'^(' + names + ')$\' -and $_.ExecutablePath -like (\'*\\' + ROOTNAME + '\\*\') } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }" >nul 2>&1')
    # the audio / UI harnesses start the packaged streamer (and its host) through their own scheduled tasks (va_*): end those tasks too, and any streamer, launcher or desktop mirror
    # running from the harness's own folders (runs\, out\, build\; never an install the user started elsewhere). A streamer left by an aborted run kept its host's ports, and the next
    # start's host died on them.
    b_run('powershell -NoProfile -Command "Get-ScheduledTask | Where-Object { $_.TaskName -like \'va_*\' } | ForEach-Object { Stop-ScheduledTask -TaskName $_.TaskName }" >nul 2>&1')
    b_run('powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { $_.Name -match \'^(streamer|AirFrameXR|launcher|configure|mirrordesktop|uitest)\\.exe$\' -and $_.ExecutablePath -match \'\\\\(runs|out|build|_tmp)\\\\\' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }" >nul 2>&1')
    # helper scripts of an aborted stability run (the sampler loops until its stop file exists, the freezers sleep): end them by their command line
    b_run('powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like \'*memsample.ps1*\' -or $_.CommandLine -like \'*suspend.ps1*\' -or $_.CommandLine -like \'*feed.ps1*\' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }" >nul 2>&1')


def derive_session(sc, dst: Path, pin=None):
    """pin = (hostname, ip): pre-trusted client reached by manual IP (discovery broadcasts do not cross subnets)."""
    s = json.load(open(ROOT / "harness" / "fixtures" / "session.user.json"))
    s["client_connections"] = {}
    if pin:
        s["client_connections"][pin[0]] = {"display_name": "Mock client", "current_ip": None, "manual_ips": [pin[1]],
                                           "trusted": True, "connection_state": "Disconnected"}
    disc = s["session_settings"]["connection"]["client_discovery"]
    disc["enabled"] = True
    disc["content"]["auto_trust_clients"] = True
    for path, val in sc.get("session_overrides", {}).items():     # "a.b.c": value
        d = s
        keys = path.split(".")
        for k in keys[:-1]:
            d = d[k]
        d[keys[-1]] = val
    oc = s["openvr_config"]
    if not oc.get("enable_foveated_encoding") and not sc.get("keep_cache_stale"):
        for k in [k for k in oc if k.startswith("foveation_")]:    # what ALVR itself persists when foveation is off
            oc[k] = 0.0
    cmp_ = sc.get("compile")
    if cmp_ is not None:
        # the scenario runs the session the streamer would compile from this one as the golden master (SessionCompiler itself, on the builder), not the fixture as it is
        import sessioncompile
        s, line, _ = sessioncompile.compile_session(s, cmp_.get("settings", {}), cmp_.get("views"))
        print(f"  session compiled: {line}")
        for path, val in sc.get("after_compile_overrides", {}).items():     # like session_overrides, but on the compiled session (to change one number the compile made)
            d = s
            keys = path.split(".")
            for k in keys[:-1]:
                d = d[k]
            d[keys[-1]] = val
    dst.write_text(json.dumps(s, indent=1))


def argline(d, mapping):
    parts = []
    for k, flag in mapping.items():
        if k in d and d[k] is not None:
            v = d[k]
            if isinstance(v, bool):
                if v:
                    parts.append(flag)
            else:
                parts.append(f"{flag} {v}")
    return " ".join(parts)


def _builder_ip():
    """The builder's address as the mock client on the builder reaches the host (AIRFRAMEXR_BUILDER_IP, else the host part of
    AIRFRAMEXR_BUILDER / tools/builder.local)."""
    if os.environ.get("AIRFRAMEXR_BUILDER_IP"):
        return os.environ["AIRFRAMEXR_BUILDER_IP"]
    b = os.environ.get("AIRFRAMEXR_BUILDER", "")
    loc = ROOT / "tools" / (f"builder.{os.environ['AIRFRAMEXR_PROFILE']}.local" if os.environ.get("AIRFRAMEXR_PROFILE") else "builder.local")
    if not b and loc.exists():
        b = next((l.split("=", 1)[1].strip() for l in loc.read_text().splitlines() if l.startswith("AIRFRAMEXR_BUILDER=")), "")
    return b.rsplit("@", 1)[-1] or "127.0.0.1"


BUILDER_IP = _builder_ip()
LOCAL_BIN = ROOT / "build" / "bin"


def builder_client_hostname():
    rc, out = b_run(r'type "%APPDATA%\ALVR\ALVR Client\session.json"')
    m = re.search(r'"hostname"\s*:\s*"([^"]+)"', out)
    if not m:       # generate the persistent client config by starting the client once
        b_run(f"{CLIENT_EXE} --connect-timeout 1 > nul 2>&1")
        rc, out = b_run(r'type "%APPDATA%\ALVR\ALVR Client\session.json"')
        m = re.search(r'"hostname"\s*:\s*"([^"]+)"', out)
    if not m:
        raise Blocked("cannot determine the mock client hostname on the builder")
    return m.group(1)


def win_scratch():
    """Windows-local scratch dir reachable from WSL (e.g. /mnt/c/Users/<u>/AppData/Local/Temp/openxr_harness)."""
    t = sh(["cmd.exe", "/c", "echo %LOCALAPPDATA%"]).stdout.strip().replace("\r", "")
    p = Path(sh(["wslpath", "-u", t]).stdout.strip()) / "Temp" / "openxr_harness"
    p.mkdir(parents=True, exist_ok=True)
    return p


class TaskProc:
    """Handle for a process started through a temporary LIMITED scheduled task in the interactive session."""
    def __init__(self, rid, task, rc_name):
        self.rid, self.task, self.rc_name, self.returncode = rid, task, rc_name, None

    def wait(self, timeout):
        t0 = time.time()
        while time.time() - t0 < timeout:
            rc, out = b_run(f"if exist runs\\{self.rid}\\{self.rc_name} (type runs\\{self.rid}\\{self.rc_name})")
            if out.strip().isdigit():
                self.returncode = int(out.strip())
                break
            time.sleep(2)
        b_run(f"schtasks /delete /tn {self.task} /f")
        if self.returncode is None:
            raise subprocess.TimeoutExpired(self.task, timeout)
        return self.returncode


def start_limited(rid, task, script_name, body, rc_name, env=None):
    """Starts `body` (cmd lines) non-elevated in the interactive session (needed for XR_RUNTIME_JSON and for D3D shared
    resources, which do not cross Windows sessions). The exit code is written to runs\\<rid>\\<rc_name>."""
    rc, home = b_run("echo %USERPROFILE%")
    home = home.strip().splitlines()[-1].strip()
    cmd = "@echo off\r\n" + "".join(f"set {k}={v}\r\n" for k, v in (env or {}).items()) + f"cd /d {home}\\{ROOTNAME}\r\n" + body + \
          f"echo %ERRORLEVEL% > runs\\{rid}\\{rc_name}\r\n"
    local = CACHE / script_name
    CACHE.mkdir(parents=True, exist_ok=True)
    local.write_text(cmd)
    b_put(local, f"runs/{rid}/{script_name}")
    b_run(f'schtasks /create /tn {task} /tr "cmd /c {home}\\{ROOTNAME}\\runs\\{rid}\\{script_name}" /sc once /st 00:00 /rl LIMITED /it /f')
    b_run(f"schtasks /run /tn {task}")
    return TaskProc(rid, task, rc_name)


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


def run_scenario(sc, outdir: Path, log=print):
    outdir.mkdir(parents=True, exist_ok=True)
    rid = outdir.name
    rd = f"runs\\{rid}"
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
            if h.get("encode_mask"):   # docs/PLAN_1_4_FOUNDATION.md F1: the mask object (polygon_uv_v1) as the session compile writes it, handed over as a file
                mf = CACHE / "encode_mask.json"
                CACHE.mkdir(parents=True, exist_ok=True)
                mf.write_text(json.dumps(h["encode_mask"]))
                b_put(mf, f"runs/{rid}/encode_mask.json")
                dump_arg += f"--encode-mask {rd}\\encode_mask.json "
            envpre = "".join(f"set {k}={v}&& " for k, v in {"AIRFRAMEXR_PIPELINE_CSV": f"{rd}\\host_pipeline.csv", "AIRFRAMEXR_HEAD_CSV": f"{rd}\\host_head.csv", **(h.get("env") or {})}.items())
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
                       + argline(h, {"fps": "--fps", "seconds": "--seconds", "min_frames": "--min-frames", "live": "--live", "shim": "--shim", "daemon": "--daemon", "gui": "--gui", "split_encode": "--split-encode", "gpu_keepalive": "--gpu-keepalive",
                                     "width": "--width", "height": "--height", "height_m": "--height-m", "noise": "--noise", "qp_map": "--qp-map",
                                     "idle_rgb": "--idle-rgb", "gpu_priority": "--gpu-priority", "encode_profile": "--encode-profile",
                                     "install_dir": "--install-dir", "debug": "--debug", "log_level": "--log-level", "benchmark_network": "--benchmark-network", "bench_step_s": "--bench-step-s",
                                     "connect_timeout": "--connect-timeout", "exit_after_frames": "--exit-after-frames",
                                     "running_start_ms": "--running-start-ms",
                                     "head_wait_ms": "--head-wait-ms", "predict_missing_head": "--predict-missing-head", "head_in_order": "--head-in-order",
                                     "frame_gen": "--frame-gen", "frame_gen_rate": "--frame-gen-rate", "frame_gen_cap": "--frame-gen-cap", "drop_duplicate_frames": "--drop-duplicate-frames", "lab_identity": "--lab-identity", "frame_gen_t": "--frame-gen-t", "client_box": "--client-box", "fov_quality": "--fov-quality", "mask_fill": "--mask-fill"})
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
        time.sleep(2)
    if ballast_started:
        b_run(f"echo x > {rd}\\ballast.stop")
        time.sleep(2)
        b_run("schtasks /delete /tn openxr_ballast_tmp /f")
    steps["wall_s"] = round(time.time() - t0, 1)
    log("  fetching artifacts")
    if h is not None and topo["host"] == "builder":
        for f in ("host_report.json", "host_stdout.txt", "host_frames.csv", "host_pipeline.csv", "host_pipeline_fates.csv", "host_head.csv"):
            b_get(f"runs/{rid}/{f}", outdir / f)
        if sc.get("install"):
            b_get(f"runs/{rid}/AirFrameXR/config/session.json", outdir / "host_session_final.json")
            b_get(f"runs/{rid}/AirFrameXR/logs", outdir / "logs")      # AirFrameXR.log, alvr.log, debug\<time>\...
        else:
            b_get(f"runs/{rid}/host_cfg/session_log.txt", outdir / "host_session_log.txt")
            b_get(f"runs/{rid}/host_cfg/session.json", outdir / "host_session_final.json")
        if h.get("dump_qpmap"):
            b_get(f"runs/{rid}/qpmap.json", outdir / "qpmap.json")   # what ALVR negotiated (openvr_config)
    if gpu_p:
        b_get(f"runs/{rid}/gpu.csv", outdir / "gpu.csv")
    if mem_p:
        b_get(f"runs/{rid}/mem.csv", outdir / "mem.csv")
    if ballast_started:
        b_get(f"runs/{rid}/ballast.log", outdir / "ballast.log")
    for fl in fault_logs:
        b_get(f"runs/{rid}/{fl}", outdir / fl)
    if audio_state:
        (outdir / "audio_events.log").write_text("\n".join(audio_state.get("log", [])) + "\n")
    if app:
        for f in ("app.log", "app_pose.csv", "app_input.csv", "app_timing.csv", "app_markers.csv", "shim_frames.csv", "app_stdout.txt", "app.rc", "ovrshim.log", "mirror_events.csv", "modsim.csv"):
            b_get(f"runs/{rid}/{f}", outdir / f)
        nthen = len([app["then"]] if isinstance(app.get("then"), dict) else (app.get("then") or []))
        for i in range(nthen):
            for f in (f"app{i + 2}.log", f"app{i + 2}_stdout.txt", f"app{i + 2}.rc", f"ovrshim{i + 2}.log", f"app{i + 2}_events.csv"):
                b_get(f"runs/{rid}/{f}", outdir / f)
    if storm:
        for i in range(storm_sessions):
            for f in (f"client_s{i}_report.json", f"client_s{i}_stdout.txt", f"frames_s{i}.csv", f"display_s{i}.csv"):
                b_get(f"runs/{rid}/{f}", outdir / f)
    else:
        for f in ("client_report.json", "client_stdout.txt", "frames.csv") + (() if sc.get("client", {}).get("no_stream_dump") else ("client.hevc",)):
            b_get(f"runs/{rid}/{f}", outdir / f)
    if sc.get("reconnect"):
        for f in ("client2_report.json", "client2_stdout.txt", "frames2.csv", "client2.hevc"):
            b_get(f"runs/{rid}/{f}", outdir / f)
    if sc.get("client", {}).get("controllers"):
        b_get(f"runs/{rid}/controllers.csv", outdir / "controllers.csv")
    if sc.get("client", {}).get("display_sim") and not storm:
        b_get(f"runs/{rid}/display.csv", outdir / "display.csv")
    if not storm:
        b_get(f"runs/{rid}/poses.csv", outdir / "poses.csv")
    return steps


# ---------------------------------------------------------------------------------------------------------
def jload(p):
    try:
        return json.load(open(p))
    except Exception:
        return None


def report_from_stdout(path):
    """Fallback: the last {"event":"report"} JSON line printed by alvr_host."""
    try:
        for line in reversed(open(path, errors="replace").read().splitlines()):
            if '"event":"report"' in line.replace(" ", ""):
                return json.loads(line)["data"]
    except Exception:
        pass
    return None


def ffprobe_props(path):
    p = sh([FFPROBE, "-v", "error", "-select_streams", "v:0", "-show_entries",
            "stream=codec_name,profile,pix_fmt,width,height,color_range,color_space,color_transfer", "-of", "json", str(path)])
    try:
        return json.loads(p.stdout)["streams"][0]
    except Exception:
        return None


def win(path):
    return sh(["wslpath", "-w", str(path)]).stdout.strip()


def framemd5(path, hw=True):
    """Per-frame md5 list via Windows ffmpeg with D3D11VA (AMD iGPU), falling back to native software ffmpeg."""
    attempts = [([FFMPEG_WIN, "-hwaccel", "d3d11va"], win(path), "d3d11va"), ([FFMPEG], str(path), "software")] if hw else [([FFMPEG], str(path), "software")]
    for pre, arg, mode in attempts:
        if shutil.which(pre[0]) is None:
            continue
        p = sh(pre + ["-hide_banner", "-v", "error", "-i", arg, "-f", "framemd5", "-"], timeout=1800)
        sums = [l.split(",")[-1].strip() for l in p.stdout.splitlines() if l and not l.startswith("#")]
        if sums and "Error" not in p.stderr and "error" not in p.stderr.lower():
            return sums, mode, ""
        if sums:
            return sums, mode, p.stderr[:300]
    return [], "none", "decode failed"


def source_md5(source_rel):
    CACHE.mkdir(parents=True, exist_ok=True)
    local = CACHE / Path(source_rel.replace("\\", "/")).name
    if not local.exists():
        b_get(source_rel.replace("\\", "/"), local)
    key = CACHE / (local.name + "." + hashlib.sha1(str(local.stat().st_size).encode()).hexdigest()[:8] + ".md5.json")
    if key.exists():
        return json.load(open(key))
    sums, mode, err = framemd5(local)
    json.dump({"sums": sums, "mode": mode}, open(key, "w"))
    return {"sums": sums, "mode": mode}


def read_counters(path, block=128):
    """Decode the stamped 16-bit frame counter (16 blocks of block x block in the top-left) and the gray of the patch
    right of it, from every frame. Returns (counters, patch_values, decoder)."""
    vf = (f"split=2[a][b];[a]crop={16*block}:{block}:0:0,scale=16:1:flags=area,format=gray[c];"
          f"[b]crop={block}:{block}:{16*block}:0,scale=1:1:flags=area,format=gray,scale=16:1:flags=neighbor[g];[c][g]hstack")
    # software decode on purpose: the D3D11VA p010 download returns wrong values after crop/scale on this driver
    for pre, arg, mode in [([FFMPEG], str(path), "software")]:
        p = subprocess.run(pre + ["-hide_banner", "-v", "error", "-i", arg, "-filter_complex", vf, "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True, timeout=1800)
        data = p.stdout
        if data and len(data) % 32 == 0:
            vals, patch = [], []
            for i in range(0, len(data), 32):
                vals.append(sum((1 << b) for b in range(16) if data[i + b] > 127))
                patch.append(data[i + 16])
            return vals, patch, mode
    return [], [], "none"


# ---- ALVR foveated encoding oracle (independent Python port of FFR.cpp CalculateFoveationVars + the compress shader) ----
def fov_vars(eye_w, eye_h, cfg):
    """Port of FFR.cpp CalculateFoveationVars, including its float32 variables and double intermediates (the rounding decides whether
    the optimized size lands on a multiple of 32 or one step above it)."""
    import math
    import numpy as np
    f = np.float32
    tw, th = f(eye_w), f(eye_h)
    cx, cy = f(cfg["foveation_center_size_x"]), f(cfg["foveation_center_size_y"])
    sx, sy = f(cfg["foveation_center_shift_x"]), f(cfg["foveation_center_shift_y"])
    rx, ry = f(cfg["foveation_edge_ratio_x"]), f(cfg["foveation_edge_ratio_y"])
    d = float
    ex, ey = f(tw - f(cx * tw)), f(th - f(cy * th))
    cxa = f(1.0 - math.ceil(d(ex) / (d(rx) * 2.0)) * (d(rx) * 2.0) / d(tw))
    cya = f(1.0 - math.ceil(d(ey) / (d(ry) * 2.0)) * (d(ry) * 2.0) / d(th))
    exa, eya = f(tw - f(cxa * tw)), f(th - f(cya * th))
    sxa = f(math.ceil(d(f(sx * exa)) / (d(rx) * 2.0)) * (d(rx) * 2.0) / d(exa))
    sya = f(math.ceil(d(f(sy * eya)) / (d(ry) * 2.0)) * (d(ry) * 2.0) / d(eya))
    fsx = f(d(cxa) + (1.0 - d(cxa)) / d(rx))
    fsy = f(d(cya) + (1.0 - d(cya)) / d(ry))
    ow, oh = f(fsx * tw), f(fsy * th)
    owa = math.ceil(d(f(ow / f(32.0)))) * 32
    oha = math.ceil(d(f(oh / f(32.0)))) * 32
    ratio = (float(f(ow / f(owa))), float(f(oh / f(oha))))
    return {"opt_w": owa, "opt_h": oha, "ratio": ratio, "center": (float(cxa), float(cya)), "shift": (float(sxa), float(sya)),
            "edge": (float(rx), float(ry))}


def _fov_f(e, cs, sh, er):
    """The compress shader's output->source mapping for one axis (eye uv in, source uv out)."""
    c0 = (1.0 - cs) / 2.0
    c1 = (er - 1.0) * c0 * (sh + 1.0) / er
    c2 = (er - 1.0) * cs + 1.0
    lo = c0 * (sh + 1.0) / c2
    hi = c0 * (sh - 1.0) / c2 + 1.0
    center = e * c2 / er + c1
    d2, d3 = e * c2, (e - 1.0) * c2 + 1.0
    if e < lo:
        g1 = e / lo
        return g1 * center + (1.0 - g1) * d2
    if e > hi:
        g2 = (1.0 - e) / (1.0 - hi)
        return g2 * center + (1.0 - g2) * d3
    return center


def fov_forward(src, axis, v):
    """Source position (0..1 of the eye) -> position (0..1 of the optimized eye area) by inverting the monotone mapping."""
    cs, sh, er, ratio = v["center"][axis], v["shift"][axis], v["edge"][axis], v["ratio"][axis]
    lo, hi = 0.0, 1.0 / ratio
    for _ in range(60):
        mid = (lo + hi) / 2
        if _fov_f(mid, cs, sh, er) < src:
            lo = mid
        else:
            hi = mid
    return (lo + hi) / 2 * ratio


def stamp_points(cfg, block, foveated):
    """Where the left eye's stamp (16 counter blocks + gray patch, 64px blocks at the eye's top-left) sits in the decoded frame."""
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    srcs = [(block * i + block // 2, block // 2) for i in range(16)] + [(16 * block + block // 2, block // 2)]
    if not foveated:
        return [(x, y) for x, y in srcs]
    v = fov_vars(ew, eh, cfg)
    return [(int(fov_forward(x / ew, 0, v) * v["opt_w"]), int(fov_forward(y / eh, 1, v) * v["opt_h"])) for x, y in srcs]


def read_stamps_at(path, pts):
    """Per frame, thresholds a 2x2 average at each point: returns (counters, gray_patch_values). Software decode."""
    n = len(pts)
    chains = ";".join(f"[a{i}]crop=2:2:{max(x - 1, 0)}:{max(y - 1, 0)},scale=1:1:flags=area,format=gray[b{i}]" for i, (x, y) in enumerate(pts))
    vf = f"split={n}" + "".join(f"[a{i}]" for i in range(n)) + ";" + chains + ";" + "".join(f"[b{i}]" for i in range(n)) + f"hstack=inputs={n}"
    p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(path), "-filter_complex", vf, "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True, timeout=1800)
    d = p.stdout
    vals, patch = [], []
    if d and len(d) % n == 0:
        for i in range(0, len(d), n):
            vals.append(sum((1 << b) for b in range(16) if d[i + b] > 127))
            patch.append(d[i + 16])
    return vals, patch


# ---- composition-layer oracle: independent pinhole projection of where each layer's test points must appear ----------------
PHASE_FRAMES = 90
CUBE_FACE = {"+X": (255, 0, 0), "-X": (0, 255, 0), "+Y": (0, 0, 255), "-Y": (255, 255, 0), "+Z": (255, 0, 255), "-Z": (0, 255, 255)}
QUAD_COLORS = {"TL": (255, 0, 0), "TR": (0, 255, 0), "BL": (0, 0, 255), "BR": (255, 255, 255)}


def layer_expectations(eye_w, eye_h, tan_l, tan_r, tan_u, tan_d, cube=False):
    """[(phase, name, (x, y) in the decoded frame, expectation)], expectation = ('rgb', (r, g, b), tol) | ('dark',) | ('notred',)."""
    import math

    def px(X, Y, Z, eye=0):
        nx = (X / -Z) / (tan_r if X >= 0 else tan_l)
        ny = (Y / -Z) / (tan_u if Y >= 0 else tan_d)
        return int((nx * 0.5 + 0.5) * eye_w) + eye * eye_w, int((0.5 - ny * 0.5) * eye_h)

    def ndc_px(nx, ny, eye=0):
        return int((nx * 0.5 + 0.5) * eye_w) + eye * eye_w, int((0.5 - ny * 0.5) * eye_h)

    out = []
    quads = {"TL": (-1, 1), "TR": (1, 1), "BL": (-1, -1), "BR": (1, -1)}
    for q, (sx, sy) in quads.items():                     # P0: head-locked quad 1x1 at z=-2
        out.append((0, f"headlocked_quad_{q}", px(0.25 * sx, 0.25 * sy, -2.0), ("rgb", QUAD_COLORS[q], 45)))
    out.append((0, "headlocked_quad_outside", px(0.75, 0.0, -2.0), ("dark",)))
    a = math.radians(25.0)                                # P1: world-locked quad, centered (0.3, 0, -2) relative to the head, yawed 25 deg
    lx = (math.cos(a), 0.0, -math.sin(a))
    for q, (sx, sy) in quads.items():
        X = 0.3 + 0.25 * sx * lx[0]
        Z = -2.0 + 0.25 * sx * lx[2]
        out.append((1, f"worldlocked_quad_{q}", px(X, 0.25 * sy, Z), ("rgb", QUAD_COLORS[q], 45)))
    R, A, asp = 2.5, 1.2, 2.0                             # P2: cylinder centered on the head, radius 2.5, 1.2 rad, aspect 2 -> 1.5 m tall
    h = R * A / asp
    for q, (sx, sy) in quads.items():
        th = sx * A / 4
        out.append((2, f"cylinder_{q}", px(R * math.sin(th), sy * h / 4, -R * math.cos(th)), ("rgb", QUAD_COLORS[q], 45)))
    out.append((2, "cylinder_outside_top", px(0.0, h / 2 + 0.35, -R), ("dark",)))
    if cube:                                              # P3 (cube mode): faces seen in the middle and at the four edges
        out.append((3, "cube_forward_-Z", ndc_px(0.0, 0.0), ("rgb", CUBE_FACE["-Z"], 45)))         # P3: cube
        out.append((3, "cube_up_+Y", ndc_px(0.0, 0.9), ("rgb", CUBE_FACE["+Y"], 45)))
        out.append((3, "cube_down_-Y", ndc_px(0.0, -0.9), ("rgb", CUBE_FACE["-Y"], 45)))
        out.append((3, "cube_left_+X_(OVR_left_handed)", ndc_px(-0.9, 0.0), ("rgb", CUBE_FACE["+X"], 45)))
        out.append((3, "cube_right_-X_(OVR_left_handed)", ndc_px(0.9, 0.0), ("rgb", CUBE_FACE["-X"], 45)))
    else:                                                 # P3 (default): submission order
        out.append((3, "order_later_quad_on_top_center", px(0.0, 0.0, -2.0), ("rgb", (0, 255, 0), 45)))
        out.append((3, "order_earlier_quad_visible_outside", px(0.4, 0.4, -2.0), ("rgb", (255, 0, 0), 45)))
    out.append((4, "left_eye_only_quad_left", px(-0.25, 0.25, -2.0, 0), ("rgb", QUAD_COLORS["TL"], 45)))   # P4: eye visibility
    out.append((4, "left_eye_only_quad_right_eye_absent", px(-0.25, 0.25, -2.0, 1), ("notred",)))
    out.append((5, "alpha_blend_center", px(0.0, 0.0, -2.0), ("rgb", (255, 188, 188), 40)))           # P5: white 50% over red, blended in linear light
    out.append((5, "alpha_opaque_below", px(0.4, 0.4, -2.0), ("rgb", (255, 0, 0), 45)))
    return out


def idle_rgb(sc):
    """The colour of the streamer's waiting picture, sent until the app's first frame (the lab starts the host with --idle-rgb: 00ff00 unless the
    scenario's host sets idle_rgb)."""
    v = str((sc.get("host") or {}).get("idle_rgb", "00ff00")).lstrip("#")
    return tuple(int(v[i:i + 2], 16) for i in (0, 2, 4))


def is_idle_px(px, rgb, tol=60):
    return all(abs(int(a) - b) <= tol for a, b in zip(px, rgb))


def lead_idle_frames(frames, rgb):
    """How many decoded frames at the start of the stream are the waiting picture (every sampled point at its colour). Their number follows the
    app's start-up (7 to 55 in the same scenario on the same laptop), so a fixed skip at the start does not cover them."""
    n = 0
    for fr in frames:
        if not all(is_idle_px(p, rgb) for p in fr):
            break
        n += 1
    return n


def read_rgb_at(path, pts, win=4):
    """Per decoded frame, the mean RGB of a win x win window at each point. Software decode (the D3D11VA download is unreliable here)."""
    n = len(pts)
    chains = ";".join(f"[a{i}]crop={win}:{win}:{max(x - win // 2, 0)}:{max(y - win // 2, 0)},scale=1:1:flags=area[b{i}]" for i, (x, y) in enumerate(pts))
    # a 1 x 1 window cannot be cropped from 4:2:0 (newer ffmpeg: the chroma plane would be 0 wide, "Invalid too big or non positive size"): convert to a full-resolution RGB format first
    vf = ("format=gbrp," if win < 2 else "") + f"split={n}" + "".join(f"[a{i}]" for i in range(n)) + ";" + chains + ";" + "".join(f"[b{i}]" for i in range(n)) + f"hstack=inputs={n},format=rgb24"
    p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(path), "-filter_complex", vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, timeout=3600)
    d = p.stdout
    stride = 3 * n
    return [[tuple(d[o + 3 * i: o + 3 * i + 3]) for i in range(n)] for o in range(0, len(d) - stride + 1, stride)]


def mask_footprint_hidden(poly, u0, u1, v0, v1):
    """Port of nvh.cpp footprintHidden: the block's footprint [u0, u1] x [v0, v1] lies wholly outside the convex polygon (separating axes)."""
    n = len(poly)
    if n < 3:
        return False
    xs, ys = [p[0] for p in poly], [p[1] for p in poly]
    if u1 < min(xs) or u0 > max(xs) or v1 < min(ys) or v0 > max(ys):
        return True
    area = sum(poly[k][0] * poly[(k + 1) % n][1] - poly[(k + 1) % n][0] * poly[k][1] for k in range(n))
    if abs(area) < 1e-12:
        return False
    sgn = 1.0 if area > 0 else -1.0
    for k in range(n):
        ax, ay = poly[k]
        ex, ey = poly[(k + 1) % n][0] - ax, poly[(k + 1) % n][1] - ay
        if ex * ex + ey * ey < 1e-12:
            continue
        nx, ny = sgn * ey, -sgn * ex
        if min(nx * (qx - ax) + ny * (qy - ay) for qx, qy in ((u0, v0), (u1, v0), (u1, v1), (u0, v1))) > 1e-6:
            return True
    return False


def mask_footprint_separation(poly, u0, u1, v0, v1, sx, sy):
    """Port of nvh.cpp footprintSeparation: how far (source px, the eye is sx x sy) a hidden footprint lies outside the convex polygon, the largest gap
    along the box's axes and the polygon's edge normals."""
    import math
    n = len(poly)
    if n < 3:
        return 0.0
    xs, ys = [p[0] for p in poly], [p[1] for p in poly]
    best = max((min(xs) - u1) * sx, (u0 - max(xs)) * sx, (min(ys) - v1) * sy, (v0 - max(ys)) * sy, 0.0)
    area = sum(poly[k][0] * poly[(k + 1) % n][1] - poly[(k + 1) % n][0] * poly[k][1] for k in range(n))
    if abs(area) < 1e-12:
        return best
    sgn = 1.0 if area > 0 else -1.0
    q = ((u0 * sx, v0 * sy), (u1 * sx, v0 * sy), (u1 * sx, v1 * sy), (u0 * sx, v1 * sy))
    for k in range(n):
        ax, ay = poly[k][0] * sx, poly[k][1] * sy
        ex, ey = poly[(k + 1) % n][0] * sx - ax, poly[(k + 1) % n][1] * sy - ay
        ln = math.hypot(ex, ey)
        if ln < 1e-6:
            continue
        nx, ny = sgn * ey / ln, -sgn * ex / ln
        best = max(best, min(nx * (x - ax) + ny * (y - ay) for x, y in q))
    return best


def qp_map_expected(cfg, w, h, foveated, c, e, t, mask=None, ramp=True, band=0.0, hidden_out=None):
    """Independent Python port of nvh.cpp build_qp_map (per 32x32 CTB QP deltas). cfg = negotiated openvr_config. mask = {"left": [[u, v], ...],
    "right": [...]} (docs/PLAN_1_4_FOUNDATION.md F1): a block whose whole footprint lies outside its eye's polygon is hidden; its QP climbs from its
    own ramp value to +51 across `band` (a fraction of the eye's source width, the host's nvidia_profile::MASK_QP_BAND as nvenc_config reports it;
    0 = +51 at once) and is +51 beyond. ramp False = the foveal ramp at 0. hidden_out (a list): filled with each block's hidden flag."""
    import math
    cx, cy = cfg["foveation_center_size_x"], cfg["foveation_center_size_y"]
    sx, sy = cfg["foveation_center_shift_x"], cfg["foveation_center_shift_y"]
    rx = ry = 1.0
    ratio = (1.0, 1.0)
    if foveated:
        ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
        v = fov_vars(ew, eh, cfg)
        cx, cy = v["center"]
        sx, sy = v["shift"]
        rx, ry = cfg["foveation_edge_ratio_x"], cfg["foveation_edge_ratio_y"]
        ratio = v["ratio"]

    def axis(cs, sh, er):
        c0, c2 = (1 - cs) / 2, (er - 1) * cs + 1
        lo, hi = c0 * (sh + 1) / c2, c0 * (sh - 1) / c2 + 1
        s0, s1 = _fov_f(lo, cs, sh, er), _fov_f(hi, cs, sh, er)
        return (cs, sh, er), (s0 + s1) / 2, max(1e-4, (s1 - s0) / 2)
    ax, ay = axis(cx, sx, rx), axis(cy, sy, ry)
    cols, rows = (w + 31) // 32, (h + 31) // 32
    eye_w = w / 2
    src_w, src_h = cfg["eye_resolution_width"], cfg["eye_resolution_height"]   # the eye before the foveation (nvh.cpp m_renderWidth / 2, m_renderHeight)
    band_px = band * src_w
    out = []

    def lround(x):   # C lroundf: half away from zero
        return int(math.floor(x + 0.5)) if x >= 0 else -int(math.floor(-x + 0.5))

    def src(v, a, r):
        try:
            s_ = _fov_f(v / r, *a[0])
        except ZeroDivisionError:
            return 0.5
        return s_ if math.isfinite(s_) else 0.5
    for j in range(rows):
        for i in range(cols):
            px, py = min((i + .5) * 32, w - .5), min((j + .5) * 32, h - .5)
            left = px < eye_w
            pe = px / eye_w if left else (w - px) / eye_w
            exx, eyy = pe / ratio[0], (py / h) / ratio[1]
            sxs, sys_ = _fov_f(exx, *ax[0]), _fov_f(eyy, *ay[0])
            d = math.hypot((sxs - ax[1]) / ax[2], (sys_ - ay[1]) / ay[2])
            tt = min(1.0, max(0.0, (d - 1) / max(1e-3, t)))
            tt = tt * tt * (3 - 2 * tt)
            val = int(math.floor(c + (e - c) * tt + 0.5)) if ramp else 0
            poly = (mask or {}).get("left" if left else "right")
            hidden = False
            if poly and len(poly) >= 3:
                x0, x1, y0, y1 = i * 32, min((i + 1) * 32, w), j * 32, min((j + 1) * 32, h)
                pa, pb = (x0 / eye_w, x1 / eye_w) if left else ((w - x1) / eye_w, (w - x0) / eye_w)
                u0, u1 = sorted((src(pa, ax, ratio[0]), src(pb, ax, ratio[0])))
                v0, v1 = sorted((src(y0 / h, ay, ratio[1]), src(y1 / h, ay, ratio[1])))
                if mask_footprint_hidden(poly, u0, u1, v0, v1):
                    hidden = True
                    sep = mask_footprint_separation(poly, u0, u1, v0, v1, src_w, src_h) if band_px > 0 else 0.0
                    val = lround(val + (51 - val) * sep / band_px) if band_px > 0 and sep < band_px else 51
            if hidden_out is not None:
                hidden_out.append(hidden)
            out.append(max(-51, min(51, val)))
    return cols, rows, out


def region_detail(frame_gray, w, h, cols, rows, data, lo_val, hi_val):
    """Mean horizontal |difference| (retained detail) over CTBs whose delta equals lo_val (center) vs hi_val (edge)."""
    import numpy as np
    img = frame_gray.astype(np.int16).reshape(h, w)
    dx = np.abs(np.diff(img, axis=1))
    res = {}
    for name, val in (("center", lo_val), ("edge", hi_val)):
        acc, n = 0.0, 0
        for j in range(rows):
            for i in range(cols):
                if data[j * cols + i] == val:
                    blk = dx[j * 32:(j + 1) * 32, i * 32:min((i + 1) * 32, w - 1)]
                    if blk.size:
                        acc += blk.mean()
                        n += 1
        res[name] = (acc / n) if n else None
        res[name + "_ctbs"] = n
    return res


def negotiated_cfg(outdir):
    """openvr_config the oracles expect: what ALVR persisted after negotiating with the client (the input session's copy is only
    a cache and may be stale on purpose). Foveation geometry that ALVR zeroed (foveation off) is filled from the session's
    foveation settings, as the host does."""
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


def analyse_mirror(sc, outdir):
    """The desktop mirror (tools/mirrordesktop, an OpenXR app): in the decoded stream everything outside the screen is 00FF00 (the headset's alpha), the screen
    straight ahead of the head shows the desktop (not green), and the host did not record the app as a game."""
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    pts = [(30, 30), (ew - 30, eh - 30), (ew + 30, 30), (2 * ew - 30, eh - 30), (ew // 2, eh // 2)]
    frames = read_rgb_at(outdir / "client.hevc", pts)[20:]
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
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(outdir / "client.hevc"), "-vf", f"crop={ew}:{eh}:0:0,scale={W}:{H}:flags=area,format=rgb24", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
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
        cfr = read_rgb_at(outdir / "client.hevc", cpts, win=1)
        vals = [0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2] for fr in cfr[max(30, lead_idle_frames(cfr, idle_rgb(sc))):] for px in fr]
        if vals:
            m = sum(vals) / len(vals)
            out["checker"] = {"mean": round(m, 1), "std": round((sum((v - m) ** 2 for v in vals) / len(vals)) ** 0.5, 1), "stream_px_per_game_px": (round(sx, 3), round(sy, 3)), "samples": len(vals)}
    if pts:
        frames = read_rgb_at(outdir / "client.hevc", pts)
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
    frames = read_rgb_at(outdir / "client.hevc", pts)[20:]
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
    if isinstance(nr, dict):   # the neural fields' counters (synthesis "neural"); their GPU time is CUDA's, outside flow_ms / synth_ms
        out["neural"] = {"on": nr.get("on") == 1, "size": nr.get("size"), "runs": nr.get("runs"), "outputs": nr.get("outputs"), "failures": nr.get("failures"),
                         "gpu_ms_avg": nr.get("ms_avg"), "cpu_ms": nr.get("cpu_ms"), "info": nr.get("info"), "synths_total": g1.get("synths"),
                         "gpu_ms_per_s": round(float(nr.get("ms_avg") or 0) * pairs_s, 2)}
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
    frames = read_rgb_at(outdir / "client.hevc", pts)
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


def pct(v, p):
    v = sorted(v)
    return v[min(len(v) - 1, int(len(v) * p))] if v else 0.0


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
    cols, rows, exp = qp_map_expected(cfg, w, h, fov, qk["center"], qk["edge"], qk["transition"], mask=mask, ramp=qk.get("ramp", True), band=band, hidden_out=hid_flags)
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
        out["expected_top"] = sum(1 for f, v in zip(hid_flags, exp) if f and v >= 51)
        out["expected_band_blocks"] = sum(1 for f, v in zip(hid_flags, exp) if f and v < 51)   # hidden blocks below the highest QP (the band)
        for line in open(outdir / "host_stdout.txt", errors="replace") if (outdir / "host_stdout.txt").exists() else []:
            if '"encode_mask"' in line and line.lstrip().startswith("{"):
                try:
                    out["mask_event"] = json.loads(line).get("data")
                except ValueError:
                    pass
    if qk.get("mask_luma") and (outdir / "client.hevc").exists():
        # the decoded picture in the hidden blocks at the highest QP (fill on: black) and in the visible ones (the scene's lines), frame `frame`;
        # the band's blocks (hidden, below the highest) are in neither: the fill leaves them, they carry the picture
        n = qk["mask_luma"].get("frame", 120)
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(outdir / "client.hevc"), "-vf", f"select=eq(n\\,{n})", "-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"], capture_output=True, timeout=600)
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
    if qk.get("effect") and (outdir / "client.hevc").exists():
        n = qk["effect"].get("frame", 60)
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(outdir / "client.hevc"), "-vf", f"select=eq(n\\,{n})", "-frames:v", "1", "-pix_fmt", "gray", "-f", "rawvideo", "-"], capture_output=True, timeout=600)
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
    """The headset tools of docs/PICTURE_EDGES_DESIGN.md sections 6 and 6b (xr_probe XR_PROBE_TOOL=fit|restrict with scripted keys, XR_PROBE_KEYS): the probe's JSON lines
    (app_stdout.txt: the box per eye after every key) against the keys that were pressed, and the decoded stream against the box: where the blue box (fit) or the scene (restrict)
    ends in each eye, which eye is black, and where the in-headset text is (white pixels, inside 12 degrees of the view axis). tool = {"samples": [{"app_frame", "eye", "what"}...]}."""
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
    headset = host_views_fov(outdir)
    cfg = negotiated_cfg(outdir)
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    out["headset_fov"], out["stream_eye"] = headset, (ew, eh)
    if not headset or not out["events"] or not (outdir / "client.hevc").exists():
        out["error"] = "no views_config / views_placeholder event / no tool event in app_stdout.txt / no client.hevc"
        return out
    hevc = str(outdir / "client.hevc")

    def decode(n):
        p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", hevc, "-vf", f"select=eq(n\\,{n})", "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"], capture_output=True, timeout=600)
        if len(p.stdout) != 2 * ew * eh * 3:
            return None
        return np.frombuffer(p.stdout, dtype=np.uint8).reshape(eh, 2 * ew, 3).astype(np.int16)

    # the stream frame that carries the app's first frame: the first one with the blue box (or the scene's sky) at the centre of the left eye, not the
    # streamer's waiting picture before it (green, bright enough to pass for the sky: it made every sample read 28-55 frames early, 2026-11-27)
    L, R, U, D = headset[0:4]
    cx0, cy0 = int(L / (L + R) * ew), int((1 - D / (U + D)) * eh)   # the view axis in the stream (left eye)
    irgb = idle_rgb(sc)
    first = next((i for i, fr in enumerate(read_rgb_at(outdir / "client.hevc", [(cx0 - 60, cy0 + 120), (cx0 + 60, cy0 - 120)]))
                  if any((px[2] - px[0] > 60 or sum(px) > 90) and not is_idle_px(px, irgb) for px in fr)), None)
    out["first_frame"] = first
    if first is None:
        out["error"] = "no frame with the tool's picture in the decoded stream"
        return out
    mode = ck.get("mode", "fit")
    box_at = {}   # the last box event at or before an app frame
    for ev in out["events"]:
        if ev.get("event") in ("box", "start", "enter"):
            box_at[ev["frame"]] = ev
    def last_box(f):
        ks = [k for k in box_at if k <= f]
        return box_at[max(ks)] if ks else None
    for smp in ck.get("samples", []):
        f = smp["app_frame"]
        img = decode(first + f)
        res = {"app_frame": f, "what": smp.get("what", ""), "decoded": img is not None}
        out["samples"].append(res)
        if img is None:
            continue
        ev = last_box(f)
        whole = bool(smp.get("whole_view"))   # the restriction's Space held: the stream shows the whole view, not the box
        res["event_frame"] = ev["frame"] if ev else None
        for e in range(2):
            l, r, u, d = headset[4 * e:4 * e + 4]
            ppt = ew / (l + r)
            ax, ay = int(l / (l + r) * ew), int((1 - d / (u + d)) * eh)
            eye = img[:, e * ew:(e + 1) * ew]
            lum = eye.mean(axis=2)
            white = (eye.min(axis=2) > 215)
            blue = ((eye[:, :, 2] - eye[:, :, 0]) > 80) & (eye[:, :, 2] > 140)
            info = {"black_frac": round(float((lum < 16).mean()), 4), "white_px": int(white.sum())}
            if white.any():
                ys, xs = np.nonzero(white)
                info["text_extent_deg"] = {"x": [round(float(np.degrees(np.arctan((xs.min() - ax) / ppt))), 1), round(float(np.degrees(np.arctan((xs.max() - ax) / ppt))), 1)],
                                           "y": [round(float(np.degrees(np.arctan((ay - ys.max()) / ppt))), 1), round(float(np.degrees(np.arctan((ay - ys.min()) / ppt))), 1)]}
            if mode == "fit" and blue.any():
                row = np.nonzero(blue[ay])[0]; col = np.nonzero(blue[:, ax])[0]
                if len(row) and len(col):
                    info["edges_px"] = {"left": int(row.min()), "right": int(row.max()), "top": int(col.min()), "bottom": int(col.max())}
                    if ev:
                        b = ev["panel" if whole else "box"][e]   # outer, inner, upper, lower (tangents; the told view = the headset's)
                        xl, xr = (-b[0], b[1]) if e == 0 else (-b[1], b[0])
                        info["expected_px"] = {"left": round((xl + l) * ppt), "right": round((xr + l) * ppt), "top": round((1 - (b[2] + d) / (u + d)) * eh), "bottom": round((1 - (-b[3] + d) / (u + d)) * eh)}
                        info["max_err_px"] = max(abs(info["edges_px"][k] - info["expected_px"][k]) for k in ("left", "right", "top", "bottom"))
            if mode == "restrict" and ev:
                b = ev["panel" if whole else "box"][e]
                xl, xr = (-b[0], b[1]) if e == 0 else (-b[1], b[0])
                exp = {"left": (xl + l) * ppt, "right": (xr + l) * ppt, "top": (1 - (b[2] + d) / (u + d)) * eh, "bottom": (1 - (-b[3] + d) / (u + d)) * eh}
                info["expected_px"] = {k: round(v) for k, v in exp.items()}
                # inside the box the scene is lit (the sky is not black), outside it is black (a few pixels of margin around the edge for the codec)
                m = 12
                x0, x1, y0, y1 = max(0, int(exp["left"])), min(ew, int(exp["right"])), max(0, int(exp["top"])), min(eh, int(exp["bottom"]))
                core = np.zeros((eh, ew), dtype=bool); core[min(eh, y0 + m):max(0, y1 - m), min(ew, x0 + m):max(0, x1 - m)] = True
                out_ring = np.ones((eh, ew), dtype=bool); out_ring[max(0, y0 - m):min(eh, y1 + m), max(0, x0 - m):min(ew, x1 + m)] = False
                info["outside_black"] = round(float((lum[out_ring] < 16).mean()), 4) if out_ring.any() else 1.0
                info["inside_lit"] = round(float((lum[core] >= 16).mean()), 4) if core.any() else 0.0
            res[f"eye{e}"] = info
    return out

def analyse(sc, outdir: Path):
    a = {}
    a["host"] = jload(outdir / "host_report.json") or report_from_stdout(outdir / "host_stdout.txt")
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
    a["bench_steps"] = [json.loads(l)["data"] for l in hs.splitlines() if '"event":"bench_step"' in l]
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
        devs = []
        for r in prow:
            f = int(r[0])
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
    cl = outdir / "client.hevc"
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
        v = sorted(v)
        return v[min(len(v) - 1, int(q * len(v)))] if v else None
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
    f, cl, fc = outdir / "modsim.csv", outdir / "client.hevc", outdir / "frames.csv"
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


def evaluate(sc, a):
    """Returns list of checks: {name, ok, value, expected}."""
    out = []

    def chk(name, ok, value, expected):
        out.append({"name": name, "ok": bool(ok), "value": value, "expected": expected})

    ck = sc.get("checks", {})
    h, c = a.get("host"), a.get("client")
    exp = sc.get("expect", {})
    if "client_connected" in exp:
        chk("client_connected", bool(c and c.get("connected")) == exp["client_connected"], bool(c and c.get("connected")), exp["client_connected"])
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
            if "host_min_reconfigurations" in ck:
                chk("host_reconfigured_for_negotiated_stream", h.get("reconfigurations", 0) >= ck["host_min_reconfigurations"], h.get("reconfigurations"), f">={ck['host_min_reconfigurations']} (encoder rebuilt from the negotiated stream parameters)")
            if "host_idr_requests_max" in ck:
                chk("host_idr_requests", h["idr_requests"] <= ck["host_idr_requests_max"], h["idr_requests"], f"<={ck['host_idr_requests_max']}")
    chk("client_streaming", c.get("connected"), c.get("connected"), True)
    if "client_min_frames" in ck:
        chk("client_frames", c["frames"] >= ck["client_min_frames"], c["frames"], f">={ck['client_min_frames']}")
    if ck.get("timestamps_monotonic", True):
        mono = c.get("timestamps_monotonic_tracked", c.get("timestamps_monotonic"))
        chk("timestamps_monotonic", mono, {"all": c.get("timestamps_monotonic"), "from_first_tracked_frame": mono, "frames_before_tracking": c.get("frames_before_tracking")}, "non-decreasing from the first frame that carries a pose the client sent (frames stamped before the first tracking sample use the host's clock)")
    dups = c.get("duplicate_timestamps_tracked", c.get("duplicate_timestamps", 0))   # from the first frame that carries a client pose (see analyse)
    chk("duplicate_timestamps", dups <= ck.get("max_duplicate_timestamps", 0), {"tracked": dups, "all": c.get("duplicate_timestamps"), "frames_before_tracking": c.get("frames_before_tracking")},
        f"<={ck.get('max_duplicate_timestamps', 0)} among the frames from the first tracked one")
    if "min_delivery_ratio" in ck and h and h.get("frames_sent"):
        r = c["frames"] / h["frames_sent"]
        chk("delivery_ratio", r >= ck["min_delivery_ratio"], round(r, 3), f">={ck['min_delivery_ratio']} (client frames / host frames sent; UDP loss)")
    if "min_pose_match_ratio" in ck and c["frames"]:
        r = c["frames_with_matching_sent_pose"] / c["frames"]
        chk("pose_match_ratio", r >= ck["min_pose_match_ratio"], round(r, 4), f">={ck['min_pose_match_ratio']}")
    if "max_latency_p95_ms" in ck:
        v = c["arrival_minus_timestamp_ms"]["p95"]
        chk("arrival_minus_timestamp_p95_ms", v <= ck["max_latency_p95_ms"], round(v, 2), f"<={ck['max_latency_p95_ms']}")
    if "fps" in ck:
        lo, hi = ck["fps"]
        chk("fps_measured", lo <= c["fps_measured"] <= hi, round(c["fps_measured"], 2), f"[{lo},{hi}]")
    if "mbps" in ck:
        lo, hi = ck["mbps"]
        chk("mbps_measured", lo <= c["mbps_measured"] <= hi, round(c["mbps_measured"], 1), f"[{lo},{hi}]")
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
    if "tool" in ck:   # the headset tools (xr_probe XR_PROBE_TOOL, scripted keys): analyse_tool
        import math
        tk, ta = ck["tool"], a.get("tool") or {}
        if ta.get("error"):
            chk("tool_seen", False, ta["error"], "the probe's tool lines, the headset's views and the tool's picture in the decoded stream")
        else:
            evs = ta["events"]
            if "corners" in tk:   # 1.4 mask: the corner fractions the tool reports with its last event (numpad keys), per eye
                last = next((e_["corners"] for e_ in reversed(evs) if "corners" in e_), None)
                err = max(abs(g - w) for e in range(2) for g, w in zip(last[e], tk["corners"][e])) if last else 9
                chk("tool_corners", err <= tk.get("corners_tol", 0.006), {"got": last, "want": tk["corners"]}, "the corner lines moved by the scripted numpad keys (n7 / n9 / n3 / n1, Shift = back) end where the keys put them, per eye")
            enter = [e for e in evs if e["event"] == "enter"]
            chk("tool_start_and_enter", any(e["event"] == "start" for e in evs) and bool(enter), [e["event"] for e in evs][:3] + ["..."], "Space started the tool and Enter kept the result (the probe's JSON lines)")
            if tk.get("expect") and enter:   # the keys that were scripted, applied to the start box of the panel the app was told
                pan = enter[-1]["panel"]; st = tk["expect"]["start"]
                exp = [[math.tan(math.atan(st * pan[e][k]) + math.radians(tk["expect"]["deltas"][e][k])) for k in range(4)] for e in range(2)]
                err = max(abs(exp[e][k] - enter[-1]["box"][e][k]) for e in range(2) for k in range(4))
                chk("tool_keys_move_edges", err <= 0.002, {"max_err": round(err, 5), "box": enter[-1]["box"], "expected": [[round(v, 4) for v in b] for b in exp]},
                    "each scripted arrow moved its edge by the step (0.5 degree out in the fit, 1 degree in in the restriction), Shift reversed it, Tab switched the eye / the edit")
            for smp in ta["samples"]:
                want = next((w for w in tk.get("samples", []) if w["app_frame"] == smp["app_frame"]), {})
                tag = f"{smp['what']}@{smp['app_frame']}"
                if not smp["decoded"]:
                    chk(f"tool_{tag}_decoded", False, None, "the stream frame decodes"); continue
                for e in want.get("edges_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_edges", i.get("max_err_px", 999) <= tk.get("edge_tol_px", 8), {"edges": i.get("edges_px"), "expected": i.get("expected_px"), "err": i.get("max_err_px")},
                        f"the blue box ends where the tool's box says (within {tk.get('edge_tol_px', 8)} px of the stream)")
                for e in want.get("black_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_black", i.get("black_frac", 0) >= 0.97, i.get("black_frac"), "the eye that is not being fitted is black")
                for e in want.get("text_eyes", []):
                    i = smp.get(f"eye{e}", {}); x = (i.get("text_extent_deg") or {})
                    lim = tk.get("text_deg", 12.5)
                    inside = bool(x) and all(abs(v) <= lim for v in x["x"] + x["y"])
                    chk(f"tool_{tag}_eye{e}_text", i.get("white_px", 0) >= tk.get("min_text_px", 150) and inside, {"white_px": i.get("white_px"), "extent_deg": x},
                        f"the in-headset text is there (>= {tk.get('min_text_px', 150)} white pixels) and inside {lim} degrees of the view axis")
                for e in want.get("no_text_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_no_text", i.get("white_px", 999) <= 40, i.get("white_px"), "no text (it faded after 5 s without a key / this eye is black)")
                for e in want.get("restrict_eyes", []):
                    i = smp.get(f"eye{e}", {})
                    chk(f"tool_{tag}_eye{e}_scene_in_box", i.get("outside_black", 0) >= 0.97 and i.get("inside_lit", 0) >= 0.9, {"outside_black": i.get("outside_black"), "inside_lit": i.get("inside_lit"), "box_px": i.get("expected_px")},
                        "the scene is lit inside the box and black outside it")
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
        chk("pipeline_measured", pp is not None, pp is not None, "staged pipeline counters in encoder_stats")
        if pp:
            if "max_superseded_frac" in pc2:
                chk("pipeline_superseded_frac", pp["superseded_frac"] <= pc2["max_superseded_frac"], pp["superseded_frac"], f"<= {pc2['max_superseded_frac']} of arrived frames replaced before a boundary (app faster than the display)")
            if "max_encoder_overruns" in pc2:
                chk("pipeline_encoder_overruns", (pp.get("encoder_overruns") or 0) <= pc2["max_encoder_overruns"], pp.get("encoder_overruns"), f"<= {pc2['max_encoder_overruns']} (encode longer than a period)")
            if "max_empty_frac" in pc2:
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
                want.update(rig["fg"][sc["name"]])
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
            if "synth_share" in want:
                lo, hi = want["synth_share"]
                chk("fg_synth_share", lo <= f.get("synth_share", -1) <= hi, f.get("synth_share"), f"[{lo}, {hi}] of the outputs generated (the rest the newest real frame)")
            if "min_stream_fps_frac" in want:
                chk("fg_holds_display_rate", f.get("stream_fps_frac", 0) >= want["min_stream_fps_frac"], f.get("stream_fps_p50"),
                    f">= {want['min_stream_fps_frac']} x the display rate (median of the steady windows; min {f.get('stream_fps_min')}){on_rig}")
            if "max_neural_ms" in want:   # the neural run's GPU time (a rig's baseline: a slower network or a slower path fails)
                nm = (f.get("neural") or {}).get("gpu_ms_avg") or 0
                chk("fg_neural_ms", 0 < nm <= want["max_neural_ms"], nm, f"(0, {want['max_neural_ms']}] ms per neural run{on_rig}")
            for k, label in (("max_flow_ms", "flow_ms_avg"), ("max_synth_ms", "synth_ms_avg"), ("max_gpu_ms_per_s", "gpu_ms_per_s")):
                if k in want:
                    chk(f"fg_{label}", 0 < f.get(label, 0) <= want[k], f.get(label), f"(0, {want[k]}]")
            if want.get("neural"):   # fg-neural: the fields ran and composed (nearly) every generated output, without a failure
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
            if g.get("pipeline"):   # the frame pipeline block the Game statistics app draws (docs/FOV_PIPELINE_OPTIM.md S8): every stage present and plausible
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
    if "min_nvenc_engines" in ck and h and h.get("encoder") and (h["encoder"].get("nvenc_engines") or 0) < ck["min_nvenc_engines"]:
        raise Blocked(f"this GPU has {h['encoder'].get('nvenc_engines')} NVENC engine(s); the scenario needs {ck['min_nvenc_engines']} (the 5090)")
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
            chk("log_routing", ok, d, "every WARN/ERROR, [shim: and client-frame-gaps line of the main log inside the run's window is in the run's log too")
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
        v = h["encoder"]["encode_ms"]["p95"]
        chk("encode_ms_p95", v <= ck["max_encode_ms_p95"], round(v, 2), f"<={ck['max_encode_ms_p95']}")
    if ck.get("content_integrity"):
        i = a.get("integrity")
        tol = ck.get("max_unknown_frame_ratio", 0.0)
        ratio = (i["unknown_frames"] / i["client_frames"]) if i and i["client_frames"] else 1.0
        chk("content_integrity", i is not None and i["client_frames"] > 0 and ratio <= tol, {**(i or {}), "unknown_ratio": round(ratio, 4)},
            f"unknown (not bit-identical to a source frame) ratio <= {tol}")
    return out
