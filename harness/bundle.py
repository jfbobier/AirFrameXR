#!/usr/bin/env python3
"""The release zips: "streamer" (the stock release package; public) and "streamer-personal" (the owner's own, never published), as folders and zips on the builder.
Until 1.5.3 a third zip carried the Black Box (the telemetry package with a recorder and an analyzer), retired in 1.5.4: the VR guard diagnoses every session instead.

    python3 harness/bundle.py            # builds the release flavour, stashes both packages, assembles out\\bundle\\<stamp>-streamer / -streamer-personal, fetches the two zips to build/bundle/

Order (the builder's outputs are shared between flavours, so each package is stashed before the next build): release build + public package -> stash; the same release build + personal
package -> stash; assemble; then the host and the shim are built again in the debug (telemetry) flavour, so the builder is left as the lab expects. Nothing is deleted anywhere: every
run uses new names.
"""
import os, re, subprocess, sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib

RUN = [sys.executable, str(lib.ROOT / "harness" / "run.py")]
VERSION = re.search(r'pub const VERSION: &str = "([^"]+)"', (lib.ROOT / "tools/host/src/vision.rs").read_text()).group(1)


def run(args, env=None):
    e = dict(os.environ); e.update(env or {})
    p = subprocess.run(RUN + args, capture_output=True, text=True, env=e)
    print(" ".join(args), "->", p.stdout.strip().splitlines()[-1] if p.stdout.strip() else "(no output)")
    return p


def ps_text(script_text, name, *a):
    f = lib.CACHE / name
    f.parent.mkdir(parents=True, exist_ok=True)
    f.write_text(script_text)
    r = subprocess.run(["bash", str(lib.BUILDER), "ps", str(f), *a], capture_output=True)
    return r.stdout.decode(errors="replace").replace("\x00", "")


def stash(name):
    out = ps_text('$r = $env:AIRFRAMEXR_ROOT\nrobocopy "$r\\out\\dist\\AirFrameXR" "$r\\out\\stash\\%s" /E /NFL /NDL /NJH /NJS /NP | Out-Null\nWrite-Host "stashed %s"\n' % (name, name), "stash.ps1")
    print(out.strip())


def need(p, what):
    if f"build package: ok" not in p.stdout:
        sys.exit(f"{what} failed:\n" + p.stdout[-800:])


TAG = sys.argv[sys.argv.index("--tag") + 1] if "--tag" in sys.argv else ""   # appended to the zip names (a candidate must not share its name with a published asset)
stamp = time.strftime("%Y%m%d-%H%M%S")
# vdxr first: the shipped runtime DLL is built from the commit pinned in deps.lock.json, not whatever the builder last built.
# probe and mirrordesktop too (since 1.5.3): the package copies bench\xr_probe.exe (also the calibration tool) and bin\mirrordesktop.exe from the
# builder's last build of them, which was an older branch's when the bundle did not build them (1.5.2's probe came from the lab suite's build)
p = run(["build", "vdxr", "neural", "host", "shim", "probe", "mirrordesktop", "gui", "package", "--release"]); need(p, "release build")
stash(f"public_{stamp}")
p = run(["build", "package", "--release"], {"AIRFRAMEXR_PERSONAL": "1"}); need(p, "personal package")
stash(f"personal_{stamp}")
dest = lib.ROOT / "build" / "bundle"
dest.mkdir(parents=True, exist_ok=True)
for kind, suffix in (("public", "streamer"), ("personal", "streamer-personal")):
    name = f"{stamp}-{suffix}"
    zipname = f"AirFrameXR-{VERSION}-{suffix}{'-' + TAG if TAG else ''}.zip"
    out = ps_text(open(lib.ROOT / "tools/remote/stage24_bundle.ps1").read(), "stage24_bundle.ps1", f"{kind}_{stamp}", name, zipname)
    print(out.strip()[-400:])
    if "RESULT: OK" not in out:
        sys.exit(f"{suffix} zip failed")
    lib.b_get(f"out/bundle/{name}/{zipname}", dest / zipname)
    print("fetched", dest / zipname, round((dest / zipname).stat().st_size / 1048576, 1), "MB")
# the lab runs on the debug (telemetry) flavour: leave the builder in it (the packages above are stashed, a later package build starts from the build it finds)
p = run(["build", "host", "shim"])
if "build host: ok" not in p.stdout or "build shim: ok" not in p.stdout:
    print("WARNING: the debug rebuild for the lab failed (the zips above are fine):\n" + p.stdout[-800:])
