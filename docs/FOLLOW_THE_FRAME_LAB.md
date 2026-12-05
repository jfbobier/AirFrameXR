# Following the frame: the lab plan (written 2026-12-04, nothing in it has been run)

On 2026-12-04 a frame was followed through 2.0 in the lab, station by station (docs/PERFORMANCE_FINDINGS.md, "Following a frame through 2.0").
Compose, IPC, encode and the hand-over to the send queue add up to about 3 ms; what is left of a frame's time on the PC is waiting. That reading
produced five candidates. This plan says how the lab verifies each one: the question, the arms, the scenarios, the numbers read, what counts as a
gain, and what the result decides. No engine code changes because of this plan: experiments 1 and 2 and every "step 0" use switches that already
exist; the steps marked **engine edit** need the owner's go first, and each lands as a lab switch that is off by default.

## 1. The candidates and what each could be worth

| # | Candidate | What was seen on 2026-12-04 (RTX 5090, mock headset) | Possible gain | Engine edit to try it |
|---|---|---|---|---|
| 1 | The intake gate acts sooner (`AIRFRAMEXR_KEEPUP_BOUNDARIES` 30 -> about 5) | without generation 29 to 36 % of the frames stand a whole period behind another one; at 5: 9 to 10 %, the headset's latency 15.8-16.2 -> 13.0-13.8 ms, no drain drop (two runs per arm, one scenario) | about 2.5 ms of latency without generation | none (the switch exists); one constant if kept |
| 2 | The drain fallback removed | with the window at 5 it never fired (10 to 11 times per run at 30) | no speed: one policy and two switches less (`AIRFRAMEXR_DRAIN_AFTER`, `AIRFRAMEXR_DRAIN_EVERY_MS`) | none to measure; a removal if kept |
| 3 | Generation: the rendered frame no longer waits a display period | in 20 of 24 runs the rendered frame waits one period in the intake (`fg_queued` on every pair): its generated frame leaves 16 ms after its arrival, itself 27 ms after (x3: 20 and 38); in the other regime 4.7 and 16.5 ms, with 229 re-sent frames of 1800 in the one run that held it | one display period (10 to 11 ms) on the age of the game's content, sticks and hands under generation; the head pose is not concerned | step 0 none; step 1 yes (host) |
| 4 | The camera-turn wait gets a bound | on the headset (2026-12-03) the first output of a turning pair waited 2.2 ms on average and 9.9 ms once; the wait has no limit | fewer late outputs during stick turns, if there are any | step 0 none; step 1 yes (generator) |
| 5 | The send path: one call per frame, not per packet | from the code: two copies of each encoded frame, about 250 `send` calls per frame at 250 Mbps, two locks per frame; the cost was never measured | CPU only (the hop itself measures 0.01 ms) | step 0 none; step 1 yes (`alvr/sockets`) |
| 6 | The late pick: a frame up to 3 ms late fills the boundary it missed (added 2026-12-04, experiment 6) | one late frame starts a standing queue that lasts until an empty boundary, a skipped release or a drain | the standing period itself, without a lost frame | yes (host); kept, on by default (the owner, 2026-12-05, after the headset pairs of section 7) |

