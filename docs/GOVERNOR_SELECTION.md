# Early presentation and host timing at ×2

This CPU study builds on the [2.1 findings](GOVERNOR_FINDINGS.md) at `1a4b7720827fce1d3094c735e9f68ecb7bf88c26`. The source references below are relative to `tools/governor/src` in this iteration. Release builds ran on the laptop in Arch WSL. The study leaves generation OFF, the production host, NVENC, ALVR and headset clients unchanged. No NVIDIA, radio, compositor or physical display measurements were made.

## Decision for hardware testing

I would take the ten rules, Fixed + Close, Guarded + Close and Fixed Reserve + Close to a headset A/B. The strongest new option for fresh FPS under load is Fixed Reserve. Guarded usually delivers slightly more real pictures. Fixed reduces visible age the most of these three. With the same two-slot queue under combined faults, their paired means were

| Host and picker | Fresh FPS | Real FPS | Input age, ms | Hitches/min | Strict gains | Failures |
|---|---:|---:|---:|---:|---:|---:|
| Ten rules | 101.79 | 51.14 | 82.68 | 2.48 | — | — |
| Fixed + Close | 102.23 | 51.52 | 79.97 | 1.81 | 15 | 33 |
| Guarded + Close | 102.19 | 51.60 | 80.61 | 1.35 | 14 | 32 |
| Fixed Reserve + Close | 102.40 | 51.56 | 80.81 | 1.25 | 19 | 24 |

**Close** takes one unseen picture due next tick only when the ordinary poll would otherwise end empty. **Fixed Reserve** uses constant nominal Reserve settings and the ordinary fixed wait. It ignores status updates but still uses individual frame receipts for phase control. The full study covers 49,832 simulated policy runs in 15 conditions, including seeded repetitions and interventions. The same underlying workloads appear under several conditions.

## Findings

**Keep Close as the default picker for the next hardware A/B. Include a fixed host with Reserve margins.** With two governed slots and the combined disturbances, this simple host gained 0.20 fresh FPS and prevented 0.09 hitches/min versus Guarded + Close. It cost 0.034 real FPS and 0.20 ms of visible age. Fifteen of the 56 workloads crossed a guard against Guarded directly. Use the ten rules as the shipping reference.

The table gives failures against the ten rules in each matched set of 56 cases. Each column uses the same Close picker.

| Condition | Fixed | Guarded | Fixed Reserve |
|---|---:|---:|---:|
| Clean | 12 | 13 | 13 |
| Mixed missed submissions | 21 | 13 | 17 |
| Feedback faults | 21 | 16 | 17 |
| Combined faults | 33 | 32 | 24 |
| Combined with slower reports and mixed misses | 33 | 35 | 25 |
| Four slots under faults | 38 | 33 | 31 |
| 2 ms poll under faults | 23 | 36 | 32 |

Across the same workloads, Fixed, Guarded and Fixed Reserve with Close passed every condition on 12, 12 and 17 cases respectively. This counts a workload only if it stays within every guard in all seven settings. Failure-free cases may still lose up to 0.3 FPS. With zero tolerance on both frame rates and a required latency gain, the corresponding counts were 4, 6 and 5.

**Taking a late picture can move the next repeat.** Among 1,457 eligible paired decisions under faults, the share losing a fresh picture on the next tick was 3.5% when the picture had waited at least 0.35 T and 14.1% otherwise. For the just-decoded subgroup, the loss was 48.8% for real pictures (43 decisions) and 7.7% for interpolations (233). The 32-tick fresh count still improved by 0.71 on average for ready pictures and 0.03 for just-decoded ones. The latter group saved 4.37 ms of mean visible age over those 32 ticks. Refusing an early pick can sacrifice useful latency even when the fresh count converges.

**The more selective picker did not consistently beat Close.** Under combined faults the Pair rule produced 35 failures on Guarded and 37 on Fixed, compared with 32 and 33 for Close. On the archived ×2 window, Pair reduced Guarded judder from 7.43 to 6.38 events/min, which brought it back inside the guard. The narrower Ready rule gave 5.78. This is one recording. Current + Pair reduced Guarded failures from 35 to 32 under combined faults, the same as ordinary Close. The fixed profiles still depend on accurate per-output receipts.

**The downstream cap was the most efficient tested change.** On the separate 41-case matrix under faults, averaging across the other settings, changing the headset cap from 0.88 T to 1.03 T gained 0.141 fresh FPS and 0.059 real FPS at 0.156 ms older content. Increasing the game cap gained 0.017 and 0.022 FPS at 0.286 ms. Delaying interpolation trim gained 0.036 fresh FPS, cost 0.030 real FPS and added 0.384 ms. Testing both higher caps with the original 1.40 T trim threshold is a useful compromise. It came within 0.034 fresh FPS of Fixed Reserve and improved real FPS by 0.040 while saving 0.45 ms in this sample. The sample differs from the 56-case selection panel, so compare policies within panels.

