"""Offline observer for a single AirFrameXR telemetry directory.

Use exact integer stamps only. A missing client report is not evidence of a
dropped picture. ALVR reports are not a record of physical display scanout.
"""
import argparse
import csv
import json
import math
from collections import Counter, defaultdict
from pathlib import Path


def read_rows(path, required):
    with path.open(encoding="utf-8-sig", newline="") as f:
        reader = csv.DictReader(f)
        if not required.issubset(reader.fieldnames or ()):
            raise ValueError(f"{path.name} needs {sorted(required)}")
        yield from reader


def indexed(rows, output=False):
    result = defaultdict(list)
    invalid = 0
    for row in rows:
        try:
            # An empty field in a truncated new row must not fall back to the plan.
            key = int(row.get("output_ts_ns", row["ts_ns"]) if output else row["ts_ns"])
            if key <= 0 or None in row or None in row.values():
                raise ValueError
        except (TypeError, ValueError):
            invalid += 1
            continue
        result[key].append(row)
    return result, invalid


def number(row, name):
    try:
        v = float(row[name])
    except (KeyError, ValueError, TypeError):
        return None
    return v if math.isfinite(v) and v >= 0 else None


def elapsed(start, end):
    if start is None or end is None or end < start:
        return None
    return round((end - start) * 1000, 4)


def stats(samples):
    values = sorted(x for x in samples if x is not None)
    if not values:
        return {"n": 0}
    return {"n": len(values), **{
        f"p{p}": values[math.ceil(p / 100 * len(values)) - 1] for p in (50, 95, 99)
    }}


def observe(directory):
    host, bad_h = indexed(read_rows(directory / "host_frames.csv", {"ts_ns", "t_send"}), True)
    client, bad_c = indexed(read_rows(directory / "client_frames.csv", {"ts_ns", "t_recv"}))
    ambiguous = {k for k in host.keys() | client.keys() if len(host.get(k, ())) > 1
                 or len(client.get(k, ())) > 1}
    counts = {
        "invalid_host_rows": bad_h, "invalid_client_rows": bad_c,
        "ambiguous_stamps": len(ambiguous), "matched": 0,
    }
    for label, rows, other in (("host", host, client), ("client", client, host)):
        counts[f"{label}_rows"] = sum(map(len, rows.values())) + counts[f"invalid_{label}_rows"]
        counts[f"ambiguous_{label}_rows"] = sum(len(rows.get(k, ())) for k in ambiguous)
        counts[f"unmatched_{label}_rows"] = sum(k not in other and k not in ambiguous for k in rows)
    pairs = []
    for stamp, rows in host.items():
        if stamp not in client or stamp in ambiguous:
            continue
        h, c = rows[0], client[stamp][0]
        send = number(h, "t_send")
        pairs.append({
            "stamp_ns": stamp, "frame": h.get("frame"), "plan": h.get("kind", ""),
            "picture_kind": h.get("picture_kind") or "Unrecorded",
            "boundary_to_send_ms": elapsed(number(h, "t_boundary"), send),
            "encode_ms": number(h, "encode_ms"),
            # Both times are host QPC. Includes return path and headset work.
            "send_to_report_ms": elapsed(send, number(c, "t_recv")),
            **{name: number(c, name) for name in (
                "decode_ms", "decoder_queue_ms", "client_comp_ms", "vsync_queue_ms",
                "frame_interval_ms", "total_ms",
            )},
        })
    counts["matched"] = len(pairs)
    stages = {key: stats(p[key] for p in pairs)
              for key in (pairs[0] if pairs else ()) if key.endswith("_ms")}
    fates = directory / "host_pipeline_fates.csv"
    events = Counter(row["kind"] for row in read_rows(fates, {"kind"})) if fates.exists() else None
    return {
        "coverage": counts, "matched_host_kinds": Counter(p["picture_kind"] for p in pairs),
        "stage_ms": stages, "host_fate_events": events,
    }, pairs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--pairs", type=Path, help="create a CSV of unambiguous matches")
    args = parser.parse_args()
    report, pairs = observe(args.directory)
    print(json.dumps(report, indent=2, sort_keys=True))
    if args.pairs and pairs:
        with args.pairs.open("x", newline="", encoding="utf-8") as f:
            writer = csv.DictWriter(f, fieldnames=list(pairs[0]))
            writer.writeheader()
            writer.writerows(pairs)


if __name__ == "__main__":
    main()