Already tried, not to be repeated here (docs/PERFORMANCE_FINDINGS.md): the pick `newest` (lost 15 to 30 % of a heavy game's frames), a gate on a single
boundary (skipped 16 % of the releases), the drain at 8 boundaries (77 drops in 206 s), the early hand-over under generation (2026-11-25: late host
outputs 4.0 -> 0.7 %, nothing the headset counts moved; it did not measure the content's age, which is what experiment 3 reads), the just-in-time
release (parked), frame-level send pacing (no gain).

## 2. Method, common to every experiment

- **Machine:** the RTX 5090 (the owner starts it and says so; shut down after), builder root `vision-alvr-refactor`, branch `2.0`, the debug
  (telemetry) flavour: only it writes the per-frame files. `AIRFRAMEXR_BUILDER=jean-@192.168.1.2 AIRFRAMEXR_BUILDER_ROOT=vision-alvr-refactor`.
- **An arm is an environment variable, not a scenario:** `AIRFRAMEXR_LAB_HOST_ENV="NAME=value;NAME=value"` (and `AIRFRAMEXR_LAB_APP_ENV` for the game
  side) in front of `python3 harness/run.py run <scenario>` (`harness/lib_run.py`).
- **Runs are interleaved** (A B A B), two per arm to start; a third pair only where the difference is above the bar but inside the spread.
- **The verdict rule is `harness/ab_report.py`'s:** a number has changed only when the difference of the means is larger than 3 times the larger
  spread of the two arms, at least the bar, and the same way in every pair. The bar: 1 ms for a latency or a wait (the project's rule: nothing under
  about 1 ms), 0.5 fps, 0.5 percentage point for a share of frames.
- **Per-frame reading:** `python3 harness/follow_frame.py <result folders>` (new today, the script behind the 12-04 numbers): the stations of a frame
  without generation and the share of frames that stood a whole period. Under generation the rows of `host_pipeline.csv` are outputs, not game
  frames: experiment 3's step 0 adds the reading of `host_pipeline_fates.csv` (A arrival, P picked, G generated, R rendered, Q re-sent, S superseded).
- **Counters, every run:** `host_report.json` -> `pipeline` (boundaries filled and empty, `standing_total`, superseded, `intake_drains`, the
  generation block with `queued`, `arrival_waits`, repeats); the shim's log line "intake gate on (skips N, standing seen while quiet N)";
  `analysis.json` (app fps, encode p50 / p95, pacing p95 / p99, late share, the mock headset's latency and repeated periods).
- **Before believing an encode time:** `gpu.csv`, the GPU's power state and clocks (a lightly loaded encoder downclocks; "Kept", GPU keepalive).
- **What the mock headset is:** the real protocol and a latency model (network, decode, draw as means with a spread); no real decoder, no Wi-Fi, no
  uneven tracking uplink. A lab gain is a candidate; section 6 lists what only a headset can confirm.

## 3. The experiments

### Experiment 1: the gate's keep-up window (no engine edit)

**Question.** Does a shorter window give back the standing period on steady games without bringing back the fault the window was added for: the gate
skipping releases of a GPU-bound game that delivers in bunches (Cyberpunk at 88 fps on 100 Hz, 2026-10-13: 258 skips in 82 s, the hold unchanged)?

**Why it should work (from `pipeline.rs`, `on_boundary`).** After one late frame the queue holds two and frames go out in order, a period late. The
gate, which removes that by skipping one release of the game, only acts when no boundary was empty for 30 boundaries. The probe has an empty boundary
every 60 to 90, so the gate is out about a third to half of the time, and the drain (same window) drops a frame in its place.

**Arms.** Stage 1: `AIRFRAMEXR_KEEPUP_BOUNDARIES=30` (today) against `=5`. Stage 2, only on the scenarios where stage 1 moved a number: 3, 10, 15,
to find the largest window that keeps most of the gain.

**Scenarios** (`harness/scenarios/`), two groups:

| Group | Scenario | What it is |
|---|---|---|
| the gain is expected | `e2e_openxr_probe` | trivial app, 90 Hz (the 12-04 measurement, repeated) |
| | `pace_probe_100` | the same at 100 Hz with the Vision Pro latency model |
| | `pacing/pace_steady`, `pacing/pace_scene` | a light steady app; the Littlest Tokyo scene |
| | `pacing/pace_jitter30`, `pacing/pace_bunch` | +-30 % frame-time jitter; tracking packets in pairs |
| the gate must stay out or do no harm | `pacing/pace_spikes` | every 30th frame costs 3 times |
| | `pacing/pace_slow` | an app at about 60 fps on 90 Hz: it free-runs, most boundaries are empty |
| | `pace_game_fgoff_95_99` | a free-running game at 95 to 99 fps on 100 Hz |
| | **to add** `pacing/pace_gpu_bound_88_on_100` | the 2026-10-13 case: GPU copies that bring the probe to about 88 fps on a 100 Hz host, frames in bunches (a scenario file, harness only) |

**Read.** Standing share and mean wait (`follow_frame.py`), the headset's total latency and its transit median, app fps, the shim's gate skips,
empty boundaries, `intake_drains`, superseded, late share, repeated periods on the mock headset.

**A gain is** at least 1 ms less total latency in the first group, by the verdict rule. **A harm is**, in the second group, app fps lower by more
than 0.5, or repeated periods higher by more than 0.5 point, or gate skips above one per second with the standing share not lower (the 2026-10-13
signature).

**Decides.** Gain and no harm: the default becomes the largest window of stage 2 that keeps the gain (one constant; the switch stays as the lab arm
until a headset has seen it). Gain and harm: the window stays; the fallback is a second look at the condition itself (a queue that has stood
`gate_after` boundaries with no empty boundary *since it formed*), which is an engine edit and a new plan. No gain: closed, recorded under "Tried".

**Free field data, before or after the lab:** 2.0.0's run record carries the frame ledger (`pipeline.ledger`: display periods, empty ones,
superseded, drains). The owner's next headset session gives, per game, how often a boundary is empty. Empty more often than one in 30 means the gate
is out for that whole game today: that number says how much of the field experiment 1 concerns. Read from `private/logs` after the session.

### Experiment 2: the drain fallback removed (no engine edit to measure)

**Question.** With the window chosen in experiment 1, does the drain ever fire, and is anything worse without it?

**Arms.** Drain as it is, against `AIRFRAMEXR_DRAIN_AFTER=1000000000` (never fires), both at the new window.

**Scenarios.** Experiment 1's runs already give the first arm's `intake_drains` (expected: 0 everywhere). The second arm on `e2e_openxr_probe`,
`pacing/pace_jitter30`, `pace_game_fgoff_95_99`, and the one case the drain was kept for, a game the gate cannot hold: both arms again with
`AIRFRAMEXR_INTAKE_GATE=0` on `e2e_openxr_probe` (how bad is a standing queue with neither).

**A pass is** zero drains in every run of the first arm, and no number worse in the second by the verdict rule. The `INTAKE_GATE=0` pair is read,
not judged: it says what a shim without the gate would lose, and no supported shim is without it.

**Decides.** Pass: ask the owner to remove the drain, its two switches and the counter (the run record's ledger carries `intake_drains`: it is
updated in the same change). Any drain firing at the new window: it stays.

### Experiment 3: generation, the rendered frame's standing period

**What the code says (`pipeline.rs` `FgState`, `fg_wait_arrival`; `ovrshim/driver.cpp` release), a hypothesis until step 0.** The shim releases the
game so that its frame lands a margin before every second boundary. If the previous rendered frame has already gone out at that boundary, the
generated frame goes there and the frame itself one period later (the tight regime). If the previous one is still owed, the new frame waits a whole
period (`fg_queued`): same arrival, everything one period later (the standing regime). One frame arriving later than the 4 ms arrival wait makes the
host re-send a frame and moves its schedule one boundary back: into the standing regime, and nothing moves it forward again, because a frame that is
early simply waits. That would explain 20 runs of 24 standing, and the re-sent frames of the run that stayed tight.

**Step 0, no engine edit: learn the regimes.**
- Add the reading of `host_pipeline_fates.csv` to `follow_frame.py`: per rendered frame, arrival -> its generated frame's boundary -> its own
  boundary; per run, the share of pairs in each regime, the moments the regime changes, and what happened at each change (a late arrival, a re-sent
  frame, a superseded one).
- Re-read the 24 existing runs of 12-03 and 12-04 (no GPU needed), then four fresh runs each of `e2e_fg_neural_small` (steady, x2),
  `e2e_fg_neural_13` (x3), `pacing/pace_fg_on` (frame time drawn from 50 to 70 fps), `e2e_vrg_clean_100_fg` (100 Hz) and a new
  `pacing/pace_fg_spikes` (every 30th frame costs 3 times, generation on).
- The new number: **content age at the display**, release of the game -> the mock headset's display of that frame, for the rendered frame and for
  its generated one (`shim_frames.csv` `t_release`, the fates, `display.csv`). It is the figure the regimes differ by; the latency the headset
  reports does not see it.
- Step 0 answers: is the hypothesis right; how long does a run stay tight for a steady and for a jittery game; what does a tight run cost in re-sent
  frames.

**Step 1, engine edit (host, a lab switch, off by default; only if step 0 confirms the hypothesis).** A resynchronisation, the generation's
counterpart of the gate: when every pair has been queued for N pairs and the arrivals have kept a margin (the worst of the last N at least some ms
before their boundary), the host skips one generated frame once, sending the waiting rendered frame in its place, which puts the schedule back in
the tight regime. Arms: off, N = 45 pairs (1 s at 90 Hz), N = 180. Same scenarios as step 0.

**A gain is** the content age lower by most of a display period on the steady scenarios. **A harm is** more than 0.5 point of re-sent or repeated
frames over today, or more than one resynchronisation per 10 s on the jittery scenarios (each one is a skipped generated frame, a visible step if
they come often), or any change in `e2e_fg_stick_turn_on`'s checks.

**Decides.** Gain and no harm: a headset A/B on a game the owner plays with generation (hands and stick), because whether 10 ms of content age is
felt, and whether one skipped generated frame every so often is seen, are questions for the eyes. Harm on jittery games only: keep the rule with a
stricter margin or drop it; the lab's numbers choose. Hypothesis wrong in step 0: stop and write what the regimes really are.

**To know whether the field needs it:** the ledger has `fg_repeats`, not `fg_queued`. Two fields more in the ledger (`fg_queued` and the pairs) would
tell from any release session which regime the owner's games run in. It is an engine edit (the ledger approval of 2026-12-03 was for one change):
asked separately, worth doing before step 1.

### Experiment 4: the camera-turn wait

**Question.** Does the unbounded wait for the pair's own turn measurement push outputs past their boundary, and does a bound cost picture?

**Step 0, no engine edit.** `optional/e2e_fg_stick_turn_on` and a copy with GPU load (`XR_PROBE_GPU_COPIES`, so the generator queues behind the game
as on the headset), against the same with `AIRFRAMEXR_FG_CAM_TURN=0` (no measurement, no wait). Read: the generator's `cam_turn` block (`waits`,
`wait_ms_avg`, `wait_ms_max`, `late`), encode p95 / p99, host outputs later than a period, on turning pairs against the others. The 12-03 headset
logs give the field's distribution of the wait (already pulled: re-read, no run).

**A reason to go on is** more than 0.5 % of the outputs late on turning pairs with the wait and not without it. Otherwise closed: a 9.9 ms wait seen
once is not a symptom.

**Step 1, engine edit (generator, lab switch).** The wait bounded at 2 ms, then the prediction as when the measurement is not ready. Arms: no bound,
2 ms, 1 ms. Picture side: the judge's stick-pan cases (the turn correction was worth -0.08 to -0.19 dB when it was moved to the fields; a bound that
skips corrections must not cost more than that). **Decides:** the bound is kept only if late outputs fall and the pans lose under 0.2 dB.

