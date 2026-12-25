#!/usr/bin/env python3
"""Automated harness entry point.

  python3 harness/run.py setup [--clone-only <dir>]        # one-time builder setup (the pinned VDXR clone), then build everything
  python3 harness/run.py list
  python3 harness/run.py build [host|client|shim|probe|package|vdxr|nvenc ...]; test-install     # (re)build binaries on the builder
  python3 harness/run.py run  <scenario> [<scenario> ...]
  python3 harness/run.py all                               # every scenario, non-zero exit if any fail
  python3 harness/run.py identity [<scenario> ...]         # the frame-identity matrix (scenarios/identity), one table (docs/PLAN_UNIVERSAL_OPENXR.md)
  python3 harness/run.py report [results_dir]              # re-evaluate saved artifacts (no builder needed)
  python3 harness/run.py bench-quality [quick|full|nvenc|qpcal|ramp] [--qp on|off] [--eye WxH] [--mbps N] [--dump N] [--motion M] [--ref-frames N]
                                                         # benchmark phase 2 headless on the builder + sanity checks (nvenc: the encoder options, lab;
                                                         # --dump N: each configuration's bitstream, warmup + N frames; --ref-frames N: the encoder's input
                                                         # of those frames once, the offline metrics' reference; --motion look|turn|pan|walk: the camera)
  python3 harness/run.py test-zip                          # unzip the package into a fresh folder and run from it (logs, debug, config)

Exit code: 0 all PASS, 1 any FAIL, 2 any BLOCKED (infrastructure), 3 usage.
Results: harness/results/<UTC>_<scenario>/{result.json, analysis.json, *_report.json, client.hevc, ...}
"""
import json, os, subprocess, sys, time
from datetime import datetime, timezone
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import buildmanifest, lib

SCEN = lib.ROOT / "harness" / "scenarios"


# where a scenario file may live: only the top level is part of `all`; a name exists in one folder only (load() refuses a name found in two)
FOLDERS = ("",                # the suite (`all`)
           "optional",        # cross-network and machine-dependent scenarios (an AV1 GPU, several NVENC engines, the 5090's speed), and the docs' screenshots
           "measure",         # measurement runs of a concluded study (the log-level cost M1, the encoder at full size): their checks are not the point
           "pacing",          # pacing lab (`run.py pacing`)
           "pacing/exp",      # experiments (named explicitly)
           "identity")        # frame-identity matrix (`run.py identity`); the e2e_ofxr_tokyo_* rows need the external OFXR build in C:\_ofxr\lab


def load(name):
    hits = [p for p in (SCEN / f / f"{name}.json" for f in FOLDERS) if p.exists()]
    if len(hits) > 1:
        raise SystemExit(f"scenario {name} exists in several folders ({', '.join(str(p.parent.relative_to(SCEN)) or '.' for p in hits)}): keep one")
    if not hits:
        raise SystemExit(f"unknown scenario {name}; available: {', '.join(x.stem for x in sorted(SCEN.glob('*.json')))}")
    sc = json.load(open(hits[0]))
    sc.setdefault("name", name)
    return sc


def print_checks(checks):
    for c in checks:
        print(f"    [{'PASS' if c['ok'] else 'FAIL'}] {c['name']}: {c['value']}  (expected {c['expected']})")


def verdict(checks):
    return "PASS" if checks and all(c["ok"] for c in checks) else "FAIL"


def run_one(name):
    sc = load(name)
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    outdir = lib.RESULTS / f"{stamp}_{name}"
    print(f"== {name}: {sc.get('description', '')}")
    result = {"scenario": name, "started": stamp, "outdir": str(outdir)}
    try:
        steps = lib.run_scenario(sc, outdir, log=print)
        markers = sc.get("blocked_if_app_log") or []   # an environment the scenario cannot measure in (e.g. a screen the OS does not let a program duplicate) is BLOCKED, not a failed product
        markers = [markers] if isinstance(markers, str) else markers
        app_log = (outdir / "app.log").read_text(errors="replace") if (outdir / "app.log").exists() else ""
        for marker in markers:
            if marker in app_log:
                raise lib.Blocked(f"the app reports {marker!r}: this machine cannot run the scenario (see the app.log)")
        a = lib.analyse(sc, outdir)
        checks = lib.evaluate(sc, a)
        result.update(status=verdict(checks), steps=steps, checks=checks)
        (outdir / "analysis.json").write_text(json.dumps(a, indent=1, default=str))
    except lib.Blocked as e:
        result.update(status="BLOCKED", reason=str(e), checks=[])
        outdir.mkdir(parents=True, exist_ok=True)
    except Exception as e:   # the scenario left nothing to analyse (a process killed, the host never started): a failed scenario, not the end of the suite
        result.update(status="FAIL", checks=[{"name": "scenario_ran", "ok": False, "value": f"{type(e).__name__}: {e}"[:300], "expected": "artifacts to analyse"}])
        outdir.mkdir(parents=True, exist_ok=True)
    (outdir / "result.json").write_text(json.dumps(result, indent=1))
    latest = lib.RESULTS / "latest"
    try:
        if latest.is_symlink() or latest.exists():
            latest.unlink()
        latest.symlink_to(outdir.name)
    except OSError:
        pass
    print_checks(result["checks"])
    print(f"   -> {result['status']}" + (f" ({result['reason']})" if result.get("reason") else "") + f"   [{outdir}]")
    return result["status"]


