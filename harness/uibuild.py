"""Builds tools/gui (uitest.exe) on the builder and stages the fixtures next to it: shared by ui_matrix.py, streamer_events.py and export_logs.py.
build(rid) returns the compiler's error lines (empty = built); the exe is _tmp\\uitest\\run\\uitest.exe, run with cwd of the builder's clone."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib

ROOT = lib.ROOT
SOURCES = "Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs FovFit.cs UserFovProfiles.cs FovCard.cs FovPanel.cs AirFrameXR.cs FindHeadset.cs AudioRoute.cs VrGuard.cs Thresholds.cs Advanced.cs Configure.cs SettingsPanel.cs SettingsValues.cs WizardModel.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs StatsCharts.cs GameStats.cs Calibrate.cs OpenComposite.cs MainForm.cs Lang.cs L.cs UiTest.cs"


def build(rid):
    for d in ("_tmp\\uitest\\src\\res", f"runs\\{rid}", "_tmp\\uitest\\run"):
        lib.b_run(f"if not exist {d} mkdir {d}")
    for f in sorted((ROOT / "tools/gui").glob("*.cs")) + [ROOT / "tools/gui/app.manifest"]:
        lib.b_put(f, f"_tmp/uitest/src/{f.name}")
    for f in ("airframexr.ico", "logo_640.png"):
        lib.b_put(ROOT / "tools/gui/res" / f, f"_tmp/uitest/src/res/{f}")
    lib.b_put(ROOT / "harness/fixtures/ui_matrix/config", "_tmp/uitest/run/")
    lib.b_put(ROOT / "harness/fixtures/ui_matrix/logs", "_tmp/uitest/run/")
    lib.b_put(ROOT / "profiles", "_tmp/uitest/")   # the shipped profiles beside the run folder, not in it: only `uitest --profiles` reads them (the README pictures)   # a debug session of a noisy laptop: the results page then shows a full list of suggestions
    lib.b_put(ROOT / "tools/gui/app.exe.config", "_tmp/uitest/run/uitest.exe.config")   # native per-monitor DPI mode, like the shipped exes
    rc, here = lib.b_run("cd")   # the builder's working folder: %USERPROFILE%\<root> over ssh, $AIRFRAMEXR_LOCAL_BASE\<root> with AIRFRAMEXR_BUILDER=local
    base = here.strip().splitlines()[-1].strip()
    src = f"{base}\\_tmp\\uitest\\src"
    files = " ".join(f'"{src}\\{n}"' for n in SOURCES.split())
    fw = "C:\\Windows\\Microsoft.NET\\Framework64\\v4.0.30319"
    refs = " ".join(f"/r:{fw}\\{r}.dll" for r in ("System", "System.Core", "System.Drawing", "System.Windows.Forms", "System.Web.Extensions", "System.IO.Compression", "System.IO.Compression.FileSystem"))
    csc = lib.vs_install() + "\\MSBuild\\Current\\Bin\\Roslyn\\csc.exe"
    bat = ("@echo off\r\n"
           f"\"{csc}\" /nologo /noconfig /target:winexe /platform:x64 /langversion:latest /nowarn:1701,1702 /main:AirFrameXR.UiTest {refs} "
           f"\"/win32manifest:{src}\\app.manifest\" \"/resource:{src}\\res\\logo_640.png,logo_640.png\" "
           f"\"/out:{base}\\_tmp\\uitest\\run\\uitest.exe\" {files} > \"{base}\\_tmp\\uitest\\build_out.txt\" 2>&1\r\n"
           "if errorlevel 1 (echo UITEST_BUILD_FAILED) else (echo UITEST_BUILD_OK)\r\n")
    lib.CACHE.mkdir(parents=True, exist_ok=True)
    (lib.CACHE / "uitest_build.bat").write_text(bat)
    lib.b_put(lib.CACHE / "uitest_build.bat", "_tmp/uitest/build.bat")
    rc, out = lib.b_run("cmd /c _tmp\\uitest\\build.bat", timeout=300)
    if "UITEST_BUILD_OK" in out:
        return []
    # the compiler's output is in a file: on a non-English Windows it carries NUL bytes that the ssh wrapper's filter swallows ("binary file matches"), and a
    # failed build then looked like a clean one while the previous uitest.exe ran (2026-12-01)
    local = lib.CACHE / "uitest_build_out.txt"
    lib.b_get("_tmp/uitest/build_out.txt", local)
    raw = local.read_bytes().replace(b"\x00", b"") if local.exists() else b""
    text = raw.decode("utf-8", errors="replace")
    errs = [l for l in text.splitlines() if "error" in l.lower()]
    return errs or ["uitest.exe did not build (no success marker; compiler output: " + (text.strip()[:300] or "none") + ")"]
