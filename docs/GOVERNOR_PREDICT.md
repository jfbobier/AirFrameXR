# Predictive timing in the CPU minilab

[Governor findings and decisions](GOVERNOR_FINDINGS.md)

Continuation of `GOVERNOR_LOOP.md` on branch 2.1, base `3d8aaffb02bcf8b67463467ff06d4737774d7f74`. The `predict` panel covers generation off and ×2. Earlier panels and ×3 retain their existing behavior. All host and headset changes here are simulated. No feature flag, runtime setting or IPC change is required for this experiment.

## Release synchronized to tracking

The goal with generation off is to avoid a render using the preceding render's pose and then skipping one, while keeping the throughput of direct encoding. A pose stamp that is changed after rendering can hide this problem. Each fresh real selection now records both the original render stamp and the outgoing stamp. `render_lag` measures the difference between the selection tick and the render stamp in display-period units converted to ms. `stamp_gap` measures the outgoing stamp minus the render stamp. `render_judder` counts sustained alternations in the former on fresh real frames only. The original combined judder guard remains unchanged and includes nonfresh submissions. Elapsed time since the physical pose measurement would need its own synchronized timestamp and presentation evidence.

In `tools/governor/src/governor/predict.rs` the controller retains the latest 64 tracking arrival times after subtracting the corresponding tick times on the nominal grid. It needs eight samples to estimate phase. The release adjustment is limited to 17 ms/s and 0.25 ms per update. The native paths always render with the latest sample that has arrived. They leave its identity intact.

| Arm | Decision relative to the previous Elastic policy |
|---|---|
| latch | Retain Elastic's phase guard. At a planned release with the same sample as the previous render, wait at most 0.28 T from the planned time. Wake immediately on a sample. Skip this wait when the game is repeatedly late. |
| phase | Replace the prior guard with a safe interval around the median arrival, using the 15th to 85th percentile spread and hysteresis. No additional wait. |
| sync | Combine phase and latch. |
| center | Aim for the middle of the tracking period, constrain the movement relative to the slack error within 0.45 T, and use the bounded latch. |

The sample and timeout events share one outstanding wait. A stale timeout cannot release a second frame. GPU throttling still applies after wake. `waited_ms` sums completed tracking waits before that throttle. Wait and forecast counters span the full run. Picture age, render lag and cadence measurements exclude the first five seconds.

## Two decisions at ×2

The client reports its estimated poll deadline, latest decoded host tick, capacity, free slots and farthest resident target after each selection opportunity. The host maintains the recent completed encoder costs separately for generated and real service, and estimates transit from prior fresh picks. It removes sent records covered by the decoder watermark. The model serializes decoding. Production would need explicit per-output acknowledgments or gap tracking under reordering, clock uncertainty, an epoch and a contiguous watermark. A predicted poll deadline is available to the simulated client even when it picks before poll close.

**Admission.** In `Predict::project`, propagate resident targets and up to 64 still unconfirmed sends onto the display grid. Estimate the first usable tick of an interpolation and the earliest eligible tick for its real endpoint on the following host slot. Estimate the endpoint's arrival if sent alone with a transit cushion capped at 0.45 T. Mark a conflict when the predicted interpolation slot reaches or exceeds the endpoint's independently estimated slot, or capacity is exhausted. Recommend omission only if the standalone real can be shown by the next opportunity after the predicted interpolation. These are estimates. A late pair can still supply two useful pictures. This forecast is disabled for insufficient history, clock estimates more than 100 ms old, or a target discrepancy exceeding four periods.

**Waiting for a render.** When a render has yet to arrive at the encoder, take the estimated poll deadline minus the sum of the 65th percentiles of synthetic encoding and transit. Bound the latest start between the inherited 3 ms wait and 0.60 T from the host tick. Combine this with a lower cap on requested upstream slack. The host can release the game later while preserving a chance to encode its result. Summing two quantiles is a heuristic. No joint coverage probability is assumed. The predictive wait reverts to the existing rule after 100 ms without a usable clock report. A smaller upstream cap also expires. The previous 250 ms feedback fallback and local headset recovery remain.

| Arm | Host policy and comparison |
|---|---|
| shadow | Run the admission estimate on Elastic without acting. Check every playback result against Elastic at the same case and seed. |
| admit | Use the admission estimate instead of the previous trim decision when available. |
| overlay | Omit an interpolation when either Elastic or the conflict estimate asks. |
| margin | Guard with a 0.28 T cap on upstream slack. |
| window | Guard with the predicted wait only. |
| reserve | Combine margin and window. Keep Guard's pair-shortening rule. |
| forecast | Use the predicted wait and a 0.22 T upstream cap on Elastic. Keep Elastic's pair-shortening rule. |

