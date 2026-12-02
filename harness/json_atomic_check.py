#!/usr/bin/env python3
"""A writer saves a 20 KB JSON through the GUI's Json.Save as fast as it can while a reader opens it with share read/write/delete (as the Rust host does) and checks it: how often
the file is missing or partial with the old way (File.Replace) and with the atomic rename (MoveFileEx). Builds uitest.exe on the builder and runs --json-race-selftest.

    python3 harness/json_atomic_check.py [seconds per strategy, default 6]
"""
import sys, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import uicheck


def main(argv):
    secs = int(argv[0]) if argv else 6
    rid = uicheck.build(f"race_{time.strftime('%H%M%S')}")
    res = {}
    for line in uicheck.run(rid, f"--json-race-selftest {secs} --out runs\\{rid}", "json_race.txt") or []:
        f = line.split("|"); res[f[0]] = {k: int(v) for k, v in (x.split("=") for x in f[1:])}
        print(" ", line)
    new = res.get("MoveFileEx", {})
    ok = bool(new) and new["file_missing"] == 0 and new["partial"] == 0 and new["reads"] >= 200
    print("CHECK", "PASS" if ok else "FAIL", "atomic save: the reader never sees a missing or partial file with the rename;", f"File.Replace missed {res.get('File.Replace', {}).get('file_missing', '?')} reads")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
