"""The builder (tools/builder.sh): run a command, copy files to and from it, start a process in its interactive session; the harness constants, the
run preflight, the session a scenario runs. The part of harness/lib.py every script needs. Stdlib only."""
import json, os, re, shutil, subprocess, time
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


def b_size(remote_rel):
    """The size in bytes of a file under the builder's root, None when it is not there (one command; for skipping an upload the builder already has)."""
    rc, out = b_run(f"for %I in ({remote_rel.replace('/', chr(92))}) do @echo %~zI")
    last = (out.strip().splitlines() or [""])[-1].strip()
    return int(last) if last.isdigit() else None


def version():
    """AirFrameXR's version: VERSION in tools/host/src/vision.rs, the one place that owns it (tools/builder.sh, build.ps1 and tools/remote/version.ps1 read the
    same line for the binaries). Empty when the line is not found."""
    m = re.search(r'pub const VERSION: &str = "([^"]+)"', (ROOT / "tools" / "host" / "src" / "vision.rs").read_text())
    return m.group(1) if m else ""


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
