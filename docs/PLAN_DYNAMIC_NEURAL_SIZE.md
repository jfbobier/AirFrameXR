# Plan: a neural network input that does not grow with the stream's sharpness

Status: **measured 2026-11-30 on the RTX 5090 (section 8); rule (B) BUILT 2026-12-01 on `release-1.5.4`, lab-tested on the RTX 3080 Ti, headset test pending [owner]**. Plan written 2026-11-30. Owner decisions marked **[owner]**; everything else is a proposal.
Rules that apply (CLAUDE.md): the engine (`nvenc/`, `tools/host/`, `ovrshim/`) is touched only after asking; targeted change; a manual setting only with a measurement
that justifies it; no auto mode (the owner declined an automatic neural-to-edge fallback on 2026-11-30).

## 1. Why this plan

A tester ("kt") reports that 1.4.1 is faster than 1.5.3 at the same parameters. His logs (`1.53.zip`, `logs1.41.zip`, SWGR on an RTX 5090, Vision Pro,
2026-11-30) were read on 2026-11-30. What they show:

| | 1.4.1 | 1.5.3 |
|---|---|---|
| FG synthesis | edge | **neural** (the default since 1.4.2) |
| Bitrate setting | 500 Mbps | 300 Mbps |
| Picture preset | **Sharp** | Sharp |
| Game fps (median) | 47.8 to 49.8 | 48.7 to 49.8 (the same) |
| Streamed fps (median) | 99.7 / 99.9 | 77 to 91 |
| Headset: new frames shown per second | about 99 | 76 to 92 (the headset's own count, independent of host accounting) |
| Encode p50 for the same encoded frame | 7.0 to 7.2 ms | 8.5 to 11.6 ms |
| GPU busy | 57 to 61 % | 72 to 85 % |
| Neural run (GPU) | none | 4.2 to 5.6 ms median, mean growing to 7.7 ms in a long run, spikes to 16 to 18 ms |

Not accounting: the host counts submits and sent frames the same way in both builds, the shim reports no resubmits to inflate them, the game's own fps is equal.
Two effects are mixed in 1.5.3: the neural run's cost (the stream is 1.84 times the game rate in the cleanest run, 2.0 in 1.4.1) and **tracking drop-outs**
(repeated "tracking dark for 100 ms", up to 21.6 % and 47 % of boundaries skipped in two runs, which cause the deepest dips; 1.4.1 had 7.4 % in one run, so it is not
build-specific). Settings that differ besides synthesis: bitrate, and debug logging (on for most 1.5.3 runs). The three could not be separated from these logs.

## 2. The idea

kt chooses the **Sharp** picture preset: all the precision the narrower field of view saves is reinvested in clarity (the stream keeps the golden 3648 x 3200 pixels
over his smaller FOV box). That is a good use of the stream. It should not also make the **motion estimate** more expensive: the neural network only computes motion
and blend fields, and the output is composed at full resolution from the two real frames (`framegen.cpp`, `neuralSynth`), so the network's size sets the *precision
of the motion*, not the sharpness of the picture.

Today the network's input is `eye size x 0.5` (`neuralScale`, `AIRFRAMEXR_FG_NEURAL_SCALE`, default 0.5), so a sharper stream means a bigger network input and a longer
run. **Proposal: size the network from the field of view at the Balanced density, not from the stream.** Sharp (or supersampling) then costs the network nothing.

Rule, per eye:

    net size = 0.5 x (the stream the Balanced preset would give for this FOV box)       [the reference: "half frame, my FOV, middle precision"]
    capped at  0.5 x (the real stream size)                                              [Performance: 3/4 density is already below Balanced]

with the Balanced stream = `golden x (box sum of the FOV) / (box sum of the Vision Pro at FoV 1)` per axis (`PipelineModel.cs`, `AvpBoxAtFov1` = 1.7909 / 1.02175 /
1.2211 / 1.02175, so sums 2.8127 wide and 2.2429 high; rounded as the GUI rounds it).

This keeps the motion precision **per degree of view** at the reference's (what the owner tests with), and makes the cost independent of the sharpness choice.
The cost still grows with the FOV (a wider FOV needs more pixels for the same precision per degree): that is the honest trade, not a bug.

### What it would change for kt (computed from the numbers above; verify in step M1)

| kt's FOV box (outer / inner / up / down) | stream today (Sharp) | network today (x 0.5) | network by the rule | ratio |
|---|---|---|---|---|
| profile `kt` 1.20 / 0.80 / 0.70 / 1.00 (box 2.00 x 1.70) | 3648 x 3200 | 1824 x 1600 = 2.92 Mpx | about 1297 x 1213 = 1.57 Mpx (scale about 0.37) | 1.9 |
| profile "AVP optimized performance" 0.97 / 0.71 / 0.69 / 0.63 (box 1.68 x 1.32) | 3648 x 3008 | 1824 x 1504 = 2.74 Mpx | about 1090 x 942 = 1.03 Mpx (scale about 0.31) | 2.7 |

The run time is roughly proportional to the network's pixels (5090: 1.2 to 1.8 ms at 0.7 Mpx in the lab, 4.2 to 5.6 ms at 2.9 Mpx in kt's logs). Estimate, not a
measurement: kt's neural run would drop from about 5 ms to about 2.5 ms, the 0.97 profile's to about 2 ms. The owner's reference net size has to be computed the same
way (his session, his FOV): the earlier Enshrouded logs showed a 3072 x 3136 stream for the 0.76 / 0.59 / 0.57 / 0.80 profile, which is not what the Balanced formula gives for that
box, so his preset and box must be checked first (M1).

