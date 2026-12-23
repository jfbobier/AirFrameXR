# Recovering from missed presentations with ×2 generation

[Governor findings and decisions](GOVERNOR_FINDINGS.md)

CPU lab on branch 2.1, base `3d8aaffb02bcf8b67463467ff06d4737774d7f74`. Builds on `GOVERNOR_PREDICT.md`. The generation-off design is frozen. The opt-in panel accepts only ×2 workloads. No production changes, headset runs, NVENC runs or bit-rate changes were made.

## Recommendation for the next prototype

Keep Forecast and Reserve available. Give the client authority to resolve a short backlog locally. After a confirmed missed display opportunity that left the queue intact, start an eight-period interval. Each new qualifying miss resets it. Within that interval the Select variant does the following.

1. If admission would otherwise refuse a picture, look for an overdue interpolation already in the queue with its own real right endpoint immediately behind it or arriving now. The interpolation must have targeted the most recent poll or earlier. Recycle its slot and preserve order. Otherwise keep the existing admission policy.
2. If an overdue interpolation is first at selection, prefer its own ready, due real endpoint. When the next picture is absent, wait only through the existing poll deadline. Fall back to the head at close. Normal duplicate avoidance, progress safeguards and host-directed recovery still apply. The additional swap rule never discards a real picture. Ordinary overflow and resends can still lose real outputs.
3. When the selected output has a known target and is displayed on a different tick, return the actual tick and mark the selection local. Retire its exact outstanding identifier at the host. Bypass that receipt's timing update. Keep pulse feedback and unshifted receipts active. Resume ordinary behavior at expiry.

The main experiment activates on every injected miss. The follow-up tests gating on a retained queue and delaying local action. If the compositor has already consumed the decoded surface, there may be no backlog. Test the original parent policy in that case. Unknown failures and empty polls need explicit classification before production use.

### Why mark the receipt

The normal host update can shift subsequent targets later after a picture was ready by its deadline but selected late. Earlier selections can move the mapping the other way. After a missed presentation, both can reflect temporary local decisions. This lab excludes a marked receipt from the entire output timing update, including slack learning and the report watermark. The experiment cannot attribute the improvement solely to persistent target correction. The separate pulse still reports occupancy, refusals, forced picks and timing. Receipts can expire or arrive out of order.

### Headset contract to test

Use stream epoch and output sequence independently of tracking pose, and associate the interpolation with its real right endpoint. Carry the original intended display tick and local clock epoch. Record decoder completion, queue contents before and after admission, poll open and close, chosen ID, displacement reason, submission outcome and actual display tick where available. Record whether the surface was consumed, retained or unknown, the time this became known and the actual repeated output. Send one pulse per display opportunity including empty opportunities, and one terminal status per issued output. Echo the original target and any reassignment. Reset recovery on epoch changes and invalidate stale IDs. A tracking-stamp-only callback can hide distinct pictures. Where an actual display event is unavailable, label the proxy and uncertainty. Validate separately on Vision Pro and Quest.

## Implementation map

Paths below are relative to `tools/governor` unless specified otherwise.

* `src/bin/modes.rs` lines 349, 432, 474 and 529 configure the trial, filter modes, enumerate the alternatives and select the unchanged host. `src/governor/predict.rs` around line 280 defines the host policies. Forecast uses the tighter 0.22-period cap with Elastic timing and Reserve uses 0.28 with Guard timing.
* `src/sim/display.rs` lines 277, 368, 457, 511, 535 and 568 handle bounded admission, receipts, decoder completion, poll close, selection and terminal status. `src/sim/display/managed.rs` lines 91, 100 and 136 handle availability, ordinary progress and tick completion.
* `src/sim/display/resume.rs` lines 119–151 model the failure class and local response. Lines 153–211 implement selection and replacement. From line 215 the offline evaluator uses the injection schedule to score windows. No picker reads future arrivals, future misses or baseline outcomes.
* `src/governor.rs` from line 645 and `src/governor/budget.rs` from lines 54 and 208 describe the existing report and pulse paths. `harness/governor_recover.py` in the repo validates matched measurements and runs the matrix. `harness/governor_score.py` accepts the complete panel for ×2 only. Scoring bands are unchanged.

## Controls and alternatives

| Suffix | Extra action after a miss |
|---|---|
| floor, reserve, forecast | Static ten-rule simulator and the two previous host policies with their ordinary pickers |
| keep | Use ordered selection for the next two polls. Overflow can still refuse new pictures. |
| bypass | At the next two polls bypass a late interpolation for its ready, due real endpoint. No extra wait. |
| remap | For two polls assign the head to the present opportunity if due by the next period. Mark those two periods' selections local. |
| shield | Unchanged picker. Mark every selection local for eight periods. |
| drain | Wait until the poll deadline for any due successor of an overdue head. Can discard real pictures. |
| repair | Drain with recycling on overflow and eight periods of local receipts. |
| local | Eight periods of paired selection and recycling alone. Normal host feedback. |
| swap | Local selection and recycling with all selections marked local for eight periods. |
| short | Same as Swap for two periods. |
| select | Same picker as Swap. Only shifted selections with known targets marked local. |

