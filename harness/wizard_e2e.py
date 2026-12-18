#!/usr/bin/env python3
"""End-to-end run of the configure wizard on the PC against the mock headset (alvr_client_headless on loopback, restarted whenever a test's host
process ends): the wizard runs unattended (`--auto`), through the handshake, every test and the proposal, and writes a report.
    python3 harness/wizard_e2e.py [--seconds 900]
Needs the lab build (python3 harness/run.py build host client gui) and the package folder C:\\Users\\<u>\\AirFrameXR_0.3test as the template."""
import json, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import live, lib

U = live.PC_USER
wd = rf"C:\Users\{U}\wizard_e2e"
# --template <folder>: the unzipped package used as the base (default C:\Users\<u>\AirFrameXR_0.3test)
# --local-profile <file>: a headset profile file (the sample: harness/wizard_e2e_profile.json) copied to config\profiles\ so the mock headset ("Windows PC", 3552x3200, 100 Hz) matches it
tmpl = sys.argv[sys.argv.index("--template") + 1] if "--template" in sys.argv else rf"C:\Users\{U}\AirFrameXR_0.3test"
local_profile = sys.argv[sys.argv.index("--local-profile") + 1] if "--local-profile" in sys.argv else None
# --mode profile|manual|existing: the wizard's setup option the unattended run takes (default profile); existing = the settings as they are (Check my setup's path, no longer a visible option since 2.0.6)
mode = sys.argv[sys.argv.index("--mode") + 1] if "--mode" in sys.argv else "profile"
root = live.CLONE
limit = int(sys.argv[sys.argv.index("--seconds") + 1]) if "--seconds" in sys.argv else 900
host = lib.builder_client_hostname()
live.log(f"mock headset hostname {host}")
live.ps(f"""
Stop-Process -Name configure,alvr_host,alvr_client_headless -Force -ErrorAction SilentlyContinue
schtasks /delete /tn va_mock /f 2>$null | Out-Null; schtasks /delete /tn va_wiz /f 2>$null | Out-Null
if (Test-Path '{wd}') {{ Remove-Item '{wd}' -Recurse -Force }}
New-Item -ItemType Directory -Force '{wd}' | Out-Null
robocopy '{tmpl}' '{wd}' /E /NFL /NDL /NJH /NJS | Out-Null
Remove-Item '{wd}\\config\\session.json','{wd}\\config\\session.base.json','{wd}\\config\\airframexr.json','{wd}\\logs' -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force '{wd}\\bin' | Out-Null
Copy-Item '{root}\\out\\gui\\AirFrameXR.exe' '{wd}\\AirFrameXR.exe' -Force
Copy-Item '{root}\\_tmp\\gui\\app.exe.config' '{wd}\\AirFrameXR.exe.config' -Force -ErrorAction SilentlyContinue
Copy-Item '{root}\\alvr\\target\\release\\alvr_host.exe' '{wd}\\bin\\alvr_host.exe' -Force
Copy-Item '{root}\\out\\vdxr-shim\\*' '{wd}\\bin' -Force
if (Test-Path '{root}\\out\\neural') {{ New-Item -ItemType Directory -Force '{wd}\\bin\\neural' | Out-Null; Copy-Item '{root}\\out\\neural\\*' '{wd}\\bin\\neural' -Force }}   # the scene test's frame generation part measures the neural synthesis
New-Item -ItemType Directory -Force '{wd}\\bench' | Out-Null
Copy-Item '{root}\\build\\probe\\xr_probe.exe' '{wd}\\bench\\xr_probe.exe' -Force
if (-not (Test-Path '{wd}\\bench\\littlest_tokyo.vab')) {{ Copy-Item '{root}\\bench\\littlest_tokyo.vab' '{wd}\\bench\\littlest_tokyo.vab' -Force }}
New-Item -ItemType Directory -Force '{wd}\\profiles','{wd}\\config\\profiles' | Out-Null
Copy-Item '{root}\\_tmp\\install\\profiles\\*.json' '{wd}\\profiles' -Force -ErrorAction SilentlyContinue
""")
if local_profile:
    live.put(Path(local_profile), f"{wd.replace(chr(92), '/')}/config/profiles/e2e-profile.json")
