#!/usr/bin/env python3
"""Reproduce the offline FG mode comparisons. Use a fresh local output directory."""
import argparse
import csv
import os
import shutil
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "tools/governor"
SCRIPTS = ROOT / "harness"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--full", action="store_true", help="add stress and random workloads")
    parser.add_argument("--profiles", type=Path, help="timing profiles from minilab_profile.py")
    parser.add_argument("--field", type=Path, help="local historical 100 Hz shim/host/client archive")
    parser.add_argument("--owner", type=Path, help="December 18 owner probe results directory")
    parser.add_argument("--workers", type=int, default=6)
    a = parser.parse_args()
    if a.workers < 1:
        parser.error("workers must be positive")
    out = a.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    raw = out / "runs"
    raw.mkdir()
    target = out / "target"
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")
    subprocess.run(["cargo", "build", "--release", "--offline", "--bin", "modes",
                    "--target-dir", target], cwd=LAB, check=True)

    def run(name, suite, seeds, size, *args, panel="all"):
        path = raw / (name + ".csv")
        cmd = [binary, "--suite", suite, "--panel", panel, "--seeds", str(seeds),
               "--workers", str(a.workers), *args]
        with path.open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)
        with path.open(newline="") as f:
            count = sum(1 for _ in csv.DictReader(f))
        expected = size * seeds * (9 if panel == "all" else 6)
        if count != expected:
            raise ValueError(f"{name} produced {count} rows, expected {expected}")

    def extract(source, kind):
        dest = out / kind
        subprocess.run([sys.executable, SCRIPTS / "governor_traces.py", dest,
                        "--" + kind, source], check=True)
        return dest

    run("built", "built", 16, 10)
    if a.full:
        run("stress", "stress", 12, 24)
        run("random", "random", 8, 120, "--count", "120", "--first", "51", "--offset",
            "30001", "--delay", "26", "--skew", "150")
    extra = []
    if a.owner:
        probe = extract(a.owner, "owner")
        run("probe", "probe", 16, len(list(probe.glob("*.service"))), "--dir", probe)
    if a.field:
        field = extract(a.field, "field")
        count = len(list(field.glob("*.profile")))
        for name, opts in {
            "trace": [], "raw": ["--scale", "1"], "slots2": ["--slots", "2"],
            "nowait": ["--poll", "0"], "longwait": ["--poll", "8"],
            "unique": ["--stamps", "unique"], "gap": ["--post-submit", "4"],
            "combined": ["--stamps", "unique", "--post-submit", "4"]
        }.items():
            run(name, "trace", 16, count, "--dir", field, *opts)
        run("matched", "matched", 12, count * 3, "--dir", field)
        run("matched_unique", "matched", 12, count * 3, "--dir", field, "--stamps", "unique")
        if any(field.glob("*.observed")):
            extra = ["--observed", field]
    if a.profiles:
        size = 8 * len(list(a.profiles.glob("*.profile")))
        run("link", "profiles", 6, size, "--dir", a.profiles)
        run("graph", "profiles", 6, size, "--dir", a.profiles, "--encode", "profile", panel="main")
        # Regression fixture from the original archive, only if present.
        reproduction = a.profiles / "field_023.profile"
        if reproduction.is_file():
            fixture = out / "regression"
            fixture.mkdir()
            shutil.copyfile(reproduction, fixture / reproduction.name)
            run("protected", "profiles", 6, 8, "--dir", fixture, "--target-overflow", "protect")
    subprocess.run([sys.executable, SCRIPTS / "governor_score.py", "--out", out / "tables",
                    *extra, *sorted(raw.glob("*.csv"))], check=True)
    print("Tables written in", out / "tables")


if __name__ == "__main__":
    main()
