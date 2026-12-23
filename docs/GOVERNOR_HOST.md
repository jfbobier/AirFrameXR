# How old can ×2 headset feedback be?

CPU minilab extension on AirFrameXR 2.1 base `3d8aaffb02bcf8b67463467ff06d4737774d7f74`. References below use the lab at `b158f2e8605d69e3b890ef51836980126bd15a48`, relative to `tools/governor/src` unless stated. Tested on the laptop under Arch WSL, offline Rust release builds and Python. This study leaves OFF, the original ten rules, the VR runtime and the two clients unchanged. No NVIDIA, headset, real Wi-Fi or motion-to-photon test.

## Causal boundaries

- **Frame receipts** carry a specific output identity and the actual disposition. The host can correct its phase and target mapping only after arrival. See `sim/display.rs` lines 388–407 and 591–625, `governor/budget.rs` lines 217–243 and `governor.rs` lines 649–689. The floor's phase loop uses receipts too (`floor.rs` lines 349–355).
- **Poll summaries** or pulses describe queue state and stage costs even after holds. The newest accepted tick wins. The pulse clock is the headset poll deadline in the host time domain. A pick at poll open can precede that deadline by 4 ms. Age at the next encoding decision includes sampling phase. It can differ from nominal reverse transit. See `sim/display/managed.rs` lines 79–94, 132–146 and 148–244. The pulse and receipt are logical inputs. Independent delay settings are a sensitivity test. No extra physical channel is assumed.
- **Tracking** has its own arrivals (`sim/display.rs` lines 496–527). Varying the two report streams leaves tracking and video service models unchanged. The simulation does not account for airtime contention caused by emitting more reports.
- The previous Forecast and Reserve policies stop applying tighter margins and the extended render wait when the latest deadline is over 100 ms old (`governor/predict.rs` lines 310–371). The shared budget uses a separate 250 ms gap since *arrival* (`governor/budget.rs` lines 54–96 and 187–215). A stream delayed continuously by 500 ms can keep this second loop alive. These cutoffs are implementation choices.
- The prediction of a conflict for a specific pair remains diagnostic in these arms. The forecast changes the render wait. The budget drives trimming and headroom. See `governor/predict.rs` lines 251–279 and `governor.rs` lines 392–419. Counts of predictions alone cannot establish how many decisions improved.

## Controls and candidates

Every panel includes the original floor. All other arms use the existing Select picker after a detected missed submission. The host never has to acknowledge a local recovery. A display period is T. The render wait below applies only when the next source render has not arrived. It is separate from the tracking stamp wait.

| Arm | Behavior |
|---|---|
| forecast | Elastic with 0.22 T upstream and 0.90 T downstream caps while fresh. Predict the render cutoff using local service estimates and the pulse clock. |
| reserve | Guard with 0.28 T and 1.05 T caps while fresh. More conservative pair trimming. |
| clamp | Forecast with the caps retained while the budget remains active. Stale data still affects the budget. The predictive wait expires at 100 ms. |
| shortwait | Ignores pulses. Retains per-output receipts and the ordinary 3 ms render cutoff. Fixed caps of 0.22 T and 0.88 T, trim at 1.40 T of host backlog, ordered pick intent. |
| fixed | Same as shortwait with the render cutoff at max(3 ms, 0.60 T). |
| bounded | Forecast with fixed pacing before the first fresh pulse and after deadline age exceeds 100 ms. |
| guarded | Reserve with the identical fixed fallback. |

Bounded and Guarded reject expired pulses before updating the two estimators. Once a fresh pulse returns they resume the adaptive loop without clearing all historical samples. There is no hysteresis. This is a testable fallback design. Fixed policies ignore pulses in the scheduler while the measurement layer continues to record them. They still use timing receipts. See `governor/predict.rs` lines 101–107 and 284–371, `governor.rs` lines 395–405 and 442–449, and `governor/budget.rs` lines 164–215.

**The _close suffix** allows the headset to present the unseen first picture marked for tick j+1 on tick j only at the end of the existing poll window. The queue order, capacity, render stamp and original target stay intact. Report the actual selection. The normal correction retires an early target once, subject to the existing local recovery exception. Existing progress rules for full queues, large offsets or two consecutive holds remain in effect. See `sim/display.rs` lines 315–331 and 536–589, `sim/display/managed.rs` lines 105–129 and `sim/display/resume.rs` lines 153–191. This can shift a later repeat or advance an interpolated image relative to its intended time. A real client must check presentation slack, prediction error and late reprojection. The model has no image-space error metric.

## Experiment and scoring

The complete command matrix is in `harness/governor_host.py` lines 118–167. Two slots, 4 ms maximum poll, +150 ppm display skew and 5 s warm-up. Synthetic encoder service is keyed by source. Seeds are paired within workloads. The first panel revisits 45 development workloads. Three disjoint synthetic ranges are then used in sequence.