**Recorded-link check.** Over 99 scaled transit profiles and synthetic-source combinations, Fixed Reserve + Close saved 5.70 ms of mean visible age and scored 80 nominal gains. It lost 0.058 fresh FPS and 0.035 real FPS on average. Real FPS fell on 98 of 99 combinations. Fixed, Guarded and Fixed Reserve with Close all earned zero strict gains. No single replacement is ready to supersede the ten rules.

The poll window and capacity also matter. In the 2 ms poll condition Fixed + Close had the fewest failures among the three (23 of 56). Increasing the governed queue from two slots to four with the original 4 ms poll gave Fixed Reserve 0.19 extra real FPS but increased mean age by 1.15 ms. The model assumes the headset can still submit immediately at poll close. Verify this assumption before enabling the rule on a device.

All three hosts with Close failed five of eight isolated bottlenecks. The CPU, GPU, load ramp, burst and tracking uplink tests need further work. Measure actual submission slack, cadence, tracking error and reprojection on both clients before promoting an early-presentation rule.

## What changed

The original **Close** decision allows the headset to use the unseen head of its queue one tick early if it is due at j+1 and the existing poll would otherwise end empty. The additional decision runs after ordinary selection and the existing Select recovery rule. It cannot displace a due picture, bypass the first picture, veto an existing forced pick or extend the poll. Each governed arm retains its normal receipt and target correction. See `sim/display.rs` lines 315–352 and 537–596, `sim/display/managed.rs` lines 105–128 and `sim/display/selection.rs` lines 26–101.

* **Ready** allows an optional advance if the decoded picture has been waiting for at least 0.35 display periods at poll close. It also allows the advance after an immediate hold to avoid extending that hold. At 100 Hz the threshold is 3.5 ms. Waiting time can include time before the poll opened.
* **Pair** adds an exception for a just-decoded interpolation when each of the six preceding periods showed fresh content. This tests whether having a real endpoint on the way makes it safer to advance an interpolation. No client query of future arrivals, encoder state or the in-flight queue is allowed.
* **Current** uses Pair and ignores phase reports tied to an older target mapping. The receipt still retires the exact pending output. Before this experiment the host already suppressed repeat changes to the target offset. This extra check also blocks the old reports from updating the phase estimator. See `sim/display.rs` lines 391–410, `governor.rs` lines 658–692 and `governor/budget.rs` lines 218–241.
* **Ordinary** retains existing progress and recovery rules without an optional close decision. The ten-rule reference uses its own picker. Their optional-advance counts are zero by construction.

The 0.35 threshold and six-period history are engineering hypotheses. Development used the previous 58 cases in 159001–159120. The same development runs screened gates based only on picture type, recent holds and decode timing. Those rows are excluded from the final matrix.

## Hold the headset rule fixed when comparing hosts

| Host | Game cap | Headset cap | Threshold to omit the interpolation | Use of poll summaries |
|---|---:|---:|---:|---|
| Fixed | 0.22 T | 0.88 T | 1.40 T | None |
| Fixed Reserve (`static`) | 0.28 T | 1.03 T | 1.53 T | None |
| Guarded | Up to 0.28 T | Guard budget, capped at 1.05 T | Adaptive | Reserve while fresh, Fixed on expiry |

T denotes the display period. Fixed Reserve takes the nominal unpressured Guard settings. It has no adaptive target pressure, delivery forecast or Recover command from the poll summaries. Both fixed variants retain normal host servo loops, per-output receipts, tracking, target corrections, local recovery and a render cutoff of max(3 ms, 0.60 T). They ignore poll summaries as control inputs. The lab still delivers the summaries for instrumentation, so this study does not credit any bandwidth reduction. Guarded rejects summaries older than 100 ms measured against the reported deadline. See `governor/predict.rs` lines 103–110 and 331–384, `governor/budget.rs` lines 131–148 and 164–217, and `governor.rs` lines 404–422.

The **factors** panel uses all eight combinations of those two fixed profiles with the same Close picker plus Guarded + Close and the ten rules. For each parameter, subtract the lower setting from the higher setting at each of the four combinations of the other two parameters. Average within workload first. This estimates the marginal effect in the tested range. `game`, `head` and `trimcap` change just the named setting from Fixed. The combined names include both changes. See `bin/modes.rs` from line 229 and `harness/governor_selection.py` lines 150–165, relative to the repository root for Python.

## Intervention and scoring

