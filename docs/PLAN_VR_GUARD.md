# Plan: the VR guard, from one check to a diagnosis after every session

Status: **steps 2 and 4 built 2026-12-01** (the detector on today's data and its UI, `tools/gui/VrGuard.cs`; checked by `harness/vr_guard_check.py`, not yet in a
real session); steps 1 and 3 (the cost measurement, the engine's gaps) and the thresholds' calibration are plan. The owner reviews the thresholds. Owner decisions marked **[owner]**; everything else is a proposal.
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
in the headset itself (we own the clients; the host's message channel to our app exists, `headset-view-message.patch`). If M1 needs an opt-in, the nudge is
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

**Field case.** RTX 5090, Vision Pro, 3648 x 3200 foveated, 100 Hz, 300 Mbps, edge, game GPU-bound (GPU 90-94 %). Frame generation x2 delivered 75 fps, not 100;
with generation off the stream was 55 fps and the headset's stat reports said 47-50.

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
Enshrouded or a GPU-saturating scene, x2 at 100 Hz, 3648 x 3200 foveated, 300 Mbps).

### 9.2 The headset's fps: three counters that disagree (same case)

With generation off: the host sends 55.6 fps, the headset's own tick counts say about 53.6 new frames per second (the `headset ticks` lines), ALVR's per-frame stat
reports (`client_fps`, `displayed_fps`) say 47-50, with 0 packets lost and at most 0.8 fps dropped by the client's queue. With generation on the ticks agree with the
stream (about 75). Reading: the tester's "5 fps lower" is most likely the stat reports undercounting, and the headset really shows about 54. Not proven (the visionOS
client was not read). **To do later:** use the tick counts, not `displayed_fps`, wherever the guard or a report quotes the headset's rate; ask testers which number
they read. The headset's repeat rule (rule 4) already uses the ticks.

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
