#!/usr/bin/env python3
"""The headset's address is not fixed: the streamer (AirFrameXR.exe, its Streamer page) against the mock headset (alvr_client_headless at the PC's own LAN address).
    python3 harness/find_headset_e2e.py [auto] [button] [unpaired] [--seconds 90] [--no-mirror]
Scenarios (each from a fresh copy of the package folder out\\dist\\AirFrameXR on the PC, default AIRFRAMEXR_PROFILE = tools/pc.local):
  auto      session pairs the mock headset at a WRONG address: the streamer must still connect (ALVR re-finds it by name from its announcements)
  button    same wrong address, AirFrameXR.exe --find-auto: the 'Find headset' dialog lists the headset at its new address, pairs it, restarts the streamer
  unpaired  nothing paired: the dialog finds the headset, pairs it, the streamer connects
A scenario passes when the mock headset reports streaming_started (and, for button/unpaired, the session holds the right address and the log says so)."""
import json, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import live, lib

U = live.PC_USER
wd = rf"C:\Users\{U}\find_e2e"
wdf = wd.replace("\\", "/")
src = rf"{live.CLONE}\out\dist\AirFrameXR"
limit = int(sys.argv[sys.argv.index("--seconds") + 1]) if "--seconds" in sys.argv else 90
names = [a for a in sys.argv[1:] if a in ("auto", "button", "unpaired")] or ["auto", "button", "unpaired"]
host = lib.builder_client_hostname()
# The mock headset lives at 127.0.0.2 (loopback, ALVR_BIND_IP). Its own announcements (UDP broadcast) do not reach the streamer from there, so
# announce.ps1 sends the same datagram a headset broadcasts, unicast from 127.0.0.2 to the streamer's port. The wrong address the session starts with
# must not be loopback (all of 127.0.0.0/8 answers on the control port): an unroutable one.
HMD_IP = "127.0.0.2"
WRONG_IP = "10.254.254.9"
live.log(f"mock headset hostname {host}")
PROTO = json.loads([l for l in live.ps(rf"& '{live.CLONE}\\out\\dist\\AirFrameXR\\bin\\alvr_host.exe' --system-check").splitlines() if l.startswith("{")][0])["data"]["alvr_protocol_id"]
default_session = json.loads((live.ROOT / "tools/install/session.default.json").read_text())


def session_for(manual_ip):
    s = json.loads(json.dumps(default_session))
    if manual_ip:
        s["client_connections"] = {host: {"display_name": "Mock headset", "current_ip": manual_ip, "manual_ips": [manual_ip], "trusted": True, "connection_state": "Disconnected"}}
    else:
        s["client_connections"] = {}
    return s


ANNOUNCE = r"""param($hostname, $ip, $proto)
# what a headset's ALVR app broadcasts every second (alvr_client_core AnnouncerSocket): "ALVR", zeros, protocol id (u64 LE) at 16, hostname at 24; sent as a
# unicast datagram to the streamer on this PC, because a broadcast from a loopback address is not delivered
$pk = New-Object byte[] 56
[Text.Encoding]::ASCII.GetBytes('ALVR').CopyTo($pk, 0)
[BitConverter]::GetBytes([uint64]$proto).CopyTo($pk, 16)
[Text.Encoding]::ASCII.GetBytes($hostname).CopyTo($pk, 24)
$u = New-Object System.Net.Sockets.UdpClient (New-Object System.Net.IPEndPoint ([System.Net.IPAddress]::Parse($ip)), 0)
while ($true) { $u.Send($pk, 56, "127.0.0.1", 9943) | Out-Null; Start-Sleep -Milliseconds 1000 }
"""


def task(name, lines):
    live.task(name, lines, wd, echo_off=False, run=False)   # registered (the lines carry their own @echo off); started with schtasks /run


def stop():
    # this test's processes only: its announcer, the window and what it starts (the desktop mirror from the test folder: a mirror left running connects to
    # the next case's streamer as an app), its two task scripts' cmd (not every cmd on the PC: the PC may be in use)
    live.ps("Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'announce.ps1' -or ($_.Name -eq 'cmd.exe' -and $_.CommandLine -match 'va_mock|va_gui') -or "
            f"($_.Name -eq 'mirrordesktop.exe' -and $_.ExecutablePath -like '{wd}\\*') }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}; "
            "Stop-Process -Name AirFrameXR,streamer,configure,alvr_host,alvr_client_headless -Force -ErrorAction SilentlyContinue; "
            "schtasks /delete /tn va_mock /f 2>$null | Out-Null; schtasks /delete /tn va_gui /f 2>$null | Out-Null")
    time.sleep(2)