Two replicas have the same seed, scenario, host, picker and history up to a common landmark. Time is 5.5 s plus a seed-keyed uniform offset of up to 22 s. On the first optional close after that time, one replica takes the picture and its twin holds. Both resume Close immediately afterward. The host receives the real consequences of the choice, so later decisions can differ. The comparison uses the 4, 8 and 32 periods starting with the decision. The next-tick loss is how often only the waiting twin displayed something fresh on the following tick. A gain of one picture on the first tick is guaranteed. A cumulative gain near zero later means the early advantage dissipated on average.

Only complete interventions enter the conditional tables. A pair without an opportunity or 32 complete periods is excluded. Before-state fields must match. The timing probe records the first available event after the landmark. This is a conditional estimate and can overrepresent rare, widely separated opportunities. The host-pooled columns weight each eligible event once. Hitches count the third consecutive held period, including history. The two alternation counts include twelve preceding periods to capture runs crossing the decision. No later interval is used to make the choice. See `sim/display/selection.rs` lines 74–185 and `harness/governor_selection.py` lines 89–149.

For whole-run comparisons, average seeds within a workload and then weight workloads equally. Real FPS is part of fresh FPS. Content age starts at source release and continues across held periods. The latency proxy cannot test projection quality or physical presentation slack. The [existing guards](GOVERNOR_HOST.md#experiment-and-scoring) remain fixed. A gain saves over 0.5 ms against the reference and passes every guard. Strict gains also preserve both frame rates without tolerance. A failure crosses at least one guard. Gains and failures need not add up to the number of workloads. Each signed delta is candidate minus reference.

`comparisons.csv` uses matched candidate and reference rows, with descriptive intervals of mean ± 1.96 standard errors across independent synthetic workload IDs where at least 30 are available. `factors.csv` uses the same construction for the separate 41-workload sample. Conditions reuse workloads. Do not count them as independent observations or interpret these intervals as simultaneous confidence guarantees.

## Run matrix

* The **selector** panel pairs 14 policies on 56 ×2 workloads from IDs 201001–201160, six seeds 1301–1306. Reuse these exact IDs and seeds across seven conditions. The **intervene** panel uses 62 different workloads from 208001–208160, 12 seeds and both hosts. The **factors** panel uses a third range, 41 workloads from 219001–219120 and four seeds. Selection is by generation multiplier only.
* Defaults are a two-slot governed ready queue, a 4 ms poll budget, +150 ppm skew and 5 s warm-up. The normal condition uses a 2 ms reverse path. The clean intervention uses 1 + 4 U³ ms of delay, with U uniform by wall-time slot. It has no injected misses or other faults.
* The faults condition combines that variable reverse component with scattered missed submissions retaining pictures, 6 ms detection, 4% feedback loss, a 1.5 s reverse blackout, extra delay up to 2.5 periods, clock error and a seven-tick temporary offset. Feedback isolates the report disturbances without injected submission misses or the offset. Misses uses variable transit and scattered misses, some consuming the picture. Crowded changes the combined faults to mixed consumption and a reverse component of 26 + 8 U³ ms. These are sensitivity assumptions.
* Deep and Short each change one parameter of faults. Deep uses four governed slots. The floor still uses its two-slot picker. Short halves the poll to 2 ms for everyone. Spikes isolates eight load and transport scenarios. Links crosses 33 scaled historical transit profiles with three synthetic sources. Replay and replayfault use a single archived ×2 timing window with 20 seeds, under clean and combined-fault timing.
* The executable matrix is in `harness/governor_selection.py` from line 202. Synthetic service is keyed to the source. The replay uses the recorded service order. See [recovery](GOVERNOR_RECOVERY.md) for details of the source sequences and the nominal-grid correction.

## Reproduction

Use a fresh output directory for each run. From the repository root, with Rust and Python 3.10 or later, run

```sh
cargo test --offline --release --manifest-path tools/governor/Cargo.toml
python3 -B -m unittest discover -s harness -p 'test_governor*.py'
python3 -B harness/governor_selection.py --out smoke
python3 -B harness/governor_selection.py --out synthetic --full --workers 12
```

To include private recordings, set `FIELD` to their directory, then run

```sh
python3 -B harness/governor_traces.py grid --field "$FIELD" --nominal-grid
python3 -B harness/governor_selection.py --out full --full --workers 12 --trace grid --profiles "$FIELD/minilab"
python3 -B harness/governor_selection.py --out rescored --rescore full/runs
```

The five tables contain per-workload results, summaries against the ten rules, direct policy comparisons, one-pick interventions and parameter effects. Preserve the suite names when rescoring. Session recordings and GPU hardware are unnecessary for rescoring.


## Verification

Arch WSL passed 63 Rust tests in release mode and 22 Python tests. The smoke run exercised 264 simulations. The rebuilt lab reproduced all 1,008 previous prediction rows after sorting, including OFF, and 416 rows sampled across all three new panels. The tables can be regenerated using Python and the per-run outcomes. These checks cover deterministic simulation and scoring. Hardware testing remains open.
