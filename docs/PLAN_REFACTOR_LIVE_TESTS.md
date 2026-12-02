# What to measure in a live test: the `refactor` branch against 1.5.4

Written 2026-12-02, when the branch had only been checked on the laptop (compile, link, unit tests, the loopback replay) and, for its first two
engine commits, in three lab runs on the RTX 3080 Ti. Nothing here is a result. It says what each change is expected to do, which number shows
it, and where that number comes from, so a live session answers a question instead of producing an impression.

**The baseline is 1.5.4 pre-release 1** (tag `v1.5.4-pre.1`, the build installed for play): same PC, same headset, same game and spot, the
release flavour, the two builds interleaved (A B A B, 10 minutes each), never one evening against another.

## 1. What the branch is trying to do

Most of it is meant to change nothing a user sees: dead code removed, files split, ALVR's code taken into the repository and cut down to what
the streamer uses. For those the question is "is anything worse?", not "is it better?". A smaller part is expected to improve a number, and
two things are new and have to earn their place.

| Group | Changes | The question |
|---|---|---|
| A. Neutral by intent | the engine's dead code, the IPC fields (version 41), `main.rs` / `nvh.cpp` / `Common.cs` / `lib.py` splits, the renamed build scripts, ALVR in `alvr/` and pruned, the encoder in `nvenc/encoder`, constant bitrate only | no number worse than the baseline beyond the run-to-run spread |
| B. Expected to improve | section 3 | does the number move, by how much |
| C. New | the `qp-map` encode profile (section 4) | is it at least as good as the warp where it matters |
| D. Not built | section 5 | the measurement that decides whether to build |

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

## 5. Group D: not built, and the measurement that decides

| Candidate | Measure first | Build if |
|---|---|---|
| The flow engine still runs under the neural synthesis, only for the camera turn | `flow_ms_avg` and encode p95 with neural on, on the 3080 Ti (where it could show) | the flow pass is a visible share of the frame's budget there; the early hand-over experiment found no gain on the 5090 |
| The generator's output pass and the foveation pass as one | `synth_ms_avg` + `ffr_gpu_ms` per output against the budget | their sum is near 1 ms on the weaker GPU |
| The shim's two passes when a game submits several layers | how often: the shim's `layers N` line in real games; then `last compose+GPU` with 1 and 2 layers | games in use do submit 2 or more layers every frame and the difference exceeds 0.2 ms |
| The second video queue behind the host's sender | A/B: frames sent through it and straight to the socket; network part of the latency, its spikes, drops under a Wi-Fi stall | the direct path is not worse under a stall and saves a measurable part |
| A frame's packets spread over 1-2 ms | arrival spread at the headset and the network part's spikes on a real Wi-Fi link | spikes fall without the mean rising |
| Intra refresh instead of an IDR after a loss | does each headset's decoder recover without an IDR (both clients), frame size after a loss | both recover; then compare the hitch after a loss |
| A drop policy at the socket | with the second queue's A/B: latency after a 200 ms Wi-Fi stall | the stall's backlog is shed instead of played out |

## 6. What exists today

Three lab runs on the RTX 3080 Ti, 2026-12-02, with the host of commit `15e6723` and the shim of `a561451` (before the encoder, ALVR and
bitrate changes): `e2e_fg_neural_small` PASS (stream 88.2 fps, neural 5.13 ms, flow 2.04 ms), `e2e_fg_edge` PASS (89.6 fps, flow 2.56 ms),
`e2e_openxr_probe` all checks but `pacing_no_stall` (one 36.6 ms gap), latency 35.1 ms, late frames 3.1 %. The probe on 1.5.4 (two runs,
2026-11-30 and 12-01): latency 33.3 and 32.5 ms, late 2.1 and 2.4 %. One run against two is inside what the lab's own repeats differ by;
it is not a verdict either way. Repeat both builds three times each before reading the difference.