### Experiment 5: the send path's CPU

**Question.** What does sending cost in CPU, and does it grow with the packet count as the code suggests?

**Step 0, no engine edit.** One scenario (`pace_probe_100`, the Vision Pro size), the bitrate at 50, 150, 250 and 400 Mbps (the packet count follows
it; nothing else changes), two runs each. New in the harness: the host process's CPU time over the steady part of a run (processor time before and
after, through the builder; a few lines in `lib_run.py`). The slope of CPU against bitrate, times the packets per frame, is the send path's cost.

**A reason to go on is** more than a tenth of a core at 250 Mbps attributable to sending (the high-resolution timers were kept for 0.12 core).
Otherwise closed and recorded: the hop's latency is already known to be 0.01 ms.

**Step 1, engine edit (`alvr/sockets`), only then.** In order of simplicity: one buffer per frame instead of two copies; one system call per frame
(Windows' UDP send offload, a proven mechanism, where the stream runs over UDP); the two per-frame locks last, and only if a profile shows them.
Checked by the loopback replay (`tools/wsl/loopback_test.sh`: the wire must stay byte-identical) and the same CPU measurement.

### Experiment 6: the late pick (added 2026-12-04; kept 2026-12-05, on by default)

**The rule (`pipeline.rs`, the intake thread; `AIRFRAMEXR_LATE_PICK_MS`, default 3, 0 = off, at most 5).** A frame that arrives up to 3 ms after a
boundary that found the intake empty goes to the encoder at once, as that boundary's frame. Today it waits for the next boundary, meets the next
on-time frame there and starts the standing queue that the gate or the drain later ends with a lost frame. It attacks the cause where experiment 1
shortens the cure. Not under frame generation (the rule never runs there); with the switch at 0 the code is the one before it.

**What it costs.** The frame leaves up to 3 ms after the grid, out of the headset's wait for its render tick (the phase lock holds its 90th percentile
at 8 ms). A frame that misses its tick is shown one tick later, as it is without the rule, and the headset's queue then holds two for one tick (the
Vision Pro's target pick or the Quest's limit removes one). Rare late frames: no worse than before. A game below the display rate without generation
fires the rule on a large share of its frames (88 fps on 100 Hz with a 3 ms window: about one frame in four by the arrival phases): that is where
regular misses would show as judder, and it was not run.