1. **Return timing** uses 55 cases × 6 seeds from 125001–125160 after filtering for ×2. The p series changes pulses alone with receipts at 2 ms. The both series changes both. r125 delays only receipts. Zero is an idealized limit. The 98–125 ms samples bracket an internal cutoff. The 500 ms samples probe stale but continuous delivery.
2. **Selection** uses 66 cases × 6 seeds from 137001–137160, comparing each host to itself with the poll-close change. The development sweep tested always keeping interpolation, several margins and waits, phase locking and queue replacement. Development sweeps were used for screening only. Their exploratory rows are excluded from the published matrix.
3. **Combined policy** uses 58 cases × 4 seeds from 159001–159120 after selecting the local change. All candidates use the close rule here. This separate sample tests the combined design at 2 and 26 ms, 98 ms pulses with 2 ms receipts, 125 ms on both and combined faults.

The wifi cases simulate retained missed opportunities with 6 ms detection time and reverse delay of 1 + 4 U³ ms, with U uniform by wall-time slot. The loss case introduces timing error, 4% loss, extra delay up to 2.5 T and a 1.5 s blackout. The faults cases combine them and add a temporary seven-tick offset. These are stress assumptions. The two legs can see the same disturbance. The historical profile cases use recorded transit with deviations scaled by 0.5 and synthetic sources. Only field03-x2 supplies an archived ×2 timing window with measured work and tracking. Multiple replay seeds still represent a single recording. See `docs/GOVERNOR_RECOVERY.md` and `docs/GOVERNOR_TRANSPORT.md`.

Age is the mean time from the content's source release to each visible period, including holds. Fresh FPS counts distinct real and generated pictures. Real FPS counts the real subset. The score first averages paired seeds, then gives each workload equal weight. A gain beats the floor by more than 0.5 ms of age with no guard failure. Strict gains also preserve both mean frame rates without tolerance. Supported gains pass a sensitivity check two paired standard errors against the candidate. This is separate from strict gains. Neither is a simultaneous confidence guarantee. Allowed regressions are 0.3 FPS each, 0.1 percentage point of repeat tails, one point of uneven seconds, 0.2 hitches or judder events per minute, 0.5 ms of mean age and one period of p95 age. A one-second freeze fails. See `harness/governor_score.py` lines 10–17 and 66–100.

`cases.csv` and `focus.csv` compare each arm to the floor at the same delay. `comparisons.csv` also compares to other named controls or the same arm at 2 ms. Signed deltas are candidate minus reference. States per minute partition repeated periods and separately the third period of each repeat run. In order of priority they are a missed submission, duplicate content picked, a queue still ready, unseen content in transit after encode, and none of these. These describe the instant of the repeat. They cannot uniquely identify the upstream cause. `drop_r` and `drop_g` count admission losses newer than the last shown content, including possible later recovery. Resends, skips and original flow counters include warm-up. Diagnostic timing and repeat counts start at 5 seconds. For the floor, sampled_outputs is zero and pulse age fields are placeholders. See `sim/display/timing.rs` lines 18–72, `sim.rs` lines 631–644 and `harness/governor_host.py` lines 23–115.

## Reproduction

Run these commands from the repository root with Python 3.10+ and Rust.

```sh
cargo test --offline --release --manifest-path tools/governor/Cargo.toml
python3 -B -m unittest discover -s harness -p 'test_governor*.py'
python3 -B harness/governor_host.py --out smoke
python3 -B harness/governor_host.py --out complete --full --workers 12
```

Use a fresh output directory on each run. The full synthetic matrix uses only the checkout. To reproduce the 33 main conditions including replay, set `FIELD` to the private recordings directory, with profiles in its `minilab` subdirectory. The combined-policy study added two checks for 1 ms and the archived ×2 window. These commands reproduce all 35 conditions including those checks.

```sh
python3 -B harness/governor_traces.py grid --field "$FIELD" --nominal-grid
python3 -B harness/governor_host.py --out with-replay --full --workers 12 --profiles "$FIELD/minilab" --trace grid
BIN=with-replay/target/release/modes
RAW=with-replay/runs
"$BIN" --panel guarded --slots 2 --skew 150 --misses scattered --suite random --offset 159001 --count 120 --first 1101 --seeds 4 --service-order source --delay 1 > "$RAW/guard1.csv"
"$BIN" --panel guarded --slots 2 --skew 150 --misses scattered --suite trace --first 41 --seeds 20 --delay 2 --dir grid > "$RAW/guard-replay.csv"
python3 -B harness/governor_host.py --rescore "$RAW" --out rescored
```

Read `rescored/tables/focus.csv` for the summaries, `cases.csv` for each workload and `comparisons.csv` for paired contrasts. See [Governor findings](GOVERNOR_FINDINGS.md) for the results and limitations.
