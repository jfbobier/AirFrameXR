# Testing the `refactor` branch: from the headset session to the lab

A runbook for a new session. It says what to pull from the 5090 after the headset evening, how to read it, and which lab runs come next, in
order, with the commands. Why each change exists and what number it should move is in `docs/PLAN_REFACTOR_LIVE_TESTS.md` (sections 0, 3, 4
and 5): this file does not repeat it. Status of what has been tested so far: `docs/progress.md`.

## 0. Where things stand (2026-12-02)

- **Branch** `refactor` (worktree `/home/jeff/openxr-refactor`, pushed), from `release-1.5.4`. What changed: `docs/ARCHITECTURE.md`.
- **What the owner tests on the 5090**: `AirFrameXR-1.5.4-streamer-personal-refactor.2.zip` (in the laptop's Windows Downloads and in
  `build/bundle/`; the release flavour, built on the laptop; the neural library is the one of 1.5.4 pre-release 1, its source is unchanged).
  The binaries say 1.5.4: only the zip's name tells it from pre-release 1. The five scenarios are in the zip's `extras\` folder
  (`tools/live_test/`).
- **Verified so far, on the laptop only**: compile and link of everything, the host's unit tests, the loopback replay over the real
  protocol, the windows' self-tests, a real Windows build of every target but the neural library. **Nothing of the last batch has run on
  a GPU, in a game or with a headset.** Three lab runs on the 3080 Ti cover the first two engine commits only.
- **Both builders were off** when this was written. The lab part below needs one of them.

## 1. The headset session (the owner)

`extras\README.txt` in the zip: close AirFrameXR, double-click a numbered file, play 5 to 10 minutes on the same game and spot with
generation x2 neural, close AirFrameXR, next file. Order 1, 2, 1, 2, then 5; 3 and 4 only if 1 shows a fault that 2 does not.

Keep after the session (from the folder the zip was unzipped to): the whole `logs\` folder and `config\games\`. Also worth a note on
paper, because no log has it: what the eye saw (edges of generated frames, turning with the stick, the mask's corners, the picture in
scenario 5), per scenario.

Four extras ride on the same session after that order, none needs a build (`docs/PLAN_VR_GUARD.md` section 10.6: scenario 5 at scenario 1's spot, two
minutes of x3 at a GPU-heavy spot, optionally one sharpness preset down, the headset's Home for about 25 s). They feed the VR guard's plan, which is
implemented after this branch; read them from the same logs in section 2.

## 2. Pull the logs and read them

```bash
# the 5090 (memory: pc-5090-mulder); <install> = where the zip was unzipped, e.g. D:/_VR/AirFrameXR_refactor
D=~/openxr/private/logs/refactor-live-$(date +%Y-%m-%d); mkdir -p $D/config
scp -r 'jean-@192.168.1.2:/<install>/logs' $D/
scp -r 'jean-@192.168.1.2:/<install>/config/games' $D/config/
cd /home/jeff/openxr-refactor && python3 harness/live_test_report.py $D
```

`private/` is not in git: the logs stay on the laptop. The report prints one block per start of the streamer (its scenario, the switches in
force, each game run with its numbers) and one table with a row per run. It judges nothing. Read it in this order:

| Step | Look at | Means |
|---|---|---|
| 1 | every block has a scenario name and the `switches:` line shows what the scenario's file sets | the scenario files worked; a block with "no scenario" was a normal start |
| 2 | `ERRORS:` lines; in scenario 1's runs the `paths:` line | **the new paths really ran**: `camera turn from the fields`, `optical flow runs` near 0, `outputs drawn straight into the encoder's input` close to the number of outputs, `direct pass ready`, network `failures 0`. `direct pass not in use` with foveated encoding on, or flow runs on every pair, means a path fell back: find why before reading any number |
| 3 | scenario 1 against scenario 2, same game: `enc p50` / `enc p95`, `stream`, `late %`, `skipped %`, `no-new %`, `latency` and its parts, `displayed` | the batch as a whole. Two runs per scenario give the spread: a difference smaller than the spread between the two runs of one scenario is nothing |
| 4 | `camera turn totals` in 1 against 2 (measured, doubtful, corrected, waited) | the new measurement behaves like the old one: similar shares of doubtful and corrected pairs. Corrections on almost every pair, or none at all while turning, is a wrong sign or scale |
| 5 | scenario 5: `decode`, `displayed`, `enc p95`, Mbps against the setting | the whole frame is decoded in time (Vision Pro: under 10 ms) and the encoder fills the setting |
| 6 | the owner's notes | what no log has |

