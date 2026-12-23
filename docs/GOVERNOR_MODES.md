# Governing the frame path by generation mode

[Governor findings and decisions](GOVERNOR_FINDINGS.md)

Status • CPU experiments based on AirFrameXR `3d8aaffb02bcf8b67463467ff06d4737774d7f74`, branch 2.1. The original `minilab` and its default policy remain the control. The separate `modes` binary exercises new client and scheduling choices offline. No runtime setting or engine dependency is added.

## What the headset should optimize

Count each complete display opportunity after the first 5 seconds exactly once. A newly visible real frame, a new interpolation and unchanged content are mutually exclusive. A re-send of a previously dropped real frame counts once on first appearance. Record tracking age separately. At fixed refresh, repeat percentage and fresh picture FPS encode the same rate. Use the distribution of repeat runs for the extra stutter penalty.

* **FG off** — seek more fresh pictures. At similar FPS, favor fewer runs of at least three repeated periods, fewer repeated periods beyond the first in each run, or fewer uneven seconds. Bound the extra average age by a fraction of the display period T. Sweep 0, ½ and 1 T. At 100 Hz these are 0, 5 and 10 ms. Extra slack has value only when it buys visible throughput or steadiness.
* **FG ×2 or ×3** — protect fresh FPS and real FPS, then seek lower age. For equal throughput and similar age prefer more real endpoints. Faster generation is a secondary result when age is flat. Keep ×2 and ×3 separate. Encoder image quality is held constant. Its service time still matters.

Age is time since the source game frame was released, measured at each modeled display tick, including holds. Interpolate release times for synthesized pictures. The onset column uses only first presentations. Neither is a measured motion-to-photon latency. Percentiles are computed per run, then averaged. Use `worst_freeze_ms` for the worst individual run.

The offline comparison uses case means of paired seeds against the modeled ten rules. Provisional tolerances are 0.3 FPS each for total and real throughput, 0.1 percentage points of extra repeat tails, 0.2 additional hitches or judder events per minute, one percentage point of extra uneven seconds, and one period of added p95 age. For FG on, mean age must fall by more than 0.5 ms for a primary gain. A rise beyond 0.5 ms fails. For FG off, a gain must exceed the respective FPS or cadence tolerance. The inherited judder measure includes pose-age oscillations, so improving it alone is secondary. Any candidate freeze of at least 1 s disqualifies that case. These bands are assumptions for review, without a perceptual validation claim.

A `tradeoff` is any failed constraint, including an outright loss. `supported` repeats the check with two paired standard errors added in the harmful direction on each metric. This is a sensitivity check. Reused recordings, overlapping start windows, rare hitches and selecting a policy on these cases prevent a statistical guarantee. The comparisons are a design tool. A live controller cannot see the counterfactual floor or future arrivals.

## The client is part of the controller

Local source check against the Vision Pro keepalive checkout `bdb15217ba8f7d221c6b0cf72be3d6bf2421406d`. In `ALVRClient/EventHandler.swift` lines 965–998, the decode callback permits repeated timestamps and caps the queue at two. Lines 645–687 select a frame and handle resubmission. Lines 699–705 suppress consecutive reports with the same timestamp. In `ALVRClient/Renderer.swift` lines 958–969 that check gates the submit report at command buffer completion. This identifies an ambiguity in old telemetry. It does not establish which version ran during an archive, whether both images reached the panel, or how Quest handles them.

Use one negotiated host and client policy with two timescales. The host sets cadence, intended display tick, lead and output order. The client owns the final local choice on each display opportunity, including a deadline when no report can reach the host in time. The client reports what it actually selected and what happened afterward. Keep the original pose timestamp unchanged throughout.

| Field or event | Purpose |
|---|---|
| Stream epoch and increasing output sequence | Identify one video output through encode, transport, decode, pick and feedback. Re-sends get new sequences. Retire the previous epoch on restart or a clock discontinuity. |
| Source render IDs, interpolation position and kind | Identify content independently of the tracking sample. Record actual extrapolation or reprojection separately. |
| Pose timestamp, intended tick and target clock epoch | Locate the authentic pose and deadline. A reused timestamp can describe two separate renders. A frame and its metadata must stay associated through reordering and loss. |
| Decoder event and queue credits | Report ready time in the client's clock, outstanding work and free slots. Explicitly classify late, refused, superseded and failed outputs. |
| Display tick, selected output, submit and presentation evidence | Emit a per-tick outcome even on empty, resubmitted and reprojected periods. A completion callback alone cannot certify scanout. Preserve the evidence level on each measurement. |

For Vision Pro, pass the output ID through the decoder callback and queued surface, make the pick target-aware, and correlate resubmission and completion by output ID. Retain the legacy ALVR report for compatibility and send governor outcomes separately. Never synthesize a pose timestamp to distinguish pictures. On Quest, derive the tick sequence from display timing independently of tracker frequency. Negotiate capacity and support before enabling host targets. Keep the existing picker and local pacing available on an incompatible client.

