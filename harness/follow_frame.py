#!/usr/bin/env python3
"""Following a frame through the PC, station by station, from one lab run's per-frame files (telemetry flavour: shim_frames.csv,
host_pipeline.csv, frames.csv). Without frame generation only: under generation the host's rows are outputs, not game frames (read
host_pipeline_fates.csv for those; docs/FOLLOW_THE_FRAME_LAB.md, experiment 3, step 0).

    python3 harness/follow_frame.py harness/results/<run> [<run> ...]

The first fifth of a run is left out (start-up). Times in ms. This is the script behind docs/PERFORMANCE_FINDINGS.md, "Following a frame through 1.6".
"""
import csv,sys,os,statistics as st
def q(v,p): v=sorted(v); return v[int(p*(len(v)-1))] if v else float('nan')
def show(name,v,unit=1000.0):
    v=[x*unit for x in v if x==x]
    if not v: print(f'   {name:46} n/a'); return
    print(f'   {name:46} p50 {q(v,.5):7.2f}  p95 {q(v,.95):7.2f}  max {max(v):7.2f} ms  (n {len(v)})')
for d in sys.argv[1:]:
    print(os.path.basename(d))
    sh={int(r['client_ts']):r for r in csv.DictReader(open(d+'/shim_frames.csv')) if r['client_ts'] not in('','0')}
    hp=[r for r in csv.DictReader(open(d+'/host_pipeline.csv')) if int(r['frame'])>=0]
    hp=hp[len(hp)//5:]
    f=lambda r,k: float(r[k])
    rel,sub,comp,pub,arr,bnd,mbox,enc,snd,age=[],[],[],[],[],[],[],[],[],[]
    tot=[]
    for h in hp:
        s=sh.get(int(h['ts_ns']))
        ta,tb,te,ts=f(h,'t_arrival'),f(h,'t_boundary'),f(h,'t_encode_start'),f(h,'t_send')
        if ta>0:
            bnd.append(tb-ta)
        mbox.append(te-tb); enc.append(f(h,'encode_ms')/1000); snd.append(ts-te-f(h,'encode_ms')/1000)
        if s and ta>0:
            tr,tsub,tc,tp,tsa=f(s,'t_release'),f(s,'t_submit'),f(s,'t_compose_start'),f(s,'t_publish'),f(s,'t_sample_arrive')
            if tr>0: rel.append(tsub-tr)
            sub.append(tc-tsub); comp.append(tp-tc); pub.append(ta-tp)
            if tsa>0: age.append(tsub-tsa); tot.append(ts-tsa)
    show('game: release -> submit (its CPU + GPU frame)',rel)
    show('pose sample on the PC -> submit (pose age)',age)
    show('shim: submit -> compose start',sub)
    show('shim: compose -> GPU done -> publish',comp)
    show('IPC: publish -> host intake',pub)
    show('host: intake -> the boundary that picks it',bnd)
    show('host: boundary -> encode start (mailbox)',mbox)
    show('host: encode (generator, foveation, NVENC)',enc)
    show('host: encode end -> handed to the send queue',snd)
    show('pose sample on the PC -> handed to the send queue',tot)
    cl=[r for r in csv.DictReader(open(d+'/frames.csv')) if r.get('decoded_ns')]
    cl=cl[len(cl)//5:]
    period=st.median([b-a for a,b in zip(sorted({f(h,'t_boundary') for h in hp}),sorted({f(h,'t_boundary') for h in hp})[1:])])
    if bnd: print(f'   frames that stood a whole period in the intake: {100*sum(1 for x in bnd if x>period)/len(bnd):.1f} %  (mean wait {1000*st.mean(bnd):.2f} ms, period {1000*period:.2f} ms)')
    show('headset (mock): arrival -> decoded',[(int(r['decoded_ns'])-int(r['arrival_ns']))/1e9 for r in cl if r['decoded_ns'] not in('','0')])
