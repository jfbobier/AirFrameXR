# AirFrameXR 2.0.8 pacing lab

**Proposed study. No 2.0.8 measurements yet. The archived 2.0.7 runs already answer part of section 4.** Start from [2.0.7 on main at 92fe94f](https://github.com/jfbobier/AirFrameXR/tree/92fe94f79c9a07f67755bf6aab1a14a1d063a87b). Keep the single host display clock. Decide whether we can show fresher game motion without adding visible skips or repeats.

At 100 Hz one display period `T` is 10 ms. At ×2 the game gets 20 ms per frame. Showing the midpoint before the new rendered frame is intentional. The shim plans for it: a frame released for target boundary `b` shows its first generated output at `b` and the rendered frame `(step − 1) T` later. **Every archived steady 100 Hz run adds one more period.** The first generated output leaves at `b + T` from the second game frame to the end of the run, and at `b + 2T` in one run of six. Fresh head tracking can hide that delay during head turns. A steady 100 outputs/s cannot reveal it. The questions for 2.0.8: what sets that phase, whether a later miss adds a period that persists, and whether the phase can be put back without a visible cost.

This continues [Follow the Frame, experiment 3](FOLLOW_THE_FRAME_LAB.md#experiment-3-generation-the-rendered-frames-standing-period), whose standing regime the archive confirms on 2.0.7, and the [earlier measurements](PERFORMANCE_FINDINGS.md). Treat the old runs as leads. Use Edge as the common control on the RTX 3080 Ti and RTX 5090. Compare other methods within a rig and at the same resolution and cadence.

## Ready on the 2.0.8 branch

The [probe](../tools/probe/xr_probe.cpp) can replay a row of work per game frame: CPU time, a stall, and two kinds of GPU work, texture copies (memory traffic) and compute dispatches (arithmetic, the workload of NVIDIA's LowLatency sample). The shim's telemetry build carries timing data through the same release queue as each game frame. Release builds compile it out (`AIRFRAMEXR_RELEASE`). Neither changes the scheduling rule. The [age report](../harness/fg_age.py) groups outputs by their type and interpolation fraction. Its `slip` section gives, for every game frame of the run including warm-up, the whole periods between the shim's target boundary and the frame's first output, the runs of equal slip, targets off the boundary grid, and the host's own count as a cross-check. It has no dependency on RIFE. The new frame-by-frame tools run in the lab only.

### First result from archived data

Reanalysis of the six RTX 5090 Vision Pro profile runs at 100 Hz from 2026-12-18 with `fg_age.py`: `e2e_owner_fg_x3` FP8 four times, `e2e_owner_fg_x2` with FP8 and FP16. The time columns are independent medians in ms for the **first** generated output, after discarding the first fifth. The slip columns cover the whole run. Display times are estimates from same-PC loopback. These traces lack `t_target`. The target is the 2.0.7 prediction minus one period of photons (`m_photonsTime` is `1 / display rate`), checked against the host's own count.

| UTC run | Rate | Release to arrival | Arrival to selected boundary | Boundary to send | Release to mock display | Slip, periods | Host `queued / reals` |
|---|---|---:|---:|---:|---:|---:|---:|
| 171347 | ×3 | 16.14 | 13.14 | 5.17 | 42.10 | 1 | 0.99 |
| 171600 | ×3 | 16.16 | **23.25** | 5.16 | **54.00** | **2** | **1.99** |
| 172235 | ×3 | 16.14 | 13.03 | 5.18 | 43.13 | 1 | 0.99 |
| 174740 | ×3 | 16.14 | 13.30 | 5.17 | 42.60 | 1 | 0.99 |
| 172700 | ×2 | 16.15 | 13.35 | 5.21 | 43.75 | 1 | 0.99 |
| 172447 | ×2, FP16 | 16.16 | 13.36 | 5.64 | 43.93 | 1 | 0.99 |

- **Every run waits at least one period in the intake.** The shim aims each frame 2 ms before its target. After warm-up the frames arrive about 3 ms before it (p50) and never later than 3.4 ms after it, inside the host's 4 ms arrival wait (`AIRFRAMEXR_FG_ARRIVAL_WAIT_MS`). The host still takes them a period later because the previous pair's output is owed (`pipeline.frame_gen.queued`, one per rendered frame). 171600 waits two.
- **The phase is set in the first frames and never changes.** The shim's frame-cost envelope starts at 4 ms (`m_appTimeS{0.004}` in [driver.cpp](../ovrshim/driver.cpp)). Frame 2 is released 6 ms before its target. Frame 3's release is planned before frame 2's cost is published, so it also gets 6 ms. Both cost about 16 ms and arrive 10.6 to 14 ms after their targets. The host takes them one boundary late, or two when the arrival is past the arrival wait (171600 frame 2 at +14.0 ms: frame 1 re-sent once more, then two periods for the rest of the run). Arrivals are back before their targets from frame 4 at ×3 and frame 6 at ×2, where the envelope climbs over two more frames. An early frame simply waits, so nothing moves the phase back. The exception is 171347 frame 2, released 12.7 ms after its target; it ends in the same phase.
- **No mid-run miss.** Zero host re-sends and zero repeated mock display ticks after warm-up, no GPU throttle timeouts. The one excursion, 171347 frame 134, was a shim prediction 7 ms off the boundary grid. It was not a late frame, and the host's outputs stayed in sequence.
- **Cost.** About 10 ms of content age is waiting in the five one-period runs, 20 ms in 171600. Period counts are unchanged, so the frame rate and the headset's latency counters do not show it.

The host's `queued / reals` is in every archived telemetry run. Since 2026-12-14 the steady 100 Hz scenarios sit at 0.98 to 0.99 (`e2e_owner_fg_x3_fp16`, `p3_fgx2`, `p4_fgx2`, `p4uni_fgx2`). `ab_x3_1k60_base` splits between runs (0.01 and 0.05 against 1.45 and 1.46), the lead for a run that starts in phase. `e2e_fg_stick_turn_gpu` stays at 0.00 to 0.01 in all four runs, but its 20 GPU copies hold the probe at 22.8 fps on the 5090, below the ×3 cadence: most likely the frames arrive after the previous pair has gone and nothing queues. These are probe loads, with arrivals as regular as they get. Confirm with `t_target` on fresh runs.

## Run order and controls

1. Replay archived traces with the analysis in section 1. Tabulate `slip` by scenario and rig and check it against `host_queued_per_real`. Check the joins with small hand-labelled traces. This needs no GPU.
2. Capture fresh baselines on both rigs with the [Windows loopback lab](../harness/README.md), telemetry builds and debug logging. Use the same machine for host and mock client. Check the actual DLL and weights, neural runs, display rate and encoder settings in the logs. The phase is drawn once per run: run each baseline four times and keep the first frames for the slip.
3. Validate the workload against a game session. Measure the GPU wait under load, then inject isolated hitches. Only change scheduling if a repeatable delay survives at the mock display. Keep new probes and overrides in the lab. Only the shim's telemetry instrumentation was approved. Review scheduling changes separately.

| Run | Purpose |
|---|---|
| `pace_edge_100_x2` and `pace_edge_100_x3` | Both GPUs, 1760×1600 per eye, Edge, 100 Hz, P4, steady 14 ms CPU work. Repeat profiles with both multipliers. |
| `e2e_owner_fg_x2` then `e2e_owner_fg_x3` | RTX 5090 Vision Pro profile at 100 Hz. HEVC P4, 240 Mbps, QP map, 1920×2368 per stream eye, FP8 RIFE at 0.5 (960×1184 per eye), 2 ms running start. |
| Matched copies of each ×2 scenario | Add a steady probe load, a single hitch, or a GPU load sweep, one change per run. For the generation-off control, match app cadence and compare release, submit and GPU wait separately from display repeats. |
| `pace_fg_on`, `pace_fg_spikes`, `pace_fg_off` | Existing 90 Hz timing controls, run with Edge set by the lab environment below. The spikes scenario triples the cost every 30th frame. Use it for repeated stress, separately from the single hitch. |
| `e2e_fg_stick_turn_on` | Check turning, frame order and visible discontinuities before a headset trial. Edge, as above. |
| `e2e_fg_stick_turn_gpu` | The overloaded control: slip near 0 in the archive because the app runs below the ×3 cadence. Confirm that reading with `slip` and the arrivals before using it as a reference. |

Hold **P4** fixed across all arms, including generation off. Keep the negotiated size, mask, codec, tracking, phase lock and arrival waits fixed within a comparison. Record actual values. The 3648×3200 native view and the owner's restricted stream have different costs. Report a native-size stress run separately if needed.

From WSL at the repo root, select the builder as described in [Development](DEVELOPMENT.md). Use a lab checkout and the default telemetry build. Start each rig with the same controls.

```sh
python3 harness/test_pacing_lab.py
python3 harness/run.py build client host shim probe
# The host's default synthesis is neural. Only the Edge scenarios set Edge themselves.
export AIRFRAMEXR_LAB_HOST_ENV="AIRFRAMEXR_NVENC_PRESET=4;AIRFRAMEXR_FG_SYNTH=edge"
python3 harness/run.py run pace_edge_100_x2 pace_edge_100_x3
python3 harness/run.py run pace_fg_on pace_fg_spikes pace_fg_off e2e_fg_stick_turn_on e2e_fg_stick_turn_gpu

# 5090 only, a separate comparison at the owner's stream size. FP8 RIFE: no Edge override.
export AIRFRAMEXR_LAB_HOST_ENV="AIRFRAMEXR_NVENC_PRESET=4"
python3 harness/run.py run e2e_owner_fg_x2 e2e_owner_fg_x3
```

P4 is already the profile's preset (`nvidia_profile.rs`). Setting it records the value in each run's `lab_env.json`. Without the Edge override the 90 Hz controls and the stick-turn runs would use neural synthesis, which on the 3080 Ti is the untested pre-RTX 40 path.

### Replay an uneven game load

[Generate profiles](../harness/pacing_load.py) in a scratch directory. These commands use 2,000 game frames, the length of both Edge cases and both owner cases. A profile replaces the probe's ordinary load pattern for that run only. The harness saves the exact numeric rows as `workload.csv` and rejects an old probe or incomplete replay.

```sh
D=$(mktemp -d)
python3 harness/pacing_load.py steady "$D/base.csv"
python3 harness/pacing_load.py cpu "$D/cpu5.csv" --at 800 --extra-ms 5
python3 harness/pacing_load.py cpu "$D/cpu8.csv" --at 800 --extra-ms 8
python3 harness/pacing_load.py stall "$D/stall.csv" --at 800 --extra-ms 8
python3 harness/pacing_load.py calibrate "$D/sweep.csv"
python3 harness/pacing_load.py calibrate "$D/sweep_alu.csv" --unit alu
for arm in base cpu5 cpu8 stall sweep sweep_alu
do
    AIRFRAMEXR_LAB_WORKLOAD="$D/$arm.csv" python3 harness/run.py run pace_edge_100_x2
done
```

For each rig, use its own sweeps' `gpu_load_times.json`. It lists the measured GPU time per count for each unit, `copies` and `alu`, from the frames where the other unit is idle. Set `COPIES` to a measured count close to the desired GPU hitch cost. For the mixed profile use a lower baseline count (`BASE_COPIES`) that leaves room for doubled bursts. Record those choices. A count measured on a 5090 does not imply the same duration on a 3080 Ti. Do not assume a copy is cheap: 20 copies held `e2e_fg_stick_turn_gpu` at 22.8 fps on the 5090, Tokyo scene included. If the default sweep (0 to 48 copies) overloads a rig or stops short of the GPU frames to convert, set the counts with `--levels`, for example `--levels 0,1,2,4,6,8,12,16`.

```sh
python3 harness/pacing_load.py gpu "$D/gpu.csv" --at 800 --copies "$COPIES"
python3 harness/pacing_load.py mixed "$D/mixed.csv" --copies "$BASE_COPIES"
python3 harness/pacing_load.py shuffle "$D/shuffled.csv" --source "$D/mixed.csv"
# The same with compute instead of copies, at the counts whose measured time matches COPIES and BASE_COPIES.
python3 harness/pacing_load.py gpu "$D/gpu_alu.csv" --at 800 --gpu "$ALU" --unit alu
python3 harness/pacing_load.py mixed "$D/mixed_alu.csv" --gpu "$BASE_ALU" --unit alu
for arm in gpu mixed shuffled gpu_alu mixed_alu
do
    AIRFRAMEXR_LAB_WORKLOAD="$D/$arm.csv" python3 harness/run.py run pace_edge_100_x2
done
```

For game captures, first extract ordered numeric costs as described in section 2. The portable CSV header is `frame,cpu_us,block_ms,gpu_us,post_us`. All fields are non-negative integers. Frames start at 1. The CPU columns surround GPU submission. `block_ms` is an independent sleep before submission. Convert GPU microseconds into rig-specific counts of one unit with `python3 harness/pacing_load.py convert "$D/game.csv" --source "$PROFILE" --calibration "$SWEEP/gpu_load_times.json" --unit copies` (or `--unit alu`). Conversion interpolates between measured points and rejects costs beyond the sweep. Check actual CPU duration, sleep duration and delayed GPU samples in `app_timing.csv`. The probe's sleep is `Sleep()`, at the 1 ms timer resolution the shim requests in the same process (`timeBeginPeriod(1)`). Join `gpu_load_ms` by `gpu_sample_frame`, ignoring zero IDs. It times the frame's copies and dispatches together. A copy is memory traffic and a dispatch is integer arithmetic with almost no memory traffic: the two bracket real shading without being it. Draw-call load (rasterisation, texture sampling) exists only as the probe's fixed Littlest Tokyo scene. Automatic extraction of game work from raw captures remains open.

For each 100 Hz result directory set `RUN` and run the following. Omit `--hitch-frame` outside the single-hitch comparison. Use the same frame number in the steady control. Supply 11.111 ms for 90 Hz.

```sh
python3 harness/fg_age.py "$RUN" --period-ms 10 --hitch-frame 800 --save
python3 harness/out_trace.py "$RUN" --period-ms 10 --json
```

`fg_age.json` reports the display-clock estimate, coverage, ages, throttle, slip and recovery. `fg_age.csv` preserves individual outputs. A null throttle section means the trace lacks timing data. For the hitch marker the analyzer looks for one release within half a period before the probe returns from begin-frame. Its recovery result measures return to the pre-event sequence. Confirm that a miss actually occurred before calling that result a recovery.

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
| [NVIDIA LowLatency](https://github.com/NVIDIA-RTX/NRISamples/blob/main/Source/LowLatency.cpp) | Its compute workload (`Shaders/Compute.cs.hlsl`, MIT) is now the probe's `alu` unit, in [trace_load.h](../tools/probe/trace_load.h) with NVIDIA's notice. One unit is a quarter of the sample's dispatch. | The rest of the sample, Reflex markers and the swap-chain queue, has no OpenXR equivalent. Keep AirFrameXR's real OpenXR wait, begin and end calls in control. |
| [Microsoft FramePacing](https://github.com/microsoft/Xbox-GDK-Samples/blob/main/Samples/Graphics/FramePacing/readme.md) | The idea of separately adjustable CPU, graphics and compute work with measured GPU durations. Copies, compute and the Tokyo scene cover it. | Xbox APIs: nothing to borrow as code. |

None of the tools reviewed covers the full capture and replay loop inside AirFrameXR. Compare the new replay against the simple patterns before adding more complexity.

### Capture, replay and prove fidelity

1. **Record a reference.** Capture two comparable passes of a repeatable game route on the 5090, for example a quiet corridor, combat and traversal through a streaming boundary. Keep 30–60 s of each, with settings and the AirFrameXR trace. Hold the second pass out for validation. Start with an existing debug session if it contains enough detail. Discard capture methods that change pacing appreciably.
2. **Extract work in order.** Align by frame ID or validated timing markers. Store a small, anonymised profile with frame index, CPU work before and after GPU submission, independent blocking time, GPU work and confidence. Separate runtime waits, limiter sleeps, queued GPU time and presentation waits from game demand. Replaying a 20 ms capped frame as 20 ms of work would charge the cap twice. Mark unknowns. The [host's game GPU summaries](../tools/host/src/stats.rs) can check averages. They lack the per-frame sequence. If only arrival times survive, use them as a target for validation and label any synthetic cost split as an estimate.
3. **Try the cheapest model first.** Fit the existing jitter, burst and spike controls. If they miss clustered stalls, use `AIRFRAMEXR_LAB_WORKLOAD` to stage the ordered profile. Preload all rows. Advance once per app frame after the real runtime wait. Keep adjacent rows together, including CPU/GPU lead and lag. Replay external stalls separately from busy work. Let GPU work overlap the CPU. Record requested and achieved costs. Use the same row sequence for both arms.
4. **Calibrate on the target GPU.** Sweep copies and compute dispatches independently (`calibrate`, then `calibrate --unit alu`). Compare copy-heavy and compute-heavy runs at equal measured GPU time with RIFE active. Read [D3D11 timestamp queries](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_query) several frames later, discard disjoint samples and avoid per-frame flushes. Keep real tracking replay (`client.replay` and `client.real_views`) as a separate variable. Run fixed tracking first.
5. **Validate on untouched 2.0.7.** Compare the held-out game pass, fitted synthetic loads, ordered replay and the same rows shuffled as a control. Compare p50/p95/p99 app intervals, lag-one correlation, runs of consecutive missed targets, CPU/GPU overlap, late picks, age and repeats. The ordered replay should reproduce clustering and recovery within real pass-to-pass variation. If shuffling leaves the same long stalls, check for a bottleneck in the runtime or encoder before attributing them to the game. If the two real passes disagree, capture a third. If the model fails, use it only for fault isolation and keep the decision with the real game. It cannot reproduce the game's exact shader mix, asset streaming or driver behaviour.

## 3. Does the GPU throttle consume the release margin?

In [driver.cpp](https://github.com/jfbobier/AirFrameXR/blob/92fe94f79c9a07f67755bf6aab1a14a1d063a87b/ovrshim/driver.cpp#L1193-L1238), prediction and the late-release count precede a GPU queue wait of up to 50 ms. Actual release is recorded afterwards. A shorter wait can use the 2 ms margin without a timeout. The throttle did not produce the archived slip: no timeouts, and the phase was set by the cold envelope before it mattered. This section is for the GPU-bound arms.

- Start with the existing release, submit, publish and pick times. Sweep from idle through the ×2 budget to slight overload using calibrated GPU work. Repeat with CPU-only delays and the validated mixed profile. Label encoder saturation separately with [out_trace.py](../harness/out_trace.py).
- Use the new telemetry-only fields for target tick and QPC time, predicted display time, planned release, cap/gate state, estimated frame cost, queue depth, wait entry/exit, timeout and actual release. The existing release FIFO associates each observation with a published counter. The shim target tick and host boundary index can have different origins. Compare their QPC times. Check tracing overhead with a paired run.
- Compute remaining slack before and after the wait as `target time − current time − estimated frame cost`. Report wait p50/p95/p99, how often slack crosses zero and how many of those frames actually miss their intended pick. Separate frames already late on entry and time spent reacquiring the lock. Compare similar loads with and without a wait.
- Only test a scheduling adjustment if waits consistently precede extra missed picks and older content. Preserve the GPU backlog limit. If the delay occurs downstream, follow the station that grew and leave the throttle alone.

## 4. What sets the phase, and does one missed tick persist?

**Startup.** On the fresh baselines confirm the archived result with `t_target`: the slip of frames 2 and 3, their arrivals against their targets and the envelope (`app_cost_s`) they were released with. Record the slip of each of the four runs per scenario and rig. If the steady runs still start one or two periods behind, the startup is the first thing to fix. A mid-run study can only start from that phase.

**One mid-run miss.** Start from the run's steady phase, which is one period behind in every archived steady run. `recovery` measures against the phase before the event, whatever it is. The question becomes whether a miss adds a second period that persists, as 171600's startup did for a whole run. After warm-up, inject **one** extra 5 ms or 8 ms of work in the probe, first on the CPU and then on the GPU in separate runs. Pair each with the same sequence without injection. Record the actual arrival against the configured [arrival deadline](../tools/host/src/pipeline.rs). Log the injected frame number and achieved cost. A delay absorbed by spare capacity is a control. If neither misses, increase the delay just enough to cross the deadline once.

Plot the 2 s before and at least 10 s after the event. Mark the target, actual arrival, owed output, resend, pick and first display. Measure recovery from the missed boundary until the first 20 consecutive pairs back at the original boundary offset and within 0.5 T of their previous median age per position. Report unrecovered runs separately. Repeat near saturation, under clustered hitches and at ×3.

**Conditional experiment, lab only, default off.** The archive meets the condition on steady runs: one extra period that persists while arrivals keep their margin. Confirm it on the fresh baselines first. Each arm below is an engine scheduling change, built only after the owner approves it, behind a lab switch. Candidates, cheapest first:

- **Warm start (shim).** No running-start release from the 4 ms default: plan the first releases from a measured cost, for example by holding running start until the first release-to-publish sample exists. Success is slip 0 from the start on steady runs. Unknown: whether a first frame that is early is then taken a period early and the next one re-sent. The slip runs show it.
- **Host resynchronisation.** Follow the Frame experiment 3, step 1, as specified below. It is the only arm that also repairs a mid-run miss.
- **Shim resynchronisation.** Delay one release by one period instead of skipping a generated output. Nothing is dropped and one game interval is 10 ms longer. It needs the host to tell the shim the pair is standing, a new IPC field.

For the host resynchronisation, compare stock ×2 against requiring 45 or 180 consecutive queued pairs with safe headroom. Derive the minimum headroom from baseline jitter and freeze it before the A/B. On one eligible boundary, show the waiting real frame in place of one generated output. Preserve order, monotonic timestamps and the host clock. Count every skipped synthetic and require 10 s between interventions. Test ×3 as a regression control until both generated positions have a separate validated rule.

## Decision for 2.0.8

- Exclude the first fifth of steady runs from ages and rates, never from `slip`, and schedule faults after warm-up. Keep the complete fault window. Interleave A/B/A/B per scenario and add a pair for borderline results. Apply the [lab rule](../harness/ab_report.py) to per-run summaries including the new metrics. Require the same direction in every pair and a mean difference above three times the larger within-arm range.
- **Proposed target for recovery.** Reduce median first-display age of G and R by at least 0.7 T (7 ms at 100 Hz) on affected steady runs, with `slip` and `host_queued_per_real` near 0 on them and not higher on the jittery ones. Keep p95 age within 1 ms of baseline or better. Confirm faster recovery against the paired missed-boundary runs. Reject a loss above 0.5 fps or an increase above 0.5 percentage point in host resends, display repeats, dropped real frames or late outputs. Reject new timestamp, turn or ordering failures, repeated phase oscillation or more than one intervention per 10 s.
- Save the manifest, revisions, profiles, settings, join coverage, per-run distributions and annotated hitch plots. Run the [simrig motion judge](../harness/simrig/judge.py) on the matching motion cases. Confirm the finalist on Vision Pro at 100 Hz with the same game route, comparing hands, stick turns, tracking and visible steps. The mock display cannot measure photons or comfort.
- Record the outcome in [performance findings](PERFORMANCE_FINDINGS.md). If the effect is absent, the replay fails validation or recovery costs smoothness, keep the current scheduler and retain the validated lab tools.