Then decide what the lab has to answer first:

| The session showed | Lab first |
|---|---|
| nothing wrong, numbers within the spread | section 3 in its order: the lab measures what the headset cannot show |
| a fault in 1, not in 2, gone in 3 | batch `turn` (3.4), then `harness/cam_turn_dump.py` on a dump with the fields source |
| a fault in 1, not in 2, gone in 4 | batch `direct` (3.4); the picture needs the comparison of 3.6 |
| a fault in 1 and in 2 | what has no switch: the send path, the typed statistics, the exit, the shim (last good pose, precise release). `e2e_openxr_probe` and the stability rows (3.3, 3.7) first, then bisect by commit (`git log --oneline 1c1820c..` lists the batch's commits: shim `40334c2`, windows `4eb67c4`, generator `589cace`, host and ALVR `d84abaf`) |
| scenario 5 decodes too slowly | section 3.8 at a smaller eye; the edge delta |
| the streamer hung at exit or the headset did not see the disconnect | `d84abaf` (exit order): the host's log has the last lines before the 4 s limit |

## 3. The lab

On a builder with an NVIDIA GPU. The 3080 Ti's root for this branch is `VisionALVR_refactor` (`tools/builder.local` in the worktree
already points at it); on the 5090 pass `AIRFRAMEXR_BUILDER=jean-@192.168.1.2 AIRFRAMEXR_BUILDER_ROOT=vision-alvr-refactor` and run
`harness/run.py setup` once (a new root). Never start a lab run on the 5090 while the owner's installed streamer runs (the harness blocks
itself; ask the owner to close it). The lab uses the debug (telemetry) flavour; the bundle is the release flavour.

### 3.1 Build everything once, for real

```bash
cd /home/jeff/openxr-refactor
python3 harness/run.py build vdxr neural host client shim probe mirrordesktop gui nvenc     # debug flavour, the lab's
python3 harness/host_tests.py                                                                # 73 + 2 expected
python3 harness/bundle.py --tag refactor.3                                                   # both zips, release flavour, then back to debug
python3 harness/run.py test-zip
```