def put_target(target):
    """Uploads what a build target reads (harness/build_manifest.json) to the builder: the destination folders first, then the files; a `same_size`
    file the builder already holds at that size is not sent again (the 12 MB scene with every host / probe build)."""
    files = buildmanifest.files(target)
    for d in sorted({dst if "tree" in fl else str(Path(dst).parent) for _, dst, fl in files} - {"."}):
        lib.b_run(f"if not exist {d.replace('/', chr(92))} mkdir {d.replace('/', chr(92))}")
    for src, dst, fl in files:
        if "tree" in fl:
            subprocess.run(["bash", str(lib.BUILDER), "put", f"{src.relative_to(lib.ROOT).as_posix()}/.", f"{dst}/"], cwd=lib.ROOT, capture_output=True)
        elif "same_size" in fl and lib.b_size(dst) == src.stat().st_size:
            print(f"  {dst}: the builder has it ({src.stat().st_size} bytes), not uploaded")
        else:
            lib.b_put(src, dst)


def build(what):
    # flavour: `--release` drops the per-frame telemetry (cargo feature `telemetry`, C++ AIRFRAMEXR_TELEMETRY); the default build keeps it
    release = "--release" in (what or [])
    what = [w for w in (what or []) if w != "--release"]
    lib.b_run("if not exist _tmp mkdir _tmp")
    flav = lib.CACHE / "flavour.txt"
    lib.CACHE.mkdir(parents=True, exist_ok=True)
    flav.write_text("release" if release else "debug")
    lib.b_put(flav, "_tmp/flavour.txt")
    print("flavour:", "release (no telemetry)" if release else "debug (telemetry)")
    stages = {"host": "tools/remote/build_host.ps1", "client": "tools/remote/build_client.ps1"}
    if any(w in ("client", "host") for w in (what or ["client", "host"])):
        put_target("workspace")   # the Cargo workspace both read: alvr/ (the ALVR crates of this repository), tools/host, tools/mock_client, built in place
    for w in what or ["client", "host"]:
        if w == "vdxr":      # VDXR from the AirFrameXR fork at the commit pinned in deps.lock.json (tools/remote/build_vdxr.ps1)
            put_target("vdxr")
            # lab A/B: AIRFRAMEXR_VDXR_COMMIT=<full hash> builds another fork commit, AIRFRAMEXR_VDXR_UNPATCHED=1 stock upstream
            vargs = ["-Unpatched"] if os.environ.get("AIRFRAMEXR_VDXR_UNPATCHED") == "1" else \
                    ["-Commit", os.environ["AIRFRAMEXR_VDXR_COMMIT"]] if os.environ.get("AIRFRAMEXR_VDXR_COMMIT") else []
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_vdxr.ps1", *vargs], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            vline = next((l.strip() for l in o.splitlines() if l.startswith("vdxr: ")), "")
            dep = " deployed to out\\vdxr-shim" if "deployed: " in o else " NOT deployed (no out\\vdxr-shim yet: build shim)"
            print(f"build vdxr: {'ok' if 'RESULT: OK' in o else 'FAILED'}{' (' + vline + ')' if vline else ''}{dep if 'RESULT: OK' in o else ''}")
            if "RESULT: OK" not in o:
                print(o[-1200:])
                return 2
            continue
        if w == "shim":      # OVRShim: fork of VDXR's OVRNull (ovrshim/), built next to it in the builder's VDXR checkout
            put_target("shim")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_shim.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            print(f"build shim: {'ok' if 'RESULT: OK' in o else 'FAILED'}")
            if "RESULT: OK" not in o:
                print(o[-1500:])
                return 2
            continue
        if w == "ballast":   # the stability harness' VRAM / RAM ballast (tools/stability/vram_ballast.cpp)
            put_target("ballast")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_ballast.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            print(f"build ballast: {'ok' if 'RESULT: OK' in o else 'FAILED'}")
            if "RESULT: OK" not in o:
                print(o[-1500:])
                return 2
            continue
        if w == "gui":       # AirFrameXR.exe, the one window (C# WinForms, .NET Framework 4.8)
            lib.b_run("if not exist _tmp\\gui\\res mkdir _tmp\\gui\\res")
            put_target("gui")   # the sources; the resources are the list below
            for f in ("airframexr.ico", "logo_640.png"):
                lib.b_put(lib.ROOT / "tools/gui/res" / f, f"_tmp/gui/res/{f}")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_gui.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            print(f"build gui: {'ok' if 'RESULT: OK' in o else 'FAILED'}")
            if "RESULT: OK" not in o:
                print(o[-3000:])
                return 2
            continue
        if w == "package":   # out\\AirFrameXR: the portable folder a user unzips (+ out\\AirFrameXR-<version>.zip)
            # the install files, the profiles (shipped as profiles\\*.json: the template and the headset profiles; users add theirs to config\\profiles), the licence
            # texts and notices, OpenComposite (GPLv3; AirFrameXR's fork since 1.5.3, github.com/jfbobier/airframexr-opencomposite: its two DLLs, the source they
            # were built from and where it came from ship in opencomposite\\, third_party/opencomposite/SOURCE.txt) and the bench scene's music (tracked in git, it
            # goes with every package: it reached the builder only with a probe build from a checkout that has build/bench/littlest_tokyo.vab, so 1.5.2's first
            # bundle, built from a worktree without it, shipped the scene silent, 2026-11-27)
            put_target("package")
            # personal build (AIRFRAMEXR_PERSONAL=1, values from private/personal_config.json, never published): other session defaults, a ready
            # config\airframexr.json and a zip suffix. A generic build overwrites these with empty ones so a stale personal file cannot leak.
            pers = lib.ROOT / "private/personal_config.json"
            out_dir = lib.ROOT / "build/personal"
            out_dir.mkdir(parents=True, exist_ok=True)
            vis, ver = "{}", ""
            if os.environ.get("AIRFRAMEXR_PERSONAL") == "1":
                if not pers.exists():
                    print("package: AIRFRAMEXR_PERSONAL=1 but private/personal_config.json is missing (copy tools/install/personal_config.example.json)")
                    return 2
                pc = json.loads(pers.read_text())
                sess = json.loads((lib.ROOT / "tools/install/session.default.json").read_text())
                for k, v in pc.get("session", {}).items():
                    d = sess
                    ks = k.split(".")
                    for kk in ks[:-1]:
                        d = d[kk]
                    if ks[-1] not in d:
                        print(f"package: personal session key {k} does not exist in session.default.json")
                        return 2
                    d[ks[-1]] = v
                def merge(dst, src):
                    for k, v in src.items():
                        if isinstance(v, dict) and isinstance(dst.get(k), dict):
                            merge(dst[k], v)
                        else:
                            dst[k] = v
                merge(sess, pc.get("session_merge", {}))   # e.g. the paired headset (client_connections)
                (out_dir / "session.default.json").write_text(json.dumps(sess, indent=2))
                lib.b_put(out_dir / "session.default.json", "_tmp/install/session.default.json")
                vis = json.dumps(pc.get("airframexr", pc.get("visionalvr", {})), indent=2)   # "visionalvr": the key before the 1.0 rename (a personal_config.json written then still works)
                ver = pc.get("version_suffix", "-personal")
                print(f"package: personal build ({ver}) from {pers.name}")
            extra = []
            if os.environ.get("AIRFRAMEXR_PERSONAL") == "1":
                extra = json.loads(pers.read_text()).get("extra_files", [])   # build-PC paths copied next to AirFrameXR.exe (personal builds only)
            (out_dir / "personal_files.txt").write_text("\n".join(extra))
            lib.b_put(out_dir / "personal_files.txt", "_tmp/install/personal_files.txt")
            # the personal bundle's own field of view profiles (config\user_fov_profiles.json), kept in private/personal_files/ and part of every personal zip: a missing or unreadable file fails the build
            fovp = "{}"
            if os.environ.get("AIRFRAMEXR_PERSONAL") == "1":
                src = lib.ROOT / "private/personal_files/user_fov_profiles.json"
                try:
                    d = json.loads(src.read_text())
                    ok = isinstance(d.get("profiles"), list) and len(d["profiles"]) > 0 and all(len(p.get("tan", [])) == 4 and all(v > 0 for v in p["tan"]) and p.get("id") for p in d["profiles"])
                except Exception as e:
                    ok = False
                if not ok:
                    print(f"package: private/personal_files/user_fov_profiles.json is missing or invalid (the personal bundle carries it: profiles with an id and four positive tangents)")
                    return 2
                fovp = src.read_text()
            (out_dir / "user_fov_profiles.personal.json").write_text(fovp)
            lib.b_put(out_dir / "user_fov_profiles.personal.json", "_tmp/install/user_fov_profiles.personal.json")
            (out_dir / "airframexr.personal.json").write_text(vis)
            (out_dir / "version_suffix.txt").write_text(ver)
            lib.b_put(out_dir / "airframexr.personal.json", "_tmp/install/airframexr.personal.json")
            lib.b_put(out_dir / "version_suffix.txt", "_tmp/install/version_suffix.txt")
            (out_dir / "version.txt").write_text(lib.version())
            lib.b_put(out_dir / "version.txt", "_tmp/install/version.txt")   # the zip is named after the host's VERSION (vision.rs)
            lic = sorted((lib.ROOT / "third_party/licenses").glob("*.txt"))
            # the package ships exactly these: the builder's staging folder keeps files the repo dropped (its guard refuses deletes; the
            # extractor's GPL text survived its removal that way, 0.6.1)
            (lib.CACHE / "licenses.txt").write_text("\n".join(f.name for f in lic))
            lib.b_put(lib.CACHE / "licenses.txt", "_tmp/install/licenses.txt")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/package.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            print(f"build package: {'ok' if 'RESULT: OK' in o else 'FAILED'}")
            if "RESULT: OK" not in o:
                print(o[-1200:])
                return 2
            continue
        if w == "mirrordesktop":   # the desktop mirror, an OpenXR app: tools/mirrordesktop/*.cpp|h compiled on the builder
            put_target("mirrordesktop")   # its sources and tools/common (aflog.h: the in-process log writer the mirror, and the shim's fallback, include)
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_mirrordesktop.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            ok = "RESULT: OK" in o
            print(f"build mirrordesktop: {'ok' if ok else 'FAILED'}")
            if not ok:
                print(o[-1500:])
                return 2
            continue
        if w == "probe":     # the OpenXR test app (+ the benchmark scene renderer it can show, and the scene file)
            # xr_probe (with xr_tool.h, the headset tool XR_PROBE_TOOL=fit|restrict), xr_modsim (the mod-loop mimic, e2e_modsim_*), the scene renderer's header,
            # stb_image, and the scene with its music (xr_probe plays it) when this checkout has build/bench/littlest_tokyo.vab
            put_target("probe")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_probe.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            ok = "RESULT: OK" in o
            print(f"build probe: {'ok' if ok else 'FAILED'}")
            if not ok:
                print(o[-1200:])
                return 2
            continue
        if w == "neural":    # the neural frame generation network: airframexr_rife.dll + rife44.afxw in out\\neural (nvenc/rife/build.ps1, docs/NEURAL_RIFE_CUDA.md)
            put_target("neural")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_neural.ps1"], cwd=lib.ROOT, capture_output=True)
            o = r.stdout.decode(errors="replace").replace("\x00", "")
            print(f"build neural: {'ok' if 'RESULT: OK' in o else 'FAILED'}")
            if "RESULT: OK" not in o:
                print(o[-3000:])
                return 2
            continue
        if w == "nvenc":
            put_target("nvenc")
            r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/build_nvenc_test.ps1"], cwd=lib.ROOT)
            continue
        # host: every module of tools/host, the nvenc\\ and ovrshim\\ trees its build.rs compiles and includes, stb_image (bench.cpp decodes the benchmark scene's
        # textures), the Optical Flow SDK headers framegen.cpp includes (a root set up from scratch had none: the host failed to build there, 2026-11-20) and the
        # scene itself (tools/bench_scene/build.sh) with its music; client: the mock headset
        ps = stages[w]
        put_target(w)
        r = subprocess.run(["bash", str(lib.BUILDER), "ps", ps], cwd=lib.ROOT, capture_output=True)
        out = r.stdout.decode(errors="replace").replace("\x00", "")
        print(f"build {w}: {'ok' if 'Finished' in out else 'FAILED'}")
        if "Finished" not in out:
            print(out[-1500:])
            return 2
    if any(w in ("host", "neural") for w in (what or ["client", "host"])):
        # the lab's host (alvr\target\release\alvr_host.exe) loads the network from its own neural folder; the build writes it to out\neural (the package's
        # source). Without this copy the lab's host kept an earlier build's DLL: on 2026-12-18, after the RIFE CUDA Graph update, the lab ran the old
        # network while the package shipped the new one, and an old/new comparison compared the old DLL with itself
        rc, out = lib.b_run("if exist out\\neural\\airframexr_rife.dll (if not exist alvr\\target\\release\\neural mkdir alvr\\target\\release\\neural) "
                            "& xcopy /y /q out\\neural\\* alvr\\target\\release\\neural\\")
        print("neural DLL beside the lab host:", "copied from out\\neural" if "copi" in out.lower() or "copied" in out.lower() else (out.strip()[-120:] or "no out\\neural yet"))
    return 0


