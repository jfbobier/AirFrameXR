#!/usr/bin/env python3
"""The per-game log export takes that game's run logs and no other's, on this PC (WSL interop, no builder). Builds the GUIs first (tools/wsl/check_gui.sh).

    python3 harness/export_select_check.py        CHECK lines; exit 0 when none failed

A fixture package with run logs for Foo.exe and FooBar.exe (logs\\games\\<exe>\\, the host's folders) and a UI log (logs\\ui\\); `uitest.exe --export-selftest
<zip> --game Foo` (LogExport.Write) must put Foo.exe's run log in the zip, not FooBar.exe's (until 2.0.1 the folder was matched by prefix: logging review,
2026-12-10), and the newest UI logs. harness/export_logs.py checks the rest of the export on the builder.
"""
import shutil, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from density_check import build_gui
from settings_save_check import local_root, run_selftest, winpath


def main():
    build_gui()
    root = local_root("airframexr_export_select_")
    for exe, name in (("Foo.exe", "20261210-000000.log"), ("FooBar.exe", "20261210-000001.log")):
        d = root / "logs" / "games" / exe
        d.mkdir(parents=True)
        (d / name).write_text(f"2026-12-10 00:00:00.000 [log] INFO  {exe}: run log started\n")
    (root / "logs" / "ui").mkdir(parents=True)
    (root / "logs" / "ui" / "20261210-000000-streamer.log").write_text("2026-12-10 00:00:00.000 [ui] INFO  window\n")
    (root / "config" / "games").mkdir(parents=True)
    (root / "config" / "games" / "Foo.json").write_text("{}")
    names = run_selftest(root, ["--export-selftest", winpath(root / "export.zip"), "--game", "Foo"], "export.txt")
    if names is None:
        print(f"BLOCKED: uitest.exe --export-selftest wrote no export.txt in {root}"); return 2
    fails = 0
    def check(name, ok, got):
        nonlocal fails
        fails += not ok
        print(f"CHECK {'PASS' if ok else 'FAIL'} {name}: {got}")
    games = [n for n in names if n.startswith("games/")]
    check("Foo.exe's run log in the zip", "games/Foo.exe/20261210-000000.log" in names, games)
    check("no FooBar.exe log (a prefix of the name is another game)", not any(n.startswith("games/FooBar.exe/") for n in names), games)
    check("the windows' UI log in the zip", "ui/20261210-000000-streamer.log" in names, [n for n in names if n.startswith("ui/")])
    check("game record and no window left open", "game/Foo.json" in names and "open_forms=0" in names, [n for n in names if n.startswith("game/") or n.startswith("open_forms")])
    print("export_select_check:", "PASS" if fails == 0 else f"FAIL ({fails}) ({root})")
    if fails == 0:
        shutil.rmtree(root, ignore_errors=True)   # a failed run's folder stays, to look at
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