The Rust lab uses epoch and sequence for reliable output receipts, verifies the original ticket and target, and rejects stale or duplicate replies. Per-tick picture accounting is separate. The two-slot legacy picker approximates the low-distance choice. The governed client defaults to four slots and protects the next in-order ticket. A target picker taking the latest eligible output can instead evict the oldest on overflow in the failure experiment. Preserve the next due picture in a real implementation. Reserve room for in-flight outputs, bound lead by actual credits and recover on missing progress even without successful feedback. A watchdog should retire stale targets, resume with a usable decoded frame, then reacquire cadence. The wire protocol, credit loop, watchdog, actual Swift resubmission and packet loss handling remain integration work.

## What the experiments vary

| Arm | Behavior |
|---|---|
| floor | Existing port of the static rules and the approximate legacy picker |
| claude | Default governor, in-order target ticks, 40 ms headset slack cap, paced re-stamping when off |
| cap | Default governor with a one-period cap on requested headset slack |
| direct / buffer / deep | Off, encode on arrival with native stamp and one end-to-end loop. Cap at 1, 1.5 or 2 T |
| native / free | Off, paced native stamp, or direct with the phase guard disabled |
| short | FG on with 0.6 T headset slack cap |
| shed / real | After a gap, discard a stale queued render or omit one interpolation if another real is ready |
| trim | Omit the first interpolation when the first scheduled tick is at least 1.5 T after publication. At ×2 send the real endpoint. At ×3 send the two-thirds position and then the endpoint. |
| due / both | Latest eligible target picker. Off uses direct, on uses cap. Both adds trim with FG on. The historical eviction behavior is deliberately retained as a failure control. |

The cap applies to requested slack. End-to-end latency can still accumulate in game, host and client queues. The recovery variants are causal. They use publication time, pending renders and output history. They do not change the generation multiplier automatically.

## Reproduce in a fresh local directory

Run from the repository root with Cargo and Python 3. The crate has no third-party dependencies. A base run uses the ten built-in games. The full historical run requires the local archives. The output directory must be new. Keep its private timing fixtures out of version control.

For commands using private data, set `FIELD` to the directory of recordings and `OWNER_RESULTS` to the archived harness results directory.

```sh
cargo test --manifest-path tools/governor/Cargo.toml --release --offline
python3 -B -m unittest discover -s harness -p test_governor_score.py
python3 harness/governor_matrix.py /tmp/afx-built
python3 harness/governor_matrix.py /tmp/afx-full --full \
  --profiles "$FIELD/minilab" \
  --field "$FIELD" \
  --owner "$OWNER_RESULTS"
```

The driver checks expected row counts. The scorer rejects unequal exposure, missing panel members, duplicate rows, unpaired seeds and invalid accounting. Read `tables/comparison.csv` by suite, mode, budget and arm. Read `tables/cases.csv` for deltas and failed constraints, and `tables/calibration.csv` for historical observations compared to raw picks and timestamp-filtered reporting. Deltas are candidate minus floor. Each case has equal weight in the summary. The three off budgets reuse the same runs.

The default model separates decode arrival from pick, allows 4 ms of polling, fixes presentation at 27 ms after poll open and delivers feedback 20 ms after selection or refusal. Game, encoder and tracking draws use separate streams. Link disturbance is indexed by send-time slot. Data from recorded links use half the spread around the median unless overridden. A recorded row is treated as one slot, an approximation for sparse data.

* `built` and `stress` use synthetic workloads. `random` uses 120 generated scenarios starting at 30001, seeds 51–58, +150 ppm display period and 26 ms feedback.
* `link` crosses eight games with each recorded link and uses work distributions by output kind. `graph` uses recorded graph encode time as a sensitivity case. That field can include preceding work. `protected` repeats the field_023 regression with the next due ticket protected.
* `probe` uses December 18 loopback game and per-position service samples with a synthetic link. `trace` uses the middle 60 s of historical single-mode 100 Hz recordings, 45 s simulated, host service from encode_ms and measured tracking arrivals where available. `matched` applies each game and link to all three modes with synthetic service by kind. It is a counterfactual workload comparison.
* `raw`, `slots2`, `nowait` and `longwait` vary transit spread, target capacity or poll allowance. `gap` inserts a 4 ms delay before the next game wait. `unique` and `matched_unique` physically reject adjacent identical tracking stamps on decode as a deliberately pessimistic sensitivity test. `combined` uses both gap and rejection. The default timestamp filter applies only to the log comparison.

Release to submit and the remaining serialized publication tail approximate game work. Recordings cannot isolate application think time, shared GPU work, timing feedback or additional re-stamping cost. Stage sequences can cycle and are started at similar relative offsets without a synchronized per-frame join. Client queue tails and actual presentation need hardware validation before tuning for deployment.
