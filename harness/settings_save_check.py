#!/usr/bin/env python3
"""A save never destroys what it does not own (tools/gui/UiTest.cs SettingsSaveSelfTest, uitest.exe --settings-save-selftest), on this PC (WSL interop, no builder).
Builds the GUIs first (tools/wsl/check_gui.sh).

    python3 harness/settings_save_check.py        prints the self-test's CHECK lines; exit 0 when none failed

What it checks: a settings file that cannot be read (config\\airframexr.json, session.base.json, user_fov_profiles.json broken by hand) is copied aside as
<name>.bad-<date>-<time> with its original bytes before the first save over it, said once, at most five copies kept, and no file is not an error; two windows that
each change a key of airframexr.json both keep theirs (AppSettings.Change); an encode profile the forms do not offer (the lab's qp-map) survives a save and
is compiled as the whole frame with the mask.

The self-test writes broken files into the config\\ next to uitest.exe, so it runs in a folder made here under the Windows temp directory (it refuses a config\\
that already holds settings). local_root / run_selftest are shared with host_errors_check.py and settings_parity_check.py.
"""
import shutil, subprocess, sys, tempfile
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck
from density_check import windows_temp, build_gui


def local_root(prefix, as_host=False):
    """A package folder under the Windows temp directory: bin\\uitest.exe (the one check_gui.sh just built), an empty config\\ and profiles\\.
    as_host: uitest.exe also stands in as bin\\alvr_host.exe (host_errors_check.py)."""
    root = Path(tempfile.mkdtemp(prefix=prefix, dir=windows_temp()))
    (root / "bin").mkdir(); (root / "config").mkdir(); (root / "profiles").mkdir()
    exe = windows_temp() / "airframexr_gui" / "uitest.exe"
    shutil.copy(exe, root / "bin" / "uitest.exe")
    if as_host:
        shutil.copy(exe, root / "bin" / "alvr_host.exe")
    return root


def winpath(p):
    return subprocess.run(["wslpath", "-w", str(p)], capture_output=True, text=True).stdout.strip()


def run_selftest(root, args, out_name, timeout=300):
    """Runs bin\\uitest.exe <args> --out <root> in `root` and returns the lines of the text file it wrote there; None when it wrote none."""
    try:
        subprocess.run([str(root / "bin" / "uitest.exe")] + args + ["--out", winpath(root)], cwd=str(root / "bin"), capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        print(f"uitest.exe {' '.join(args)} did not end in {timeout} s")
    out = root / out_name
    return out.read_text(errors="replace").splitlines() if out.exists() else None


def main():
    build_gui()
    root = local_root("airframexr_settings_save_")
    lines = run_selftest(root, ["--settings-save-selftest"], "settings_save.txt")
    if lines is None:
        print(f"BLOCKED: no output (uitest.exe --settings-save-selftest wrote no settings_save.txt in {root})"); return 2
    print("\n".join(lines).rstrip())
    fails = uicheck.fails(lines)
    ok = fails == 0 and bool(lines)
    print("settings_save_check:", "PASS" if ok else f"FAIL ({fails}) ({root})")
    if ok:
        shutil.rmtree(root, ignore_errors=True)   # a failed run's folder stays, to look at
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
