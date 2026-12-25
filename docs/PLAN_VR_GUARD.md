# Plan: the VR guard, from one check to a diagnosis after every session

Status: **steps 2 and 4 built 2026-12-01** (the detector on today's data and its UI, `tools/gui/VrGuard.cs`; checked by `harness/vr_guard_check.py`, not yet in a
real session); steps 1 and 3 (the cost measurement, the engine's gaps) and the thresholds' calibration are plan. The owner reviews the thresholds. Owner decisions marked **[owner]**; everything else is a proposal.
**Amended 2026-12-03 (section 10; decided by the owner the same day, 10.8; nothing built):** every finding ends on a lever (resolution, refresh rate, frame generation, bitrate), the frame path as a
ledger of eight stations under the constant bitrate, and what becomes of sections 3 to 9. Read section 10 before implementing anything below.
**Order [owner, 2026-12-03]: the `refactor` branch is debugged first; this plan is what follows it.**

**Built 2026-12-04 (1.6; owner: "code the VR guard improvement defined in the vr guard md"), what and how it was checked in docs/progress.md:** the
rules of 10.3 (a game without generation judged at 70 fps, the encoder's actions in the order profile / size / rate, the decode's action the
bitrate, the total latency alone in the log only), 9.3's size rule as one function with the wizard (`GuardLimits.EncodeAxisScale`), a typed
stream above the headset's size brought back to it, a Quest's next lower rate, the game's column as one line and a link (10.9), the HAGS line
(10.10), the frame ledger in the run record (`pipeline.ledger`, 10.1 / 10.5) with the encoder judged first when it loses pictures (9.1), and
category 9 (the shim's second VR guard bit; no IPC version change: the field existed). **Not built:** the GPU-bound selector (10.3: it waits
for the check on the records, so the game's finding does not propose a smaller stream), the headset queue's drops in the ledger (they are in
the headset's log only), 9.1b, 9.1c D, the dip rule (withdrawn).
This copy is on the `refactor` branch and is implemented after it: file names follow this branch (the limits are in `tools/gui/Thresholds.cs`, the saturated
lab scenarios in `harness/scenarios/measure/`).
Rules that apply (CLAUDE.md): the engine (`ovrshim/`, `nvenc/`, `tools/host/`) is touched only after asking; no logging change unless it is really needed
(logging costs performance) and measured; no setting or mode without a measurement; a manual toggle over an auto mode; the UI stays minimal.

## 1. Today

- **The VR guard** is one check: the shim's `VrGuardCheck` finds NVIDIA Smooth Motion in the game's process (IPC `shim.vrGuard`, bit 1), the host names it in
  the `game_ended` event (`vr_guard_findings`), the streamer window shows a red footer line after the game (`tools/gui/AirFrameXR.cs` `VrGuard`).
- **What a normal session records** (release build, `info`), without debug logging:
  - the per-run record (`config\games.json`, `games_record_run`): game fps and its slowest tenth, stream fps, the headset's repeated display periods (typical
    and p90 of the 10-second windows), frame generation's repeats, boundaries skipped for want of a tracking sample, the pipeline facts (stream and encoded
    size, foveation, frame generation and its synthesis, encode p50 / p95 from the 2-second windows), the GPU's name and driver, and the network summary
    (`net_summary_of`: median bitrate and throughput, mean displayed fps, latency median and p95, medians of the headset's encode, network and decode times,
    latency outliers, packets lost);
  - the run's log, every 10 s: `encoder: X Mbps ... encode p50 / p95`, `headset ticks: ... % without a new frame, N frames dropped by its queue`, and with
    frame generation on `frame generation perf: app / stream fps, gpu [...]` (one NVML sample: GPU, memory, NVENC, NVDEC utilisation, clocks, power,
    temperature, P-state, VRAM used, throttle reasons); every minute `client frame gaps` (a histogram in display periods); every ~30 s `memory: ... RAM free,
    VRAM used`; the `game ended` line.
- **Logging levels** (docs/ARCHITECTURE.md "Logging"): `error`, `warn`, `info` (default), `verbose` (periodic detail lines), `debug` (the debug session folder:
  CSVs, raw streams). Per-frame traces exist only in the telemetry build. The cost of `verbose` and `debug` in the release build is not measured.

## 2. Architecture [owner, 2026-12-01]

1. **After every session, detect** from what the session recorded (section 3): symptoms against thresholds, relative to the display period.
2. **Diagnose and advise**: what is wrong, in two columns: **the streamer** (each line clickable: yes applies the change) and **the game** (advice, not
   clickable). A game column only where the advice depends on the diagnosis (CPU-bound: CPU-heavy settings; GPU-bound game: resolution, quality preset,
   upscaler; VRAM full: textures); otherwise one line ("nothing the streamer can do: this game runs at X fps on its own").
3. **Nudge after the fact**, minimal UI (section 7).

**Attribution: the first stage that fails is the cause.** A bottleneck shows downstream as other symptoms (an overloaded encoder makes the headset repeat
frames; a saturated GPU stretches the encoder's tail). The analysis walks the pipeline in order: the game (CPU, GPU, memory) -> frame generation -> the
encoder -> the network -> the headset's decoder and display; the first stage past its threshold is reported as the cause, the later ones as its consequences.

## 3. Categories, symptoms, data

P = the display period (10 ms at 100 Hz, 11.1 at 90, 13.9 at 72). Thresholds are **provisional**: to calibrate on the owner's sessions (normal), the testers'
(kt 2026-11-30, the Enshrouded tester 2026-11-20) and lab runs that trigger each category on purpose (section 6). The owner's starting points: encode above
10 ms, network above 10 ms; forums to triangulate symptom -> cause.

| # | Category (what is maxed) | Symptom | Provisional threshold | Recorded today? | Gap |
|---|---|---|---|---|---|
| 1 | **Encoder** (NVENC): stream too big for the rate | encode p95 vs P; NVENC busy | p95 > P while the stream is below 95 % of the rate (Enshrouded: ~11 ms at P = 10, NVENC 65-74 %; a 14 ms p95 on a full stream is not it, `e2e_vrg_clean_100_fg`) | encode p50 / p95 in the record; NVENC in the FG line only | NVENC load without FG |
| 2 | **GPU**: game + frame generation + composition | game below its target with the GPU busy; with FG, stream < 0.95 x rate x game | busy > ~90 % (5090 saturated: game 47.9 of 50 at 98 %; 3080 Ti neural: stream 0.66 of target) | game and stream fps | GPU busy as a window average and p95, also without FG |
| 3 | **CPU**: a CPU-bound game | game below its target while the GPU is not busy | busy < ~70 % and game < target | game fps | the same GPU average (the heuristic); optionally the game process's CPU |
| 4 | **Memory**: VRAM, RAM | VRAM nearly full (eviction stutters); RAM short (paging) | VRAM > ~95 % used; hard page faults per s above a floor | VRAM used and RAM free (memory line) | paging |
| 5 | **Network** (Wi-Fi): bitrate above the link | network time peaks, packet loss, frame gaps of 2+ periods at a rhythm | the latency's network part and spikes (below); network p95 > ~P (Enshrouded: p95 100-113 ms, hitches every 0.68 s only above ~520 Mbps actual) | bitrate and throughput medians, network median, total latency p95, outliers, packets lost; gap histogram (log) | network p95 |
| 6 | **Headset**: its decoder and display | decode time vs P; repeated periods while the stream is full; stutter in the heavy parts (the worst tenth of the windows); frames dropped by its queue | decode p95 > P (Enshrouded: 11+ ms on the Vision Pro); **stutter: the worst tenth above 10 % repeats, the typical window at most 10 %, 10 windows or more** (built 2026-12-01, below) | decode median; repeated periods, typical and p90 of the windows (record); queue drops (log) | decode p95 |
| 7 | **Tracking drop-outs** | boundaries skipped for want of a tracking sample | > a few % (owner 0.5-0.9 %; kt 21-47 %) | yes (record, `game ended`), under frame generation only | the same count without frame generation |
| 8 | **Software that breaks VR** | NVIDIA Smooth Motion in the game's process | present | yes (today's VR guard) | none |
| 9 | **A game that submits each picture several times** (needs the compatibility mode) | the shim's repeat pattern (1-2 repeats per real picture, 40-70 % of submits, two 40-submit windows) while `video.drop_duplicate_frames` is off: the game is paced per submit | pattern confirmed with the mode off | **no**: the shim counts it but logs it at `debug` only and does not send it to the host | a second VR guard bit (shim -> host), section 5 |

(`host_repeats` in the record is frame generation's repeats, not the shim's duplicate submits: it does not serve category 9.)

**Latency (owner 2026-12-01: "data we have that points towards clear symptoms").** ALVR's total (the head pose the headset sent to the picture it shows, a
median on a 10 ms grid) and its parts are in every run's record. Benchmarks:

