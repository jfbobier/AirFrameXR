#!/usr/bin/env python3
"""A headset session's logs, read per live-test scenario (docs/REFACTOR_TESTING_PLAN.md, closed 2026-12-04; the scenarios were tools/live_test, in the zip's extras\\).

    python3 harness/live_test_report.py <folder>        the install folder's copy: logs\\ (AirFrameXR*.log, games\\<exe>\\*.log) and, when there, config\\games\\*.json
                                                        (a folder that holds AirFrameXR.log and games\\ directly works too)

Every start of the host is one block: its scenario (AIRFRAMEXR_LIVE_TEST in the "effective configuration" line; without one, "no scenario"), the switches
in force, then each game run that started while that host ran, from the run's own log (the 10-second lines: encoder, frame generation perf, paths, camera
turn; the client's gaps and ticks; memory) and from the game's record (config\\games\\<exe>.json: fps, the headset's repeated periods, latency and its parts).
Then one table, a row per run, and the warnings and errors per start. Nothing is judged here: it puts the numbers side by side."""
import json, re, statistics, sys
from datetime import datetime
from pathlib import Path

LINE = re.compile(r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)\.\d+ \[([^\]]+)\] (\w+)\s+(.*)$")
T = lambda s: datetime.strptime(s, "%Y-%m-%d %H:%M:%S")
med = lambda v: statistics.median(v) if v else None
fmt = lambda v, f="{:.1f}": "-" if v is None else f.format(v)


def read_lines(p):
    for l in p.read_text(errors="replace").splitlines():
        m = LINE.match(l)
        if m:
            yield T(m.group(1)), m.group(2), m.group(3), m.group(4)


def run_log(p):
    """The numbers of one run's log."""
    enc50, enc95, mbps, app, stream, late, rel, gaps, ticks, priv, vram = [], [], [], [], [], 0, 0, [], [], [], []
    paths = turn = None
    for _t, _c, _lv, msg in read_lines(p):
        if m := re.match(r"encoder: ([\d.]+) Mbps .*?, ([\d.]+) fps, encode p50 ([\d.]+) ms p95 ([\d.]+) ms", msg):
            if float(m.group(1)) > 5:   # the first windows of a run and a paused game encode almost nothing
                mbps.append(float(m.group(1))); enc50.append(float(m.group(3))); enc95.append(float(m.group(4)))
        elif m := re.match(r"frame generation perf: app ([\d.]+) fps \(envelope [\d.]+ ms, (\d+)/(\d+) releases late\), stream ([\d.]+) fps", msg):
            app.append(float(m.group(1))); stream.append(float(m.group(4))); late += int(m.group(2)); rel += int(m.group(3))
        elif msg.startswith("frame generation paths: "):
            paths = msg[len("frame generation paths: "):]
        elif m := re.search(r"frame generation camera turn: .*totals: (.*)$", msg):
            turn = m.group(1)
        elif m := re.search(r"client frame gaps .*periods skipped ([\d.]+) %", msg):
            gaps.append(float(m.group(1)))
        elif m := re.search(r"headset ticks \(\w+\): .*?([\d.]+) % without a new frame", msg):
            ticks.append(float(m.group(1)))
        elif m := re.match(r"memory: host (\d+) MB private.*host process (\d+) MB of", msg):
            priv.append(int(m.group(1))); vram.append(int(m.group(2)))
    return {"encode_p50": med(enc50), "encode_p95": med(enc95), "mbps": med(mbps), "app_fps": med(app), "stream_fps": med(stream),
            "late_pct": 100.0 * late / rel if rel else None, "gaps_pct": med(gaps), "ticks_pct": med(ticks),
            "private_mb": (priv[0], priv[-1]) if priv else None, "vram_mb": vram[-1] if vram else None, "paths": paths, "turn": turn}


