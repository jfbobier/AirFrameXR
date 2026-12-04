# What to measure in a live test: the `refactor` branch against 1.5.4

**CLOSED 2026-12-04.** The headset session of 2026-12-03 and the lab's batches of 2026-12-03/04 (RTX 5090) settled every switch this plan lists;
the branch is `1.6`. Kept: the camera turn from the network's fields, the precise release, the 6-frame video queue, the host without its sender
stage, constant bitrate. Removed with their code: the layer rectangle, packet pacing, intra refresh, the direct output, the prep reuse, and every
way-back variable. The scenario files (`tools/live_test`) and `harness/refactor_ab.py` went with them. Results: `docs/progress.md` and
`docs/PERFORMANCE_FINDINGS.md` ("Tried and removed"). What follows is the plan as it was written.

Written 2026-12-02, when the branch had only been checked on the laptop (compile, link, unit tests, the loopback replay, a Windows build) and,
for its first two engine commits, in three lab runs on the RTX 3080 Ti. Nothing here is a result. It says what each change is expected to do, which number shows
it, and where that number comes from, so a live session answers a question instead of producing an impression.

**2026-12-04:** the shim's layer rectangle, packet pacing and intra refresh named below were removed with their code (owner; docs/PERFORMANCE_FINDINGS.md,
"Tried and removed"). Their rows are kept as written.

**The baseline is 1.5.4 pre-release 1** (tag `v1.5.4-pre.1`, the build installed for play): same PC, same headset, same game and spot, the
release flavour, the two builds interleaved (A B A B, 10 minutes each), never one evening against another.

## 0. The live session on the 5090: five scenarios (2026-12-02)