All arms compare to the ten-rule floor. Direct and cap are OFF controls. Trim and Guard are ×2 controls. Elastic is common to both. With generation on the host already re-stamps outputs. The fresh real render diagnostic exposes the resulting separation. Shadow counts only flagged interpolations that Elastic actually encoded in `flag_sent`. `flag_shown` counts selections and `flag_adjacent` requires the associated real endpoint on the immediately following tick. A flag still in flight at run end is included in sent only. The G and R accuracy counts condition on selected predictions. They cannot establish the benefit of omission. Use the active arms for that question.

## Reliability and validation

The new field import uses the known 10 ms nominal period of these archived sessions. A median tracking packet gap of 9.951 ms in field06 produced a final relative index of 6029 over about 60 seconds, while the known grid yields 5999. The old conversion even produced negative average tracking lag. The paired legacy_grid suite retains this failure as a diagnostic. Ignore its absolute pose-lag values. Nominal conversion cannot identify actual scanout, and repeated or non-increasing indices are filtered in the older sample replay path. For new captures log the display counter independently of the tracking clock.

The synthetic encoder can now use a random draw keyed by source render and kind, so skipping a synthetic output leaves later real-frame costs paired. Resends also depend on tick. Recorded service remains in recorded order and the simulated link uses wall-time disturbances. The peer `stream` suite tests the original sequential draw order on the first 60 random scenario IDs and four seeds of the larger holdout. Work by release, service tails, pipeline overlap and stage contention remain approximations.

Use the existing score and tolerances from `GOVERNOR_MODES.md`. The working allowance with generation off is 0.5 T of additional average age. Generation on requires more than 0.5 ms of average age reduction. Both protect fresh and real throughput to within 0.3 FPS and use the original stability and freeze guards. Strict counts gains with no observed decline in either throughput measure. Supported counts use a sensitivity check of two paired standard errors in the unfavorable direction. Trials with reused recordings, seeds or subsets are correlated. Avoid pooling suites or treating these counts as deployment probabilities.

The lead hypotheses before validation were Center and the two timing variants Reserve and Forecast. Development used the preceding study's random IDs and recorded windows. The fresh test starts at scenario 87001 and seed 501, with 26 ms feedback, +150 ppm display period skew and 180 scenario IDs filtered to OFF and ×2. The 52-case two-slot subset has a clean control and separate feedback, target error, missed submission and combined faults from the previous study. The extra isolated fault checks diagnose a combined failure after the policy freeze. The archived timing variants compare like seeds 41 through 50. The 125 ms case exercises expiry. Probe uses owner loopbacks and link crosses 33 recorded link profiles with seven synthetic workloads. The trace and matched suites use different service assumptions.

## Reproduction

Run from the repository root and choose fresh output directories. The last command reads private timing captures. With no private inputs the full public run exercises built-ins, stress, holdout and the random sensitivity cases.

For commands using private data, set `FIELD` to the directory of recordings and `OWNER_RESULTS` to the archived harness results directory.

```sh
cargo test --release --offline --manifest-path tools/governor/Cargo.toml
python3 -B -m unittest discover -s harness -p 'test_governor*.py'
python3 -B harness/governor_predict.py /tmp/afx-predict-public --full --workers 8
python3 -B harness/governor_predict.py /tmp/afx-predict-private --full --workers 8 \
  --field "$FIELD" --owner "$OWNER_RESULTS" \
  --profiles "$FIELD/minilab"
```

Use `--rescore <runs-directory>` for completed CSVs and optionally `--observed <grid-directory>` for the calibration comparison. The `focus.csv` table counts each run once. `comparison.csv` includes 0, 0.5 and 1 T for OFF. `cases.csv` reports case means, failure reasons and changes versus the floor. `calibration.csv` compares estimated report behavior with archived client reports. Positive differences in age or disruption measures are harmful. Counts of events in the tables are means per run.

For hardware validation, negotiate the extra headset fields, retain the native pose, carry output and source IDs through decode and submit, and report each opportunity including holds. Begin with shadow measurements and equal queue capacity. Test clock discontinuity, resubmission, packet gaps and local recovery on each headset before enabling actuators.
