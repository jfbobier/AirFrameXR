# AirFrameXR 2.0.8 pacing lab

**Proposed study. No 2.0.8 measurements yet.** Start from [2.0.7 on main at 92fe94f](https://github.com/jfbobier/AirFrameXR/tree/92fe94f79c9a07f67755bf6aab1a14a1d063a87b). Keep the single host display clock. Decide whether we can show fresher game motion without adding visible skips or repeats.

At 100 Hz one display period `T` is 10 ms. At ×2 the game gets 20 ms per frame. Showing the midpoint before the new rendered frame is intentional. The question is whether **another** 10 ms persists after a missed boundary. Fresh head tracking can hide that delay during head turns. A steady 100 outputs/s cannot settle it.

This continues [Follow the Frame, experiment 3](FOLLOW_THE_FRAME_LAB.md) and the [earlier measurements](PERFORMANCE_FINDINGS.md). Treat the old runs as leads. Use Edge as the common control on the RTX 3080 Ti and RTX 5090. Compare other methods within a rig and at the same resolution and cadence.

## Ready on the 2.0.8 branch

The [probe](../tools/probe/xr_probe.cpp) can replay a row of work per game frame. The debug shim carries timing data through the same release queue as each game frame. Neither changes the scheduling rule. The [age report](../harness/fg_age.py) groups outputs by their type and interpolation fraction. It has no dependency on RIFE. The new frame-by-frame tools run in the lab only.

### First result from archived data

Reanalysis of four RTX 5090 `e2e_owner_fg_x3` FP8 runs from 2026-12-18, 100 Hz, after discarding the first fifth. All columns are independent medians in ms for the **first** generated output. Display times are estimates from same-PC loopback.

| UTC run | Release to arrival | Arrival to selected boundary | Boundary to send | Release to mock display |
|---|---:|---:|---:|---:|
| 171347 | 16.14 | 13.14 | 5.17 | 42.10 |
| 171600 | 16.16 | **23.25** | 5.16 | **54.00** |
| 172235 | 16.14 | 13.03 | 5.18 | 43.13 |
| 174740 | 16.14 | 13.30 | 5.17 | 42.60 |

The extra period is visible before encoding. All four runs had zero host resends and zero repeated mock display ticks in the measured window. They lack the new throttle trace. A startup offset, a missed boundary and a sustained queue are still competing explanations. Test them on both rigs.

## Run order and controls

1. Replay archived traces with the analysis in section 1. Check the joins with small hand-labelled traces. This needs no GPU.
2. Capture fresh baselines on both rigs with the [Windows loopback lab](../harness/README.md), telemetry builds and debug logging. Use the same machine for host and mock client. Check the actual DLL and weights, neural runs, display rate and encoder settings in the logs.
3. Validate the workload against a game session. Measure the GPU wait under load, then inject isolated hitches. Only change scheduling if a repeatable delay survives at the mock display. Keep new probes and overrides in the lab. Only debug shim instrumentation was approved. Review scheduling changes separately.

| Run | Purpose |
|---|---|
| `pace_edge_100_x2` and `pace_edge_100_x3` | Both GPUs, 1760×1600 per eye, Edge, 100 Hz, P4, steady 14 ms CPU work. Repeat profiles with both multipliers. |
| `e2e_owner_fg_x2` then `e2e_owner_fg_x3` | RTX 5090 Vision Pro profile at 100 Hz. HEVC P4, 240 Mbps, QP map, 1920×2368 per stream eye, FP8 RIFE at 0.5 (960×1184 per eye), 2 ms running start. |
| Matched copies of each ×2 scenario | Add a steady probe load, a single hitch, or a GPU load sweep, one change per run. For the generation-off control, match app cadence and compare release, submit and GPU wait separately from display repeats. |
| `pace_fg_on`, `pace_fg_spikes`, `pace_fg_off` | Existing 90 Hz timing controls. The spikes scenario triples the cost every 30th frame. Use it for repeated stress, separately from the single hitch. |
| `e2e_fg_stick_turn_on` | Check turning, frame order and visible discontinuities before a headset trial. |

Hold **P4** fixed across all arms, including generation off. Keep the negotiated size, mask, codec, tracking, phase lock and arrival waits fixed within a comparison. Record actual values. The 3648×3200 native view and the owner's restricted stream have different costs. Report a native-size stress run separately if needed.

From WSL at the repo root, select the builder as described in [Development](DEVELOPMENT.md). Use a lab checkout and the default telemetry build. Start each rig with the same controls.

```sh
python3 harness/test_pacing_lab.py
python3 harness/run.py build client host shim probe
export AIRFRAMEXR_LAB_HOST_ENV=AIRFRAMEXR_NVENC_PRESET=4
python3 harness/run.py run pace_edge_100_x2 pace_edge_100_x3
python3 harness/run.py run pace_fg_on pace_fg_spikes pace_fg_off e2e_fg_stick_turn_on

# 5090 only, a separate comparison at the owner's stream size.
python3 harness/run.py run e2e_owner_fg_x2 e2e_owner_fg_x3
```

### Replay an uneven game load

[Generate profiles](../harness/pacing_load.py) in a scratch directory. These commands use 2,000 game frames, the length of both Edge cases and both owner cases. A profile replaces the probe's ordinary load pattern for that run only. The harness saves the exact numeric rows as `workload.csv` and rejects an old probe or incomplete replay.

```sh
D=$(mktemp -d)
python3 harness/pacing_load.py steady "$D/base.csv"
python3 harness/pacing_load.py cpu "$D/cpu5.csv" --at 800 --extra-ms 5
python3 harness/pacing_load.py cpu "$D/cpu8.csv" --at 800 --extra-ms 8
python3 harness/pacing_load.py stall "$D/stall.csv" --at 800 --extra-ms 8
python3 harness/pacing_load.py calibrate "$D/sweep.csv"
for arm in base cpu5 cpu8 stall sweep
do
    AIRFRAMEXR_LAB_WORKLOAD="$D/$arm.csv" python3 harness/run.py run pace_edge_100_x2
done
```

For each rig, use its own sweep's `gpu_copy_times.json`. Set `COPIES` to a measured count close to the desired GPU hitch cost. For the mixed profile use a lower baseline count (`BASE_COPIES`) that leaves room for doubled bursts. Record those choices. A count measured on a 5090 does not imply the same duration on a 3080 Ti.

```sh
python3 harness/pacing_load.py gpu "$D/gpu.csv" --at 800 --copies "$COPIES"
python3 harness/pacing_load.py mixed "$D/mixed.csv" --copies "$BASE_COPIES"
python3 harness/pacing_load.py shuffle "$D/shuffled.csv" --source "$D/mixed.csv"
for arm in gpu mixed shuffled
do
    AIRFRAMEXR_LAB_WORKLOAD="$D/$arm.csv" python3 harness/run.py run pace_edge_100_x2
done
```

For game captures, first extract ordered numeric costs as described in section 2. The portable CSV header is `frame,cpu_us,block_ms,gpu_us,post_us`. All fields are non-negative integers. Frames start at 1. The CPU columns surround GPU submission. `block_ms` is an independent sleep before submission. Convert GPU microseconds into rig-specific copy counts with `python3 harness/pacing_load.py convert "$D/game.csv" --source "$PROFILE" --calibration "$SWEEP/gpu_copy_times.json"`. Conversion interpolates between measured points and rejects costs beyond the sweep. Check actual CPU duration, sleep duration and delayed GPU samples in `app_timing.csv`. Join `gpu_copy_ms` by `gpu_sample_frame`, ignoring zero IDs. A GPU copy is a bandwidth workload. Shader-heavy replay and automatic extraction of game work from raw captures remain open.

For each 100 Hz result directory set `RUN` and run the following. Omit `--hitch-frame` outside the single-hitch comparison. Use the same frame number in the steady control. Supply 11.111 ms for 90 Hz.

```sh
python3 harness/fg_age.py "$RUN" --period-ms 10 --hitch-frame 800 --save
python3 harness/out_trace.py "$RUN" --period-ms 10 --json
```

`fg_age.json` reports the display-clock estimate, coverage, ages, throttle and recovery. `fg_age.csv` preserves individual outputs. A null throttle section means the trace lacks timing data. For the hitch marker the analyzer looks for one release within half a period before the probe returns from begin-frame. Its recovery result measures return to the pre-event sequence. Confirm that a miss actually occurred before calling that result a recovery.

## 1. How old is the game content when it is shown?

Use the new output-level report for comparisons. Two details affect the older [follow_fg.py](../harness/follow_fg.py) baseline. Its dictionary currently keeps only the last generated output for each game frame at ×3. Also, [pipeline.rs](../tools/host/src/pipeline.rs) passes the start of encode (`t0`) to the G/R/Q fate records. Use `host_pipeline.csv.t_send` for send time. Recalculate old figures before comparing them.

| Join within one game session | What to retain |
|---|---|
| `shim_frames.csv` → `host_pipeline_fates.csv` | Match the game counter and validate `client_ts` against the A row's `b`. Keep release, submit, publish, arrival (A), pick (P), supersession (S) and encoder overrun (O). |
| Fates → `host_pipeline.csv` | Match counter to `frame` and G/R/Q output stamp to `ts_ns`. Retain `bidx`, `t_boundary`, `kind`, `t_pos`, encode start and send. Keep G½ or both G⅓ and G⅔, rendered R and host resend Q. |
| Sent rows → `frames.csv` → `display.csv` | Match output timestamps in stream order to `shown_ts_ns`. Count first displays, client drops and repeated display ticks separately. Preserve unmatched rows and report coverage. |

Follow [frames.py](../harness/frames.py) for the loopback clock estimate. Subtract the median of paired client arrival minus host send from the mock tick, all in seconds. Check the offset by time window and arm. This estimate absorbs transport delay. If drift or ambiguous matches could explain a gain, capture paired mock elapsed time and Windows QPC samples and repeat. Never subtract raw client ticks from host QPC.

For each first display compute **content age = mapped display time − release of the newest contributing game frame**. Report release → send and send → display alongside it. For an interpolated A/B output, B is the reference. Keep A's ID and the interpolation fraction. This measures the age of available game information. Physical input-to-photon latency needs a separate test. Also track the age of held content on every repeated tick so dropping slow frames cannot improve the verdict.

Report p50/p95/p99 by output position. Measure how often a new frame arrives before a boundary still owed to the previous pair, how long that persists and what starts or ends it. Confirm with the boundary sequence and display age. A long encode alone can also make an output late. Test the reader with ×2, ×3, a missing output, a resend with a fresh stamp and a repeated display tick.

## 2. Can the lab reproduce an uneven game?

[The probe](../tools/probe/xr_probe.cpp) already models random FPS, spikes, ramps and bursts. It applies one factor to a CPU spin and D3D11 texture copies. [Simrig](../harness/simrig/make_profile.py) models headset timing from recordings. Neither captures the sequence of independent CPU stalls, GPU bursts and recovery in a game. Two sessions with identical FPS histograms can miss very different numbers of consecutive deadlines.

### Tools worth trying

| Tool | Use in this lab | Limit |
|---|---|---|
| [XRFrameTools](https://github.com/fredemmott/XRFrameTools) | Pilot per-frame OpenXR capture on Windows. Export unaggregated CPU, runtime wait and D3D11 render GPU times. | Early alpha. Verify alignment on the probe first. Its GPU measurement is D3D11-specific. Disable other timing overrides and compare logging on/off. |
| [PIX Timing Captures](https://learn.microsoft.com/en-us/windows/win32/direct3dtools/pix/articles/timing-captures/pix-timing-captures) and [GPUView](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/using-gpuview) | For a D3D12 title, inspect a short PIX timeline where supported. Use GPUView to check CPU scheduling and GPU queues across game and host. | Use these to distinguish work, blocked time and queue delay. A GPU interval spanning a preemption can include someone else's work. |
| [PresentMon](https://github.com/GameTechDev/PresentMon/blob/main/README-ConsoleApplication.md) | Cross-check busy time when a game's present stream maps to the game frames. | Verify against the OpenXR trace. A desktop mirror can have its own cadence. |
| [NVIDIA LowLatency](https://github.com/NVIDIA-RTX/NRISamples/blob/main/Source/LowLatency.cpp) and [Microsoft FramePacing](https://github.com/microsoft/Xbox-GDK-Samples/blob/main/Samples/Graphics/FramePacing/readme.md) | Borrow the idea of separately adjustable CPU, graphics and compute work with measured GPU durations. | Swap-chain and Xbox samples. Keep AirFrameXR's real OpenXR wait, begin and end calls in control. |

None of the tools reviewed covers the full capture and replay loop inside AirFrameXR. Compare the new replay against the simple patterns before adding more complexity.

### Capture, replay and prove fidelity

1. **Record a reference.** Capture two comparable passes of a repeatable game route on the 5090, for example a quiet corridor, combat and traversal through a streaming boundary. Keep 30–60 s of each, with settings and the AirFrameXR trace. Hold the second pass out for validation. Start with an existing debug session if it contains enough detail. Discard capture methods that change pacing appreciably.
2. **Extract work in order.** Align by frame ID or validated timing markers. Store a small, anonymised profile with frame index, CPU work before and after GPU submission, independent blocking time, GPU work and confidence. Separate runtime waits, limiter sleeps, queued GPU time and presentation waits from game demand. Replaying a 20 ms capped frame as 20 ms of work would charge the cap twice. Mark unknowns. The [host's game GPU summaries](../tools/host/src/stats.rs) can check averages. They lack the per-frame sequence. If only arrival times survive, use them as a target for validation and label any synthetic cost split as an estimate.
3. **Try the cheapest model first.** Fit the existing jitter, burst and spike controls. If they miss clustered stalls, use `AIRFRAMEXR_LAB_WORKLOAD` to stage the ordered profile. Preload all rows. Advance once per app frame after the real runtime wait. Keep adjacent rows together, including CPU/GPU lead and lag. Replay external stalls separately from busy work. Let GPU work overlap the CPU. Record requested and achieved costs. Use the same row sequence for both arms.
4. **Calibrate on the target GPU.** Sweep copies and a small shader workload independently. Compare bandwidth-heavy and shader-heavy runs at equal nominal GPU time with RIFE active. Read [D3D11 timestamp queries](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_query) several frames later, discard disjoint samples and avoid per-frame flushes. Keep real tracking replay (`client.replay` and `client.real_views`) as a separate variable. Run fixed tracking first.
5. **Validate on untouched 2.0.7.** Compare the held-out game pass, fitted synthetic loads, ordered replay and the same rows shuffled as a control. Compare p50/p95/p99 app intervals, lag-one correlation, runs of consecutive missed targets, CPU/GPU overlap, late picks, age and repeats. The ordered replay should reproduce clustering and recovery within real pass-to-pass variation. If shuffling leaves the same long stalls, check for a bottleneck in the runtime or encoder before attributing them to the game. If the two real passes disagree, capture a third. If the model fails, use it only for fault isolation and keep the decision with the real game. It cannot reproduce the game's exact shader mix, asset streaming or driver behaviour.

## 3. Does the GPU throttle consume the release margin?

In [driver.cpp](https://github.com/jfbobier/AirFrameXR/blob/92fe94f79c9a07f67755bf6aab1a14a1d063a87b/ovrshim/driver.cpp#L1193-L1238), prediction and the late-release count precede a GPU queue wait of up to 50 ms. Actual release is recorded afterwards. A shorter wait can use the 2 ms margin without a timeout.

- Start with the existing release, submit, publish and pick times. Sweep from idle through the ×2 budget to slight overload using calibrated GPU work. Repeat with CPU-only delays and the validated mixed profile. Label encoder saturation separately with [out_trace.py](../harness/out_trace.py).
- Use the new telemetry-only fields for target tick and QPC time, predicted display time, planned release, cap/gate state, estimated frame cost, queue depth, wait entry/exit, timeout and actual release. The existing release FIFO associates each observation with a published counter. The shim target tick and host boundary index can have different origins. Compare their QPC times. Check tracing overhead with a paired run.
- Compute remaining slack before and after the wait as `target time − current time − estimated frame cost`. Report wait p50/p95/p99, how often slack crosses zero and how many of those frames actually miss their intended pick. Separate frames already late on entry and time spent reacquiring the lock. Compare similar loads with and without a wait.
- Only test a scheduling adjustment if waits consistently precede extra missed picks and older content. Preserve the GPU backlog limit. If the delay occurs downstream, follow the station that grew and leave the throttle alone.

## 4. Does one missed tick persist?

Start from a verified low-age ×2 sequence. After warm-up, inject **one** extra 5 ms or 8 ms of work in the probe, first on the CPU and then on the GPU in separate runs. Pair each with the same sequence without injection. Record the actual arrival against the configured [arrival deadline](../tools/host/src/pipeline.rs). Log the injected frame number and achieved cost. A delay absorbed by spare capacity is a control. If neither misses, increase the delay just enough to cross the deadline once.

Plot the 2 s before and at least 10 s after the event. Mark the target, actual arrival, owed output, resend, pick and first display. Measure recovery from the missed boundary until the first 20 consecutive pairs back at the original boundary offset and within 0.5 T of their previous median age per position. Report unrecovered runs separately. Repeat near saturation, under clustered hitches and at ×3. If the run starts one tick behind, measure startup separately.

**Conditional experiment, lab only, default off.** If one extra period persists despite early arrivals, compare stock ×2 against requiring 45 or 180 consecutive queued pairs with safe headroom. Derive the minimum headroom from baseline jitter and freeze it before the A/B. On one eligible boundary, show the waiting real frame in place of one generated output. Preserve order, monotonic timestamps and the host clock. Count every skipped synthetic and require 10 s between interventions. Test ×3 as a regression control until both generated positions have a separate validated rule.

## Decision for 2.0.8

- Exclude the first fifth of steady runs and schedule faults after warm-up. Keep the complete fault window. Interleave A/B/A/B per scenario and add a pair for borderline results. Apply the [lab rule](../harness/ab_report.py) to per-run summaries including the new metrics. Require the same direction in every pair and a mean difference above three times the larger within-arm range.
- **Proposed target for recovery.** Reduce median first-display age of G and R by at least 0.7 T (7 ms at 100 Hz) on affected steady runs. Keep p95 age within 1 ms of baseline or better. Confirm faster recovery against the paired missed-boundary runs. Reject a loss above 0.5 fps or an increase above 0.5 percentage point in host resends, display repeats, dropped real frames or late outputs. Reject new timestamp, turn or ordering failures, repeated phase oscillation or more than one intervention per 10 s.
- Save the manifest, revisions, profiles, settings, join coverage, per-run distributions and annotated hitch plots. Run the [simrig motion judge](../harness/simrig/judge.py) on the matching motion cases. Confirm the finalist on Vision Pro at 100 Hz with the same game route, comparing hands, stick turns, tracking and visible steps. The mock display cannot measure photons or comfort.
- Record the outcome in [performance findings](PERFORMANCE_FINDINGS.md). If the effect is absent, the replay fails validation or recovery costs smoothness, keep the current scheduler and retain the validated lab tools.