def main(argv):
    if len(argv) != 2:
        print(__doc__)
        return 3
    root = Path(argv[1])
    logs = root / "logs" if (root / "logs").is_dir() else root
    mains = sorted(logs.glob("AirFrameXR*.log"))
    if not mains:
        print(f"no AirFrameXR*.log in {logs}")
        return 2
    # the host's starts, in time order
    starts = []
    for t, comp, lv, msg in sorted((x for p in mains for x in read_lines(p)), key=lambda x: x[0]):
        if comp == "host" and " host start" in msg:
            starts.append({"t": t, "head": msg, "scenario": "no scenario", "env": "", "changed": "", "games": [], "warn": {}, "err": {}, "recorded": []})
        if not starts:
            continue
        s = starts[-1]
        if m := re.match(r"effective configuration: (.*); environment: (.*)$", msg):
            s["changed"], s["env"] = m.group(1), m.group(2)
            if lt := re.search(r"AIRFRAMEXR_LIVE_TEST=([^,\s]+)", m.group(2)):
                s["scenario"] = lt.group(1)
        elif msg.startswith("game run recorded: "):
            s["recorded"].append(msg[len("game run recorded: "):])
        if lv in ("WARN", "ERROR"):
            key = re.sub(r"[\d.]+", "N", msg)[:110]
            d = s["warn" if lv == "WARN" else "err"]
            d[key] = d.get(key, 0) + 1
    # the game records (latency and its parts are only there), by the run log they name or by their start time
    recs = {}
    for p in sorted((root / "config" / "games").glob("*.json")) if (root / "config" / "games").is_dir() else []:
        try:
            for ses in json.loads(p.read_text(errors="replace")).get("sessions", []):
                if ses.get("log"):
                    recs[Path(str(ses["log"]).replace("\\", "/")).name + "|" + p.stem.lower()] = ses
        except Exception as e:
            print(f"(unreadable record {p.name}: {e})")
    rows = []
    for p in sorted(logs.glob("games/*/*.log"), key=lambda p: p.stem):   # by start time, whatever the game
        try:
            t = datetime.strptime(p.stem, "%Y%m%d-%H%M%S")
        except ValueError:
            continue
        s = next((x for x in reversed(starts) if x["t"] <= t), None)
        if s is None:
            continue
        exe = p.parent.name
        r = run_log(p)
        r.update(exe=exe, t=t, rec=recs.get(p.name + "|" + Path(exe).stem.lower()))
        s["games"].append(r)
        rows.append((s, r))
    for s in starts:
        print(f"\n== {s['t']}  scenario {s['scenario']}")
        print(f"   {s['head']}")
        if s["env"]:
            print(f"   switches: {s['env']}")
            print(f"   settings not at their default: {s['changed'][:400]}")
        for r in s["games"]:
            rec = r["rec"] or {}
            net = rec.get("net") or {}
            print(f"   {r['exe']} at {r['t']:%H:%M:%S}" + (f", generation {rec.get('level')}, {rec.get('seconds', 0):.0f} s: rendered {fmt(rec.get('rendered_fps'))} fps (slowest tenth {fmt(rec.get('rendered_fps_low'))}), "
                  f"streamed {fmt(rec.get('streamed_fps'))}, headset repeated {fmt(100 * rec['headset_repeated_typ'] if rec.get('headset_repeated_typ') is not None else None)} % typical" if rec else " (no record: config\\games not in the folder, or a run under 20 s)"))
            if net:
                print(f"      headset: displayed {fmt(net.get('displayed_fps'))} fps, latency {fmt(net.get('latency_ms'))} ms (p95 {fmt(net.get('latency_p95_ms'))}): encode {fmt(net.get('encode_ms'))}, network {fmt(net.get('network_ms'))}, "
                      f"decode {fmt(net.get('decode_ms'))}; {fmt(net.get('throughput_mbps'), '{:.0f}')} Mbps, packets lost {net.get('packets_lost', '-')}")
            print(f"      encoder: p50 {fmt(r['encode_p50'], '{:.2f}')} ms, p95 {fmt(r['encode_p95'], '{:.2f}')} ms, {fmt(r['mbps'], '{:.0f}')} Mbps (medians of the 2 s lines)")
            if r["app_fps"] is not None:
                print(f"      generation: game {fmt(r['app_fps'])} fps, stream {fmt(r['stream_fps'])} fps, releases late {fmt(r['late_pct'])} %")
            if r["paths"]:
                print(f"      paths: {r['paths']}")
            if r["turn"]:
                print(f"      camera turn totals: {r['turn']}")
            print(f"      headset: periods skipped {fmt(r['gaps_pct'])} % (client frame gaps), ticks without a new frame {fmt(r['ticks_pct'])} %"
                  + (f"; host memory {r['private_mb'][0]} -> {r['private_mb'][1]} MB private, {r['vram_mb']} MB VRAM" if r["private_mb"] else ""))
        for l in s["recorded"]:
            print(f"   recorded: {l}")
        for name, d in (("warnings", s["warn"]), ("ERRORS", s["err"])):
            if d:
                print(f"   {name}: " + "; ".join(f"{n} x {k}" for k, n in sorted(d.items(), key=lambda kv: -kv[1])[:6]))
    if rows:
        print("\n== one row per run")
        cols = ["scenario", "game", "start", "gen fps", "stream", "late %", "enc p50", "enc p95", "skipped %", "no-new %", "latency", "network", "decode", "displayed"]
        print("  ".join(c.ljust(20) if i < 2 else c.rjust(9) for i, c in enumerate(cols)))
        for s, r in rows:
            net = (r["rec"] or {}).get("net") or {}
            vals = [s["scenario"][:20].ljust(20), r["exe"][:20].ljust(20), f"{r['t']:%H:%M:%S}".rjust(9)] + [fmt(v, f).rjust(9) for v, f in (
                (r["app_fps"], "{:.1f}"), (r["stream_fps"], "{:.1f}"), (r["late_pct"], "{:.1f}"), (r["encode_p50"], "{:.2f}"), (r["encode_p95"], "{:.2f}"), (r["gaps_pct"], "{:.1f}"),
                (r["ticks_pct"], "{:.1f}"), (net.get("latency_ms"), "{:.1f}"), (net.get("network_ms"), "{:.1f}"), (net.get("decode_ms"), "{:.1f}"), (net.get("displayed_fps"), "{:.1f}"))]
            print("  ".join(vals))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
