# AirFrameXR governor findings for 2.1

**Use Guarded with the local poll-close rule as the leading candidate for hardware A/B. Keep Fixed with the same picker as the simpler challenger. Retain the ten rules as the shipping reference.** In the combined test at 2 ms, Guarded gained 0.77 fresh FPS and 0.27 real FPS, reduced visible age by 3.25 ms and removed 0.79 hitches per minute on average. Only 29 of 58 workloads achieved a latency gain while preserving both frame rates exactly or improving them. This is insufficient for a universal replacement.

All results below are CPU simulations on the laptop in Arch WSL. The latest study covered 72,944 runs in 35 conditions, including a supplemental 1 ms experiment and a replay of one archived ×2 window. Repeated seeds and conditions reuse workloads. No headset, GPU or over-the-air measurement was made. OFF is frozen. No runtime, headset or encoder changes were applied.

## Decisions from the earlier experiments

These studies used different workloads and seeds. Compare policies within a study. The [host timing methods](GOVERNOR_HOST.md) identify the control logic, counters, source lines and guard thresholds for the final experiment. The tested simulator and harness are at `b158f2e8605d69e3b890ef51836980126bd15a48`.

* [Generation objectives](GOVERNOR_MODES.md) and [headset control](GOVERNOR_LOOP.md). Count distinct pictures displayed, including the real subset. OFF prioritizes frame rate and consistency within a latency budget. With generation on, reduce age while protecting throughput and cadence. Keep a local headset decision available when feedback is delayed.
* [Predictive timing](GOVERNOR_PREDICT.md). Freeze the OFF design for now. On 92 held-out OFF workloads, Center earned 88 gains with no guard failures. Mean fresh FPS rose from 99.09 to 101.85. Latch and Sync also earned 88 gains. At ×2, predictions that a pair would compete for a display slot were a poor reason to drop an interpolation.
* [Recovery](GOVERNOR_RECOVERY.md). On 45 workloads with two slots and retained video after a missed presentation, local Select raised Reserve from 98.37 to 98.70 fresh FPS and lowered mean age from 84.03 to 82.67 ms. Guard failures fell from 37 to 25.
* [ALVR transport](GOVERNOR_TRANSPORT.md). Separate logical streams share the wireless medium. With 6 ms simulated detection time and variable 1–5 ms delays on each leg, only 51.56% of host replies arrived before the next poll. Forecast with local recovery averaged 82.60 ms of visible age in the first eight periods after a miss, compared with 84.33 ms when waiting for the host.

## 1. Where feedback time matters

Treat headset coordination as three jobs. The client resolves the current poll locally. The host uses the latest tick summary for pressure and render timing. Separately, per-output receipts adjust the phase and the mapping from host ticks to presentation targets. Neither host input is instantaneous.

The following experiment isolates each path on 55 ×2 workloads with six paired seeds. Times are mean displayed content age in ms. A lower value means the visible picture represents more recent input. The ten-rule phase loop also uses per-frame receipts.

| Status delay | Receipt delay | Ten rules | Forecast | Bounded | Outputs with deadline age over 100 ms in Forecast |
|---:|---:|---:|---:|---:|---:|
| 2 | 2 | 83.50 | 80.47 | 80.47 | 0% |
| 26 | 2 | 83.50 | 80.50 | 80.50 | 0% |
| 60 | 2 | 83.50 | 80.56 | 80.56 | 0% |
| 90 | 2 | 83.50 | 80.60 | 80.60 | 0.04% |
| 98 | 2 | 83.50 | 81.78 | 80.64 | 43% |
| 100 | 2 | 83.50 | 82.35 | 80.64 | 61% |
| 125 | 2 | 83.50 | 83.47 | 80.65 | 100% |
| 2 | 125 | 83.46 | 81.64 | 81.64 | 0% |
| 125 | 125 | 83.46 | 84.60 | 81.95 | 100% |
| 500 | 500 | 83.47 | 85.60 | 83.18 | 100% |

**The sharp change comes from a 100 ms software cutoff.** Forecast releases its tight caps and loses its extended wait at that age. Another timer keeps the budget active as long as reports arrive within 250 ms of each other. Bounded keeps a local pacing budget and ignores expired summaries. At 125 ms status delay and quick receipts this saves 2.82 ms versus Forecast. Retaining the caps alone raised hitches from 1.28 per minute at the fast Forecast reference to 2.20, versus 1.13 with Bounded. Both the cap and the wait deserve attention.

**The receipt path is still exposed.** Delaying only receipts from 2 to 125 ms raised Forecast's age by 1.17 ms. Its headset queue contribution increased by 1.13 ms. The fallback does not fix old phase corrections. Even at 26 ms status-only delay, 16 of 55 cases crossed at least one guard relative to the same policy at 2 ms. Stable averages cannot establish a guaranteed delay budget.

## 2. The headset can avoid a hold without a round trip

The new counters distinguish missed submissions, repeated content selected, a nonempty queue left unpicked, newer content still in transit and the remaining empty polls. Without injected compositor failures, workload 103087 averaged 84.2 unpicked repeats with a queued picture per Forecast run. In 103030, 12.2 of 12.7 hitches per run began on a repeated selection. The two failures need different remedies.

**Close rule.** At the end of the existing 4 ms poll window, if the first picture is unseen and its target is exactly the next tick, allow it now. Preserve queue order and tell the host the actual outcome. The client already has the picture. No extra network response or poll time is required. This assumes that the headset can submit at that boundary with sufficient composition slack. Keep the earlier Select policy for local recovery after a missed submission.