**Counters.** `late_picks` (the pipeline's statistics and the run record's ledger); a late-picked boundary counts as filled, not empty (the lab runs
of section 7 were made before that correction: their `empty` includes the late picks). The gate's keep-up window still starts at such a boundary.
`follow_frame.py`'s "intake -> the boundary that picks it" is negative for a late pick, which flatters its mean; the standing share is right. The
send phase (`pace_p95`) of a late pick includes its lateness.

**Owed.** Lab: `pacing/pace_gpu_bound_88_on_100`, `pacing/pace_slow`, `pace_game_fgoff_95_99`, `pace_probe_100`, `pacing/pace_spikes`, and the
window at 1, 2 and 5 ms. Headset: a variety of games against their earlier run records (the headset's repeated share and its queue drops, rendered
fps, `late_picks` and `empty` in the ledger); one game below the display rate without generation; a Quest 3.

## 4. Order and time

| Session | Content | Engine edits | Runs (about 2 min each) |
|---|---|---|---|
| A, laptop | `follow_frame.py` reads the fates; re-read the 24 generation runs and the 12-03 headset logs (experiments 3 and 4, step 0, the part without a GPU); the two new scenario files; the CPU sampling | none | 0 |
| B, 5090, about 3.5 h | experiment 1 stage 1 (40 runs) and stage 2 (about 18), experiment 2 (12), experiment 3 step 0 (20), experiment 4 step 0 (8), experiment 5 step 0 (8) | none | about 106 |
| review with the owner | the tables of section 7; which step 1 is worth an engine edit | | |
| C, 5090 | the step 1 switches the review kept | yes, each asked | by the review |
| headset | what section 6 lists, for each change kept | | |

