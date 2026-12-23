#!/usr/bin/env python3
"""Create timing-only inputs for modes in a private scratch directory.
Use --field for historical headset CSVs, --owner for Dec 18 probe captures.
No game names, poses or source timestamps are written.
"""
import argparse
import csv
from pathlib import Path
from statistics import median


def read(path):
    with path.open(encoding="utf-8-sig", newline="") as f:
        return list(csv.DictReader(f))


def window(path, key, center):
    return [r for r in read(path) if r.get(key) and abs(float(r[key]) - center) < 30]


def write_game(dest, rows):
    # Submit to publish includes the residual GPU, compositor and publish overhead.
    prev = 0.0
    with dest.with_suffix(".game").open("w") as f:
        for row in rows:
            try:
                a, b, c = (float(row[k]) for k in ("t_release", "t_submit", "t_publish"))
            except (TypeError, ValueError):
                continue
            if 0 < a <= b <= c and c - a < 1.0:
                print(f"{1000*(b-a):.6f} {max(0.05,1000*(c-max(b,prev))):.6f}", file=f)
                prev = c


def field(src, out, nominal_grid=False):
    # These archived windows are 100 Hz. Require independent cadence information
    # before using this importer for other archives or a different display rate.
    for n, path in enumerate(sorted(src.rglob("shim_frames*.csv")), 1):
        rows = read(path)
        if not rows:
            continue
        center = float(rows[len(rows)//2]["t_release"])
        host = path.with_name("host_pipeline.csv")
        graph = path.with_name("client_graph.csv")
        if not host.exists() or not graph.exists():
            continue
        h = window(host, "t_send", center)
        g = window(graph, "t_recv", center)
        # These historical archives predate kind/t_pos. Negative slots include
        # synthesized and FG real passes. Only homogeneous windows are usable.
        if not h or not g or len({int(x["slot"]) < 0 for x in h}) != 1:
            continue
        game = window(path, "t_release", center)
        mode = "off"
        if int(h[0]["slot"]) < 0:
            ratio = len(h) / len({x["frame"] for x in h})
            if not 1.9 < ratio < 2.1:
                continue
            mode = "x2"
        dest = out / f"field{n:02}-{mode}"
        write_game(dest, game)
        with dest.with_suffix(".profile").open("w") as f:
            print("period_ms 10.0", file=f)
            print("encode", len(h), file=f)
            for x in h:
                print(float(x["encode_ms"]), file=f)
            print("transit", len(g), file=f)
            for x in g:
                print(float(x["network_ms"]) + float(x["decode_ms"]), file=f)
        # A separate reference for calibration. A new client submission can still
        # contain a repeat. The scorer compares raw picks and timestamp-filtered reports.
        client = path.with_name("client_frames.csv")
        if client.exists():
            frames = window(client, "t_recv", center)
            gaps = [float(r["frame_interval_ms"]) for r in frames
                    if 0 < float(r["frame_interval_ms"]) < 1000]
            waits = sorted(float(r["decoder_queue_ms"]) for r in frames)
            if gaps:
                ticks = sum(max(1, round(d / 10)) for d in gaps)
                host_stamps = {x["ts_ns"] for x in h}
                client_stamps = {x["ts_ns"] for x in frames}
                observed = dict(host_outputs=len(h), host_stamps=len(host_stamps),
                                client_rows=len(frames), client_stamps=len(client_stamps),
                                common_stamps=len(host_stamps & client_stamps),
                                no_pick_pct=100*(1-len(gaps)/ticks),
                                wait50=median(waits), wait90=waits[int(0.9*len(waits))])
                with dest.with_suffix(".observed").open("w", newline="") as f:
                    w = csv.DictWriter(f, fieldnames=observed.keys())
                    w.writeheader()
                    w.writerow(observed)
        samples = path.with_name("head_samples.csv")
        if samples.exists():
            ss = window(samples, "t", center)
            if len(ss) > 1:
                ts = [int(x["ts_ns"]) for x in ss]
                # This importer only handles the 100 Hz archives. The median gap
                # between tracking packets can drift from the display period.
                period = 10_000_000 if nominal_grid else median(b-a for a,b in zip(ts,ts[1:]))
                start = float(ss[0]["t"])
                with dest.with_suffix(".samples").open("w") as f:
                    for x, stamp in zip(ss, ts):
                        at = (float(x["t"])-start)*1000
                        print(f"{at:.6f} {round((stamp-ts[0])/period)}", file=f)
        print(dest.name, len(game), "releases,",len(h),"host outputs")


def owner(src, out):
    for path in sorted(src.glob("20261218T*Z_e2e_owner_fg_x*")):
        mode = "x3" if "_x3" in path.name else "x2"
        dest = out / ("probe"+path.name[9:15]+"-"+mode)
        write_game(dest, read(path/"shim_frames.csv"))
        with dest.with_suffix(".service").open("w") as f:
            for row in read(path/"host_pipeline.csv"):
                if row["kind"] not in ("R", "G"):
                    continue
                position = 0 if row["kind"] == "R" else round(float(row["t_pos"])*int(mode[-1]))
                print(position, float(row["encode_ms"]), file=f)
        print(dest.name, "per-position host service, synthetic link")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("--nominal-grid", action="store_true", help="map field timestamps to the known 100 Hz grid")
    inputs = p.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--owner", type=Path)
    inputs.add_argument("--field", type=Path)
    args = p.parse_args()
    args.out.mkdir(exist_ok=False, parents=True)
    if args.field:
        field(args.field, args.out, args.nominal_grid)
    else:
        owner(args.owner, args.out)
    if not any(args.out.glob("*.game")):
        p.error("no usable windows")