In 66 new workloads at 2 ms, adding this rule to Reserve lowered ready-but-unpicked repeats from 21.42 to 0.18 per minute. Fresh FPS increased from 101.53 to 101.76 and mean age fell from 81.08 to 80.66 ms. Hitches increased slightly from 1.88 to 1.95 per minute. Against the ten rules, guard failures fell from 25 to 13. Of the original 25 failures, 13 passed after the change and one former gain became a failure. In a direct comparison to ordinary Reserve, 15 of 66 still regressed beyond a guard. Early selection can spend a picture needed on a later tick.

With injected missed submissions and 6 ms local detection, Reserve + close earned 43 gains and had 18 failures. Adding feedback loss, clock errors, a blackout and a temporary target offset gave 27 gains and 32 failures. These stress cases use a simulated 1–5 ms reverse component before other disturbances. This distribution is an assumption.

## 3. Final comparison

Guarded runs Reserve when fresh and switches to Fixed before the first usable summary or once deadline age exceeds 100 ms. Fixed retains receipt steering, keeps a 0.22-period upstream cap and a 0.88-period headset cap, and waits for a missing source render until max(3 ms, 0.60 period) after the tick. No expired pulse may update the adaptive budget. All combined candidates use the local close rule.

A separate 58-workload set uses four seeds each. Deltas compare Guarded + close to the ten rules at matched timing. Lower age and fewer hitches are favorable.

| Return delays | Δ fresh FPS | Δ real FPS | Δ age, ms | Δ hitches/min | Gains | Strict gains | Supported gains | Failures |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 ms both | +0.78 | +0.27 | −3.30 | −0.81 | 41 | 29 | 26 | 13 |
| 2 ms both | +0.77 | +0.27 | −3.25 | −0.79 | 42 | 29 | 24 | 13 |
| 26 ms both | +0.71 | +0.26 | −3.08 | −0.74 | 44 | 27 | 23 | 11 |
| 98 ms status, 2 ms receipts | +0.73 | +0.25 | −3.52 | −0.61 | 44 | 26 | 24 | 11 |
| 125 ms both | +0.62 | +0.16 | −3.09 | −0.08 | 33 | 15 | 15 | 21 |
| Combined faults | +0.44 | +0.50 | −2.58 | −0.56 | 23 | 17 | 8 | 33 |

A gain saves more than 0.5 ms while preserving frame rates and consistency within the existing tolerances. A strict gain also preserves both frame rates with zero tolerance on the paired means. Supported gains pass a separate sensitivity screen of two paired standard errors. These columns overlap. Cases can pass without earning a gain. At 2 ms, 15 workloads lost some fresh FPS and 14 lost some real FPS. Workload 159027 lost 0.65 fresh FPS. Mean age increased by 4.69 ms on workload 159056.

**One millisecond is useful as an optimistic one-way input.** Increasing both base delays to 2 ms cost 0.047 ms of average visible age and 0.004 fresh FPS. The experiment provides no measurement of a Wi-Fi transit percentile. Model status and receipt latency individually, include callback delay and bursts, and avoid a per-tick dependency on the host. The 98 ms result is a sensitivity point where the two policies alternate. Intentionally adding delay would require separate evidence.

At 125 ms the fallback removed 3.39 ms versus Reserve + close, but lost 0.21 real FPS and added 1.28 hitches/min. Under combined faults, Fixed + close had 27 failures versus Guarded's 33, with fewer real pictures and more hitches. Both options merit testing.

## 4. Reality checks and next decision

* In 99 recorded-link and synthetic-source combinations, Reserve + close had 91 nominal gains and **zero strict gains**. Average visible age dropped 6.14 ms, while fresh and real FPS fell 0.07 and 0.04. Real FPS declined in all 99. A latency reward alone would hide this.
* On field03-x2, the only archived ×2 timing window, Guarded + close improved fresh FPS by 1.71, real FPS by 1.26 and age by 1.42 ms against the floor. Judder rose from 7.13 to 7.43 events/min, exceeding the 0.20 tolerance. The increase came from content spacing. Fixed + close passed with +1.76 fresh FPS, +1.16 real FPS, −2.65 ms and 6.38 judder events/min. That gain failed the two-standard-error screen. Twenty replay seeds do not supply twenty independent recordings.
* **Next experiment.** Compare ordinary Reserve, Guarded + close, Fixed + close and the ten rules. Test expiring phase corrections independently from receipt bookkeeping. A late receipt must still retire its exact output ID. Allow the phase adjustment only if the original target mapping still applies. Test whether an early pick immediately after a spacing disturbance increases later alternating frame intervals. Do not promote the early rule without checking reprojection and presentation deadlines on each client.
* Instrument client poll, selected output and target, actual submission result, callback and send time, host receive and consumption time, and correction applied. Record clock uncertainty. Estimate each path's distribution with video flowing. Keep tracking separate. Measure total age, real throughput and consecutive holds before comparing latency. The current simulator omits image quality, prediction error, actual scanout, radio contention and hardware-specific encoder behavior.

## Verification

The [reproduction instructions](GOVERNOR_HOST.md#reproduction) cover the CPU runs. The full matrix includes private replay inputs. The public synthetic experiments run without those files. Session logs, raw profiles, generated tables and executable artifacts are excluded from this checkout.

Arch WSL passed 58 offline release Rust tests and 19 Python tests. All 1,008 previous built-in prediction rows matched after sorting, including OFF. All 810 shared clean control rows matched the preceding recovery study. A further run of the combined 2 ms experiment reproduced all 1,160 rows. These checks establish repeatability of the model. Hardware validation remains open.