client = rf"{root}\{lib.CLIENT_EXE}"
loop = ["@echo off", "set ALVR_BIND_IP=127.0.0.2", ":loop",
        f'"{client}" --report {wd}\\mock_report.json --connect-timeout 900 --seconds 1200 --refresh 100 --real-views --poll-ms 5 --queue-max 2 --display-sim --display-hz 100 > {wd}\\mock_stdout.txt 2>&1',
        "goto loop"]
wiz = ["@echo off", f'"{wd}\\AirFrameXR.exe" --auto --headset-ip 127.0.0.2 --headset-host {host} --auto-mode {mode} --report {wd}\\report.json']
for name, lines in (("va_mock", loop), ("va_wiz", wiz)):
    live.task(name, lines, wd, echo_off=False, run=False)   # registered here (the lines carry their own @echo off), started below
live.log("starting the mock headset, then the wizard")
live.ps("schtasks /run /tn va_mock | Out-Null")
time.sleep(4)
live.ps("schtasks /run /tn va_wiz | Out-Null")
t0 = time.time()
done = False
while time.time() - t0 < limit:
    time.sleep(10)
    if live.ps(f"Test-Path '{wd}\\report.json'").strip() == "True":
        done = True
        break
live.log("wizard finished" if done else "TIMEOUT: the wizard did not finish")
out = live.ROOT / "harness" / "results" / f"wizard_e2e_{time.strftime('%Y%m%dT%H%M%S')}"
out.mkdir(parents=True, exist_ok=True)
live.ps("Stop-Process -Name configure,alvr_host -Force -ErrorAction SilentlyContinue; schtasks /delete /tn va_mock /f 2>$null | Out-Null; Stop-Process -Name alvr_client_headless -Force -ErrorAction SilentlyContinue; Stop-Process -Name cmd -Force -ErrorAction SilentlyContinue")
time.sleep(2)
live.get_dir(wd.replace("\\", "/"), out / "folder_files") if False else None
for f in ("report.json", "mock_stdout.txt", "config/session.base.json", "config/session.json", "config/airframexr.json", "logs/AirFrameXR.log"):
    (out / Path(f).parent).mkdir(parents=True, exist_ok=True)
    live._retry(["scp", "-o", "BatchMode=yes", *live.MUX, "-q", f"{live.PC}:{wd.replace(chr(92), '/')}/{f}", str(out / f)])
rep = out / "report.json"
if rep.exists():
    r = json.loads(rep.read_text())
    print(json.dumps({k: r[k] for k in ("handshake", "proposal")}, indent=1))
    for t in r["tests"]:
        print(f"  [{t['state']:8s}] {t['name']}: {t['note']}")
    print(json.dumps(r["results"], indent=1))
    fg = (r.get("results") or {}).get("fg")   # the scene test's frame generation part (2026-11-24): neural stays only if it held the rate, else edge is written
    cfgf = out / "config" / "airframexr.json"
    if (r.get("results") or {}).get("neural_supported") is False:
        # 2.0.7: a GPU before the RTX 40 series (FP8 RIFE does not run there): edge is written and the scene test never loads the network
        got = ((json.loads(cfgf.read_text(encoding="utf-8-sig")) if cfgf.exists() else {}).get("video") or {}).get("frame_gen_synthesis")
        ran = fg.get("synthesis") if fg is not None else None
        ok = got == "edge" and ran in (None, "edge")
        print(f"CHECK {'PASS' if ok else 'FAIL'} wizard_fg_old_gpu: {(r.get('results') or {}).get('gpu')}: neural not supported; the scene test ran {ran or 'no frame generation part'}, written {got} (want edge, never neural)")
    elif fg is not None and fg.get("synthesis") == "neural":
        got = ((json.loads(cfgf.read_text(encoding="utf-8-sig")) if cfgf.exists() else {}).get("video") or {}).get("frame_gen_synthesis")
        want = "neural" if fg.get("holds") else "edge"
        print(f"CHECK {'PASS' if got == want else 'FAIL'} wizard_fg_synthesis: x2 {fg.get('stream_fps', 0):.1f} fps streamed, neural {fg.get('neural_ms', 0):.1f} ms a run, holds {fg.get('holds')}; written {got} (want {want})")
    elif fg is not None:
        print(f"CHECK INFO wizard_fg_synthesis: the frame generation part ran with {fg.get('synthesis') or 'an unknown synthesis'} (neural unavailable): nothing written")
    else:
        print("CHECK INFO wizard_fg_synthesis: no frame generation part in the report")
else:
    print("no report; see", out)