If the 5090 is available for less than that: experiment 1 stage 1 alone (80 min) is the one that can change a default.

## 5. What a result changes

| Experiment | Result | Then |
|---|---|---|
| 1 | gain, no harm | the window's default changes (one constant), headset check |
| 1 | no gain or harm | nothing changes; recorded under "Tried and removed or left off" |
| 2 | never fires, nothing worse | the drain and its two switches are removed (owner's go) |
| 3 | step 0 confirms, step 1 gains | headset A/B before any default; else recorded |
| 4 | no late outputs from the wait | closed at step 0 |
| 5 | under a tenth of a core | closed at step 0 |

Every outcome, kept or not, gets its row in docs/PERFORMANCE_FINDINGS.md and its line in docs/progress.md with what was run and what was not.

## 6. What the lab cannot say

- **Real games' frame timing.** A pipelined engine takes more than a period from release to submit, so a skipped release reaches the host late (the
  gate's quiet time); the probe is not pipelined. Experiment 1 needs one GPU-bound game and one light game on the headset, the ledger read after.
- **The uplink.** Tracking packets arrive unevenly on Wi-Fi (gaps over 12 ms on 13 to 19 % of samples); the lab's in-order wait looked good and
  failed on the headset for that reason (2026-10-13). Anything that depends on a sample being there in time (experiment 3's tight regime) is a
  candidate until a headset has run it.
- **The eyes.** Whether 2.5 ms without generation or 10 ms of content age with it is felt, and whether a skipped generated frame is seen.
- **The headset's own queues** (about 31 of 57 to 67 ms on the Vision Pro, 2026-11-26): none of these experiments touches them, and a period gained
  on the PC can be taken back by the headset's pick if its target moves. Read the parts of the headset's latency, not the total.

## 7. Results

(experiments 1 to 5: empty, filled per experiment with the arms' table, the verdict lines of `ab_report.py`, the result folders, and what was not run)

### Experiment 6, 2026-12-04 (RTX 5090, mock headset, debug flavour): one scenario, the second run of the rule's arm incomplete

`e2e_openxr_probe` (trivial app, 90 Hz), off / 3 ms interleaved; result folders `harness/results/20261204T204232Z`, `T204559Z`, `T204925Z`,
`T205251Z` (`_e2e_openxr_probe`). The lab was stopped during the fourth run: it has its host report and no analysis.

| Run | Arm | Late picks | Boundaries left standing | Drain drops | Frames a whole period in the intake | Intake wait p95 | Headset latency (total) | App fps |
|---|---|---|---|---|---|---|---|---|
| T204232Z | off | 0 | 770 | 12 | 46.4 % | 16.2 ms | 16.4 ms | 89.1 |
| T204559Z | 3 ms | 30 | 3 | 0 | 0.0 % | 5.2 ms | 12.2 ms | 88.9 |
| T204925Z | off | 0 | 566 | 10 | 32.4 % | 16.0 ms | 18.3 ms | 89.5 |
| T205251Z | 3 ms | 30 | 30 | 1 | not analysed | not analysed | not analysed | not analysed |

By `ab_report.py`'s rule only the send phase's 99th percentile (22.2 -> 14.3 ms) and the late share (1.3 -> 0 %) count as changed: one analysed
run of the rule's arm is not a spread. The standing queue is gone in both runs of the arm (30 late picks for 30 and 31 empty boundaries: every late
frame of this app is under 3 ms late). Not run: every other scenario (none below the display rate, none at 100 Hz, none with a real game), the
other windows, a headset. The owner's decision the same day: on by default at 3 ms on `main` as a candidate, the headset sessions of the weekend
decide.

### Experiment 6 in the field, 2026-12-04 and 12-05 (RTX 5090, Apple Vision Pro at 100 Hz, release flavour, generation off)

The released logs only (run records and run logs). "Host wait" is the record's `net.encode_ms` (submit to sent) less its `nvenc.encode_p50_ms`.
The record's total latency sits on steps of one display period (67 or 77 ms here): read it as a step, the host wait as the measure.

One off / on pair on the same build, the same game and the same spot, back to back (STAR WARS Galactic Racer, 3840 x 2368 full frame with the
QP map; off = the streamer started with `AIRFRAMEXR_LATE_PICK_MS=0`). The ticks, queue drops and gaps are over the race only (the last 150 s).

| | Off (00:33, 200 s) | 3 ms (00:36, 205 s) |
|---|---|---|
| Late picks / boundaries | 0 / 20,024 | 4,892 / 20,528 (24 %) |
| Rendered fps (slowest tenth) | 85.1 (84.8) | 85.5 (85.8) |
| Host wait | 4.72 ms | 1.39 ms |
| Total latency, median (p95) | 76.4 (77.1) ms | 67.2 (76.9) ms |
| Headset ticks without a new frame | 11.9 % | 12.1 % |
| Frames dropped by the headset's queue, per 1000 ticks | 10.0 | 6.6 |
| Frame gaps of more than two periods | 2.42 % | 1.59 % |
| Drain drops, encoder overruns, video queue drops | 2, 0, 0 | 1, 0, 0 |

The off arm reproduces the five sessions of 2026-12-03 on the build before the rule (host wait 4.56 to 4.70 ms, latency 73.8 to 76.9 ms); the
3 ms arm reproduces the 788 s session of 12-04 (host wait 1.54 ms, latency 67.1 ms, 19,024 late picks of 78,795 boundaries). So the 3.3 ms is
the rule's, on this rig, for a game at 85 fps on a 100 Hz headset, and it costs no frame rate. The headset's side shows no harm; its two
improvements (queue drops, long gaps) are one pair, inside the spread between the earlier sessions (queue drops 10.3 to 14.3, long gaps 1.1 to
3.0 %): not a finding.

Other games with the rule, no off arm (12-04): Mortal Shell 2 at 97 fps, 2,072 late picks (5.9 % of boundaries), host wait 2.25 ms; Killzone
Shadow Fall (three sessions, a mod that resubmits to the display rate), 887 to 1,743 late picks (1.5 to 2 %), host wait 2.9 ms, latency 97 ms
in all three; Gravity Rush 2 (60 fps resubmitted to the display rate), 183 late picks, host wait 3.3 ms. No encoder overrun and no video queue
drop in any session. A game that fills every boundary (by itself or by resubmitting) gives the rule almost nothing to do.

Quest 3 at 90 Hz the same night (3264 x 1760 full frame with the QP map, 60 Mbps, generation off), one off / on pair per game, back to back.
The Quest is on the ISP's router, the Vision Pro on its own access point: compare each pair within its headset, not the latencies across the two.

| | SWGR, off (150 s) | SWGR, 3 ms (195 s) | Gears of War E-Day, off (77 s) | Gears of War E-Day, 3 ms (85 s) |
|---|---|---|---|---|
| Game frame rate in play | about 90 (the display rate) | about 90 | 40 (GPU bound) | 38 |
| Late picks / boundaries | 0 / 13,454 | 861 / 17,555 (4.9 %) | 0 / 6,889 | 975 / 7,663 (12.7 %) |
| Host wait | 2.36 ms | 2.37 ms | 5.83 ms | 2.51 ms |
| Total latency, median (p95) | 80.4 (83.7) ms | 81.6 (83.2) ms | 90.2 (105.2) ms | 89.5 (107.7) ms |
| Headset ticks without a new frame, in play | 1.6 % | 0.8 % | 46 % (the game's rate) | 46 % |
| Frames dropped by the headset's queue | 0 | 0 | 0 | 0 |

The owner by eye: Gears visibly better with the rule, SWGR no difference seen, nothing wrong in any run. Gears is the case the rule was written
for (a game well under the display rate, no generation): 3.3 ms less in the host, as on the Vision Pro; the logs have no measure of the
evenness the eye saw (the two sessions are short and mix menus and play). SWGR reaches the display rate at this size: the median wait does not
move, the rule fills about half of the boundaries the game missed by a little (one pair). The stutter warning of the off SWGR run is its
loading screen, not the rule's absence.

**The owner's decision, 2026-12-05: the rule stays, on by default at 3 ms** (it gains about 3.3 ms in the host where a game runs under the
display rate without generation, on both headsets, costs nothing elsewhere, and one case is visible by eye).

Not tested: frame generation on with the rule's build beyond the code path being closed, 120 Hz, a weaker GPU (encode + 3 ms against the
period), a second off / on pair per case (the spread of the pair itself). Logs: the owner's machine, `private/logs/latepick3-2026-12-04`,
`latepick3-2026-12-05` and `latepick3-2026-12-05-quest` (not in the repository).