This is the first build of the neural library and of the package from this branch on a real builder (the laptop cannot: no CUDA toolkit),
and the first `bundle.py`. Check the personal zip against `AirFrameXR-1.5.4-streamer-personal-pre.1.zip`: the same file list (plus
`extras\` only if `private/personal_config.json` lists the scenario files), `bin\flavour.txt` = release, 14 of our binaries with version
information. If the builder's bundle differs from the laptop's in more than compiler noise, the owner should retest on the builder's.

### 3.2 The checks that need no GPU

`harness/README.md` lists them; the ones this branch touched: `settings_save_check.py`, `host_errors_check.py`,
`settings_parity_check.py` (laptop), `session_compile_check.py`, `mask_compile_check.py`, `density_check.py`, `log_hygiene_check.py`,
`build_manifest_check.py`, and the builder's UI harnesses (`ui_matrix.py`, `launcher_flow.py`, `fov_store_check.py`,
`encoding_radios_check.py`). Known to fail on untouched 1.5.4 as well, so not a regression: `session_compile_check` (4 mismatches),
`mask_compile_check` case `quest3_mask`.

### 3.3 Nothing may be worse than 1.5.4

```bash
python3 harness/run.py all                                   # the suite (about 100 scenarios)
python3 harness/run.py run e2e_qpmap_only                    # new, never run
python3 harness/run.py pacing
python3 harness/run.py identity
```

Then the same three scenarios three times on each build, alternating, for the comparison that matters
(`e2e_openxr_probe`, `e2e_fg_neural_small`, `e2e_fg_edge`). 1.5.4 is the worktree `/home/jeff/openxr-release-154` with the builder root
`VisionALVR_trim154` (`AIRFRAMEXR_BUILDER_ROOT=VisionALVR_trim154`, the builder from this worktree's `tools/builder.local`). Write the
runs into a manifest by hand and read it with the A/B rule:

```bash
# one line per run: arm,scenario,result folder (each worktree's harness/results/<UTC>_<scenario>)
python3 harness/ab_report.py /tmp/refactor_vs_154.csv --min 0.5
```

Known intermittent: `pacing_no_stall` (about one run in eight, on 1.5.4 too). The numbers that exist for these scenarios:
`docs/PLAN_REFACTOR_LIVE_TESTS.md` section 6.

### 3.4 The switches, one question per batch

`harness/refactor_ab.py` runs a batch's arms interleaved, three rounds by default, and keeps a manifest per batch
(`harness/results/refactor_ab/<batch>.csv`). An arm is the build plus environment variables of the host or of the OpenXR app; each result
folder has `lab_env.json`.

```bash
python3 harness/refactor_ab.py list
python3 harness/refactor_ab.py run whole            # then: turn, direct, prep, release
python3 harness/refactor_ab.py report whole --min 0.3
```

| Batch | Arms | Decides | Read |
|---|---|---|---|
| `whole` | new / old (every way back) | is the batch as a whole a gain on this GPU | `encode_p50/p95`, `fg_flow`, `fg_synth`, `fg_gpu_ms_s`, `fg_stream_fps`, `repeat_pct`, `late_pct`, `latency_tot` |
| `turn` | fields / flow | the camera turn from the network's fields | `turn_fields` = the pairs, `flow_runs` near 0; `fg_flow` falls (it is prep + record pass now); `turn_meas`, `turn_doubt`, `turn_corr` in the same proportions as the flow arm on the stick-turn scenarios; `encode_p95` |
| `direct` | direct / two_pass | the output drawn straight into the encoder's input | `direct_out` = the outputs; `fg_synth` + `ffr_gpu` per output falls; `encode_p95` |
| `prep` | reuse / redo | the prep reused at x3 | `prep_reused` = one per pair; `fg_neural` |
| `release` | precise / coarse | the shim's release at its computed time | the probe's pose age and release lateness (`app_timing`, the `pacing:` line of `ovrshim.log`), `late_pct`, `pace_p95` |

Lab-only switches, after those (each is off in the build; a batch says whether it earns a place):

| Batch | Arms | Keep only if |
|---|---|---|
| `layers` | two_pass / rect / rect_100 | `e2e_layers` passes its pixel oracle with the rectangle on, and `compose` falls by more than 0.2 ms; the field logs say real menus are too large for it (PLAN_REFACTOR_LIVE_TESTS section 0) |
| `queue` | q6 / q1024 | no difference without a stall (expected); the stall cases are 3.7 |
| `pace` | off / 1 ms / 2 ms | every frame keeps its exact pose match (the open defect: one frame per run lost it at 2 ms in the loopback), and the arrival spread at the client falls without `latency_p50` rising by the window |
| `intra` | off / refresh_90 | the mock headset decodes every frame with no key frame after the first, and after an injected loss (`harness/stability` `tracking_blackout_*` do not lose video: a loss case has to be added to the mock client first) |

The rule for a difference is `ab_report.py`'s: larger than three times the larger spread, at least `--min`, the same sign in every pair.
On the 3080 Ti keep the eye small with generation on (it does not hold more: `docs/PERFORMANCE_FINDINGS.md`); the 5090 runs the real size.

### 3.5 The camera turn against a rendered ground truth

The judge (`docs/FRAME_GENERATION_JUDGE.md`) scores a generated frame against the frame the scene really renders at that moment; `--pans`
is the stick turn. Both sources, same cases:

```bash
python3 harness/fg_judge.py --env AIRFRAMEXR_FG_JUDGE_NEURAL=1 --pans 60,180 --walks 0.5,1,2
python3 harness/fg_judge.py --env AIRFRAMEXR_FG_JUDGE_NEURAL=1+AIRFRAMEXR_FG_TURN_SOURCE=flow --pans 60,180 --walks 0.5,1,2
python3 harness/fg_judge.py --env AIRFRAMEXR_FG_JUDGE_NEURAL=1 --pans 60,180 --t 0.333      # x3: the measurement is staged after the first network run
```

Pass: the PSNR on the moving region and its boundary band with the fields source is not below the flow source's by more than the judge's
standard error, at every pan speed. A dump of the measurement itself: `AIRFRAMEXR_FG_CAM_TURN_DUMP=<dir>` and `harness/cam_turn_dump.py`.

### 3.6 The direct output's picture: not covered yet

The judge and the sim rig read the generator's full-size output, so they keep the two passes: **no automated check compares the picture
of the direct output with the two-pass one.** Until one exists the evidence is the headset (scenario 4 against 1) and the decoded stream
of an `e2e_fg_*` run with each arm. To build if scenario 4 raises a doubt: a lab entry that renders one output both ways into two
textures and reports their difference per region (the centre must match to the rounding; the edges differ by one resample).

### 3.7 Stalls, reconnects, the exit

```bash
python3 harness/stability/run_stability.py run tracking_blackout_frame,host_freeze_30s,reconnect_storm,client_freeze_5s,client_freeze_30s
python3 harness/stability/run_stability.py run client_freeze_5s,reconnect_storm --host-env AIRFRAMEXR_VIDEO_QUEUE_FRAMES=1024
```

These cover what has no switch (the send path without the host's sender stage, the exit order, the connection flag) and the video queue's
depth: with 6 frames the picture must come back within a few frames of the stall's end with one key frame; with 1024 the backlog plays
out. `e2e_daemon_reconnect` and `e2e_app_lifecycle` are in the suite. The exit: `host stop` must return within 4 s and the mock headset
must log the disconnect.

### 3.8 Foveation by the QP map only

```bash
python3 harness/run.py run e2e_qpmap_only e2e_qpmap_mask_fill      # the same mask without and through the warp
python3 harness/qpmap_ab.py quick
```

Compare in the two host reports the encode time, the slices per frame and the bitrate fill. What the headset session adds is the decode
time and the picture (PLAN_REFACTOR_LIVE_TESTS section 4). If the edges keep too many bits: `QP_MAP_EDGE_DELTA` (+6 today).

## 4. What decides, and what "ready for main" means

- A switch whose new path is right and not slower in every scenario stays on and **its way back is removed** in the release after the one
  that ships it (no setting without a measurement, and no dead switch).
- A switch whose path is wrong goes off by default at once (one line), the lab finds why, and it comes back only with its own A/B.
- A lab-only switch that does not earn its place is removed with its code path, and the result goes to `docs/PERFORMANCE_FINDINGS.md`
  ("Tried and removed") so nobody builds it twice.
- **Ready for main**: 3.1 to 3.3 pass on a builder; the headset session shows no fault in scenario 1; every batch of the first table in
  3.4 is "not worse", with the numbers in `docs/progress.md`; a Quest 3 has connected once (the session and wire are unchanged, the
  statistics path is new); the version is bumped and the release notes are written. Then merge `refactor` into `main` as any release
  branch (the owner's decision; nothing here pushes or releases).

## 5. Open when this was written

- With packet pacing at 2 ms in the loopback, one frame per run lost its exact pose match in 2 of 3 runs. Cause not found. Off by default.
- The direct output has no automated picture check (3.6).
- `OVRSHIM_LAYER_RECT` and `OVRSHIM_PRECISE_RELEASE` are variables of the game's process: a `.bat` that starts the streamer cannot set
  them for a game Steam starts. In the lab they go in the scenario's app environment.
- Not built, from the review of the per-frame costs: one send call per shard (about 250 per frame), two copies of each encoded frame, the
  statistics locks per frame. The first wants a measurement of the send thread's CPU before anything is built.
- The neural library in the laptop's bundle is 1.5.4 pre-release 1's binary. A builder's bundle (3.1) replaces it.

## 6. The tools this plan uses

| Tool | What |
|---|---|
| `tools/live_test/*.bat` (the zip's `extras\`) | the five headset scenarios |
| `harness/live_test_report.py <folder>` | the headset session's logs per scenario |
| `harness/refactor_ab.py list / run <batch> / report <batch>` | the lab's A/B batches |
| `harness/ab_report.py <manifest>` | the A/B table and its rule, for any manifest |
| `AIRFRAMEXR_LAB_HOST_ENV`, `AIRFRAMEXR_LAB_APP_ENV` (`NAME=value;NAME=value`) | add variables to any scenario's host or app for one `run.py run` |
| `tools/wsl/*.sh` | the laptop's checks without a builder (`docs/DEVELOPMENT.md`) |
| `AIRFRAMEXR_BUILDER=local` | the laptop's Windows side as a builder: every target but the neural library, nothing that needs NVENC |
