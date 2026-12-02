# Frame generation (optical flow)

Branch `fg/optical-flow`, first version 2026-10-14. Off by default; experimental.

## What it does

Games that cannot hold the display rate (50-70 fps on a 90/100 Hz headset) look choppy: the headset repeats a frame every few
ticks, and in-scene motion (and everything the headset's own rotation reprojection cannot fix: translation, moving objects,
animation) stutters. With frame generation on:

1. The shim paces the game at **a fraction of the display rate** (IPC `appPeriodMul` m: `WaitForVsync` releases the app every m-th
   compositor boundary; the predicted display time moves accordingly, see below). At the default **1/2** (x2) a 60 fps game becomes a steady
   50 fps (100 Hz) or 45 fps (90 Hz) game with a 20 ms budget per frame; at **1/3** (x3) a 40 fps game becomes a steady 33 fps game with a 30 ms
   budget and two generated frames per rendered one (see "Rates" below).
2. For every rendered frame B the host keeps a copy, computes the **optical flow** between the previous rendered frame A, rotated into
   B's camera first, and B (NVIDIA Optical Flow API: the flow engine of Turing-and-later GPUs, through the driver's `nvofapi64.dll`,
   on the frame downscaled to 50 %, 4x4 vector grid, cost output), and sends the **interpolated frame S(A, B)**, drawn by the synthesis in
   force: **neural** (the default since 1.4.2: RIFE 4.4's fields, "Neural fields" below) or **edge** (from the optical flow alone, the
   fallback; "Synthesis" below), one D3D11 output pass per eye in `nvenc/hostlib/framegen.cpp`. The first version (2026-10-14) used
   OFXR-Bridge's crossfade recipe, the "classic" synthesis, removed in 1.5.0.
3. At the next boundary the host sends **B itself**. A boundary with nothing new re-sends B. So the headset receives one picture per
   display period: S, B, S, C, S, D ... each a period apart.