### Quality: what to expect, and the risk

- Sharpness is kept (full-resolution composition from one sample of each real frame). What can degrade is the motion: at a fast edge, a coarser flow gives ghosting.
- Hypothesis in favour: RIFE works in network pixels, so a **smaller** network input makes the same motion a smaller displacement in pixels, which is easier for the
  network. A network that is too small loses fine motion, a network that is too big sees large pixel motions. Both to be measured, not assumed.
- Constant cost and constant quality per degree cannot both hold for every FOV: the rule fixes quality per degree and lets the cost follow the FOV. If a very wide FOV
  makes the network too slow, the lever is the Performance preset, a manual choice, not an automatic fallback.

## 3. Where it would live (proposal)

The host should stay a plain executor, and a fact lives in one place:

- **The GUI model computes the network scale** (it already knows golden, FOV box, preset and rounding, `PipelineModel.cs`) and writes **one number** with the other
  compiled settings (a `video.frame_gen_neural_scale`-style key in `airframexr.json`, or the compiled session).
- **The host reads it** where it reads `AIRFRAMEXR_FG_NEURAL_SCALE` today (`framegen.cpp:446`, `NeuralFields::Init(eyeW, eyeH, scale, ...)`). The environment variable stays
  as the lab override. Engine change: a few lines, **ask first**.
- No new user setting and no mode: the rule is the default; the Advanced switch for synthesis (neural / edge) stays the only manual choice.
- The network pads to multiples of its stride, so sizes are discrete; the same rounding applies to the rule.

## 4. Measurement plan (no code before M1 to M3)