The full panel has sixteen arms. The three original strategies and the isolation tests use Reserve. Swap, Short and Select also run with Forecast. The floor keeps the legacy two-slot picker even in the four-slot sensitivity.

## Paired design

The main development panel used random IDs 87001–87060 with seeds 501–504 and the previous periodic miss model. The new test uses the 45 ×2 cases from IDs 103001–103140 with seeds 701–706, two slots, 4 ms polling, 26 ms base feedback delay and +150 ppm period skew. Synthetic encoder noise is keyed to source render and kind. Link disturbances follow wall time. Every 180 ticks the scattered schedule selects a random start and injects a single or double miss with 25% probability of a double. The decision is shared across policies. This is a stress distribution. It is not an estimate of device failure frequency.

* `holdout` skips a poll and preserves the queue. `consumed` runs the picker and loses its selected surface if any. Both hold the previously visible picture. `clean` uses identical measurement windows with no injected misses.
* `disrupted` adds delayed and lost feedback, a 1.5 s outage and a temporary seven-tick target error. `feedback` includes the same non-compositor faults with no missed submissions.
* `wide` uses four governed slots. `isolated` and `nomiss` pair one missed opportunity per run with no miss. These three use the first 70 IDs and four seeds. The isolated comparison removes history from earlier injections.
* The exploratory second test uses IDs 113001–113090 and seeds 801–804. Per block a separate fair coin chooses retained or consumed failure. `mix_every` reacts to either. `mix_retained` reacts only to retained failures. `mix_delayed` also suppresses the first period of local action while retaining the original expiry. It tests a delayed local reaction with unchanged pulse timing. In particular it does not simulate a late correction of an already sent successful submission.
* `built`, `stress`, `legacy`, `matched` and `link` cover fixed scenarios, stress, the development sample, five windows forced to ×2 with synthetic per-kind service, and recorded links crossed with synthetic games. The only actual ×2 timing window in the field replay set is field03-x2. Its six trace variants use 16 replay offsets each with the nominal 100 Hz grid. The recorded service order and halved transit spread are approximations. Compare 0, 4 and 8 ms polling and full transit spread. No injection was labeled by the recorded headset.

## Measurements

Each policy is scored for the same complete opportunities after 5 s warm-up. Fresh FPS counts distinct real and generated pictures. A hold keeps aging the last displayed content. Generated pictures use interpolated source release times. The full-session mean includes the misses. Frame age is an input-release-to-modeled-display proxy in ms. Physical motion-to-photon latency, interpolation artifacts, decoder surface lifetimes, asynchronous reprojection and platform-specific scanout are unverified.

For every scheduled last miss with 32 clear periods following it, measure the next eight individually. A double miss contributes once. The placebo uses exactly the same indices. The columns f1–f8 and r1–r8 are fresh and fresh-real fractions. a1–a8 are average visible ages. fresh8 and real8 count pictures. age8 averages periods 1–8. age32 averages periods 9–32. extra_holds counts consecutive initial holds. tail8 counts repeats beyond the first in each run, including carry from the miss. recovery_tick is the first completion of three consecutive fresh pictures, coded as nine when absent by period eight. unsettled gives that censored fraction. This separates fresh delivery from recovery of content age.

Means average events within a run, then seeds within a case, then workloads equally. Counter columns include warm-up. dropped_real includes re-sends and chosen_lost includes selected surfaces lost on submission. displaced counts recycled queue slots. overdue_ready counts late selections decoded by their original deadline, including events outside recovery. It does not count actual host clock corrections. total_windows and double_windows count matched observations per arm. Trials sharing seeds, periods or source traces are correlated. Do not sum windows across arms to claim additional independent events.

The primary score compares to the ten rules. A win requires more than 0.5 ms younger mean content with no guard failure. Protect fresh and real rates within 0.3 FPS each, repeat tails within 0.1 percentage point, uneven seconds within one point, hitches and judder within 0.2/min each and p95 age within one display period. A freeze reaching one second rejects a candidate. Strict gains allow no measured decline in either mean FPS. Supported gains recheck the bands two paired standard errors in the unfavorable direction. This is a sensitivity check. The same point screen is also shown against each arm's own parent. Negative age differences and positive FPS differences favor the arm. Effects are injected minus placebo. Avoid pooling suites.

## Reproduce from the repository root

Use fresh destination directories. The final command requires private recordings.

For commands using private data, set `FIELD` to the directory of recordings.

```sh
cargo test --offline --release --manifest-path tools/governor/Cargo.toml
python3 -B -m unittest discover -s harness -p 'test_governor*.py'
python3 -B harness/governor_recover.py /tmp/afx-recover-public --full --workers 8
python3 -B harness/governor_recover.py /tmp/afx-recover-all --full --workers 8 \
  --field "$FIELD" --profiles "$FIELD/minilab"
```