| | The owner's healthy field sessions (24, Vision Pro, 100 Hz, 200-280 Mbps, 2026-11-20..22) | Problem sessions | The web (anecdotal: Virtual Desktop users, mostly Quest; one standards target) | Rule (provisional) |
|---|---|---|---|---|
| total, median | 57-67 ms | Silas 85, GoW at 55 fps 93, Dead Space 107; ALVR on a Vision Pro "108 ms is huge" (a forum) | 40-50 ms "smooth", about 70 common, 75-100 "driving me crazy", under 100 "OK" | **above 85 ms** (was 75; raised 2026-12-01 after Mortal Shell 2 read 77 with encode 4.6 and network 7 ms, all game; in ms, not periods: what is felt does not scale with the display rate) |
| p95 minus median | 0-10 ms | SWGR +15-20, Hellraiser at 41 % repeats +22, the Enshrouded tester's Wi-Fi saturation about +90 | | spikes: a warning above 15 ms, an alert above 30 (bursts, most often the Wi-Fi) |
| network part | 5.9-8.2 ms | Hellraiser (1.4.1) 10.1 | 1-4 ms on a good link, 7 called "high"; the Wi-Fi Alliance's target for the link alone: p75 < 5, p95 < 10, p99.9 < 50 ms | **a warning above 20 ms, an alert above 30** (owner 2026-12-01: the network is where the streamer has the least control, some users simply have a bad Wi-Fi; the part grows with the bitrate; not measured between 10 and 20) |
| decode part | 3.9-7.0 ms | the Enshrouded tester 11+ ms | 12-15 ms usual on a Quest (HEVC / AV1) | above 10 ms on a Vision Pro, 15 on a Quest (no field data from our Quest client) |
| ALVR's "encode" part | 2.8-7.4 ms | Dead Space 13.4 with NVENC's own p95 at 2.95 | 3-7 ms | **above 10 ms** (owner), judged on the encoder itself (NVENC's median): ALVR's part is the encoder plus the frame's wait for its display slot; a slow encoder gets the lighter stream; a part that is mostly the wait is not a finding of its own (no setting changes it; the lab's runs read 15-23 ms with NVENC at 7.8, `e2e_vrg_clean_90`), only a line with a note when something else is over |

**Stutter in the heavy parts** (owner 2026-12-01: one of "the 2 recommended candidates", no engine change), built the same day:

- **Stutter in the heavy parts**: the headset repeating more than 10 % of its periods in the worst tenth of the run's 10-second windows while the typical
  window is at most 10 % (above that the headset finding speaks), over 10 windows or more (a 40-second lab run of 4 windows reads 14.8 % on noise). The owner's
  healthy sessions: 1.2-5.8 %; Silas 30.7 (the game at 96.8 fps even in its slowest tenth: the stream), SWGR 13.0 (the game at 86.9 there: the game), Mortal
  Shell 49.9. The game when its own slowest tenth is below its target (frame generation on or x3, as for the game), else the stream (the bitrate a fifth
  lower, and the Wi-Fi). A warning.

**Tried and removed: the Wi-Fi link's load** (built and removed 2026-12-01, the owner's choice). The other candidate, the stream's bitrate over ALVR's
throughput, is not a second measurement: ALVR's throughput is a frame's bits over its network time and its bitrate the bits over the frame interval, so the
ratio is the network time over the frame interval. As a rule (a warning above 0.9, an alert above 1) it alerted at about 10 ms of network time at 100 Hz,
under the owner's 20 / 30 ms, and the network time also holds a headset falling behind (its receive thread busy: `pace_probe_100`, the mock headset with 2.5 ms of network and 7 ms of decode at 100 Hz,
read as a "saturated link" carrying 0.3 Mbps of a 0.7 Mbps stream). A Wi-Fi maxer shows in the network part and its spikes.

**Two levels** (owner 2026-12-01: not the alert all the time): a **warning** (the footer, dark orange) and an **alert** (the footer, red, and a Windows
notification when the streamer window is not in view): a streamer-side throughput stage with the stream below 80 % of the display rate, tracking drop-outs
above 10 %, Smooth Motion, the network part above 30 ms or spikes above 30 ms. Everything else is a warning.