The switches of section 5 were cut down with what the lab and the field logs already say, so a headset evening answers a few questions
instead of a dozen. One file per scenario, `tools/live_test/*.bat` (in the personal zip: `extras\`): it sets the streamer's environment
for that start, starts AirFrameXR and writes the scenario into `logs\live_test_scenarios.txt`; the host logs the switches in force
(`effective configuration`, with `AIRFRAMEXR_LIVE_TEST=<scenario>`).

**Settled without a headset A/B:**

| Switch | Decision | From what |
|---|---|---|
| Optical flow under the neural synthesis | **does not run** (the camera turn is measured from the network's fields); no A/B scenario, only a way back if turning looks wrong | The flow's vectors never reach the picture under neural (code). Its cost is measured: 2.04 ms of a pair at 2496x1120 and 2.56 ms at 3520x1600 on the 3080 Ti next to 5.13 ms for the network, 1 to 2.2 ms on the 5090. The early hand-over experiment (2026-11-25, 5090 + Vision Pro) took that work out of the first output's slot: outputs later than a period 4.0 -> 0.7 %, encoder thread 6.3 -> 3.4 ms, and nothing the headset counts moved; on the 3080 Ti the same gave 87.9 -> 90.0 fps. So it is pure cost, it matters on weaker GPUs, and on the 5090 no headset number is expected to move: what is left is whether the new measurement is right, which scenario 3 isolates and the judge's stick-turn rows measure |
| Network prep reused at x3 | on, no scenario | an exact reuse of identical inputs; only x3 runs it; the judge compares pictures |
| The shim's layer rectangle | **off by default** (`OVRSHIM_LAYER_RECT=1` turns it on in the lab) | field logs, 222 multi-layer layouts of 7 games (UEVR menus and cutscene screens, Enshrouded's HUD): the quads cover 41 to 100 % of an eye (median 54 %), the one small HUD has 5 quads (the path takes 4). It would run on a quarter of the layouts and save at most a tenth of a sub-millisecond pass there |
| The shim's precise release | on, no scenario | it shortens the age of the game's pose by 1 to 2 ms; the just-in-time measurement (2026-11-26) showed that pose age is not what the headset's figures show. Lab A/B with the probe. Way back by hand: `setx OVRSHIM_PRECISE_RELEASE 0`, restart Steam and the game |
| Video queue of 6 frames | on; back to 1024 only in the reference scenario | it acts only in a stall: the lab's stall scenarios judge it |
| A second queue behind the host's sender | **settled, nothing to test**: the host's own sender stage is gone (no switch; every scenario runs without it), ALVR's queue and send thread stay | the removed hop measured 0.013 ms at the median and under 0.1 ms at p99 in three lab runs (PERFORMANCE_FINDINGS, "Tried and removed"): a queue hop is not a latency item. The remaining one keeps the socket sends off the encoder thread |
| Packet pacing | off, not in the session | frame-level send pacing gave no visible gain (PERFORMANCE_FINDINGS, "Tried and removed"); one open defect in the loopback; lab first |
| Intra refresh | off, not in the session | each headset's decoder has to recover without a key frame; the mock headset first |

**The scenarios** (same game and spot, generation x2 neural, 5 to 10 minutes each, order 1 2 1 2, then 5; 3 and 4 only on a symptom):

| File | Switches | Answers |
|---|---|---|
| `1_new_paths.bat` | none: every new path on | does the build work as a whole |
| `2_old_paths.bat` | `AIRFRAMEXR_FG_TURN_SOURCE=flow`, `AIRFRAMEXR_FG_NEURAL_PREP_CACHE=0`, `AIRFRAMEXR_FG_DIRECT=0`, `AIRFRAMEXR_VIDEO_QUEUE_FRAMES=1024` | the reference inside the same build; a fault in 1 and in 2 is in what has no switch (the send path, the statistics, the exit, the shim) |
| `3_old_camera_turn.bat` | `AIRFRAMEXR_FG_TURN_SOURCE=flow` | is a stick-turn fault the new measurement |
| `4_old_output_pass.bat` | `AIRFRAMEXR_FG_DIRECT=0` | is a generated-frame fault the direct output; the edges side by side with 1 |
| `5_qp_map.bat` | `video.encode_profile` = `qp-map` (1 to 4 put the previous profile back) | section 4: does the headset decode the whole frame in time, is the picture at least as good |

What to look at in each: `tools/live_test/README.txt` and section 5 below.

## 1. What the branch is trying to do

Most of it is meant to change nothing a user sees: dead code removed, files split, ALVR's code taken into the repository and cut down to what
the streamer uses. For those the question is "is anything worse?", not "is it better?". A smaller part is expected to improve a number, and
two things are new and have to earn their place.

| Group | Changes | The question |
|---|---|---|
| A. Neutral by intent | the engine's dead code, the IPC fields (version 41), `main.rs` / `nvh.cpp` / `Common.cs` / `lib.py` splits, the renamed build scripts, ALVR in `alvr/` and pruned, the encoder in `nvenc/encoder`, constant bitrate only | no number worse than the baseline beyond the run-to-run spread |
| B. Expected to improve | section 3 | does the number move, by how much |
| C. New | the `qp-map` encode profile (section 4) | is it at least as good as the warp where it matters |
| D. Built without a measurement (owner, 2026-12-02: "go with all the proposals, we aim at best performance, we'll debug and verify as a whole") | section 5 | does it work at all, then does the number move; each has a switch that goes back |

## 2. Group A: nothing may be worse

The spread first: two runs of the baseline against each other give the noise. A difference smaller than that is not a finding.

| What | Number | Source |
|---|---|---|
| Frames reach the headset | displayed fps, repeated display periods (%) | the run record (`config\games.json`, event `game_run`), the VR guard's footer |
| Latency | total and its parts: game, encode, network, decode, queue (ms) | run record, `status` event every 10 s |
| Encoder | encode p50 / p95 (ms), Mbps produced against the setting, rate fill factor | the `encoder:` line every 10 s in the run log, `encoder_stats` |
| Frame generation | stream fps against the display rate, synthetic share, flow / neural / output pass ms, errors | `fg_perf` event, the `frame generation` log lines |
| Pacing | late frames, the longest gap, the latency's drift over the run | lab: `e2e_openxr_probe`, `e2e_baseline`, the pacing scenarios |
| First connection | one attempt, no ERROR line, the negotiated stream (size, rate, gamma, foveation) equal to the baseline's | `AirFrameXR.log`, `nvenc_config` event |

What only a real session can break, and nothing on the laptop covered:

- **The first Windows build.** Every renamed or rewritten script runs for the first time: `run.py build vdxr neural host shim probe mirrordesktop gui package`,
  both flavours, then `bundle.py`. The file list of the zip must equal 1.5.4's.
- **Real headsets.** The wire was proven by serializing every packet before and after, and by the mock headset; a Vision Pro and a Quest 3 have
  not connected to this code. Check the handshake, controllers, haptics, the recenter key, a reconnect after sleep.
- **Audio.** Game audio capture and the microphone: their crates lost dependencies (the Linux and Android parts, unused features).
- **The shim with version 41 of the IPC block** against a game started before the streamer, and a game that submits several layers.
- **The windows.** Settings and the wizard write through one implementation now; six differences between them were kept on purpose (the commit
  message of `bd84460` lists them). The Game statistics window lost a chart that never had data. Closing the streamer from the launcher,
  Advanced and the FOV panel is asynchronous.
- **A fault.** A panic or an audio error in ALVR's code is logged; it no longer opens a message box. Provoke one (unplug the audio device).

Lab, before any headset: `run.py all` (104 scenarios), `host_tests.py` (52 + 1 expected), the uitest checks, `test-zip`. Open on the baseline too,
so not a regression if they still fail: `session_compile_check` (4 mismatches), `mask_compile_check` case `quest3_mask`.

## 3. Group B: where a number should move

Each line is a prediction. The estimates are from reading the code, not from a measurement.

| Change | Expected | Number, and how to read it |
|---|---|---|
| The benchmark's statistics window no longer fills in normal sessions | the host's memory stops growing: about 17 MB per hour less at 100 fps (estimate) | `memory:` line every 30 s (`private_mb`): slope over a 1 h session, both builds |
| The foveation pass makes no texture it never reads; the generator keeps 3 frames, not 4, and no raw flow / cost copies | less VRAM: about 190 MB for the foveation textures at the Vision Pro's size (estimate), one stream frame for the generator | `memory:` line (`host_vram_mb`) with a game running, generation on, both builds |
| The flow engine no longer writes a cost output; two copies per pair are gone | flow pass a little shorter | `fg_perf` `flow_ms_avg`; the lab's `fg_cost`. Lab so far, this branch only: 2.04 ms at 2496x1120, 2.56 ms at 3520x1600 (3080 Ti); the same two scenarios on 1.5.4 are owed |
| A late camera-turn correction of a pair that is no longer shown does not redo its flow and its network run | fewer long encodes while turning with the stick | `encoder_stats` encode p95 / p99 and `cam_turn.corrections` during a stick-turn passage (Hellraiser, Gears) |
| The camera turn's measurement allocates nothing and converts half floats without libm | CPU of the measurement down from 0.35-0.9 ms | `cam_turn.cpu_ms` in the generator's stats |
| The pipeline's counters are built once per 2 s, not on every pass of the main loop; the encoder lock is taken once per window | less host CPU, fewer waits of the main loop on the encoder | the host process's CPU time over 10 minutes of streaming (Task Manager / `Get-Process`), both builds |
| `ffr_gpu_ms` is the foveation pass's GPU time (it was always 0) | a plausible value, about 0.1 ms | `encoder_stats.ffr_gpu_ms`, the run record's `ffr_ms` |
| The mirror's idle colour default equals the host's | between games the mirror's background is transparent on an install without a saved colour | look: a fresh `config\` folder, no game running |
| An unused picture is no longer embedded in every program | the zip about 7 MB smaller | the bundle's size |

None of these is large. If the memory slope and the VRAM do not move, the estimate was wrong, not the measurement.

## 4. Group C: foveation by the QP map only (`qp-map`)

The profile sends the whole frame (no warp) with the QP map and the mask. It moves bits, not pixels: the encoder and the headset's decoder
work on every pixel. The comparison is with `foveated` at the same eye size, bitrate and rate.

| Question | Number | Pass |
|---|---|---|
| Does the encoder keep up? | encode p50 / p95 (ms), slices per frame (3 strips on the 5090) | p95 inside the frame period with the game's GPU load; the lab's 3080 Ti has one engine, judge there at 1760x1600 or smaller |
| Does the headset's decoder keep up? | decode ms, decoder queue ms, displayed fps | Vision Pro: decode under the VR guard's 10 ms limit; Quest 3: under 15 ms. This is where the full frame is most likely to fail |
| Does the bitrate go where it should? | Mbps produced against the setting, rate fill factor; the QP map's histogram | the stream fills the setting; lab `e2e_qpmap_only` (the map equals the port, the hidden blocks decode black) |
| Is the picture at least as good? | the owner's eyes: centre sharpness, the edge, the mask's corners, motion | no visible loss in the centre; an edge that is softer but not blocky |
| Latency | total and network part | not worse than `foveated` (the frame is larger on the wire only if the edges keep bits) |

If the edge keeps too many bits, the first thing to try is a larger edge delta (`QP_MAP_EDGE_DELTA`, +6 today, chosen for a frame the warp had
already shrunk). Lab pair: `e2e_qpmap_only` against `e2e_qpmap_mask_fill`.

Constant bitrate only (the adaptive mode removed): nothing to gain, one thing to confirm: the setting reaches NVENC at the first frame of a
connection and again after the streamer's bitrate Apply, and the `encoder:` line shows it.

## 5. Group D: built without a measurement, and what to look at first

Everything in this section was written from reading the code and compile-checked; none of it has run on a GPU, in a game or with a headset.
The order below is the order to test in: a row that fails is switched back (the variable in the third column, set before the streamer or the
game starts) and the session goes on, so one fault does not hide the others. A row passes when its first-look symptom is absent and its
number is not worse than with the switch back, on the same build.

**Step 0: does it start.** One game, frame generation x2 neural, foveated: a picture in the headset, `frame generation` lines without errors,
no ERROR in `AirFrameXR.log`. If the picture of generated frames is wrong, go back one switch at a time in this order: `AIRFRAMEXR_FG_DIRECT=0`,
`AIRFRAMEXR_FG_TURN_SOURCE=flow`, `AIRFRAMEXR_FG_NEURAL_PREP_CACHE=0`.

| Change | Look at first | Way back | Then the number |
|---|---|---|---|
| Camera turn measured from the network's fields, no optical flow under neural | `flow_runs` near 0 and `cam_turn.from_fields` near `pairs`; turning with the stick (Hellraiser, Gears): corrections on every pair or a doubled turn = a sign or scale error in the record | `AIRFRAMEXR_FG_TURN_SOURCE=flow` | `flow_ms_avg` (now prep + record pass) against 2.04 ms / 2.56 ms on the 3080 Ti; encode p95; `cam_turn` measured / doubtful / corrections in the same proportions as with `flow`; `wait_ms` is expected to rise (it now includes the network) |
| Network prep reused for the second output at x3 | x3: `neural.prep_reused` = 1 per pair; a wrong second generated frame = a stale prep | `AIRFRAMEXR_FG_NEURAL_PREP_CACHE=0` | `neural.ms_avg` at x3 |
| Generated output drawn straight into the foveated encoder input | `direct.outputs` follows the outputs, foveation time near 0; generated frames only bent or shifted = the mapping; the mask's corners black; shimmer at the edges against `0` (one bicubic evaluation per foveated pixel instead of a bilinear tap of the full-size output) | `AIRFRAMEXR_FG_DIRECT=0` | `synth_ms_avg` + `ffr_gpu_ms` per output, encode p95 |
| The shim's layer rectangle for a HUD or menu over the world (off by default since the field-log count of section 0; lab: `OVRSHIM_LAYER_RECT=1`) | the rectangle's edge over a textured background, old pictures inside the rectangle, its place per eye, a HUD at the frame's edge; the `frames` line's three counters | unset or `0` (game's environment) | `last compose+GPU` with the HUD shown, both ways |
| Last good pose on a failed pose read | the `frames` line: `pose reads answered with the last good pose` stays near 0; no jump of the view to the origin | none | - |
| The shim's precise release | `pacing:` line: late releases not higher; one core's use by the game process (the spin is at most 1.5 ms per frame) | `OVRSHIM_PRECISE_RELEASE=0` (game's environment) | pose age at submit, latency's game part |
| The host's sender stage removed (no switch) | frames reach the headset in order, the first connection shows a picture (configuration NALs before the first frame), reconnect after sleep | none: a fault here is a bug to fix | `send_after_tick_ms` in the pipeline statistics, network part of the latency |
| ALVR's video queue bounded to 6 frames | a Wi-Fi stall (walk out of range for a second): the picture comes back within a few frames with one key frame, not a replay of the backlog | `AIRFRAMEXR_VIDEO_QUEUE_FRAMES=1024` | latency in the 5 s after a stall |
| Exit order (ALVR's shutdown really runs) | closing the streamer from the launcher: no hang, the headset shows "disconnected" at once; exit takes 1 to 2 s longer, at most 4 s | none | - |
| Settings precedence flag > environment > json | the `effective configuration:` line at start equals what the windows show | none | - |
| Typed headset statistics | the `status` event's `client` block has values (decode, network, fps) on a Vision Pro and a Quest; the VR guard's footer works | none | - |

**Lab switches, off by default: test only after everything above passes.**

| Switch | Try | Keep if |
|---|---|---|
| `AIRFRAMEXR_PACKET_PACE_MS=1` (then 2) | real Wi-Fi: arrival spread at the headset, the network part's spikes. Known open: in the loopback at 2 ms, one frame per run lost its exact pose match in 2 of 3 runs, cause not established | spikes fall without the mean rising, and no frame loses its pose |
| `AIRFRAMEXR_INTRA_REFRESH=<frames>` (start at the rate, e.g. 90) | each headset's decoder recovers from a loss without a key frame (Vision Pro and Quest separately); `idr_requests_ignored` in the report | both recover, and the hitch after a loss is smaller than with a key frame |

Still not built: a drop policy at the socket beyond the bounded queue, and the per-frame costs the review listed (one send call per shard,
about 250 per frame; two copies of each encoded frame; the statistics locks per frame). The first is the largest and wants a measurement of
the video send thread's CPU first.

## 6. What exists today

Three lab runs on the RTX 3080 Ti, 2026-12-02, with the host of commit `15e6723` and the shim of `a561451` (before the encoder, ALVR and
bitrate changes): `e2e_fg_neural_small` PASS (stream 88.2 fps, neural 5.13 ms, flow 2.04 ms), `e2e_fg_edge` PASS (89.6 fps, flow 2.56 ms),
`e2e_openxr_probe` all checks but `pacing_no_stall` (one 36.6 ms gap), latency 35.1 ms, late frames 3.1 %. The probe on 1.5.4 (two runs,
2026-11-30 and 12-01): latency 33.3 and 32.5 ms, late 2.1 and 2.4 %. One run against two is inside what the lab's own repeats differ by;
it is not a verdict either way. Repeat both builds three times each before reading the difference.

A real Windows build exists since the same day, on the laptop (Visual Studio 2026 Build Tools, MSVC 14.52, cargo 1.100.1), through
`harness/run.py setup` and `build` with `AIRFRAMEXR_BUILDER=local`: VDXR at the pin, the client, the host, the shim, the probe, the desktop
mirror, the windows and `nvenc_test` build from this branch. It proves the renamed scripts and the in-tree `alvr/` layout; the laptop has no
NVIDIA GPU, so nothing was run, and the neural library and the package were not built there (no CUDA toolkit).
