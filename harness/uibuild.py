"""Builds tools/gui (uitest.exe) on the builder and stages the fixtures next to it: shared by ui_matrix.py, streamer_events.py and export_logs.py.
build(rid) returns the compiler's error lines (empty = built); the exe is _tmp\\uitest\\run\\uitest.exe, run with cwd of the builder's clone."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib

ROOT = lib.ROOT
SOURCES = "Common.cs PipelineModel.cs Advanced.cs Configure.cs SettingsPanel.cs Reference.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs OpenComposite.cs StatsCharts.cs FindHeadset.cs AudioRoute.cs AirFrameXR.cs Launcher.cs Performance.cs FovFit.cs Calibrate.cs UserFovProfiles.cs FovCard.cs FovManager.cs FovPanel.cs VrGuard.cs UiTest.cs BlackBoxBrand.cs BlackBoxChart.cs BenchRecorder.cs PerfAnalyze.cs PerfCore.cs PerfReport.cs PerfResources.cs"


def build(rid):
    for d in ("_tmp\\uitest\\src\\res", f"runs\\{rid}", "_tmp\\uitest\\run"):
        lib.b_run(f"if not exist {d} mkdir {d}")
    for f in sorted((ROOT / "tools/gui").glob("*.cs")) + sorted((ROOT / "tools/bench").glob("Perf[CR]*.cs")) + [ROOT / "tools/gui/app.manifest"]:   # the Bench recorder and analyzer compile with perfcore's two sources
        lib.b_put(f, f"_tmp/uitest/src/{f.name}")
    for f in ("airframexr.ico", "logo_640.png", "chroma_passthrough.png", "blackbox_128.png"):
        lib.b_put(ROOT / "tools/gui/res" / f, f"_tmp/uitest/src/res/{f}")
    lib.b_put(ROOT / "harness/fixtures/ui_matrix/config", "_tmp/uitest/run/")
    lib.b_put(ROOT / "harness/fixtures/ui_matrix/logs", "_tmp/uitest/run/")   # a debug session of a noisy laptop: the results page then shows a full list of suggestions
    lib.b_put(ROOT / "tools/gui/app.exe.config", "_tmp/uitest/run/uitest.exe.config")   # native per-monitor DPI mode, like the shipped exes
    rc, home = lib.b_run("echo %USERPROFILE%")
    base = f"{home.strip().splitlines()[-1].strip()}\\{lib.ROOTNAME}"
    src = f"{base}\\_tmp\\uitest\\src"
    files = " ".join(f'"{src}\\{n}"' for n in SOURCES.split())
    fw = "C:\\Windows\\Microsoft.NET\\Framework64\\v4.0.30319"
    refs = " ".join(f"/r:{fw}\\{r}.dll" for r in ("System", "System.Core", "System.Drawing", "System.Windows.Forms", "System.Web.Extensions", "System.IO.Compression", "System.IO.Compression.FileSystem"))
    csc = lib.vs_install() + "\\MSBuild\\Current\\Bin\\Roslyn\\csc.exe"
    bat = ("@echo off\r\n"
           f"\"{csc}\" /nologo /noconfig /target:winexe /platform:x64 /langversion:latest /nowarn:1701,1702 /main:AirFrameXR.UiTest {refs} "
           f"\"/win32manifest:{src}\\app.manifest\" \"/resource:{src}\\res\\logo_640.png,logo_640.png\" \"/resource:{src}\\res\\chroma_passthrough.png,chroma_passthrough.png\" \"/resource:{src}\\res\\blackbox_128.png,blackbox_128.png\" "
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