| # | What | How | Needs |
|---|---|---|---|
| M1 | The exact network sizes today and by the rule, for kt's boxes, the owner's, and stock, in each preset | `harness/pipeline_model_check.py` / the GUI model, a table | WSL only |
| M2 | Motion quality against network size at kt's size | the FG judge (`harness/fg_judge.py`, docs/FRAME_GENERATION_JUDGE.md): scale 0.5, the rule's scale, and one step below, on the Tokyo scene and the walk scenario; the dB against ground truth | lab (3080 Ti or 5090) |
| M3 | Run time and pipeline cost at those sizes on the 5090 | the env var `AIRFRAMEXR_FG_NEURAL_SCALE` already allows it with **no code change**: a lab scenario at kt's stream size, neural ms (`stats.neuralMs`), stream fps / (2 x game fps), GPU busy, encode p50 | 5090 |
| M4 | The field comparison, matched | ask kt: 1.5.3 with edge, 500 Mbps, debug off, the same `kt` profile, then neural with the same settings; send both `config\` folders (`airframexr.json`, `session.json`). If the tracking gaps persist with edge, they are the network or headset, not the streamer | kt |

Decision rule: build it only if M2 shows no visible quality loss at the rule's scale (judge within about 0.3 dB of scale 0.5 at the reference box) and M3 shows the
stream / (2 x game fps) ratio recovering toward 1.0. If the ratio does not move, the network size was not the main cost (the encode path and GPU contention would be next).

## 5. Related, already decided or open

- **[owner, 2026-11-30]** A log-based warning (no debug logs): the streamed rate divided by twice the game rate (0.92 in kt's cleanest 1.5.3 run, 1.0 in 1.4.1), the
  neural run time as a share of the game's frame period, GPU busy, and NVENC (encode p50 near the frame period). A red line after the game, like the VR guard. Not
  built. This plan and the warning are independent; the warning also covers users who stay on 1.5.x defaults.
- **[owner, 2026-11-30]** No automatic neural-to-edge fallback ("not worth doing"). Not reopened here.
- The 1.5.4 branch (`release-1.5.4`) does not contain this; it is the baseline this plan would build on.
- Open: why the encode of the same encoded frame is 1.5 to 4 ms longer in 1.5.3 even at 40 % of the data rate (contention with the network on the GPU is the leading
  guess; M3 shows it if the encode time falls with the network's size).

## 6. Order for tomorrow

1. M1 (no machine needed), then ask the owner for kt's reference (his preset and box) so the rule's "reference" is the one he tests with.
2. M3 on the 5090 with the environment variable (no code), M2 on the lab judge in parallel.
3. Send kt the M4 request.
4. If the decision rule passes: ask to change the engine (the scale read in `framegen.cpp`, the GUI model writing the number), build on `release-1.5.4`, lab, then a headset test.

## 7. Sources

`1.53.zip` and `logs1.41.zip` (kt, 2026-11-30); the Enshrouded logs of the same day; `docs/NEURAL_RIFE_CUDA.md`; `nvenc/hostlib/framegen.cpp` (`neuralSynth`, `neuralPass`,
`Init`); `nvenc/hostlib/neural.h`; `tools/gui/PipelineModel.cs` (the presets and `AvpBoxAtFov1`); `tools/gui/FovPanel.cs` (the three presets: Performance = 3/4 of the
default sharpness, Balanced = the default density, recommended, Sharp = the default resolution's pixels over the user's FOV).

## 8. Results (2026-11-30 evening, RTX 5090, branch `release-1.5.4`)

**[owner, 2026-11-30]** Build rule (B) below on 2026-12-01 ("the only possible explanation for the issues of these users"); the engine change is approved
for that. Open: a rule for other GPUs (8.5).

### 8.1 M1: the rule, (B) = the reference density in network pixels

The reference is the owner's network: 960 x 1184 per eye over his box 0.92 / 0.58 / 0.90 / 0.77 at Balanced (stream 1920 x 2368 from the golden 3648 x 3200,
streamer log of 2026-11-30), that is **640 x 709 network pixels per tangent unit**. Half the default Balanced density (0.5 x 3648 / 2.8127 = 648.5 and
0.5 x 3200 / 2.2429 = 713.4) is the same within the stream's 32-pixel rounding. Rule (B), per eye:

    scale = min(0.5, max(648.5 x (outer + inner) / eye width, 713.4 x (upper + lower) / eye height))

Unlike rule (A) of section 2 (half the Balanced stream of the user's own golden), (B) also holds the network when the golden resolution is raised. It never
goes above today's 0.5, and the larger of the two axes keeps both at or above the reference density. Network per eye today and with (B) (before the
network's 32-pixel padding; `PipelineModel.StreamDensity.Eye` and `NeuralFields::Init` rounding):

| Case (box outer / inner / up / down) | Preset | Stream | Network today | Network (B) |
|---|---|---|---|---|
| owner 0.92 / 0.58 / 0.90 / 0.77 | Balanced | 1920 x 2368 | 960 x 1184 | **960 x 1184 (unchanged)** |
| owner | Sharp | 3424 x 3200 | 1712 x 1600 | 960 x 1184 |
| kt 1.20 / 0.80 / 0.70 / 1.00 | Sharp | 3648 x 3200 | 1824 x 1600 (2.92 Mpx) | 1280 x 1205 (1.56 Mpx) |
| "AVP optimized performance" 0.97 / 0.71 / 0.69 / 0.63 | Sharp | 3648 x 3008 | 1824 x 1504 | 1075 x 936 |
| owner box, golden 4096 x 3584 | Sharp | 3424 x 3584 | 1712 x 1792 | 960 x 1184 |
| stock FoV 1 (Vision Pro box) | Balanced | 3648 x 3200 | 1824 x 1600 | 1800 x 1590 (cost follows the FOV) |

### 8.2 M3: cost (lab, `vision-alvr-154` on the 5090)

Scenarios `harness/scenarios/measure/e2e_nsize_*` (in `measure/` since the 1.5.4 cleanup: runnable by name, not part of `run.py all`) (light probe load; the emulated display ran at 90 Hz, the game at 45) and `e2e_nsizeL_*` (the Littlest Tokyo scene
drawn `XR_PROBE_SCENE_PASSES` times as a game's GPU load, host and emulated display at 100 Hz, frame generation rate half, game 50); the network size through
`AIRFRAMEXR_FG_NEURAL_SCALE`; summary `harness/nsize_summary.py`. These are measurement scenarios: their bookkeeping checks (app exit, display rate, startup
duplicates) fail and are not the point. (The sweep scenarios and `nsize_summary.py` were deleted in the harness prune of 2026-12-17,
the study being concluded; they are in the history up to tag `v2.0.5`.)

Light load, network GPU time per run (both eyes in one batch):

| Stream per eye | Scale | Network per eye | Mpx per eye | ms | Encode p50 / p95 (ms) | GPU busy |
|---|---|---|---|---|---|---|
| 1920 x 2368 | 0.377 | 724 x 893 | 0.65 | 1.13 | 3.26 / 5.77 | 25 % |
| 3648 x 3200 | 0.25 | 912 x 800 | 0.73 | 1.27 | 4.83 / 9.18 | 30 % |
| 1920 x 2368 (owner) | 0.5 | 960 x 1184 | 1.14 | 1.77 | 3.40 / 7.01 | 29 % |
| 3648 x 3200 | 0.311 | 1135 x 995 | 1.13 | 1.82 | 4.64 / 8.64 | 34 % |
| 3648 x 3200 | 0.377 | 1375 x 1206 | 1.66 | 2.78 | 4.85 / 11.20 | 37 % |
| 3648 x 3200 | 0.444 | 1620 x 1421 | 2.30 | 3.92 | 4.80 / 12.48 | 42 % |
| 3648 x 3200 (kt) | 0.5 | 1824 x 1600 | 2.92 | 4.89 | 4.82 / 13.52 | 47 % |

Game load at 100 Hz (16 passes: 72 % busy at kt's size, like his 72 to 85 %; 32 passes: saturated):

| Load | Stream per eye | Network per eye | ms | Game fps | Stream fps | Encode p95 | GPU busy |
|---|---|---|---|---|---|---|---|
| 16 | 1920 x 2368 (owner) | 960 x 1184 | 1.77 | 50.0 | 98.9 | 7.71 | 38 % |
| 16 | 3648 x 3200 | 1824 x 1600 (0.5) | 4.92 | 50.0 | 98.9 | 14.09 | 72 % |
| 16 | 3648 x 3200 | 1375 x 1206 (0.377) | 2.81 | 50.0 | 98.9 | 11.82 | 62 % |
| 16 | 3648 x 3200 | 1135 x 995 (0.311) | 1.83 | 50.0 | 98.9 | 10.45 | 57 % |
| 32 | 3648 x 3200 | 1824 x 1600 (0.5) | 4.96 | **47.9** | 97.2 | 15.07 | 98 % |
| 32 | 3648 x 3200 | 1375 x 1206 (0.377) | 2.83 | **50.1** | 99.0 | 12.68 | 91 % |
| 32 | 3648 x 3200 | 1135 x 995 (0.311) | 1.83 | 50.0 | 98.9 | 11.35 | 87 % |
| 32 | 1920 x 2368 (owner) | 960 x 1184 | 1.78 | 50.0 | 98.9 | 7.63 | 50 % |

### 8.3 M2: quality (`harness/fg_judge.py`, 5090)

60 cases each (3 starts, gaps 20 / 33.3 ms, scene / head / both / walk 0.5, 1, 2 m/s), `--views` = the box (`harness/fixtures/views_box_owner.json`, `views_box_kt.json`: fov_tan per eye, the right eye mirrored),
`--env AIRFRAMEXR_FG_JUDGE_NEURAL=1+AIRFRAMEXR_FG_NEURAL_SCALE=<s>`; PSNR on the boundary band, neural minus edge, mean and standard error:

| Stream and box | Scale | Network px per tangent (h, v) | Neural - edge (dB) | Network ms |
|---|---|---|---|---|
| owner 1920 x 2368, owner box | 0.5 | 640, 709 | **+1.09 +- 0.19** (44/60) | 1.77 |
| kt 3648 x 3200, kt box | 0.25 | 456, 471 | +0.09 +- 0.17 (a tie) | 1.27 |
| kt | 0.311 | 568, 585 | +0.70 +- 0.17 | 1.82 |
| kt | 0.377 (B) | 688, 709 | **+0.99 +- 0.20** (42/60) | 2.60 |
| kt | 0.444 | 810, 836 | +1.31 +- 0.20 | 3.64 |
| kt | 0.5 (today) | 912, 941 | +1.55 +- 0.21 (49/60) | 4.44 |

### 8.4 Reading

- The network's run time is proportional to its pixels: about 1.66 ms per Mpx per eye on the 5090 (two eyes in one batch); the stream's own size barely
  matters to it (+0.05 ms at the same network pixels). kt's field medians (4.2 to 5.6 ms at 2.92 Mpx) match the lab's 4.9.
- The network delays the encoder's tail on the same GPU, not its median: at the same stream, encode p95 13.5 -> 8.6 ms as the network shrinks, p50 flat
  (the open question of section 5).
- At kt's stream, quality follows network pixels per degree, with no plateau up to kt's density; neural ties edge at scale 0.25 there. (Corrected 2026-12-01,
  8.6: across streams the floor follows the network's fraction of the stream, not an absolute density.)
- At kt's size, (B) gives the owner's quality (+0.99 against +1.09 dB, within the error) for 42 % less network time, 10 % less GPU busy and 2.3 ms less encode
  p95; on a saturated GPU the game keeps its 50 fps (47.9 at 0.5). It is 0.56 dB below kt's quality today: more than section 4's 0.3 dB, but the owner's
  criterion is the reference quality, not the surplus a Sharp user buys with GPU time.
- Not reproduced: the lab at kt's size and load held 98.9 of 100 fps even at 0.5; kt's 77 to 91 fps include his tracking drop-outs (section 1). What the lab
  reproduces is the mechanism at the GPU's limit: the network takes the game's frames.

### 8.5 Next (2026-12-01)

1. Build (B): the GUI model computes the scale when it compiles the session and writes `video.frame_gen_neural_scale` in `airframexr.json`; the host reads it
   into `neuralScale` (`framegen.cpp:446` keeps the environment variable as the lab override); a `harness/pipeline_model_check.py` case for the table of 8.1.
2. Lab: `e2e_fg_neural`, the sweep at the rule's scales, the judge; then a headset test.
3. **[owner idea, 2026-11-30]** A rule for other GPUs, with the RTX 3080 Ti as the reference "bad for VR" GPU (it still copes with a Quest's smaller stream):
   the same sweep on the 3080 Ti (`e2e_nsize*`, root `VisionALVR_trim154`) gives its ms per Mpx against the 5090's, for a broader scaling law. To design from
   that measurement. Done 2026-12-01: 8.6.

### 8.6 The RTX 3080 Ti and 2K streams (2026-12-01)

**[owner, 2026-12-01]** The design: (1) the wizard chooses neural or edge (its scene test); (2) the network factor is computed to keep a fixed quality advantage
over edge (rule B: the owner's trade-off, which a recent GPU absorbs); no smaller networks, since the advantage falls fast below the reference: either it holds,
or it is edge, no regret; (3) after a session the VR guard measures the cost and warns with a recommendation (wizard at setup, guard for users who change
their settings later). On a Meta Quest the FOV / PPD settings (Vision Pro only) are off: the factor is a fraction of the resolution. Vision Pro users may also
aim at about 2K on an older GPU.

3080 Ti Laptop (root `VisionALVR_trim154`, on AC power), Quest 3 stream 2064 x 2208 at 90 Hz, game 45 (x2), `e2e_nsizeQ_*` (Littlest Tokyo x 2 passes: the game
holds 45 at 84 % busy; 1 pass = a light game):

| Synthesis, scale | Network per eye (Mpx) | ms per run | Stream fps (of 90) | Ratio | Encode p95 | Power-capped |
|---|---|---|---|---|---|---|
| edge | none (motion search 3.46 ms) | | **90.0** | 1.00 | 12.4 | 2 % |
| neural 0.5 | 1024 x 1104 (1.13) | 12.63 | 59.5 | 0.66 | 34.9 | 73 % (98 W) |
| neural 0.4 | 819 x 883 (0.72) | 9.45 | 70.7 | 0.79 | 27.9 | 72 % |
| neural 0.3 | 614 x 662 (0.41) | 6.39 | 74.4 | 0.83 | 25.1 | 63 % |
| neural 0.25 | 512 x 552 (0.28) | 4.84 | 74.8 | 0.83 | 22.7 | 33 % |
| neural 0.2 | 410 x 442 (0.18) | 3.50 | 80.9 | 0.90 | 20.3 | 22 % |
| neural 0.5, light game | 1024 x 1104 | 10.88 | 62.6 | 0.70 | 29.3 | |
| neural 0.3, light game | 614 x 662 | 6.54 | 74.0 | 0.82 | 24.9 | |

At the owner's stream (light load, the 5090's e2e_nsize scenarios): 14.06 ms at 960 x 1184 (stream 64 of 90) and 9.33 ms at 724 x 893 (73.8), against 1.77 and
1.13 ms on the 5090. The laptop is not a scaled-down 5090: about 8 times slower at the same size with a fixed part (about 3 ms a run), its network time grows
with the game's load (12.6 -> 22.2 ms from 2 to 8 passes: one power budget shared by the game and the network), and the encoder's tail stretches past the
period. Edge, with a motion search as long as the network at 0.2, holds 90: the neural cost there is not only GPU time.

Quality at 2K (judge, 60 cases, gaps 22.2 / 33.3 ms; boxes `harness/fixtures/views_box_quest3.json` = the Quest 3's declared 54 / 40 / 44 / 55 degrees and
`views_box_avp_fov1.json` = the Vision Pro box at FoV 1), neural minus edge on the boundary band:

| Stream and box | 0.5 | about 0.3 | 0.2 to 0.25 |
|---|---|---|---|
| Quest 3 2064 x 2208 (network 466 x 461 px per tangent at 0.5) | **+1.76 +- 0.31** | +0.74 (0.3) | -0.30 (0.2, a tie) |
| Vision Pro 2048 x 1792 over the FoV 1 box (364 x 399 px per tangent at 0.5) | **+1.84 +- 0.33** | +1.07 (0.35) | +0.31 (0.25, a tie) |
| kt 3648 x 3200 (8.3) | +1.55 | +0.70 (0.311) | +0.09 (0.25, a tie) |
| owner 1920 x 2368 (8.3) | +1.09 | | |

Reading:
- At 2K, the network at 0.5 gives a larger advantage over edge than the owner's (+1.8 against +1.1) for a network no bigger than his (the Quest's is 1.14 Mpx,
  the owner's size; the Vision Pro 2K's 0.92): rule B's cap at 0.5 is right for small streams.
- The advantage falls fast below about 0.3 of the stream on all three streams and ties edge at 0.2 to 0.25: the floor follows the network's fraction of the
  stream, not an absolute density (the Quest at 0.5 is 466 px per tangent and wins by 1.76 dB). Rule B's density matched the owner's advantage on kt's 4K by
  measurement, not by a law.
- On the 3080 Ti no network size that keeps an advantage holds the stream, even with a light game at a Quest's 2K: edge. The user's "it works on a Quest" was
  not reproduced with neural in the lab (lighter games, 72 Hz or edge are possible explanations).
- A cost law is measured on two GPUs only, the RTX 5090 (proportional, 1.66 ms per Mpx per eye, stable under load) and the 3080 Ti Laptop (above); other GPUs
  are not measured. The wizard's scene test measures the user's own GPU; the VR guard checks the result after every session.