**What the streamer can do, apart from what is the user's** (owner 2026-12-01): the report's left column is the streamer; the right column, each with its own
heading, is what is outside it: the user's Wi-Fi (a 5 or 6 GHz channel 80 MHz wide or more, the router in or near the play space, nothing else downloading,
the PC on a cable), the headset (tracking), the NVIDIA App (Smooth Motion), the game (only where the advice is specific). **Every streamer action that is a
setting has an Apply button** (2026-12-01): frame generation on, x3, x2, the edge synthesis, a lower bitrate, a lighter stream. For the network the lever is
**the bitrate** (Apply writes the session's constant Mbps and the stream size that follows it, as the Settings panel does; the value is computed: the network
part brought near 15 ms when it is over 20, a fifth lower for spikes, stutter or late frames). The bitrate is set in Mbps, so a smaller stream or a lower
refresh rate sends about as much (a lower rate sends the same Mbps in bigger frames): the first version of this advice offered them for the network and was
corrected the same day. **A lighter stream** (the encoder, frame generation, the headset's decode) is, on a Vision Pro whose size follows the bitrate, the next
sharpness preset down and then a lower bitrate; with a size the user typed (always so on a Quest), that size 0.85 per side (about 0.72 of the pixels), saved
as the Settings panel saves a typed size (`PipelineModel.SaveTypedEye`). Advice without a button is left only where the setting is unknown (a session without
a constant bitrate) or outside the streamer.

**Two groups** (2026-12-01): **throughput** (can the pipeline keep the rate: the game's target, frame generation, the encoder's p95 against the period, the
headset repeating while the stream is full, stutter in the heavy parts; the first stage past its
threshold the cause, the later ones its consequences) and **latency** (how long a
frame takes: one finding when the total or one of its parts is over its limit, with a line per part in the report; its action follows the part that is
over: the network, then the decode, then the encoder). Latency, tracking drop-outs and Smooth Motion are reported in their own right, never as a
consequence of a throughput stage.

## 4. Advice

| # | The streamer (clickable) | The game (only where specific) |
|---|---|---|
| 1 | a lighter stream sharpness (`video.stream_density` balanced / performance); foveation on (not FullSplit); 90 Hz instead of 100 is set in the headset app (text, not clickable) | |
| 2 | synthesis edge (`video.frame_gen_synthesis`); x2 instead of x3 (`video.frame_gen_rate`); a lighter stream sharpness | lower resolution or quality preset, an upscaler |
| 3 | frame generation on, or x3 (the display filled from 33-50 game fps) | CPU-heavy settings: view distance, crowds, physics |
| 4 | | VRAM: texture quality; RAM: close other programs |
| 5 | a lower bitrate (the session's constant Mbps, a computed value, Apply; built) | (the network: 5 / 6 GHz, closer to the router: text) |
| 6 | a lower bitrate or stream size | |
| 7 | (headset and network side: text) | |
| 8 | (turn off Smooth Motion in the NVIDIA app: text) | |
| 9 | turn on "Maximum OpenXR compatibility mode" (`video.drop_duplicate_frames`): offered only when the pattern was seen in that session (owner 2026-11-23: no compatibility mode without facts) | |

## 5. Logging: levels and the gaps

**Levels.** The engine's scale stays as it is (one filter, the lab relies on it). **What the user sees: at most one switch with two states, Normal and VR
guard** (VR guard = `verbose` plus the guard's aggregates below); `debug` (CSVs, raw streams) leaves the user's choice and stays a developer and support
tool, with the telemetry build. **If measurement M1 shows the aggregates cost nothing measurable, there is no switch at all**: every session records what
the guard needs, the analysis runs after every game, and no user has to be talked into running another session. Proposal, decided by M1.

**The gaps** (section 3), all cheap aggregates, none per frame; all in the engine (ask first):
- GPU and NVENC load as a window average and p95 (NVML sampled about once a second, also without frame generation), instead of one instant sample per 10 s (what NVML and the Windows counters cost, measured for the Black Box: the appendix);
- network and decode time p95 per window (the client statistics already reach the host; only their medians are kept);
- paging: the change of the system's hard page faults over the window;
- category 9: a second bit in the VR guard channel the shim already has (`shim.vrGuard`), "repeat pattern seen while the compatibility mode was off".

## 6. Measurements

- **M1, the cost of the guard's data** (RTX 5090, then the 3080 Ti): `e2e_baseline` and `e2e_nsizeL_sharp_050` at `info`, at `verbose`, and with the
  aggregates; stream fps, pacing p99, host CPU, encode p95. Decides one or two states (section 5).
- **M2, thresholds**: the distributions of each symptom in the owner's clean sessions (normal) against the testers' and against lab runs that trigger each
  category: encoder (a FullSplit 4K stream at 100 Hz), GPU (`e2e_nsizeL_sat_*`, `XR_PROBE_SCENE_PASSES`), CPU (`XR_PROBE_CPU_MS` above the period), network and
  headset (the mock headset's `net_ms` / `decode_ms` emulation, as in `pace_probe_100`), compatibility (`e2e_modsim_*` duplicates), VRAM (to find).
- **M3, the verdicts**: on each of those runs the detector names its category first; on the owner's clean sessions it names nothing.
- **Built (2026-12-01): `harness/vr_guard_e2e.py`** over the `e2e_vrg_*` scenarios: each provokes one problem or none through the real streamer, shim and mock
  headset, and the run's `game_run` record goes through the real rules; the scenario's `vr_guard_expect` says what must and must not be reported, with which
  action and level, per GPU where the answer depends on it (the lab's records carry no GPU name: the run's rig is used). Triggers: the game below its rate with
  frame generation off (frame generation on) and under x2 (x3), neural frame generation at the owner's stream size on the RTX 3080 Ti (edge), the encoder on a
  3648 x 3200 FullSplit stream at 100 Hz (a lighter stream, an alert), a 12 ms decode on a Vision Pro (a lighter stream), network bursts (late frames on a full
  stream: a lower bitrate, the Wi-Fi), a saturated link (an alert, a lower bitrate), a late and bunched tracking uplink, Smooth Motion (an alert, nothing else).
  Silent: a clean 90 Hz run, a clean 100 Hz run with x2, a 9 ms decode, a run below 60 s; a 12 ms decode on a Quest gives no decode action.
  - **What the first lab pass changed in the rules (2026-12-01):** the encoder is a cause only when the stream falls below the rate (a clean 100 Hz run held 98.6 %
    with a 14 ms p95); the encode part is the encoder's own finding only when NVENC's median is over 10 ms (the lab's NVENC at 7.8 plus the pacing wait read 15 to
    23 ms); late frames on a full stream also give the Wi-Fi advice; frame generation and the encoder are judged against the rate tracking left them
    (rate x (1 - skipped): a boundary skipped for want of a pose is a frame tracking took away; the late-uplink run streamed 78.5 of 90 with 12.6 % skipped and
    was first blamed on frame generation).
  - **The mock headset's limits:** its `--net-ms` sleeps inside the decoder callback, after ALVR's receive timestamp, so ALVR counts it as decode time; a network part
    appears only as a backlog, when the callback takes longer than the frame interval (14 ms at 90 Hz: 145 ms of network). Short bursts do not show as latency spikes:
    the delayed frames are dropped from the display queue and leave no latency sample, they show as repeated periods. A silent tracking uplink skips nothing (the
    stream goes on with the last pose): the record's tracking symptom is the late, bunched uplink (`--track-late`), and **only under frame generation**: the record
    counts a skipped boundary when a generated frame has no fresh pose, so without frame generation the count is 0 and tracking drop-outs go unseen (a gap).
  - Not covered end to end: stutter in the heavy parts (it needs 10 windows, 100 s), a steady network part between 20 and 30 ms (the mock cannot make one); both are
    in `vr_guard_check.py`.

### 6.1 Results of 2026-12-04 (RTX 5090, `refactor` build, debug flavour; the lab's second pass)

- **M1, the log level (warn / info / verbose), part measured.** `e2e_m1_baseline_*` and `e2e_m1_fg_neural_small_*` (`harness/scenarios`), two interleaved rounds per
  level, read with `ab_report.py` (`harness/results/refactor_ab/m1_logging.csv`): baseline encode p50 2.80-2.84 ms and p95 4.76-5.18 ms at every level, client fps
  86.3-86.9; neural-small encode p95 4.31-4.53 ms, stream 89.99-90.00 fps at every level. **No difference at any level beyond the run-to-run spread**, so
  the log level alone needs no switch. **Not measured:** the aggregates of section 5 (they are engine work, not built), host CPU (not in the lab's table), the
  3080 Ti. The baseline scenario's own pacing checks fail in 5 of 6 runs at every level (p99 22.2 ms against 20): a lab pacing property of this build, not a level effect.
- **10.6 A, the full frame against the foveated one (headset session 2026-12-03, same game, scenarios 5 and 1 at x2 neural):** encode p50 4.17 against 3.03 ms, p95 6.89
  against 5.68; **decode 5.3 against 5.5 ms** (3840 x 2368 encoded against 3264 x 1824, 1.5 times the pixels): the decode did not move. The size is not a decode lever
  at these sizes on a Vision Pro. The lab's `qp-map` numbers (the map costs no encode time; the full frame costs the pixels): `docs/QP_MAP_TUNING.md`.
- **A new finding, split encoding not in effect** (owner, 2026-12-04): the record already carries `pipeline.nvenc.engines`, `expected_strips`, `conditions_met`,
  `slices_seen` and `split_mode`. The guard reports it when the GPU has two or more engines, the user did not turn split off, and the frame was one slice.
  NVIDIA's accepted bounds (programming guide 13.1, 8.15): implicit mode needs two or more engines, a frame at least 2112 high (HEVC), a low-latency preset up to P4;
  no mode works with weighted prediction, an alpha layer, sub-frame readback or video-memory output. Built in `VrGuard.cs` (id `split`, advice only), cases in
  `harness/vr_guard_check.py` (`split_*`). Not seen in the field: the streamer asks for the forced three strips, which the live logs show as 3.0 slices.
- **Still to measure from the plan:** M1's aggregates and 3080 Ti; M2 thresholds and M3 verdicts on a real second session (`vr_guard_e2e.py` was not re-run on this build).

## 7. The UI (decided 2026-12-01, built)

**[owner, 2026-12-01]** The footer line, red and clickable, for every finding; a Windows notification only for severe findings and only when the streamer
window is not in view; no pop-up dialogs (a modal window after a game steals the focus from the next game or the mirror, and the user is in the headset).
Built (`tools/gui/VrGuard.cs` `VrGuardForm`, `tools/gui/AirFrameXR.cs` `VrGuardRun` / `GuardOpen` / `GuardApply` / `GuardNotify`): the footer says the cause
and its action, "Click for details"; the report window (non-modal, sized from its content) gives the cause, its consequences, the streamer's actions with an
Apply button each (frame generation on and x3 through the window's own controls, live; the synthesis, the stream sharpness and the bitrate saved for the
next start, the window says so), the game's advice in a second column only when it is specific (none yet: it needs the GPU's load to tell a GPU-bound game from a CPU-bound
one), and one line for what is neither (the NVIDIA App, the Wi-Fi and the headset, the game's own limit). Severe = a streamer-side cause with the stream
below 80 % of the display rate, tracking drop-outs above 10 %, Smooth Motion; one notification per run (a tray balloon, a toast on Windows 10 and 11),
clicking it opens the report. Checked: `vr_guard_check.py` 45 cases (findings, actions, severity: the two lab records, one-stage variants, the owner's 7 field
sessions; 2026-12-01 on the RTX 3080 Ti) and the report window rendered by `uitest.exe` for nine of them. Not yet: a real session (the footer's click, Apply, the notification), the window at 150-200 % display scale.

The candidates before the decision, kept for the record: Candidates: the footer line (today) made clickable when it shows a finding, opening one window with the diagnosis and the two columns (apply
buttons); a Windows notification only for the worst findings (the user is in the headset during the game, so everything is after the fact); later, a line
in the headset itself (we own the clients; the host's message channel to our app exists, `vision.rs`). If M1 needs an opt-in, the nudge is
"turn on the VR guard for your next session" with one sentence on why.

## 8. Order

1. M1 (the 5090).
2. The detector on the data recorded today, in the GUI (host records, GUI decides, as the launcher's "Recommended" tick from `games.json`): categories 1, 2
   (with FG), 5-8 and their advice, calibrated by M2. **Built 2026-12-01:** `tools/gui/VrGuard.cs` (`VrGuardRules.Diagnose` on the host's `game_run` record:
   the game below its target, frame generation, the encoder, the network, the headset's decoder or repeats, the tracking, Smooth Motion; the first stage past
   its threshold the cause, later ones its consequences; provisional thresholds as named constants; each finding with a streamer action and the setting it
   would write); the streamer window shows the cause and its action in the footer (red) and logs every finding; `harness/vr_guard_check.py` (16 cases: two
   real lab records, the RTX 3080 Ti with neural and the RTX 5090 clean, and one-stage variants) passes on the 3080 Ti. Not yet: a real session, M2's
   calibration, the apply buttons (step 4).
3. The gaps (engine, ask): what categories 2-4, 6 and 9 still need.
4. The UI (section 7).

## 9. Improvements to implement later

Candidates from field feedback, not built, not scheduled. Each needs the owner's go.

### 9.1 Encoder overruns: the guard should say which frames were lost and why (2026-12-03, the Discord "maxer", Enshrouded)

**Field case.** RTX 5090, Vision Pro, 4096 x 3840 per eye FullSplit (the encode profile full-split, foveation off, the whole 8192 x 3840 frame encoded in 3 slices), 100 Hz, 300 Mbps, edge, game GPU-bound (GPU 90-94 %). Frame generation x2 delivered 75 fps, not 100;
with generation off the stream was 55 fps and the headset's stat reports said 47-50.

**Correction (2026-12-03).** An earlier reading took the tester's stream for the foveated 3520 x 3104 / 2400 x 2016 session of the 16:56 wizard run. The runs analysed (22:40-22:48) are all `profile FullSplit`, "foveation off (full frame)", 4096 x 3840 per eye, sharp: about 31 Mpx encoded per frame against 9.7 Mpx foveated. That is 3 to 3.5 times the encoder's pixels, and it fits the owner's numbers (about 5 ms foveated, under 8 ms split at the Vision Pro's resolution) against the tester's 10.5-12.4 ms. His own remark that foveated is smoother and keeps the headset fps at the cap agrees. The zip holds no game run with the foveated profile, so the comparison is not measured here. (Owner, 2026-12-03: split encoding is always on now, whatever the foveation; choosing between them was an old design. So "foveated vs split" in the tester's remark means the foveated profile vs the full-frame profile, both split.) The advice for this case is therefore the foveated profile or a smaller stream first, then the game's settings.

**What the logs show** (`host_events.jsonl`, `encoder_stats`, deltas per 2 s in the 75 fps window): 200 boundaries = about 75 real + 75 generated + about 50
`pipeline.encoder_overruns`. Encode p50 12.2 ms, p95 15.5 ms against a 10 ms boundary (10.5 ms without generation, 3.7 ms in the wizard's idle-GPU test). An
overrun is a boundary whose frame replaced the previous one still waiting for the encoder ("newest wins", `pipeline.rs` `on_boundary`), so the encoder's
throughput (about 1 / 12.2 ms, 75-82 fps) became the stream's rate, and about a quarter of the game's real frames never reached the stream (about 100 arrived
per 2 s, about 75 sent). Not an old `two_thirds` config: the record says `rate half` throughout, and 1.5.0 runs a leftover `two_thirds` as x2 anyway.

**What the guard says today.** Rules 2 (frame generation) and 3 (encoder) of `VrGuardRules.Diagnose` would fire on this record (game 50 of 50, stream 75 < 95 %
of 100; encode p95 15.5 > 10). The text is right but incomplete: rule 2 offers the edge synthesis (already on) or `LighterStream`, and nothing says that real
frames are being dropped, nor that the cause is the encoder's time on a saturated GPU rather than frame generation's own cost. (Not checked against the real
GUI: the zip has no GUI verdict, only the host's live "game ran at 54.6 fps" line.)

**Proposal (small, in this order):**
1. **Record the count** (engine, ask first): `encoder_overruns` and the boundary count in the `game_run` record's `pipeline` (the live counter exists, `pipeline.rs`
   `encoder_overruns`; it is not in the record today, checked on the tester's `game/enshrouded.json`: 0 matches).
2. **A refinement of rule 3, no new category**: when `encoder_overruns` / boundaries is above a share (provisional 5 %; the case is 25 %, healthy runs to be read
   from the owner's 24 records and the lab's clean runs before the number is fixed), the encoder finding's text names the loss: "N % of the display periods lost
   a picture because the encoder was still busy (encode median X ms for a Y ms period)". Rule 2 then does not offer the synthesis when the encoder is the
   cause: with overruns present, the encoder check runs before the frame-generation one (the plan's ordering: the first stage past its threshold is the cause).
3. **The advice, ranked by what the case supports:** (a) a lighter stream (`video.stream_density` performance, smaller stream; the existing `LighterStream`);
   (b) text: the headset's 90 Hz (set in the headset app) gives 11.1 ms, still below this case's 12.2 ms median, so it only helps when the median is under about
   10 ms; (c) text: the game's own settings, since the GPU is shared (game 92-94 %).
4. **Not part of this item:** why encode time rises under GPU load (10.5 ms at 55 fps, 12.3 ms with generation, 3.7 ms idle) is a lab measurement (the 5090 with
   the game GPU-saturated), not a guard rule. NVENC itself is separate silicon and only 53-64 % busy in the case; `encode_ms` spans the host's whole encode call
   (the work before NVENC, the wait for the packet), so the extra time is more likely data movement or queueing behind the game on the shared GPU engines and
   memory than NVENC contention. `ffr_gpu_ms` is 0 in this record, so the parts cannot be split from it (the send-after-tick median was 10.3 ms without
   generation and 18.4 ms with it: the backlog). Not read: the native encode code.
5. **Check:** a `vr_guard_check.py` case built from this tester's record (fixture: `game_run` with the overrun count added by hand), and one clean 5090 record
   that must stay silent.

### 9.1b Overrun policy under frame generation: drop a generated frame, keep the real ones (idea, owner 2026-12-03; engine, ask first)

**Today.** When the encoder is still busy at a boundary, the new picked frame replaces the waiting one ("newest wins", `pipeline.rs` `on_boundary`, `picked.replace`;
the loser is counted in `encoder_overruns`). Under generation either kind can lose: in the field case about a quarter of the game's real frames never reached the
stream (about 100 arrived per 2 s, about 75 sent), so the headset got stale content where the game had a fresh frame.

**Idea.** Under frame generation, at an overrun drop the **generated** frame (synthetic) and keep the **real** one; never replace a waiting real frame with a
generated one, and never drop a real frame while a generated one could go instead. The game's own frames all arrive, the stream carries fewer generated frames
(a lower rate than 100, as today, but made of the game's content first), and the headset's repeats fall on the generated slots.

**Open, to settle by measurement, not by argument:**
- Whether it looks better. A dropped generated slot is a repeat of the previous picture (a visible 2-period hold between two real frames at a 20 ms rhythm);
  a dropped real frame is a hold and also 20 ms of stale content. The judge (`fg_judge.rs`, the head-locked HUD baseline and the walks) and a headset A/B decide.
- Whether it changes the encoder's backlog (send-after-tick 18.4 ms median with generation): fewer replaced frames should not change the encoder's work, since
  both kinds cost the same to encode; it changes which frames are lost, not how many.
- Interaction with the real frame's arrival wait and the order rule (the stream shows B, S(B, C), C in order: `fg_queue`, `fg_plan_app`): a real frame that
  arrives while a generated one waits must still go out in order.
- A way back: behind a switch (default = today's policy) until the A/B says otherwise (the project's rule: no new setting without a measurement; this one is
  for the lab first, an env/stdin switch, not the Advanced window).

**Order.** After 9.1 step 1 (the overrun count recorded), so the lab can count real and generated frames lost under both policies on the tester's setup (5090,
Enshrouded or a GPU-saturating scene, x2 at 100 Hz, 4096 x 3840 FullSplit, 300 Mbps).

### 9.1c The session's typical encode time, known to the chain; the backgrounded headset (idea, owner 2026-12-03; engine, ask first; nothing built)

(Section 10.5, 2026-12-03, proposes to withdraw ideas B and C and steps T3's planned drops and T6; A is already in the record; D stands.)

**Observation.** The median encode time is a stable property of a session: 10.4-10.6 ms for 50 s without generation, 12.1-12.4 ms with it (the case's `encoder_stats`).
Nothing downstream knows it: the pick, the pacing and the send all assume the encoder is free at every boundary. Overruns (about a quarter of the boundaries in
the case) and a send-after-tick median of 18.4 ms with generation (10.3 ms without) are what that costs.

**Second observation, same record.** The headset app was in the background for about 25 s (22:46:33-22:46:58: "app in the background", 281 ticks in 25 s). The host kept
encoding at 55 fps and about 160 Mbps, and the headset asked for about 29 IDRs (1.3 per second, honoured at most every 100 ms: `RequestIDR`, `tracking.rs`
`ServerCoreEvent::RequestIDR`, `pipeline.rs` `restart_from_idr`). Encode time did not move (average 10.4-10.6 ms, max 12-13), so the IDRs are not the cause of the
12 ms; the bitrate went from 119 to 156-181 Mbps. Not checked: what the host does with the "app in the background" state today, and why the client asks for IDRs there.

**Ideas, each to be tested before any is built:**
- **A. The typical encode time as a session figure.** The median of the encode times after a warm-up (a few seconds), excluding windows where the headset is in the background
  and the IDR frames, so one odd stretch does not move it. Published in the record and the log line (it is half of 9.1 step 1's data).
- **B. A planned drop instead of a random overrun** (the generalisation of 9.1b): when the typical encode time exceeds the display period under frame generation,
  the host plans which generated outputs it will not encode (never a real frame) instead of letting overruns pick. The cadence stays regular, which random overruns do not give.
- **C. The send lead.** The phase lock and the display clock take the typical encode time into account as part of their lead (the 18.4 ms send-after-tick suggests
  the lead is too short under load). Only if the A/B shows a gain; 1.5.1's lock is already delicate.
- **D. The backgrounded headset.** While the headset reports the app in the background, the host lowers its output (no frame generation, a low frame rate, or a hold)
  and the guard does not judge that window. Saves GPU and bandwidth for a display nobody sees.

**Test plan** (lab first, the 5090, the tester's setup: x2 at 100 Hz, 4096 x 3840 FullSplit, plus the same run foveated for the comparison, 300 Mbps, a GPU-saturating scene; harness lab scenarios in
the project's style, one switch each with a way back, default = today's behaviour):

| Step | What | Pass / decision |
|---|---|---|
| T0 | Reproduce the field symptom: the game saturating the GPU (a synthetic load if the real game is not at hand), x2 at 100 Hz, record the encode p50 / p95, `encoder_overruns`, real and generated frames sent, send-after-tick. | The lab reproduces about 25 % overruns and a stream below 80 fps; otherwise find the load that does, before anything else |
| T1 | Split `encode_ms` into the work before NVENC, NVENC and the wait for the packet (counters in the engine, ask). Also: is the encode call blocking the loop? | Tells which stage grows under load (data movement vs queueing); decides whether a preset dial (p3 to p1) can help at all |
| T2 | p1 / p3 and spatial AQ on / off hardcoded in the lab at T0's load: the slope in ms and the quality cost (judge, bits per frame). | A preset dial is worth designing only if p1 saves 1 ms or more and the judge shows no visible loss |
| T3 | Idea B and 9.1b under T0's load: policies (newest wins, drop generated first, planned generated drops) compared on frames lost by kind, cadence (client frame gaps, repeats) and the judge's score. | Keep the one that holds the most real frames with an even cadence; a headset A/B (AVP) before it becomes default |
| T4 | Idea A: the typical encode time on every lab scenario, healthy and loaded, with a backgrounded-headset window (the mock client's background state, or the AVP's Home during a run). | Within 5 % of a hand computation; not moved by the background window or by IDRs |
| T5 | Idea D: a lab run that backgrounds the headset for 25 s: GPU, bandwidth, IDR count and the guard's verdict with and without the hold; the headset's recovery time (first fresh frame after the app returns). | Saves GPU and bits; recovery is not slower than today's; no visible hiccup on return |
| T6 | Idea C last, only if T3 shows the lead matters: pacing A/B on the pacing rig (`e2e_pacing_*`). | No regression in the 1.5.1 lock's checks |

**Order.** After 9.1 step 1 (the counts recorded) and the refactor branch: T0 and T1 first, since they say whether the rest is worth doing. T2 only if T1
shows NVENC is a large share of `encode_ms`.

### 9.3 A maxed configuration: the guard's feedback loop recommends resolution and Hz (owner 2026-12-03; guard and UI only; nothing built)

(Section 10.4, 2026-12-03: the linear size rule below is kept as it is, the user iterates; the rate is never proposed for a Vision Pro.)

**Case.** The tester streamed 4096 x 3840 per eye (set as 4096 x 4096), full frame, split in 3 slices: about 31 Mpx per frame against 9.7 Mpx foveated, on a Vision Pro whose
client downscales it anyway (golden 3648 x 3200). "Maxers" will always push the number.

**Decision (owner, 2026-12-03): no fixed limit, no 20 % alert, no cap and no popup.** An earlier draft of this section had a per-axis 20 % limit on the golden size with an alert
popup; it is removed for a simpler design. What stays is the VR guard's own feedback loop: the guard must **chase maxed configurations** and give a **clear recommendation on
resolution and refresh rate**, because those are the two things the user can act on.

**The loop.** Each session the guard judges (the existing `VrGuardRules.Diagnose` on the `game_run` record). When the encoder or the stream rate is the limit, the finding
names the configuration (stream size per eye, Hz, the profile, encode p50 / p95 against the period) and recommends a concrete next step with the setting it writes (Apply):
- **Resolution, the rule of thumb (linear gain: encode time proportional to the encoded pixels).** With P = the display period (ms) and p95 = the session's encode p95 (ms):
  1. pixel scale k = 0.9 x P / p95 (the p95 because an overrun is any single frame past the period; 0.9 leaves a tenth of the period as margin);
  2. per-axis scale a = sqrt(k), the aspect ratio kept;
  3. the proposed size = the current size per eye x a, **rounded down** to a multiple of 16 on each axis, and never above the client's golden size;
  4. no finding (nothing to propose) when k >= 1.
  Worked on the case (P = 10, p95 = 15.5, 4096 x 3840): k = 0.58, a = 0.76, proposed 3120 x 2912 (58 % of the pixels), which is **below the Vision Pro's golden
  3648 x 3200**: the proposal goes under the golden when the encoder demands it. (With the median instead, 12.2 ms: k = 0.74, a = 0.86; the p95 is the one that matches the
  overruns.) The foveated profile shortcut: foveation off in the session means the first proposal is the profile (the encoded pixels fall from 31 to 9.7 Mpx, k = 0.31, which clears
  the same budget with room), and only when it is already on does the size rule apply.
  The gain is **assumed** linear and probably is not: in the case the encode time was mostly load (3.7 ms idle against 10-12 ms in the game), and a smaller render also frees the GPU
  for the encoder, so the real gain may be larger or smaller. The rule is a first step; if the next session still reports the finding, the same rule runs again on that session's
  numbers (geometric convergence, no memory needed).
- **Refresh rate, same linear logic:** the encode time does not depend on the rate, so the rate that fits is Hz <= 900 / p95 (the case: 900 / 15.5 = 58 Hz, which no client offers); propose the highest offered rate at or below it, and none when there is none. So Hz only helps when the encoder is just over the period, and the resolution is the lever otherwise.
- **Refresh rate (the offered rates):** the next lower rate the client offers (the host logs them, "headset refresh rates: 100 / 96 / 90 Hz"), only when it would clear the budget: 90 Hz gives
  11.1 ms, which would not have cleared this case's 12.2 ms median. **The Vision Pro (M2) is effectively locked at 100 Hz** (owner), so for it the recommendation is the
  resolution, the foveated profile and the game's settings; the Hz advice is for clients that can move (Quest).
- **Profile:** when foveation is off, the foveated profile first (the tester's own remark: foveated is smoother and keeps the headset's fps at the cap). Foveation
  cuts the encoder's pixels by 3 to 3.5 times.
- The order of advice: profile, then resolution, then Hz (where the client allows it), then the game's own settings.

**What the loop needs:** the overrun count and the typical encode time in the record (9.1 step 1 and 9.1c A), the chosen size and Hz in the record (to be checked: the
`game_run` record has the display Hz; the chosen stream size per eye may need adding), and each client's golden size and offered rates from the views record
(`airframexr_views.json`).

**Clickable, stateless (owner, 2026-12-03).** The recommendation is a clickable proposal on resolution and Hz (the guard's existing Apply: it writes the setting). If the user
ignores it, the next session simply raises the same finding again: **the guard remembers nothing** across sessions, and compares nothing with the session before. The
"did it work" check is the next session's own verdict (clean = no finding). No history file, no suppression, no counter.

**No notice before the session** (owner, 2026-12-03: simple). **Open:** whether the Hz proposal is
shown at all for a client that offers only 100 Hz (the Vision Pro: then the resolution proposal only).

### 9.2 The headset's fps: three counters that disagree (same case)

With generation off: the host sends 55.6 fps, the headset's own tick counts say about 53.6 new frames per second (the `headset ticks` lines), ALVR's per-frame stat
reports (`client_fps`, `displayed_fps`) say 47-50, with 0 packets lost and at most 0.8 fps dropped by the client's queue. With generation on the ticks agree with the
stream (about 75). Reading: the tester's "5 fps lower" is most likely the stat reports undercounting, and the headset really shows about 54. Not proven (the visionOS
client was not read). **To do later:** use the tick counts, not `displayed_fps`, wherever the guard or a report quotes the headset's rate; ask testers which number
they read. The headset's repeat rule (rule 4) already uses the ticks.

## 10. Amendment 2026-12-03: every finding ends on a lever, and the frame path is a ledger

**Decided by the owner 2026-12-03 (10.8); nothing built.** Written from evidence already collected (the source is named on each line), for the implementation that follows the `refactor`
branch. The owner's two aims: findings the user can act on (nothing in the streamer changes a game's fps or latency directly; its big levers are the
**resolution**, the **refresh rate** and **frame generation**), and a firmer frame path now that the bitrate is constant by construction. What this section
changes in sections 3 to 9 is listed in 10.5; where the two disagree, this section is the newer reading. The points that were open when it was written are settled in 10.8.

### 10.0 What the guard is for [owner, 2026-12-03]

- **Performance is not traded for users who max.** The engine is tuned for a sound configuration; a maxed one is the guard's job (get the user out of it),
  not a state the frame path grows machinery for.
- **The setup the guard nudges to:** medium settings in the game, with DLSS Balanced where the game has it and ray tracing off (the owner plays with DLSS
  Quality himself: the recommendation is what behaves reliably, not what looks best on a 5090; the lists are in 10.9); a stream size equal to or slightly under what the headset can show; frame generation when
  the game goes under 70 fps or stutters.
- **And one Windows setting: hardware-accelerated GPU scheduling (HAGS) on** ("my telemetry proves it's always better in VR"). The guard reads it only
  when the game does not produce enough frames (10.10).
- **Field case, the owner's own:** SWGR (Unreal Engine 5) on the RTX 5090 at about 4K per eye, 80 fps without frame generation, 100 Hz. The guard warned (the
  built rule: the game below 0.9 x the display rate) on a session the owner calls a feat. A rule that fires on the recommended setup is wrong, not the setup.

### 10.1 The frame path, left to right

One frame per display period leaves the host (docs/ARCHITECTURE.md). On its way a frame passes eight stations; each has a depth, a rule for when it is full
or late, and a counter that already exists in the engine (`pipeline.rs` `stats_json`, `server_core`, the headset's reports):

| # | Station | Holds | When full or late | Counter | In the run record today |
|---|---|---|---|---|---|
| 1 | The game's release (shim) | one release per boundary (per 2 or 3 under generation), one frame in flight on the GPU | a game slower than a period free-runs; a standing queue skips one release (the gate) | `releases_late`, `gate_holds` | no |
| 2 | Intake queue (host) | 3 frames, in order | a fourth frame drops the oldest; under generation the newest wins; a queue standing 30 boundaries drops one | `superseded`, `intake_drains` | no |
| 3 | Boundary pick (clock thread) | one job per display period | nothing arrived: the boundary stays empty (generation: the game was late, nothing sent since 2.1.1 and a re-sent frame before; or a skip without a tracking sample) | `slots_empty`, `fg.repeats`, `fg.no_sample` | `host_repeats_typ`, `skipped` |
| 4 | Encoder mailbox | 1 job | the encoder still busy at the next boundary: the new job replaces the waiting one, whatever its kind | `encoder_overruns`, `fg.dropped` | no |
| 5 | Encoder thread | the generator's passes, the foveation pass, NVENC | (its time is station 4's cause) | encode p50 / p95 | yes |
| 6 | ALVR's video queue | 6 frames (`refactor`) | full: the frame is dropped and a key frame asked for | `server_core`'s dropped count, `idr_restarts` | no |
| 7 | The link | about 250 shards per frame at the owner's 275 Mbps | a lost shard loses the frame: a key frame request (no parity, no retransmit) | packets lost, the network part | yes |
| 8 | The headset | the decoder, two decoded frames, the pick | the pick drops the older frame (Vision Pro target pick: about 15 per 1000, 2026-11-26) | the decode part, frames dropped by its queue, repeated periods | decode and repeats; the queue's drops are in the log only |

**What the constant bitrate fixes** (NVENC CBR, VBV of 1.1 frames, a key frame capped at one frame's budget, the rate fill loop):

- Every frame carries about bitrate / Hz bits whatever is in it. So **after the encoder no station's work depends on the game**: the network and decode times
  are properties of the configuration (bitrate, link, headset). The owner's 24 field sessions read 5.9-8.2 ms and 3.9-7.0 ms across every game; lowering the
  bitrate from 275 to 150 Mbps moved both and nothing else (2026-11-26).
- **Before the encoder the work follows the pixels and the GPU's load, never the bits.** The bitrate is not a lever for stations 1 to 5, and the resolution is
  not a lever for station 7.
- A stream below the display rate also sends fewer bits than the setting (the budget is per frame): the Discord case sent about 160 Mbps of its 300 at 55 fps
  (300 x 0.55 = 165). A picture that stutters is also a picture encoded below its setting.

**The rule for a full station (proposal).** One rule at every station instead of one per station: the frame that loses is the one with the least new content,
a re-sent frame before a generated one before a rendered one, and **a rendered frame is never dropped for a generated one**. Stations 1 to 3 already follow it
(the gate loses nothing; in order, every rendered frame is shown). Station 4 does not (newest wins, a quarter of the game's frames lost in the Discord case):
9.1b is this rule applied there, and it stays behind a lab switch until its A/B. An encoder that cannot hold the period is not a regime to optimise; it is a
configuration the guard must get the user out of (10.5, the fate of 9.1c B and C).

### 10.2 What each lever buys, from the measurements we have

| Lever | The game (1) | The generator (5) | The encoder (4, 5) | The network (7) | The decode (8) |
|---|---|---|---|---|---|
| **Resolution** (the stream's size; the game renders the stream's density, `PipelineModel`) | SWGR on the 5090: 92.9 / 73.7 / 52.1 fps at the 1.3 sizing / Balanced / Sharp (2026-11-19): about 1 ms per Mpx per eye on top of 7 to 8 ms that do not move (with the presets' lab sizes, 3.2 / 6.2 / 11.7 Mpx) | output pass 0.04-0.06 ms per Mpx; the network is held at the reference density (1.66 ms per Mpx per eye, RTX 5090), so above Sharp it does not grow | lab, RTX 3080 Ti, generation on, idle GPU (2026-11-20): p50 about 2.2 + 1.2 ms per encoded Mpx, p95 about 6 + 1.7; a part that does not follow the pixels | none (the bitrate is in Mbps) | **not measured** at a constant bitrate (10.6 A) |
| **Encode profile** (foveated instead of the full frame) | none | none | 3 to 3.5 times fewer pixels | none | **not measured** (10.6 A) |
| **Bitrate** | none | none | none expected (not measured) | 7.6 -> 5.8 ms for 275 -> 150 Mbps: about 0.014 ms per Mbps on top of 3.6 ms (the owner's link) | 6.0 -> 3.9 ms: about 0.017 ms per Mbps (Vision Pro) |
| **Refresh rate** (a Quest; never a Vision Pro, below) | the target falls with it (x2: 50 fps at 100 Hz, 45 at 90, 36 at 72) | fewer outputs per second | the budget grows (10 -> 11.1 -> 13.9 ms), fewer frames per second | more bits per frame (+11 % from 100 to 90 Hz: +0.4 ms by the slope above) | the same (+0.5 ms) |
| **Frame generation** (off -> x2 -> x3) | the target is halved or cut to a third: headset repeats 38-52 % -> 0.3-2 %; total latency 86 -> 57 ms on a 73 fps game; under its x2 cap 15-31 % re-sent frames, 0.2 % at x3 (Valor Mortis) | its own GPU time | every display slot is encoded | none | none |

What the table says about the rules as written:

1. **Time is not exactly proportional to the pixels** (a fixed part: Sharp to Balanced is 0.53 of the pixels, proportional says 98 fps, SWGR gave 73.7; the
   GPU's load: the Discord case reads 3.7 ms on an idle GPU and 10.5 to 12.4 ms in the game at the same pixels). **The guard assumes it is anyway [owner,
   2026-12-03]:** the encode time is taken as a linear cost of the pixels, and the user iterates. A proposal that falls short is followed by another after
   the next session, on that session's numbers, until the finding is gone. No law more complex than that is built (10.4).
2. **The resolution is a lever for a station that is over its budget, not for the feel of a healthy session** (render scale 0.75 changed nothing in a session
   that held its rate, PERFORMANCE_FINDINGS "Tried and removed"). The guard proposes it only on a throughput finding.
3. **On a Vision Pro the refresh rate is not a lever** (owner 2026-12-03: 100 Hz is the measured sweet spot, the M2 is nudged to it, and it stayed at 100
   with the app set to 90, 2026-10-23). This closes 9.3's open point: no rate proposal is ever shown for a Vision Pro.
4. **The decode's measured lever is the bitrate**, and the built rule offers the sharpness preset first (`LighterStream`), which is not measured.

### 10.3 The rules, amended

**No finding without a lever.** A finding is raised only when a streamer setting moves it (Apply) or a named thing outside the streamer does (the Wi-Fi, the
NVIDIA App, the headset's tracking). A symptom with neither is a line in the log, not a footer. This extends the owner's "no dumb game column" to the whole report.

| Finding | Today | Amended | From |
|---|---|---|---|
| The game below its target | without generation the target is 0.9 x the display rate (90 fps at 100 Hz); generation on, or x3; the note "nothing in the streamer makes the game faster" | **Without generation the target is 70 fps** (10.0; 0.9 x the rate where that is lower, a 72 Hz Quest), judged on the average **[owner, 2026-12-03]** ("or stutters" is the stutter finding as built, 10.8 point 11; no rule on dips is added); between 70 fps and the display rate nothing is raised. With generation on the target stays 0.9 x its cap. Actions: 1. generation on, or x3 (a certain effect: it divides the target). 2. **a smaller stream** (the game renders fewer pixels), only when the game is GPU-bound (below): the headset's own size first when the stream is above it, else one step. 3. on a Quest, the next lower offered rate. The note goes: it is wrong; the game's column is the list of 10.9 for the case | SWGR (both ways: 80 fps is not a finding; the size moves the fps); the fixed regimes |
| Frame generation cannot keep up | the edge synthesis, then x2, then a lighter stream | unchanged; with losses at the encoder mailbox the encoder is judged first (9.1) | 9.1 |
| The encoder over its period | a lighter stream | 1. the foveated profile when the full frame is on. 2. the size: on a Vision Pro one preset down (a step is about half the pixels, so one or two sessions), with a typed size the linear rule of 10.4. 3. on a Quest the highest offered rate that clears it. 4. x3 instead of x2 **only if 10.6 B shows the encode time follows the GPU's load** | the lab's table; the Discord case |
| The headset repeats on a full stream; stutter with the game holding | the bitrate a fifth lower, the Wi-Fi | unchanged | 2026-11-26 |
| Latency, the network part and spikes | the bitrate (proportional), the Wi-Fi | unchanged; the fixed 3.6 ms means the proposal undershoots on a good link, and the next session corrects it | 2026-11-26 |
| Latency, the decode part | the sharpness preset, then the bitrate | **the bitrate first** (0.017 ms per Mbps), the size second and only once 10.6 A has a number for it | 2026-11-26 |
| Latency, the total above 85 ms with every part inside its limit | a warning with the note "most of it is the game" | **[owner, 2026-12-03]** no footer and no notification, the log line stays: nothing in the streamer moves it. The one case with a lever is a game free-running below the display rate without generation (86 -> 57 ms), and the first row already raises it. The total stays a line of the report when a part is over | the lever rule; Mortal Shell 2 at 77 ms |
| Tracking drop-outs, Smooth Motion, the compatibility mode (category 9) | as built / as planned | unchanged: each has an action | |
| CPU and memory (categories 3 and 4) | advice for the game's own settings | **category 3 is not a finding of its own: it is what picks the lever** in the first row (GPU-bound: the smaller stream helps; CPU-bound: only generation does). Category 4 goes: paging and RAM have no lever; VRAM returns only with a field case | the lever rule |
| Considered and not added: the realtime GPU class refused | a WARN in the log | no rule: the class was granted in 156 of 156 statistics windows of the field logs read for it (the owner's 5090, the Enshrouded tester, a Quest session; 2026-11-20 to 11-30), so there is no field case. The WARN stays in the log for the day one appears | class 0: stream 70-86 fps, 25 % holes (2026-10-23) |

**GPU-bound or not, without new data first.** Hypothesis to check on the records we have before any engine change: the session's encode median over the
wizard's idle-GPU encode median (the wizard's result file has it with its encoded size, `Wizard.cs` `encode_p50` / `enc_size`; a stream changed since
the wizard ran is scaled by its pixels, or the ratio is not computed). The Discord case reads 12.2 / 3.7 = 3.3; a session with
room on the GPU should read near 1. If the owner's 24 records and the lab's saturated runs (`e2e_nsizeL_sat_*`) separate on it, the ratio is the selector and
the GPU-load average of section 5 is not needed. If they do not, that average is the one gap of section 5 that earns its engine change, because it picks the lever.

### 10.4 The size proposal: 9.3's linear rule, kept [owner, 2026-12-03]

**Encoding is assumed a linear cost of the pixels; the user iterates.** Stateless, clickable, one proposal a session: when the next session still shows the
finding, the same rule runs on that session's numbers and proposes again. An earlier draft of this section replaced 9.3's rule by one with a fixed part
(pixels x (0.9 P - a) / (p95 - a)); it is withdrawn: one more constant to measure per PC for a step the loop takes by itself.

- **The rule is 9.3's, unchanged:** pixel scale k = 0.9 x P / p95, the per-axis scale its square root, rounded down to a multiple of 16, nothing when
  k >= 1. The wizard already scales by the square root of the same ratio (`WizardModel.cs`, "encode time follows the pixel count"): one function for both,
  so the two cannot drift apart.
- **A stream above the headset's own size is first brought back to it** (10.0; the Discord case's 4096 x 3840 on a 3648 x 3200 Vision Pro). Only on a
  finding, as 9.3 decided: no alert for the configuration alone.
- **A Vision Pro whose size follows the presets** takes the preset the rule's size falls on or under (the foveated profile first, then Sharp -> Balanced ->
  Performance): the presets are the sizes it has. This is what `LighterStream` does, one preset at a time.
- Already in the record, so nothing to add for it: `pipeline.stream_eye`, `encoded`, `game_render`, `foveated` (9.3 lists the size as "may need adding").

### 10.5 What this changes above

- **Section 3, categories:** 3 becomes the lever selector, 4 is dropped, the others stand. **Section 4:** the table of 10.3 replaces the rows it names.
- **Section 5, the gaps:** the list shrinks to two engine asks. (a) **The ledger**: the counters of 10.1 that are not in the record (`superseded`,
  `intake_drains`, `encoder_overruns` split by the kind of frame lost, `fg.dropped`, the video queue's drops, key frames sent, the headset queue's drops) and
  the boundary count, written once at the end of the run. They are atomics that exist; nothing is added per frame, so M1 has nothing left to measure for them
  and there is no user-facing logging switch. This is 9.1 step 1, widened from one counter to all of them: frames in = frames shown + the losses, each loss
  named by its station. (b) **Category 9's bit**, as planned. Dropped: network and decode p95 per window (the spikes rule covers the first; under a constant
  bitrate the decode median is stable), paging. The GPU-load average only if the selector of 10.3 fails.
- **With the ledger the cause is counted, not inferred**: the first-failing-stage walk of section 2 stays for the stations that have no drop (the game below
  its target, latency), and for the others the cause is the station where the frames were lost.
- **9.1** stands, step 1 becoming the ledger. **9.1b** is 10.1's rule at station 4, and by 10.0 it is built only if the ledger shows rendered
  frames lost there in sessions at the recommended setup (a load spike in a sound configuration); for a maxed configuration alone it is not (lab switch and A/B if built). **9.2** stands.
- **9.1c A** (the typical encode time) is the record's `encode_p50_ms` already; what is left is to leave the backgrounded windows out of it.
  **9.1c B (planned drops) and C (the send lead) are withdrawn**: B is a cadence that follows the load, which is what the 2/3 rate, the uncapped mode and the
  Auto controller were removed for (a rate that is not a whole fraction of the display's has no fixed pattern on the boundary grid); C reopens the 1.5.1 lock
  for a state the guard should end, and the early hand-over showed that a narrower spread on the host does not reach the headset. With them go T3's third
  policy and T6. **9.1c D** (the backgrounded headset) stands as its own small item; the guard's part is not to judge those windows. T0 and T1 wait for 10.6 B.
- **9.3** stands whole, its linear size rule included (10.4); added: a stream above the headset's size goes back to it first, and the rate is never
  proposed for a Vision Pro.

### 10.6 What the 2026-12-03 headset session can add, without a build

The session's purpose is the `refactor` branch (docs/REFACTOR_TESTING_PLAN.md on that branch); these ride on the same bundle, after its planned order (1 2 1 2, then 5).

| | What | Cost | Gives |
|---|---|---|---|
| A | Nothing new to do: play scenario 5 at the same spot as scenario 1, then read `enc p50 / p95` and `decode` of 5 against 1 | none | the two numbers 10.2 lacks: encode and decode time per encoded Mpx at one bitrate, under a real game's load on the 5090 (the full frame against the foveated one, same eye). Not needed for the size rule any more (10.4: linear, the user iterates); it still says whether the size is a lever for the decode at all |
| B | At the end of a scenario 1 run, at a GPU-heavy spot: x3 with the streamer's button for 2 minutes, then back to x2 | 4 min | whether the encode time follows the GPU's load (`encoder:` and `frame generation perf` lines, 10 s each): decides x3 as an encoder action, and whether 9.1c's T0 / T1 are worth a lab day |
| C | Optional: one more start of scenario 1 one sharpness preset down, same spot | 5 to 10 min | the guard's own Apply measured end to end (game fps, encode, decode); only worth it where the game sits at its cap or the GPU above 90 % |
| D | At the end of a run: the headset's Home for about 25 s, then back | 1 min | what the new send path does with a headset in the background (the 6-frame queue, key-frame requests, Mbps) and how fast the picture returns: the baseline for 9.1c D, and the queue row of PLAN_REFACTOR_LIVE_TESTS section 5 |

**Not tonight, already answered** (so nobody spends headset time on them): a bitrate step (275 against 150 Mbps, 2026-11-26: the numbers of 10.2); 90 against
100 Hz on the Vision Pro (10.2, point 3); packet pacing and intra refresh (out of the session by decision: frame-level pacing was a dead end, an open defect in
the loopback); a second send queue (0.013 ms a hop); the GPU scheduling class and HAGS (class 0 and HAGS off both worse, 2026-10-23); a smaller network input
(below 0.5 it loses to edge); the link load as bitrate over throughput (removed 2026-12-01); the just-in-time release (parked twice); newest-wins and
drop-before-encode (15-30 % of frames lost); debug logging on for the overrun count (it changes the A/B, and its cost was 4.6 ms of send delay when last measured).
**Not tonight, needs a build:** the ledger, 9.1c D.

### 10.7 Order (replaces section 8 for what is left; all of it after the `refactor` branch is debugged)

1. From tonight's logs: 10.6 A and B, into 10.2.
2. GUI only, no engine: the selector check on existing records (10.3); the rules of 10.3 and 9.3's size rule in `VrGuard.cs`, one function with the
   wizard; the Discord record and the owner's clean ones as `vr_guard_check.py` cases; a first real session with the footer, Apply and the notification.
3. Engine, one ask: the ledger and category 9's bit, with the IPC and record changes they need.
4. Lab: 9.1c D; 9.1b only if the ledger's field counts ask for it (10.5).

### 10.8 Decisions [owner, 2026-12-03: "go with your recommendations"]

1. **A game without frame generation is a finding below 70 fps on the average** (0.9 x the rate where that is lower), not below 0.9 x the display rate. No
   rule on dips is added (point 11).
2. **The total latency alone raises nothing in the footer**; the finding is logged as today, so a tester's zip still shows it. The parts keep their limits.
3. **9.1c B (planned drops) and C (the send lead) are withdrawn. 9.1b is parked**: built only if the ledger shows rendered frames lost at the encoder
   mailbox in sessions at the recommended setup.
4. **The engine is opened once, for the ledger and category 9's bit together** (10.5; approved as one change to the host's run record, the shim's VR guard
   bits and the IPC version, after the `refactor` branch is debugged). Anything beyond those two is asked again.
5. **GPU-bound or not: the encode ratio is checked first** on the owner's 24 records and the lab's saturated runs (no engine change). Only if it does not
   separate them does the GPU-load average join the change of point 4.
6. **The guard nudges on a symptom only**, never on the configuration alone (9.3 stands). When it does, the proposal lands on the recommended setup of 10.0:
   a stream above the headset's size goes back to that size first, and the game's column is the list of 10.9 for the case (GPU-bound, CPU-bound, or the short one when the guard cannot tell).
7. **No rule for a refused GPU class** (granted in 156 of 156 field windows).
8. **The game's column is one line with a link** (10.9): "Optimize your in-game settings (more details here)". The advice itself is general good
   practice for VR games and lives on a page of the repository, not in the window: the UI stays minimal. This replaces the 2026-12-01 rule "a game column
   only where the advice is specific", and the per-case lists an earlier draft of 10.9 put in the report.

9. **HAGS is read only when the guard finds the game does not produce enough frames** (10.10), and then one line recommends trying it on. No finding
   of its own. The only state the guard raises without a symptom stays Smooth Motion (it breaks VR mods outright).

10. **Encoding is a linear cost of the pixels, and the user iterates** (10.4): 9.3's size rule is kept as it is, no law with a fixed part or a load term.
11. **Stutter is judged on what the record measures, nothing else**: the percentiles it already has (the worst tenth of the 10-second windows for the
    headset's repeats and for the game's rate, the p95 of the latency against its median, the encoder's p95). The stutter finding stays as built (section 3);
    no new detector, no new data. Known and accepted: a game without generation between 70 fps and the display rate is not judged for stutter (its typical
    window already repeats more than the finding's 10 %).

### 10.9 The game's column: one line and a link [owner, 2026-12-03]

- **In the report**, next to a finding whose cause is the game (below its target, or stutter where the game dips), under the heading "The game": the one
  line **"Optimize your in-game settings (more details here)"**, "more details here" a link that opens the browser. No list, no button, nothing per game.
- **The link**: `https://github.com/jfbobier/AirFrameXR/blob/main/docs/GAME_SETTINGS.md` (one constant in the windows' code, next to the other links). It
  resolves once this branch is `main`; the page is written (`docs/GAME_SETTINGS.md`).
- **The page**: the recommended setup of 10.0 (Medium, DLSS Balanced, ray tracing off, a stream at or slightly under the headset's size, frame generation
  under about 70 fps or on stutter), the things to try when the graphics card is the limit, when the processor is, and how to tell which (one step down in
  resolution: the frame rate moves or it does not). The owner's practice and what hardware guides agree on; nothing in it is measured by us.
- **What this takes off the guard**: the report no longer needs to know whether the game is GPU-bound to word the game's column (the page covers both). The
  selector of 10.8 point 5 is still needed for the streamer's own action in the first row of 10.3 (a smaller stream helps only a GPU-bound game).
- The first row of 10.3 and 10.8 point 6 read "the list of 10.9": that is now this line and its link.

### 10.10 Hardware-accelerated GPU scheduling: a line of the game's finding [owner, 2026-12-03; windows only, no engine change; not built]

- **Trigger [owner].** Only when the guard finds that the game does not produce enough frames: the findings whose cause is the game (below its target, or
  stutter where the game dips), the same ones that show the game's column of 10.9. Then, and only then, the windows read whether HAGS is off; if it is, the
  report recommends trying it on. A session where the game holds its target raises nothing about HAGS, whatever its state: no finding of its own, no footer
  for it alone, no notification.
- **Evidence.** The owner's measurements across many games, UEVR titles among them: always better on, whatever the advice of two years ago said (turn it
  off for VR). The one A/B written down in numbers (RTX 5090, Vision Pro, Gears of War: E-Day, 2026-10-23, the realtime GPU class in both arms): with it off
  the headset's holes rose from under 1 % to 5-11 % of the periods per 10-second window, the run record's repeated periods from 1.5 % to 7.6 %, the stream
  at 90-97 fps instead of about 99.
- **Reading it.** Registry `HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers`, value `HwSchMode` (2 = on, 1 = off; 1 is what the 2026-10-23 off run
  read). No value, or any other: unknown, no line. Nothing in the host, the shim or the record changes; it is a `Context` field of `VrGuardRules`, as Smooth
  Motion's flag is.
- **The line.** In the report, under the game's finding, heading "Windows": "Hardware-accelerated GPU scheduling is off. Try it on: in our measurements
  across many games it was always better in VR. Settings > System > Display > Graphics > default (or advanced) graphics settings, then restart the PC." Not
  clickable: a machine-wide setting behind an administrator prompt and a restart, which the streamer does not write. The footer keeps the game finding's own
  sentence.
- **To check when it is built:** the Settings path's wording on Windows 10 and on Windows 11 24H2 / 25H2; a PC where the value is absent; `vr_guard_check.py`
  cases (the game below its target with HAGS off, on and unknown; the game at its target with HAGS off: silent); a laptop with two GPUs.
- It joins step 2 of 10.7 (the windows only).

## Appendix: what the probe's sources cost (measured for the Black Box, 2026-10-30)

Kept from the retired Black Box's plan (`docs/permanent_record/TELEMETRY_PLAN.md`) for the gaps of section 5. "The probe" was the Black Box's separate sampling
process (`perfcore.dll`), removed in 1.5.4.

### What the sources cost (3080 Ti laptop, driver 617.42, idle desktop)

| Source | Result |
|---|---|
| NVML utilization, clocks, power, temperature, memory, P-state, encoder / decoder util | 0.1-0.6 us per call |
| NVML clock-event reasons | 2.4 us |
| NVML encoder stats | 6.9 us (reads 0 sessions, 0 fps with no encoder running: not yet seen under load) |
| **NVML PCIe throughput** | **about 30 ms per call** (it measures over a window): own thread, never in the tick |
| **NVML stalls** | any call can block 0.4-1.3 s now and then (seen about once per 15-60 s, whichever call was running): the probe lives on its own thread |
| NVML fan speed, process utilization | not supported / error on this card (process utilization err 6-7) |
| Windows CPU, RAM, faults, NIC | about 2 ms per tick |
| `GPU Engine` counters | 362 instances in total, 90 ms for one full read; **about 0.25 ms per instance** (75 instances = 19 ms): filter by process id |
| Probe process CPU | 1 Hz with 75 engine instances 3.0 % of one core; 5 Hz 11.7 %; 5 Hz without PCIe the same (PCIe is not the cost); engine counters are the cost |

Not usable: a `Thread.Sleep(10)` jitter probe in the probe process (15.6 ms timer granularity without `timeBeginPeriod`, p50 5.6 ms late).

### What the probe does to the stream

Lab scenario `e2e_openxr_probe` (1800 frames at 90 Hz, mock client on the same laptop), probe started on the builder as a separate process during
the run (`Win32_Process.Create`: a process started over ssh dies with the session, the first attempt at this test measured nothing).
3 runs per condition, counterbalanced order OFF L0 L1 L1 L0 OFF OFF L1 L0 (medians of the 3 runs):

| Condition | client p95 | client p99 | client max | late frames | host vsync p99 | intake p99 |
|---|---:|---:|---:|---:|---:|---:|
| OFF | 12.58 ms | 21.94 | 23.16 | 2.85 % | 11.38 | 25.03 |
| L0: 1 Hz, no engine counters | 12.63 | 21.63 | 24.19 | 2.70 % | 11.42 | 24.45 |
| L1: 5 Hz, 75 engine instances, CSV flushed every tick | 12.83 | 22.20 | 27.30 | 3.30 % | 11.44 | 24.95 |

Reading (practical effect threshold from the plan: p99 +5 % or late frames +0.5 point):
- **L0 is invisible** next to the run-to-run noise (OFF alone spans p99 21.8-22.0, late 2.3-3.0 %).
- **L1 is below the threshold on p99 (+1.2 %) and late frames (+0.45 point), but p95 (+0.25 ms) and max (+4 ms: 27.3, 24.0 and 27.8 against 23.1-23.7) are consistently higher in all three runs.** On this laptop, with the mock client on the same CPU, 19 ms engine-counter bursts every 200 ms are the likely cause (untested: not isolated from the per-tick flush).
- Consequence for the design: the engine counters read at 1-2 Hz and only for the named processes, the other counters may run at 5 Hz; a batched raw-PDH query (one `PdhCollectQueryData` for all instances) is the only optimisation worth trying, and only if the 1 Hz engine cost shows up.
- Not measured: the telemetry build against the release build on the same scenario (the engine's own per-frame CSVs cost), the 5090, a real headset.