4. **Every output is stamped with the newest tracking sample** (newer than the last sent frame) and **rotated to that sample's head
   orientation** (the parked re-stamp warp, one rotation per eye inside the synthesis pass). The headset's reprojection then has only
   the sample-to-display motion left to do; head turns stay smooth while the in-between pictures carry the scene motion. The flow
   itself never sees head rotation (A is aligned into B's camera before the engine runs), so fast turns do not produce flow artefacts.
   Translation (parallax) is not compensated, like the headset's reprojection.

Cost: one display period of added latency for the rendered frames (an interpolated picture is shown before each of them), one more when the
app publishes before the previous rendered frame has gone out (the arrival waits for the next boundary rather than displacing it), plus the
generation itself (3080 Ti at 2048x1024: flow 3.3 ms, synthesis 0.2 ms; the RTX 5090 at the foveated size to be measured).

## Where it lives

| Part | File | Role |
|---|---|---|
| Pacing | `ovrshim/driver.cpp` `WaitForVsync`, `GetPredictedDisplayTime` | release every `appPeriodMul` boundaries, display time + (mul-1) periods |
| Render orientation | `ovrshim/driver.cpp` `FrameRenderOrientation`, `ovrshim/ipc.h` `frameRenderQuat` (IPC v25) | the per-eye orientation each frame was rendered with |
| Generator | `nvenc/hostlib/framegen.{h,cpp}` | NVOF session, flow-input prep pass, synthesis/rotation pass, output texture; the passes it runs: "Passes per pair and per output" below |
| Host glue | `nvenc/hostlib/nvh_fg.cpp` `nvh_fg_*` | the output into the encoder: drawn straight in the foveated layout (direct output), else own foveation pass on the output; encode tail shared with the slot path, stats JSON |
| Decision per boundary | `tools/host/src/pipeline.rs` `FgState`, `fg_plan_app`, `fg_plan_hold` | synth / real / repeat, sample stamping, counters |
| Sample ring | `tools/host/src/main.rs` `Shared::recent_samples`, `tracking.rs` `push_recent_sample` | the last 48 tracking samples with their head orientation |
| Settings | `config/airframexr.json` `video.frame_gen` , `--frame-gen on|off`, `AIRFRAMEXR_FRAME_GEN=1/0`; live: GUI command `frame_gen on|off` | CLI > env > settings; checkbox "Frame generation" in the streamer window (applies at once: generator created or dropped under the encoder lock, shim pacing follows) and in Settings |
| Headers | `third_party/nvof/` | `nvOpticalFlowCommon.h`, `nvOpticalFlowD3D11.h` (MIT notice; nothing of NVIDIA's is redistributed) |

Rules of the per-boundary decision (`FgState`): the output schedule is a fixed pattern per game period, the m - 1 synthetic frames at
t = 1/m ... (m-1)/m then the rendered frame (`due`); at 1/2 that is the strict alternation synthetic, rendered. A rendered frame
that arrives while the previous one is still due waits in the intake for one boundary (`fg_queued`); a boundary with nothing due waits up to
`AIRFRAMEXR_FG_ARRIVAL_WAIT_MS` (4) past the boundary for the frame the app is about to publish (`fg_arrival_waits` / `fg_arrival_hits`) and
only then repeats the rendered frame. Both rules exist because an app released at a boundary publishes its frame near a boundary: without
them the schedule flipped between "just before" and "just after" (a frame dropped, then one frozen) at 6 % of the boundaries in the rig's
ideal-timing case. Every output is stamped with a tracking sample newer than the last sent frame, and when two are waiting the older of
the two is taken so that one stays in hand for the next boundary (`fg_in_hand`; the Vision Pro sends one sample per display period and
Wi-Fi delivers them bunched, a quarter of the gaps over 15 ms, so a boundary that takes the newest sample as it lands leaves the next
boundary waiting for a late one: 7-14 % skipped boundaries on 2026-10-16, each a frozen frame). A boundary that still finds none sends
nothing and what it owed stays owed (`fg_no_sample`, the pattern slides one boundary); a frame without a
projection layer (quad-only loading screens) goes out as is; a frame still due when the encoder overran is dropped for the synthetic frame
between the two newest (`fg_dropped`). With the generator on the newest waiting frame always wins a pick (older ones superseded): the shim's
half-rate pacing runs open loop and the generator consumes one frame per two boundaries, so a standing queue would never drain otherwise.
When the GPU/driver has no flow engine the host logs a WARN, streams as without the feature and keeps the game at full rate. **The regime switch, and the hold that was tried (2026-10-23, removed in 1.0.1).** With one sample in hand every output's stamp
advances by exactly one of the headset's samples per boundary, and a sample late by less than a period costs nothing (the one in hand covers
its boundary, the late one is stamped at the next). A sample late by more than a period, or lost, left a boundary with a single unused
sample, which was stamped: the stamp jumped two samples and every later output was one period younger, until a skipped boundary followed by
a bunch rebuilt the one in hand and moved them back. On the Vision Pro that was the total latency switching between 67 and 77 ms in 10-20 s
cycles, each switch a pose-age jump shown as a hitch while the head turns. `regime_switches` counts these switches (the number
of unused samples left behind the stamped one changing between one and none). With the hold on (it was a setting then) such a boundary waits for the next sample like any other and otherwise repeats once (`hold_skips`); more than 5 of those in a second step
the hold aside until they thin out (`hold_bypassed`). The rig argued against it as a default: its uplink tail (up to 14 ms, over a period) makes such
late samples frequent, the hold skipped 3.4 boundaries a second and the head path went TREMBLE (`late_turn_fg`, one sample in 150 delivered two
and a half periods late, hold on: 149-208 hold skips, 22-57 bypassed, 114 regime switches left, head TREMBLE once and CLEAN once, motion JUDDER; hold off: 60-75 skipped boundaries, 1278 regime switches a minute, CLEAN and SMOOTH). The Vision Pro's Wi-Fi is
like that: the night of 2026-10-23 (Gears, 4 h 39 at 1/2, hold on) counted 5.5 regime switches a second, hold skips 2.4 a second = 97 % of all
skipped boundaries (2.6 % of boundaries against 0.6-2.4 % with the old rule on earlier nights), the bypass engaging about once a second. So the
67/77 ms reading is not a slow cycle but a sample late by more than a period about three times a second, a Wi-Fi fact the pipeline can only
trade between a repeat and a pose-age jump; the old rule (jump) is the only rule now, and `regime_switches` stays as the counter.

## Rates (1.5.0): x2 and x3

The streamer window offers the multiplier as two segments, **x2** and **x3** (`video.frame_gen_rate`, live command `frame_gen_rate <name>`). The
game is paced at a fixed fraction of the display rate, and every generated frame sits at a fixed fraction of the time between two rendered frames:

| multiplier | setting | the game | the host | for games that render at |
|---|---|---|---|---|
| x2 | `half` (default) | released every 2nd boundary (50 fps at 100 Hz, 45 at 90) | S(A, B, 1/2), B | 50-66 fps, and the safe choice |
| x3 | `third` | every 3rd boundary (33 / 30 fps) | S(A, B, 1/3), S(A, B, 2/3), B | 34-49 fps |

An older `two_thirds` or `uncapped` setting runs at x2. The game fps lock (`video.frame_gen_cap_fps`, docs/EXPERIMENTAL_SWITCHES.md) applies in
every mode, generation off included. Choosing: the 10-second `frame generation perf` line reports the game's `app fps`; pick the multiplier the
game sustains with margin. x4 was considered and not added (the owner: visually bad).

Why fixed regimes only (1.5.0, 2026-11-22):
- **RIFE 4.4 places the content right only at fixed fractions.** Measured 2026-11-22 (`harness/rife/t_linearity.py`, docs/NEURAL_RIFE_CUDA.md
  "Output time"): below about t = 0.12 it puts the content behind frame 0, between 0.5 and 0.6 it sticks to 0.5, above about 0.9 it overshoots;
  1/3, 1/2 and 2/3 are within 0.02. The 2/3 rate ("x1.5") asked for any t and wobbled in the field (Hellraiser, 2026-11-22); the 1.4.2 hotfix
  made it steady but no better than the optical-flow generation. On the boundary grid a 2/3 rate cannot be a fixed pattern (boundary-locked
  releases alternate 10 and 20 ms frame times, which engines with frame-time smoothing turn into judder), so it had to ask for any t.
- **A regime that follows the game's jitter amplifies its hitches.** The automatic level ladder was removed on 2026-10-17 for the same reason
  (each switch a visible hiccup, "Game profiles" below).
- **OFXR-Bridge reached the same design**: fixed integer multipliers and fixed RIFE fractions.

Removed in 1.5.0: the 2/3 rate (`two_thirds`, "x1.5", since 2026-10-16) and the experimental **uncapped** mode (config and an Advanced row, since 2026-10-15), both run by
the content-clock planner (any t between two rendered frames, behind a lag controller; `fg_uncapped.csv`, the perf line's game period, lag,
mean t, mean age, behind and ahead). Their design and headset nights are archived in docs/permanent_record/FRAME_GENERATION_UNCAPPED.md.

### Game profiles (2026-10-17): the engine records, the launcher proposes

The in-engine controller ("Auto": a level ladder with trials, a settle rule, an off level, a per-game memory) was removed on 2026-10-17 after
two headset nights. It worked where the stream's verdict was clean, but every trial was a visible hiccup, its memory was keyed by executable
only (the Vision Pro's verdicts polluted the Quest's, half the pixels), and the "off" level it was built to reach lost to 2/3 on both
headsets (the plain path repeats 9-14 % of the display periods at display rate). The level is now **fixed per run** as far as the engine is
concerned; the launcher owns the judgement.

- **The host records.** At every game end (runs of 20 s or more) one entry in `config/games.json`, keyed by executable, then the headset's
  name, then the level (`third` | `half` | `off`; a record made before 1.5.0 may hold `two_thirds`, shown as x1.5 in Game history): duration, display Hz, rendered and streamed fps, the headset's repeated
  display periods as the **median 10-second window** of the run (`headset_repeated_typ`, what the game is like most of the time) and its
  90th percentile (`headset_repeated_p90`, the heavy parts), the rendered fps of the slowest tenth of the windows (`rendered_fps_low`), the
  host's repeat share, the skipped-boundary share, the run count. A level
  changed during the run restarts the record from that moment, so a record belongs to one level. Log line `game run recorded:` and event
  `game_run`. The host decides nothing.
- **The launcher proposes.** A game is only known once it streams, so the proposal is applied at game start (the first second runs at the
  slider's level, the record restarts at the switch); the slider is the default for a game without a record, and the user's choice with the
  tick off. The "Recommended" tick (`video.frame_gen_recommended`, off by default since 2026-11-10) reads games.json when a game starts on the connected headset: the fastest level whose last run was clean (typical window: the headset repeated under 5 % of its periods AND the
  host repeated under 5 % of its outputs, run of 30 s or more) is set on the
  slider, which is greyed while the tick is on; if that run filled its cap (rendered at least 95 % of the level's fps) and the next level
  has no run yet, the next level is proposed once, and its run then speaks for itself. No clean level: the one with the fewest repeats.
  No run at all for the game on this headset: nothing is proposed and the slider stays live (1/2 on a fresh install). Unticked, the slider
  is yours at its current value. The proposal is made on the typical window, not the worst: hiccups are a fact of life in VR and a heavy
  corridor must not cost the rest of the game a level (user, 2026-10-17). No pop-up: when the game ends the launcher's "Streaming" box turns
  into "Streaming (last session stats)" (average and slowest-tenth fps, repeated periods typical and heavy parts, host repeats, skipped) with
  the line "Frame generation recommendation: ... next time"; the live numbers come back with the next game.
- **Recenter.** A generic host command `recenter` turns the published tracking space so the head's forward at that moment is forward and
  its position the origin (height as before). The launcher sends it at every game start (verified on the Quest 3 with Valor Mortis and
  Carma, 2026-10-17; the Vision Pro's own centring at connection agrees with it) and has a "Recenter" button.

Lab for the rates (3080 Ti simrig, 2026-10-16, 40 s each, marker on the wall clock; `third`, `third_slow`, `third_mv`, `stutter_third`,
`stutter_fg` as the half-rate regression; the 2/3 rate's variants went with it in 1.5.0):
- 1/2 unchanged: stutter_fg SMOOTH, frozen 1.3 %, step cv 0.18-0.20.
- 1/3: the pattern runs as designed (two synthetic outputs then the rendered frame, superseded frames 8-10 per 2200 once the sample-miss
  rule below was in), but the lab's 5 px marker is a hard case at 30 ms game steps: it moves 14 px per pair, past what the optical flow's
  8 px blocks resolve, so the synthetic frames under-move it and the rendered frame catches up (steps small, small, big). With the probe's
  exact vectors the steps are uniform (4.0 / 4.0 / 4.0 px) except where a boundary had no fresh tracking sample. The 1/3 rate is where the
  per-frame motion is largest, which is the case the vectors exist for; a 1/3 verdict with flow is a thin-object verdict, not a planner one.
- The sample misses. The lab's misses depended on the random phase between the host's boundary grid and the simulated headset's sample
  delivery (1 % to 13 % of boundaries between runs), and a rule was tried that dropped the synthetic output of a missed boundary instead
  of delaying it (delaying slid the pattern, the next arrival queued and a newer one superseded it: 7 % of the game's frames at 1/3 in
  the lab). On the headset (2026-10-16) the misses were 7-14 % of the boundaries in every mode, the headset's samples arriving bunched
  over Wi-Fi, and the drop rule turned each miss into a frozen frame followed by a double step: a regression in every rate against the
  night before. Both are gone with the one-sample-in-hand stamping above (the miss needs a sample a whole period late) and the delayed
  output is back (a rare miss then costs one repeat, not a jump). The `frame generation samples` log line every 10 s and the game summary
  carry the skipped boundaries, the waits and the headset's sample spacing, so a bad Wi-Fi night is read from the log, not guessed.

## Telemetry

`encoder_stats.pipeline.frame_gen`: `synths`, `reals`, `repeats`, `holds` (boundaries filled by the generator), `no_sample`, `in_hand`, `ts_jumps`, `dropped`,
`queued`, `arrival_waits` / `arrival_hits` / `arrival_wait_ms_sum`, `sample_waits` / `sample_wait_ms_sum`, `errors`, `passthrough`, and `gen` = `nvh_fg_stats` (flow/synthesis GPU ms, flow size, engine info; since the refactor after 1.5.4 also `flow_runs`, `cam_turn.source` / `from_fields` / `from_flow`, `neural.prep_reused`, `direct.ready` / `outputs`).
General log every 10 s with generation on: `frame generation samples: N outputs, S boundaries skipped for want of a tracking sample (x %), W waited for one (mean m ms), H stamped
with one in hand; tracking spacing p95 / max (gaps over 15 ms)`; the `game ended` line carries the game's skipped boundaries. Event `frame_gen`
at start (and at every encoder rebuild). Frame fates (debug flavour, `host_pipeline_fates.csv`): `I` ingested (1 = pair), `G` synthetic
sent, `R` rendered frame sent, `Q` rendered frame re-sent; `host_frames.csv` slot column -2 (synthetic) / -3 (re-stamped rendered).

## Lab (headset-less)

`harness/simrig`: `python3 harness/simrig/run_sim.py build` then `run stutter,stutter_fg` (head still, app frame time drawn from 50-70 fps,
moving marker) and `run stutter_turn,stutter_turn_fg` (head turning 45 deg/s); `steady` (generator off, ideal timing) is the generator-off
reference (the rig's own ~6 % empty boundaries read as frozen periods there). The probe's `XR_PROBE_MOVING=25:0.25` draws a rectangle
swinging in world yaw 7 deg below the ring; the viewer measures it (`moving.csv`) and `judge.py` reports `motion`, measured per distinct shown
frame against the frame's timestamp (the rig's viewer wakes up late, so per-tick measurements were luck): hf rms of its world angle after a
local quadratic fit in time, frozen display periods (a new frame whose marker did not move, or a timestamp gap the host did not fill: frames the
viewer missed are cross-checked against `host_frames.csv` and counted apart), step regularity; verdict SMOOTH (hf <= 0.10 deg, frozen <= 5 %) /
JUDDER next to the usual CLEAN / TREMBLE of the head-rotation path. The marker's measurement also doubles as a ghosting probe: a synthetic frame
whose marker is doubled or lost to the crossfade fallback shows no single rectangle (`visible_pct`). `steady_fg` is the generator's null case (ideal timing, must be CLEAN + SMOOTH). Generated frames are always
rendered and encoded for real in the rig (the viewer shows the encoder's input).

Live harness: variant setting `{"frame_gen": true}`; scenario key `frame_gen` in `harness/scenarios/*.json`.

## Synthesis: neural (default) and edge (the fallback)

Two syntheses draw a generated frame (`video.frame_gen_synthesis`, Advanced settings: `neural` | `edge`; env `AIRFRAMEXR_FG_SYNTH`,
`--frame-gen-synthesis`): **neural** (the default since 1.4.2, "Neural fields" below) and **edge**, from the optical flow alone:

- **edge** (the default from 0.6.1 to 1.4.1, the fallback since; it also draws every output by itself without the network's files or on a GPU
  before the RTX 30 series), ideas from VectorXR (MPL-2.0, github.com/DienerTech/vectorxr), re-implemented: per flow block our own luma
  match cost (sampled at the sub-texel vector; a vector must beat no motion, which zeroes the engine's noise vectors on flat content) and a
  3x3 cost-weighted vector median; per output pixel the vector solved where the content comes from (two fixed-point steps), at motion
  boundaries the neighbouring vector both frames agree on, doubtful motion shrunk toward the real frame (a little local judder instead of a
  double image), the previous frame blended in by the time weight, gated by its colour agreement only as far as the vector is doubted.
  Lab (5090, steady_fg / stutter_fg, marker position error): 0.030-0.036 deg, CLEAN + SMOOTH; headset (Valor Mortis, 2026-10-24): "looked
  great". Cost (5090, 7104x3200, stutter_fg, all outputs): synthesis 0.24 ms average, flow 2.17 ms, no added latency.

Removed in 1.5.0: **classic** (the 0.4-0.6 crossfade recipe studied from OFXR-Bridge, see "Borrowed from OFXR-Bridge") and **edge-blend** (edge
without the photometric gate). Edge beat classic (judge, 2026-10-26: whole-frame PSNR +2.0 dB, 52 of 63 cases; sharper at the motion boundaries in
63 of 63; visibly better side by side on the headset, 2026-10) and tied with edge-blend (docs/FRAME_GENERATION_JUDGE.md). An older `classic` /
`edge-blend` setting draws with edge.

The game's DLSS motion vectors were an alternative motion source from 0.4 to 0.6; they were removed in 0.6.1 (archived: docs/PERMANENT_RECORD.md).

## Neural fields (on by default since 1.4.2)

The default synthesis since 1.4.2 (`frame_gen_synthesis` "neural" in the Advanced window; "edge", the optical flow's synthesis, is the
fallback the user can pick, 1.4.1's generation): RIFE 4.4 (Practical-RIFE's weights, vs-rife's model code, MIT) computes, per
pair, the motion from the output time to each frame and a blend mask, at a fraction of the eye resolution (`video.frame_gen_neural_scale`, computed by the launcher at every start since 1.5.4: the network held at the owner's reference density over the box, at most 0.5, so a Sharp stream or a raised resolution no longer makes it, and its GPU time, grow; a Quest keeps 0.5; the lab's env `AIRFRAMEXR_FG_NEURAL_SCALE` overrides it; smaller networks than the reference lose most of the gain over edge, docs/PERFORMANCE_FINDINGS.md, docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8), with our own
CUDA network (`airframexr_rife.dll`, docs/NEURAL_RIFE_CUDA.md: the recipe, build, checks); the output pass composes the picture at full resolution
from them (one sample of each original frame through the same rotation chain as the flow; the older frame fills outside the newer view), and
keeps still content exact where both frames agree within `AIRFRAMEXR_FG_NEURAL_STILL` (0.02) and the fields move less than
`AIRFRAMEXR_FG_NEURAL_STILL_PX` (1 px). The network places the content right only at fixed fractions, so the rates ask only for those (docs/NEURAL_RIFE_CUDA.md
"Output time"). Each output uses fields of its own time: x2, one run per game frame at t = 1/2, made early; x3, one run per output, at 1/3 and 2/3.
Until the refactor after 1.5.4 the optical flow kept running for every pair, only to feed the camera turn's measurement; the measurement now reads
the fields and the flow runs only for an output the edge synthesis draws ("Passes per pair and per output" below; `AIRFRAMEXR_FG_TURN_SOURCE=flow`
is the way back). Files, loaded at run time from the host's `neural` folder (or
`AIRFRAMEXR_FG_NEURAL_DIR`): `airframexr_rife.dll` (747 KB, CUTLASS compiled in, BSD-3-Clause) and `rife44.afxw` (10.5 MB of weights), built by
`nvenc/rife/build.ps1`; CUDA through the driver's nvcuda.dll; RTX 30 or newer. Missing files, a GPU before the RTX 30 series or a failure leave the edge synthesis in charge;
in debug mode the host log says which ("frame generation neural fields WxH per eye" or "... off: <why>" at enable, a "frame generation neural"
perf line per window).

Measured: judge (5090, docs/FRAME_GENERATION_JUDGE.md), neural minus edge, boundary band PSNR: +0.91 dB over 60 cases at 1032 x 1104 (stick walks
+2.3 .. +3.9; t = 1/3: +0.89), +1.04 dB at the owner's 1920 x 2368 (walks +2.5 .. +3.1, head +0.3 .. +0.5, scene x8 -0.3 .. -1.1); fewer double
images, a little softer. Cost at the owner's size: the network 1.77 ms GPU per run (CUDA, on the shader cores the game uses), the compose pass
0.14 ms (edge 0.19), CPU 0.3 ms per run. Streamer path (2026-11-22) `e2e_fg_neural` (1760 x 1600, probe at 45 fps) and `e2e_fg_neural_23` (the 2/3
rate, removed with it in 1.5.0): every generated output composed from the fields, 0 failures, 90 fps held, 1.24 ms per run. Field (TensorRT backend, same model, same fields,
2026-11-22, Hellraiser, Gears): better than the edge synthesis; x1.5 / x3 shook until each output got fields of its own time (fixed). Not yet: a
game on the CUDA backend; the GPU cost under a GPU-bound game.

## Passes per pair and per output (the refactor after 1.5.4; built, not run on a GPU)

Three changes to what the generator runs, each with its switch (an environment variable read once at start: `docs/EXPERIMENTAL_SWITCHES.md`
section 2), the new behaviour the default. **Nothing here has run on a GPU**: checked by `tools/wsl/check_cpp.sh`, `check_msvc.sh`, `test_host.sh`
and `tools/wsl/check_fg_shaders.sh`, which compiles the generator's shaders (HLSL inside `framegen.cpp` / `neural.cpp`, compiled at run time) with
fxc: every entry point with the profiles and macro sets the code uses, read from the code.

| | until 1.5.4 (and with the switch) | now (neural synthesis, the default) |
|---|---|---|
| per pair | prep (4 small draws), the optical-flow engine, the cost per block (PSUnpack), the copy to the staging texture, the 3x3 median (PSFilter); the network's prep + run (x2: 1, x3: 2, the prep both times) | the network's prep + run (x2: 1; x3: 2, **the prep once**); with the camera turn: prep (4 small draws), **one pass per flow block that turns the fields into the measurement's record** (PSTurnNeural), the copy to the staging texture. No engine, no median |
| per output | the output pass at the stream size, then the encoder's foveation pass resampling it into NVENC's input | **one pass, in the foveated layout, into NVENC's input** (PSOutFov) |

The edge synthesis (the user's fallback, or no network) runs what it ran. `docs/PERFORMANCE_FINDINGS.md` has the measurements these start from: the
flow stage at 1 ms (1920 x 2368) to 2.2 ms (7104 x 3200) of GPU per pair on the 5090 ("Branch fg-performance", whose item 2 was the same lazy rule
for the DLSS vectors of the time), and the zero-copy encoder input the direct output draws into ("Tried and removed or left off": 0.2 ms, kept).

**1. The camera turn is measured from the network's fields (`AIRFRAMEXR_FG_TURN_SOURCE`: unset / `neural` = this, `flow` = the flow of every pair,
as before).** The estimator (`harvestTurn`) is unchanged and reads the same record per flow block: xy = the backward vector in full-resolution pixels
(the block's content in the newer frame B is at centre + xy in the older frame A as aligned into B's camera), z = our luma match cost of that vector
on the flow-size prep (plus the small motion penalty; "still" with the still cost when standing still matches within 0.004), w = 1 where the block
has texture. Only the vector's source differs: RIFE gives, at the output-time pixel o, the displacement to A (xy) and to B (zw) in network pixels,
so the content at B's pixel b is the o with o + zw(o) = b (two fixed-point steps) and its backward vector is xy(o) - zw(o), whatever the fields'
time; network pixels x (eye width / network width, eye height / network height) = full-resolution pixels. The cost is still measured on the
flow-size prep (the four small draws stay), not on the full-resolution frames or the network's own inputs: it is then the number the estimator's
thresholds were set on, at one size whatever the network's scale. Order of operations (`FrameGen::startPairFields` has it in full): x2, at ingest:
the fields at 1/2, then the record and the copy; the first output reads it (waiting only while a turn is in progress, and then for the network run
it is composed from anyway). x3: nothing at ingest (fields belong to one output time); the first output runs its fields, stages the measurement from
them and reads it under the same rule; the second output reads it otherwise. A correction moves the yaws and the fields are run once more with the
corrected turn. An output the network cannot make is drawn by the edge synthesis, which runs the flow then (and stages the measurement from its
vectors if the pair has none). Stats (`gen.cam_turn`): `source` (`fields` | `flow`), `from_fields`, `from_flow` (pairs measured from each);
`gen.flow_runs` (engine runs: about 0 with the fields); `gen.flow_ms` is then the measurement's own passes.
**2. The network's prep is kept between two runs of one pair (`AIRFRAMEXR_FG_NEURAL_PREP_CACHE=0`: redone every run).** At x3 the second output's
run differs from the first only in t; the two frames at the network's size are a function of the pair and the views alone (the network does not
write them). A new frame or a corrected camera turn redoes it. Stat `gen.neural.prep_reused`.
**3. The direct output (`AIRFRAMEXR_FG_DIRECT=0`: the two passes).** With foveated encoding on and the zero-copy encoder input on, the streamer's
outputs are drawn once, in the foveated layout, into NVENC's next input frame: for each foveated pixel the source position is computed with the
encoder's own mapping (`fovSource` in `framegen.cpp`: the lines of `CompressAxisAlignedPixelShader.hlsl`, which `check_fg_shaders.sh` compiles in
that shader's frame and compares with the committed bytecode of the encoder's pass) and the output is shaded there. The same picture in the
centre, where the foveation is 1:1 and pixel-aligned; at the edges one Catmull-Rom evaluation per foveated pixel where the two passes took a
bilinear tap of the full-size output. A rendered frame that needs no rotation is no longer copied: it goes through the same pass with the
identity (counted in `copies` as before). The mask: the polygon is tested per pixel in the source eye's uv, black outside (the foveation's edges
are a quadratic blend, not linear pieces: a straight edge of the polygon is a curve in the foveated frame, so it is not drawn as geometry there);
the mask's fill, the QP map and the timing queries run as on the two-pass path (`ffr` time is then the fill alone; the pass is in `synth_ms`). Not
used: without foveated encoding, with `AIRFRAMEXR_ZEROCOPY=0`, in a sim-rig build (its viewer shows the stream-size output) and by the lab's own
callers (the judge, the benchmark), which read `FrameGen::Output()`. Stat `gen.direct`: `ready`, `outputs`.

What a GPU run looks at first: `flow_runs` stays near 0 and `cam_turn.from_fields` follows `pairs` (else the switch did not engage); the stick-turn
scenarios (`optional/e2e_fg_stick_turn_{off,on}`, `harness/fg_judge.py --pans`) against `AIRFRAMEXR_FG_TURN_SOURCE=flow`: `measured` / `doubtful` /
`corrections` in the same proportions and the same dB (a camera-turn dump, `AIRFRAMEXR_FG_CAM_TURN_DUMP`, holds the records of either source in
one format); `neural.prep_reused` = one per pair at x3; with the direct output `direct.outputs` follows the generator's outputs, the picture is in
place on the headset (a wrong mapping shows as a bent or shifted picture on generated frames only) and `ffr` time falls to about 0.

## With a mask profile: only what the lens shows is generated (1.4-foundation, 2026-11-20)

With a mask in force (the profile's `video.encode_mask`, the polygons the encoder's QP map already uses), each eye's output pass draws the eye's
visible polygon (a triangle fan, scaled about its centroid for a margin of at least 2 px + the band of 10 % of the eye width) instead of the full-screen
triangle: the pixels the lens hides are never computed. Outside it the output keeps black (cleared once) or the last copied frame; the encoder gives
those blocks QP +51 anyway. The band: until 2026-11-21 the margin was 2 px, so with frame generation on everything past the outline showed an old frame
(7 whole-frame copies in 25 minutes of Gears of War E-Day) while the encoder's QP jumped to +51 there; the encoder's QP now climbs across the same band
(`docs/EXPERIMENTAL_SWITCHES.md`, `encode_mask`) and the generator draws it live. The motion
search still runs on the whole frame: the engine's ROIs were tried and are slower (`docs/PERFORMANCE_FINDINGS.md`). With the direct output
(above) the same polygon is tested per pixel instead of drawn. Lab switch `AIRFRAMEXR_FG_MASK=0`
draws the whole eye (`docs/EXPERIMENTAL_SWITCHES.md`). Measured (3080 Ti laptop, Balanced, half rate, the shipped trade-off profile's mask, 59 % of the
eyes visible, 3 pairs): output pass 0.74 -> 0.54 ms, generator 172 -> 153 GPU ms per second, stream 77.2 -> 80.4 fps.

## Stick turns: the camera turn (on by default since 1.4.1; `AIRFRAMEXR_FG_CAM_TURN=0` turns it off)

Field 2026-11-20 (Hellraiser, 1.5x, ~41 fps): trailing on the right stick, none on head turns. A head turn never reaches the optical flow (A is turned
into B's camera first); a stick turn is a turn of the play space the head pose does not carry, so it reached the flow whole, and the flow as configured
does not follow a large uniform motion (no engine setting helps: `docs/FRAME_GENERATION_JUDGE.md`). With the switch on:

1. Each rendered frame carries a **camera yaw** (about the tracking up axis) on top of its head orientation; every rotation the generator uses (the
   alignment before the flow, the output view, A from B) takes the effective orientation. The output view is the stamp's head orientation turned by the
   yaw interpolated at t, so a generated frame shows the turn at its own moment.
2. The **pair's turn** is predicted as the measured turn rate times the pair's own content-time step (`nvh_fg_ingest` frame time: the display time the
   frame was rendered for); under our pacing a game's frames are 2 or 3 display periods apart and its turn steps with them.
3. The flow of a pair runs when its newer frame arrives (not at its first output), and its unpacked vectors are copied to a staging texture.
   (With the neural synthesis, since the refactor after 1.5.4: no flow; the same record per block is written from the network's fields,
   "Passes per pair and per output" above.)
   The **measurement** (`FrameGen::harvestTurn`, CPU, every second block): per textured block, the azimuth about the up axis of its direction in B
   against its match in the aligned A, in tracking space; the weighted mode of the differences (0.05 deg histogram, then the mean around the peak) is
   the part of the turn the prediction missed. The HUD, moving things and parallax do not turn with the camera and fall outside the peak. Under 200
   blocks or under 30 % agreeing: no turn. **v4 (2026-11-21, from the Hellraiser dumps):** a block where standing still won votes only if that match
   is good (cost < 0.008): in a dark, grainy game such blocks are noise and voted "the prediction was right", which hid every turn start (17 % of the
   measurements doubtful, 12 % corrected in the field); the peak window is +-0.2 deg (a real game's turn is a broad peak), a non-zero miss must
   spread over 35 % of the eye width (not one moving object), and a doubtful measurement keeps half of the prediction instead of dropping it. Offline on
   the 120 dumps: 119 / 120 confident (v2: 104); the lab's cases unchanged within 0.2 dB.
4. A **missed prediction** (more than 0.25 deg: a turn starting, stopping, reversing) moves the pair's yaw (and the newer frames') and redoes the
   pair's flow once. The pair's first output reads its measurement without waiting when it is ready; while a turn is in progress (a prediction
   over 0.1 deg) it waits for it (the rest of our own GPU work: 0.7 ms on average, 3.9 ms at most in the lab).
5. The edge the turned newer frame does not cover is taken from the older one (it showed it), else black as before.

Cost (5090, the owner's stream 1920 x 2368): the flow as before (1 ms) plus one more at turn changes (5.6 % of the pairs on the lab's stick
cycle), the measurement 0.35-0.9 ms CPU per pair on the encoder thread. (Measured with the flow as the turn source. With the fields, the default
with the neural synthesis since the refactor after 1.5.4: no flow, the measurement's own small passes, one more network run at a turn change, and
the wait of a turn in progress now covers the network run; not measured.) Measured: `harness/fg_judge.py --pans ... --pan-warm 3` (sustained, start,
stop, reverse) and `optional/e2e_fg_stick_turn_{off,on}` (the probe's `XR_PROBE_STICK_TURN`; at x3 since 1.5.0). Not yet: a headset,
pitch (yaw only: VR games turn on the stick in yaw), a game whose stick turn rolls the view.

## Borrowed from OFXR-Bridge (LGPL-3.0, github.com/tig3rmast3r/OFXR-Bridge): the first synthesis and the never-block rule

The first synthesis ("classic": the default until 0.6, an option until 1.4.2, removed in 1.5.0: edge beat it): rotation-compensated flow (there analytically subtracted,
here by aligning A into B's camera before the engine), midpoint sampling at ±flow/2, confidence = saturate(1 - 6 max|dRGB|) x (1 - cost/255),
crossfade fallback, no hole filling. Still in use: the rotation compensation before the flow and the never-block rule (the generator runs in the
encoder thread off the game's path; errors fall back to the plain frame). Not taken: its
D3D12 synthesis path and D3D11 interop (our frames are already composed side by side on the encoder's device), the FidelityFX backend
(NVIDIA only), the DLSS motion-vector provider.

## Known limits and open questions (2026-10-14)

- **Vision Pro re-stamp question: answered, fine.** Every output is stamped with a sample it was not rendered with and rotated to it; the
  Vision Pro trembled with the alternating host-side re-stamping of 2026-10-13, but with every frame treated the same (uniform staleness)
  the first headset session (2026-10-14, Callisto Protocol, 5090) was visually good, no tremble, 1.1 % missed display periods against 38 %
  without the generator, total latency 57 ms against 86 ms (the half-rate budget removes the GPU-bound game's standing queue). Generator cost
  on the 5090 at the foveated size: flow 2.3 ms, synthesis 0.13 ms.
- Interpolation only (t = 1/2 at x2, 1/3 and 2/3 at x3); extrapolation (t > 1) would remove the added period at the cost of
  disocclusion artefacts.
- Generation off is a choice, not a level: a game holding a steady 70-75 fps is often better left at full rate (2026-10-16); the switch and
  the multiplier in the streamer window act live.
- Quad/cylinder layers are composed into the frame by the shim before the generator sees them, so HUD quads are interpolated like the
  scene (OFXR-Bridge copies them verbatim instead). A frame with no projection layer at all (a loading screen or a menu made of quads:
  Zelda BotW through BetterVR) is passed through as it is and drops the generator's held frame, so nothing stale is repeated between such
  frames (2026-10-16: the inventory alternated with the last world frame before this).
- The flow runs on gamma-encoded colour at 50 %; its input scale (0.5) and engine preset (fast) are fixed.
- **Small fast high-contrast objects ghosted** with the first (classic) synthesis (2026-10-14): its confidence fell to zero at any misaligned hard
  edge, so the rig's marker fell back to the crossfade (two half-bright copies) in 11 % of the synthetic frames. Edge shows the real frame where
  the motion is doubtful instead, and classic was removed in 1.5.0.
- **Sharpness.** Every output is a resample of the rendered frame at sub-pixel offsets (the rotation to the stamp sample; the flow displacement
  for synthetic frames), which the first headset session saw as a lower resolution. Since a1dfeb3 the colour fetches are Catmull-Rom (5 bilinear
  taps) and a rendered frame whose stamp orientation is within 0.02 deg of its render orientation is copied as is (`gen.copies`). If it still
  reads softer than the game, the next steps are a sharpening term in the output pass or sending rendered frames unwarped once the client can
  take their own stamp.

Why both repeat counts (2026-10-17, Valor Mortis on the Vision Pro at 100 Hz): at 1/2 the game rendered 39 fps against a 50 fps cap, the host
re-sent its last frame on 14 % of the outputs (`host_repeats_typ`) while the headset itself repeated only 0.4 % of its periods (it was shown
a frame every period, with frozen content). A proposal made on the headset's count alone said 1/2; the user's eyes and the host's count said
1/3 (0.2 % host repeats, 0.5 % headset). Both are in the record and both must be under 5 % for a level to count as clean.
