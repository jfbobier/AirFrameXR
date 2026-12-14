#!/usr/bin/env python3
"""Experiment 5 step 0 (docs/FOLLOW_THE_FRAME_LAB.md): the host's CPU (cores) over the steady part of runs made with sample_cpu, against the
bitrate; the slope per Mbps and the packets' share. python3 harness/cpu_slope.py <result dir> ..."""
import csv, json, sys, statistics as st
rows = []
for d in sys.argv[1:]:
    try:
        r = []
        for line in open(d + "/cpu.csv").read().splitlines()[1:]:
            f = line.split(",")
            if len(f) == 7:   # a French-locale run: decimal commas (t_int,t_frac,name,cpu_int,cpu_frac,threads,handles)
                f = [f[0] + "." + f[1], f[2], f[3] + "." + f[4], f[5], f[6]]
            if len(f) == 5 and f[1] == "alvr_host":
                r.append(dict(zip(("t", "name", "cpu_s", "threads", "handles"), f)))
        a = json.load(open(d + "/analysis.json"))
    except Exception as e:
        print(d[-40:], "no data", e); continue
    t = [float(x["t"]) for x in r]; c = [float(x["cpu_s"]) for x in r]
    i, j = len(t) // 4, int(len(t) * 0.9)
    cores = (c[j] - c[i]) / (t[j] - t[i])
    mbps = (a.get("host", {}).get("encoder", {}) or {}).get("mbps") or (a.get("client", {}) or {}).get("mbps_measured") or (a.get("client", {}) or {}).get("mbps")
    thr = r[j]["threads"]
    rows.append((d.split("/")[-1], mbps, cores))
    print(f"{d.split('/')[-1][:48]:48} produced {mbps} Mbps  host CPU {cores:.3f} cores  threads {thr}")