def bench_quality(plan, qp=None, eye=None, mbps=None, dump=0, motion=None, ref_frames=0):
    """Runs the quality sweep (tools/remote/run_bench_quality.ps1) and checks that it measured something real: the
    reconstructed frame was used and matches the input's colour conversion, quality orders sensibly, proposals exist."""
    rid = f"bq_{plan}" + (f"_qp{qp}" if qp else "") + (f"_{eye}" if eye else "") + (f"_{mbps}mbps" if mbps else "") + (f"_{motion}" if motion else "")
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    outdir = lib.RESULTS / (f"{stamp}_bench_quality_{plan}" + (f"_qp{qp}" if qp else "") + (f"_{eye}" if eye else "") + (f"_{mbps}mbps" if mbps else "") + (f"_{motion}" if motion else ""))
    outdir.mkdir(parents=True, exist_ok=True)
    lib.b_run(f"if not exist runs\\{rid} mkdir runs\\{rid}")
    sess = lib.ROOT / "harness/fixtures/session.user.json"
    if eye:   # --eye WxH: the base eye size of the sweep (the fixture is the Vision Pro's 3552x3200; 2064x2208 = Meta Quest 3, lighter for a laptop GPU)
        w, h = (int(x) for x in eye.lower().split("x"))
        d = json.load(open(sess))
        for k in ("transcoding_view_resolution", "emulated_headset_view_resolution"):   # the bench's stream, as the host builds it (2.0.3: the settings, floored to 32)
            d["session_settings"]["video"][k] = {**d["session_settings"]["video"][k], "variant": "Absolute", "Absolute": {"width": w, "height": {"set": True, "content": h}}}
        sess = lib.CACHE / f"session_bq_{w}x{h}.json"
        sess.parent.mkdir(parents=True, exist_ok=True)
        json.dump(d, open(sess, "w"), indent=1)
    lib.b_put(sess, f"runs/{rid}/session.json")
    frames = ["-Frames", "30", "-Warmup", "10", "-Every", "10"] if plan == "quick" else []
    r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/run_bench_quality.ps1", "-Label", rid, "-Plan", plan, *frames, *(["-DumpFrames", str(dump), "-RefFrames", str(ref_frames)] if dump else []), *(["-Motion", motion] if motion else []), *(["-QpMap", qp] if qp else []), *(["-EnvVars", os.environ["AIRFRAMEXR_BQ_ENV"]] if os.environ.get("AIRFRAMEXR_BQ_ENV") else []), *(["-Mbps", str(mbps)] if mbps else [])],
                       cwd=lib.ROOT, capture_output=True, timeout=900)
    o = r.stdout.decode(errors="replace").replace("\x00", "")
    for f in ("stdout.jsonl", "stderr.txt", "bq.json", "preview.png"):
        lib.b_get(f"runs/{rid}/{f}", outdir / f)
    events = []
    for line in (outdir / "stdout.jsonl").read_text(errors="replace").splitlines() if (outdir / "stdout.jsonl").exists() else []:
        try:
            events.append(json.loads(line))
        except ValueError:
            pass
    res = [e["data"] for e in events if e.get("event") == "bq_result"]
    summ = next((e["data"] for e in events if e.get("event") == "bq_summary"), None)
    for e in events:   # --ref-frames: the encoder's input of the dumped frames (raw) and its description
        if e.get("event") == "bq_reference" and e["data"].get("ok"):
            for f in ("reference.raw", "reference.raw.json"):
                lib.b_get(f"runs/{rid}/dump/{f}", outdir / "dump" / f)
    for x in res:   # --dump: the bitstream files, beside the results (dump\NN_<label>.hevc)
        if x.get("dump"):
            name = x["dump"].replace("\\", "/").split("/")[-1]
            lib.b_get(f"runs/{rid}/dump/{name}", outdir / "dump" / name)
    ok = [x for x in res if x["ok"]]
    by = {x["label"]: x for x in ok}
    def psnr(label, k="weighted"):
        return by.get(label, {}).get("psnr", {}).get(k)
    p1, p5 = by.get("100% strong foveation P1 AQ on split auto"), by.get("100% strong foveation P5 AQ on split auto")
    checks = [
        ("ran", "exit 0" in o and summ is not None, o.strip().splitlines()[-2:] if o.strip() else "no output"),
        ("all_configs_ok_or_size_limit", all(x["ok"] or "INVALID_PARAM" in x["error"] for x in res), [x["label"] for x in res if not x["ok"]]),
        ("recon_used", bool(ok) and all(x["recon"] == 1 for x in ok), sorted({x["recon_format"] for x in ok})),
        ("recon_matches_input", bool(ok) and all(abs(x["y_fit"][0] - 1) < 0.05 and abs(x["y_fit"][1]) < 0.05 for x in ok), sorted({round(x["y_fit"][0], 3) for x in ok})),
        ("codec_psnr_plausible", bool(ok) and all(30 < x["psnr"]["codec"] < 70 for x in ok), [round(x["psnr"]["codec"], 1) for x in ok]),
        ("slower_preset_not_worse", p1 is not None and p5 is not None and p5["psnr"]["codec"] >= p1["psnr"]["codec"] - 0.2,
         p1 and p5 and (round(p1["psnr"]["codec"], 2), round(p5["psnr"]["codec"], 2))),
        ("encode_time_by_preset", p1 is not None and p5 is not None and p5["encode_ms"]["p50"] > p1["encode_ms"]["p50"],
         p1 and p5 and (round(p1["encode_ms"]["p50"], 1), round(p5["encode_ms"]["p50"], 1))),
    ]
    if plan == "full":   # the b. and c. stages (the nvenc plan has its own: harness/nvenc_sweep.py reads it)
        checks += [
            ("foveation_costs_periphery", (psnr("100% no foveation P1 AQ on split auto", "periphery") or 0) > (psnr("100% mild foveation P1 AQ on split auto", "periphery") or 99) > (psnr("100% strong foveation P1 AQ on split auto", "periphery") or 99),
             [psnr(f"100% {f} foveation P1 AQ on split auto", "periphery") for f in ("no", "mild", "strong")]),
            ("lower_resolution_costs_center", (psnr("100% mild foveation P1 AQ on split auto", "center") or 0) > (psnr("80% mild foveation P1 AQ on split auto", "center") or 99),
             [psnr(f"{s} mild foveation P1 AQ on split auto", "center") for s in ("100%", "80%")]),
            ("proposals", summ is not None and all(summ["proposals"].get(k) for k in ("lowest_latency", "recommended", "best_quality")),
             summ and {k: (summ["proposals"][k] or {}).get("label") for k in ("lowest_latency", "recommended", "best_quality")}),
            ("within_time", summ is not None and summ["seconds"] < 180, summ and round(summ["seconds"])),
        ]
    for name, passed, detail in checks:
        print(f"  {'PASS' if passed else 'FAIL'}  {name}: {detail}")
    verdict = "PASS" if all(c[1] for c in checks) else "FAIL"
    json.dump({"plan": plan, "verdict": verdict, "checks": [{"name": n, "pass": bool(p), "detail": str(d)} for n, p, d in checks]},
              open(outdir / "result.json", "w"), indent=1)
    print(f"bench-quality {plan}: {verdict} ({outdir})")
    return 0 if verdict == "PASS" else 1


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 3
    cmd = argv[1]
    if cmd == "list":
        for p in sorted(SCEN.glob("*.json")):
            print(f"{p.stem:28s} {json.load(open(p)).get('description', '')}")
        return 0
    if cmd == "build":
        return build(argv[2:])
    if cmd == "test-install":      # installer logic against a throwaway HKCU key (never touches HKLM or the real runtime)
        lib.b_put(lib.ROOT / "tools/install/Test-Install.ps1", "_tmp/install/Test-Install.ps1")
        rc, out = lib.b_run('powershell -NoProfile -ExecutionPolicy Bypass -File _tmp\\install\\Test-Install.ps1', timeout=300)
        for line in out.splitlines():
            if line.startswith(("CHECK", "RESULT")) or "rror" in line:
                print(line)
        return 0 if "RESULT: PASS" in out else 1
    if cmd == "setup":             # fresh builder: tools check, pinned sources (deps.lock.json), prerequisites, then every build
        lib.b_run("if not exist _tmp mkdir _tmp")
        put_target("setup")
        extra = ["-CloneOnly", "-Src", argv[3]] if len(argv) > 3 and argv[2] == "--clone-only" else []
        r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/setup_builder.ps1", *extra], cwd=lib.ROOT, capture_output=True, timeout=7200)
        out = r.stdout.decode(errors="replace").replace("\x00", "")
        for line in out.splitlines():
            if line.startswith(("SETUP", "RESULT")):
                print(line.rstrip())
        if "RESULT: OK" not in out:
            return 2
        return 0 if extra else build(["nvenc", "vdxr", "client", "host", "shim", "probe", "mirrordesktop", "gui", "package"])
    if cmd == "test-zip":          # the shipped zip, unzipped into a fresh folder and run from there (no registry)
        r = subprocess.run(["bash", str(lib.BUILDER), "ps", "tools/remote/test_zip.ps1"], cwd=lib.ROOT, capture_output=True, timeout=600)
        out = r.stdout.decode(errors="replace").replace("\x00", "")
        for line in out.splitlines():
            if line.startswith(("CHECK", "RESULT", "folder")):
                print(line.rstrip())
        return 0 if "RESULT: PASS" in out else 1
    if cmd == "bench-quality":     # alvr_host --benchmark-quality on the builder (no headset), then checks on its results
        qp = argv[argv.index("--qp") + 1] if "--qp" in argv else None   # on | off: the foveal QP delta map (default: the engine's, on)
        eye = argv[argv.index("--eye") + 1] if "--eye" in argv else None
        mbps = argv[argv.index("--mbps") + 1] if "--mbps" in argv else None
        dump = int(argv[argv.index("--dump") + 1]) if "--dump" in argv else 0
        motion = argv[argv.index("--motion") + 1] if "--motion" in argv else None
        ref_frames = int(argv[argv.index("--ref-frames") + 1]) if "--ref-frames" in argv else 0
        return bench_quality(argv[2] if len(argv) > 2 and not argv[2].startswith("--") else "quick", qp, eye, mbps, dump, motion, ref_frames)
    if cmd == "pacing":            # the pacing lab: every scenarios/pacing/*.json (or the named ones), then one KPI table
        names = argv[2:] or [p.stem for p in sorted((SCEN / "pacing").glob("*.json"))]
        rows = []
        for n in names:
            run_one(n)
            d = lib.RESULTS / "latest"
            a = json.load(open(d / "analysis.json")) if (d / "analysis.json").exists() else {}
            r = json.load(open(d / "result.json"))
            dk, pp, ak = a.get("display") or {}, a.get("pipeline") or {}, a.get("app_timing") or {}
            dw = dk.get("dwell_ms") or {}
            nan = float("nan")
            rows.append([n, r["status"], f'{(ak.get("fps") or 0):.0f}', f'{dk.get("repeat_pct", nan):.1f}', f'{dk.get("skip_pct", nan):.1f}',
                         f'{dw.get("p05", nan):.1f}', f'{dw.get("p50", nan):.1f}', f'{dw.get("p95", nan):.1f}',
                         str(pp.get("slots_empty")), str(pp.get("superseded")), str(pp.get("encoder_overruns")),
                         f'{((pp.get("shim") or {}).get("app_frame_ms") or 0):.1f}', str((pp.get("shim") or {}).get("releases_late")),
                         f'{(dk.get("pose_age_ms") or {}).get("p50", nan):.0f}/{(dk.get("pose_age_ms") or {}).get("p95", nan):.0f}/{(dk.get("pose_age_ms") or {}).get("max", nan):.0f}', str(dk.get("same_ts_shown"))])
        hdr = ["scenario", "status", "app_fps", "repeat%", "skip%", "dwell_p05", "dwell_p50", "dwell_p95", "empty", "superseded", "overruns", "app_env_ms", "rel_late", "age_p50/p95/max", "same_ts"]
        w = [max(len(h), *(len(r[i]) for r in rows)) for i, h in enumerate(hdr)]
        print("\n== pacing lab (reference SteamVR + ALVR on the headset: repeat 3.4 %, dwell 9-11 ms)")
        print("  ".join(h.ljust(w[i]) for i, h in enumerate(hdr)))
        for r in rows:
            print("  ".join(c.ljust(w[i]) for i, c in enumerate(r)))
        return 0 if all(r[1] == "PASS" for r in rows) else 1
    if cmd == "identity":          # the frame-identity matrix (docs/PLAN_UNIVERSAL_OPENXR.md): every scenarios/identity/*.json (or the named ones), one table
        names = argv[2:] or [p.stem for p in sorted((SCEN / "identity").glob("*.json"))]
        rows = []
        for n in names:
            run_one(n)
            d = lib.RESULTS / "latest"
            a = json.load(open(d / "analysis.json")) if (d / "analysis.json").exists() else {}
            r = json.load(open(d / "result.json"))
            I = a.get("identity") or {}
            W, V, S = I.get("window") or {}, I.get("vdxr") or {}, I.get("shim") or {}
            if not I:   # a row without the app's truth (the real OFXR layer on xr_probe): VDXR's and the shim's counts alone
                V = a.get("vdxr_trace") or {}
                S = (a.get("modsim") or {}).get("shim") or {}
            w = max(W.get("submits") or 0, 1)
            pc = lambda k: f'{100.0 * (W.get(k) or 0) / w:.0f}' if W else "-"
            A = (I.get("shim_identity") or {})   # the arm the shim ran (its identity line; absent before IPC 39)
            T = a.get("identity_stamp") or {}   # plan 5b: share of received frames showing a picture under another pose, before / after the late shapes
            sh = lambda p: f'{100.0 * p["share"]:.1f}' if p and p.get("frames") else "-"
            rows.append([n, r["status"], str(W.get("submits", "-")), pc("true_dup"), pc("same_pose_new_pic"), pc("re_released"), pc("stale_pose"), pc("one_eye"),
                         f'{V.get("resubmits", "-")}/{W.get("no_release", "-")}', f'{S.get("dups_seen", "-")}/{S.get("dups_dropped", "-")}', str(S.get("free_waits", "-")),
                         str(I.get("pause_wait_rate_hz", I.get("wait_rate_hz", "-"))),
                         f'{sh(T.get("before"))}/{sh(T.get("after"))}' if T else "-",
                         str(A.get("arm", "-")) + (f'/r{A["restamped"]}' if A.get("restamped") else "") + (f'/nf{A["no_facts"]}' if A.get("no_facts") else "") + (f'/mf{A["multi_facts"]}' if A.get("multi_facts") else ""),
                         ",".join(c["name"] for c in r.get("checks", []) if not c["ok"]) or "-"])
        hdr = ["scenario", "status", "submits", "true_dup%", "samepose_new%", "rereleased%", "stale%", "one_eye%", "vdxr/app_norel", "seen/dropped", "free_waits",
               "wait_hz", "stamp_err% b/a", "arm", "failed checks"]
        w = [max(len(h), *(len(r[i]) for r in rows)) for i, h in enumerate(hdr)]
        print(f"\n== frame-identity matrix, arm requested {os.environ.get('AIRFRAMEXR_LAB_IDENTITY', '0 (default)')} (AIRFRAMEXR_LAB_IDENTITY; the arm column is what the shim reported: arm/re-stamped/no facts/several facts)")
        print("  ".join(h.ljust(w[i]) for i, h in enumerate(hdr)))
        for r in rows:
            print("  ".join(c.ljust(w[i]) for i, c in enumerate(r)))
        return 0 if all(r[1] == "PASS" for r in rows) else 1
    if cmd == "report":
        d = Path(argv[2]) if len(argv) > 2 else lib.RESULTS / "latest"
        r = json.load(open(d / "result.json"))
        sc = load(r["scenario"])
        a = json.load(open(d / "analysis.json"))
        checks = lib.evaluate(sc, a)
        print_checks(checks)
        print(verdict(checks))
        return 0 if verdict(checks) == "PASS" else 1
    names = [p.stem for p in sorted(SCEN.glob("*.json"))] if cmd == "all" else argv[2:] if cmd == "run" else None
    if not names:
        print(__doc__)
        return 3
    statuses = {n: run_one(n) for n in names}
    print("\n== summary")
    for n, s in statuses.items():
        print(f"  {s:8s} {n}")
    vals = set(statuses.values())
    return 2 if "BLOCKED" in vals else 1 if "FAIL" in vals else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
