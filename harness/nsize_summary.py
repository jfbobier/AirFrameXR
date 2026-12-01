#!/usr/bin/env python3
"""Summary of the e2e_nsize* runs (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8): one row per result folder (network size and GPU ms per run, game and stream fps,
encode p50 / p95, GPU busy).    python3 harness/nsize_summary.py [results dir]"""
import json, glob, os, sys, csv, statistics as st
root = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), 'results')
rows = []
for d in sorted(glob.glob(os.path.join(root, '*_e2e_nsize*'))):
    try:
        a = json.load(open(f'{d}/analysis.json')); h = json.load(open(f'{d}/host_report.json')); r = json.load(open(f'{d}/result.json'))
    except Exception as e:
        print(f'skip {d}: {e}'); continue
    fg = a.get('fg') or {}; nr = fg.get('neural') or {}; enc = (h.get('encoder') or {}).get('encode_ms') or {}
    busy = []
    try:
        for row in csv.reader(open(f'{d}/gpu.csv')):
            if len(row) > 5 and row[5].strip().endswith('%') and row[0][:4].isdigit():
                v = float(row[5].strip().rstrip('%').strip())
                if v > 0: busy.append(v)
    except Exception:
        pass
    app, strm = fg.get('app_fps_p50') or 0, fg.get('stream_fps_p50') or 0
    rig = str(a.get('rig') or '').replace('NVIDIA GeForce ', '').replace(' Laptop GPU', ' L')
    rows.append((os.path.basename(d).split('_e2e_nsize')[1].lstrip('_'), rig[:12], nr.get('size'), nr.get('gpu_ms_avg'), nr.get('runs'), nr.get('failures'),
                 app, strm, fg.get('stream_fps_min'), round(strm / (2 * app), 3) if app else None, round(enc.get('p50', 0), 2), round(enc.get('p95', 0), 2),
                 round(st.median(busy), 0) if busy else None, r.get('status')))
print(f"{'case':16} {'gpu':12} {'net/eye':>10} {'nn ms':>6} {'runs':>5} {'fail':>4} {'app':>5} {'strm':>5} {'min':>5} {'ratio':>5} {'enc50':>6} {'enc95':>6} {'gpu%':>4} status")
for c in rows:
    print(f"{c[0]:16} {c[1]:12} {str(c[2]):>10} {c[3] or 0:6.2f} {c[4] or 0:5} {c[5] or 0:4} {c[6]:5.1f} {c[7]:5.1f} {c[8] or 0:5.1f} {c[9] or 0:5.3f} {c[10]:6.2f} {c[11]:6.2f} {c[12] or 0:4.0f} {c[13]}")
