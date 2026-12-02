#!/usr/bin/env python3
"""The windows and the host read config\\airframexr.json with the same key names and the same defaults (tools/gui/UiTest.cs SettingsParitySelfTest,
uitest.exe --settings-parity-selftest <fixture>), on this PC (WSL interop, no builder). Builds the GUIs first (tools/wsl/check_gui.sh).

    python3 harness/settings_parity_check.py [fixture.json]        default: harness/fixtures/settings_parity.json

The fixture is the host's side: {"settings": an airframexr.json in which every key the host reads has a valid value that is not its default,
"host_defaults": {"<dotted.key>": the host's default, null = absent}, "notes": {"<dotted.key>": why the windows' default differs on purpose}}.
For every key AppSettings has a typed property for (the table ParityKeys in UiTest.cs): the windows over the fixture's settings must read the fixture's value
(a key name that differs reads the default instead), and over an empty file the host's default, unless a note says why not (printed as INFO). Keys without a
window property are listed, not failed. Exit 0 when no CHECK failed, 2 when it could not run (no fixture).
"""
import shutil, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck
from density_check import build_gui
from settings_save_check import local_root, run_selftest, winpath

ROOT = Path(__file__).resolve().parent.parent


def main():
    fixture = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "harness/fixtures/settings_parity.json"
    if not fixture.exists():
        print(f"BLOCKED: no fixture ({fixture})"); return 2
    build_gui()
    root = local_root("airframexr_settings_parity_")
    shutil.copy(fixture, root / "settings_parity.json")
    lines = run_selftest(root, ["--settings-parity-selftest", winpath(root / "settings_parity.json")], "settings_parity.txt", timeout=120)
    if lines is None:
        print(f"BLOCKED: no output (uitest.exe --settings-parity-selftest wrote no settings_parity.txt in {root})"); return 2
    print("\n".join(lines).rstrip())
    fails = uicheck.fails(lines)
    ok = fails == 0 and any(l.startswith("CHECK PASS") for l in lines)
    print("settings_parity_check:", "PASS" if ok else f"FAIL ({fails}) ({root})")
    if ok:
        shutil.rmtree(root, ignore_errors=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