def run(name):
    live.log(f"=== {name}")
    stop()
    live.ps(f"""
if (Test-Path '{wd}') {{ Remove-Item '{wd}' -Recurse -Force }}
robocopy '{src}' '{wd}' /E /NFL /NDL /NJH /NJS | Out-Null
Remove-Item '{wd}\\logs','{wd}\\config\\session.json','{wd}\\config\\session.base.json','{wd}\\config\\airframexr.json' -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force '{wd}\\config' | Out-Null
""")
    sess = live.SCRATCH / "find_session.json"
    live.SCRATCH.mkdir(parents=True, exist_ok=True)
    sess.write_text(json.dumps(session_for(None if name == "unpaired" else WRONG_IP), indent=2))
    live.put(sess, f"{wdf}/config/session.base.json")   # the golden master: the windows read and save it, session.json is compiled from it at the start
    if "--no-mirror" in sys.argv:   # the desktop mirror off (display.mirror_desktop): the cases without the OpenXR app the window starts between games
        st = live.SCRATCH / "find_settings.json"
        st.write_text(json.dumps({"display": {"mirror_desktop": False}}))
        live.put(st, f"{wdf}/config/airframexr.json")
    client = rf"{live.CLONE}\{lib.CLIENT_EXE}"
    ann = live.SCRATCH / "announce.ps1"
    ann.write_text(ANNOUNCE)
    live.put(ann, f"{wdf}/announce.ps1")
    task("va_mock", ["@echo off", f"set ALVR_BIND_IP={HMD_IP}",
                     f'start "" /b powershell -NoProfile -ExecutionPolicy Bypass -File {wd}\\announce.ps1 {host} {HMD_IP} {PROTO}', ":loop",
                     f'"{client}" --report {wd}\\mock_report.json --connect-timeout 900 --seconds 1200 --refresh 90 --real-views > {wd}\\mock_stdout.txt 2>&1', "goto loop"])
    gui_args = "--test" + (" --find-auto" if name != "auto" else "")
    # 2.0: the one window in the package root; a batch file waits for it, so its exit code is kept (gui_exit.txt: how the window ended, if it ended)
    task("va_gui", ["@echo off", f'"{wd}\\AirFrameXR.exe" {gui_args}', f'echo %errorlevel% > {wd}\\gui_exit.txt'])
    live.ps("schtasks /run /tn va_mock | Out-Null")
    time.sleep(3)
    live.ps("schtasks /run /tn va_gui | Out-Null")
    t0 = time.time()
    ok = False
    # auto: the first stream is the pass. button / unpaired: the stream that follows the dialog's pairing. With a headset paired at a wrong address the
    # streamer may already stream to it (ALVR re-finds it by name) before the dialog has paired anything, and that first stream ended the case early
    # (the window killed while its dialog worked, 2026-12-05). The dialog stops the streamer first (the mock logs streaming_stopped), so once the window's
    # log says "find headset: paired", a mock whose last event is streaming_started streams to the streamer the pairing restarted.
    after_dialog = name in ("button", "unpaired")
    base = None
    while time.time() - t0 < limit:
        time.sleep(5)
        out = live.ps(f"$l = ''; if (Test-Path '{wd}\\mock_stdout.txt') {{ $m = @(Select-String -Path '{wd}\\mock_stdout.txt' -Pattern 'streaming_started','streaming_stopped' -SimpleMatch); if ($m.Count) {{ $l = $m[-1].Line }} }}; "
                      f"$p = (Test-Path '{wd}\\logs\\AirFrameXR.log') -and [bool](Select-String -Path '{wd}\\logs\\AirFrameXR.log' -Pattern 'find headset: paired' -SimpleMatch -Quiet); "
                      "'LAST ' + $(if ($l -match 'streaming_started') { 'started' } elseif ($l -match 'streaming_stopped') { 'stopped' } else { 'none' }) + ' PAIRED ' + $p").strip()
        streaming = "LAST started" in out
        paired = "PAIRED True" in out
        if paired:
            base = True
        if streaming and (not after_dialog or paired):
            ok = True
            break
    took = time.time() - t0
    time.sleep(3)
    res = live.ROOT / "harness" / "results" / f"find_headset_{time.strftime('%Y%m%dT%H%M%S')}_{name}"
    res.mkdir(parents=True, exist_ok=True)
    for f in ("config/session.base.json", "config/session.json", "logs/AirFrameXR.log", "mock_stdout.txt", "gui_exit.txt"):
        (res / Path(f).parent).mkdir(parents=True, exist_ok=True)
        live._retry(["scp", "-o", "BatchMode=yes", *live.MUX, "-q", f"{live.PC}:{wdf}/{f}", str(res / f)])
    stop()
    detail = []
    try:
        s = json.loads((res / "config/session.base.json").read_text())   # the dialog saves the master (and ALVR's pairing is taken into it at the next start)
        cc = s.get("client_connections", {}).get(host, {})
        detail.append(f"session: manual_ips={cc.get('manual_ips')} trusted={cc.get('trusted')} state={cc.get('connection_state')}")
        if name in ("button", "unpaired") and HMD_IP not in (cc.get("manual_ips") or []):
            ok = False
            detail.append(f"the dialog did not save the headset's address {HMD_IP}")
    except Exception as e:
        detail.append(f"session unreadable: {e}")
    ge = res / "gui_exit.txt"
    if ge.exists() and ge.read_text(errors="replace").strip():
        code = ge.read_text(errors="replace").strip()
        detail.append(f"the window ended during the run, exit code {code}" + (f" (0x{int(code) & 0xffffffff:08X})" if code.lstrip('-').isdigit() else ""))
    try:
        lg = (res / "logs/AirFrameXR.log").read_text(errors="replace")
        detail += [l for l in lg.splitlines() if "find headset" in l]
    except Exception:
        detail.append("no AirFrameXR.log")
    why = ("no streaming within {limit} s" if not after_dialog else "the dialog paired nothing within {limit} s" if base is None
           else "no new stream after the dialog paired the headset within {limit} s").format(limit=limit)
    print(f"[PASS] {name}: streaming after {took:.0f} s" if ok else f"[FAIL] {name}: {why if took >= limit else 'see below'}")
    for d in detail:
        print("   ", d)
    return ok


results = {n: run(n) for n in names}
print(json.dumps(results))
sys.exit(0 if all(results.values()) else 1)
