# Closing the loop at the headset

[Governor findings and decisions](GOVERNOR_FINDINGS.md)

Offline iteration on branch 2.1 at `3d8aaffb02bcf8b67463467ff06d4737774d7f74`, following `GOVERNOR_MODES.md`. All added decisions run only in the CPU lab. The original minilab and runtime configuration are unchanged.

## Decision

Keep the ten rules available. Test the bounded local picker as part of any target-aware client. Keep the upstream timing policy experimental. At 100 Hz on five matched workloads the coordinated controller saves about 10 ms at ×3, mostly on the host. In the single recorded ×2 workload the same policy removes 2.05 ms of host waiting and adds 3.14 ms of client waiting. Its total age rises 1.12 ms. Removing a queue on one side can move the wait to another stage.

## The control path

The host uses the previous release, slack and encoder pacing logic as actuators. The simulator attaches a command and intended tick to each outgoing video output. Each display opportunity ends in a selection or an explicit empty result. A skipped compositor submission holds the previous image and leaves queued video available. The host gets delayed outcomes including empty periods, a missed-submit flag, ready capacity and free slots, refused arrivals, early picks and stage estimates. Each output separately has an epoch and a sequence for its decision receipt. A tick pulse and an output receipt have different purposes.

* `tools/governor/src/sim/display.rs` from lines 369 and 424 handles send, admission and the poll window. The legacy picker always has two slots. Target pickers default to four. In-order admission protects the next ticket by refusing excess arrivals.
* `src/sim/display/managed.rs` from lines 95 and 121 under the crate implements picking, ordered feedback and tick accounting. Ordered mode takes the next frame early if the queue is full, its target lies more ticks ahead than the capacity or two opportunities have passed without a fresh picture. It can bypass a redundant output when the next is due. Recovery mode can also bypass one overdue synthetic output for a due real endpoint. Decisions see only what is already decoded. Empty periods without available content can still be arbitrarily long.
* `src/governor/budget.rs` from lines 54, 99 and 131 estimates pressure, sets margin caps and decides when to omit one interpolation. For the latest fresh picture, add source lag, render, host, encoder, transit and receiver queue time. Subtract slowly filtered render plus encode plus transit cost and the nominal (m − 1) T interpolation allowance. Smooth the residual in units of the display period T. This estimates variable delay. It does not measure a hard deadline. In particular the allowance can overestimate intrinsic lag after a shortened pair. Display tail and held age are scored separately. Misses add a capped reserve, excluding skipped submissions. Full or refusing queues and early picks reduce that reserve. The controller allocates margin using measured receiver wait, free-space pressure and local host backlog. In direct mode the headset slack loop controls release. In paced mode both release and the headset cap can change.
* From line 150 the same module sends Ordered or Recover. It returns to a one-period headset cap and the previous host recovery rule after 250 ms of pulse silence, keeping local progress possible. Stale tick pulses cannot overwrite newer data. After an early pick, line 207 adjusts the host's target mapping by up to two ticks, once per group of in-flight outputs. Unanswered tickets expire after 1 second and the outstanding map is bounded at 512. Late receipts for retired tickets are ignored. The margins are soft and can be exceeded. This controller has no reservation of capacity for frames still in flight.

### Alternatives

The loop panel always has eight arms per case. `floor` is the static port. `cap` uses the earlier paced governor with a one-period cap and re-stamping. `direct` with generation off or `trim` with it on is the earlier lead candidate. `client` adds local ordered progress and stale report filtering to direct or trim. `host` uses the adaptive timing policy with tick feedback and plain in-order selection. `elastic` joins that host with managed presentation and recovery. `joint` is tighter when generating and allows more buffering when off. The last arm is `buffer` when off or `guard` with a wider margin when on. These component comparisons include their feedback interactions.

The first aggressive trial discarded too many interpolations. On the recorded ×2 workload it lowered age at a cost of roughly three fresh pictures per second versus trim. Elastic and Guard retain more interpolation slots and limit repeated target adjustments. Their settings were fixed before the new randomized cases. Neither the recorded nor the matched workloads are independent validation.

## Measurement

The measured quantity is age at every complete modeled display opportunity after 5 seconds, since the source render was released. An interpolation uses the interpolated input time. A repeat continues aging the previous source. A re-send is fresh only on first appearance. `src/outcomes.rs` line 24 measures content independently of tracking timestamps. `src/bin/modes.rs` line 397 runs the policies, verifies stage totals, checks for reversals and rejects unmatched receipts.

The eight terms in the tables are time from interpolated input to the later render release, release to publish, publish to actual encoder start, encoder service, send through decode, ready queue to pick, pick to predicted display and extra time holding that picture. Units are ms per scored tick. The host term includes later outputs owed on the same render. The display opportunity is scheduled from poll open, so waiting within a poll reduces the remaining display tail. The stage sum must equal mean age within 0.000001 ms per run. P95 is averaged over run percentiles. The worst freeze is the maximum repeat duration. Diagnostic event counters include warm-up and are averages per run. Reordered counts refer to superseded tick pulses and expired counts to unanswered output receipts. The two judder columns split sustained alternations in fresh onset spacing and tracking stamp age at selection. They must sum to the original combined metric. Neither stamp age nor predicted display time certifies actual motion-to-photon latency.

`harness/governor_score.py` line 71 keeps the previous screen. Compare each case to the floor over matching seeds. Require no loss beyond 0.3 fresh FPS or 0.3 real FPS, 0.1 percentage points of repeat tails, 0.2 hitches/min, 0.2 judder runs/min, 1 point of uneven seconds or one period of p95 age. A tail counts repeated periods after the first in a run. A hitch requires three consecutive repeats. Reject any seed with a freeze of at least a second. With generation off seek a gain beyond the throughput or cadence band, allowing up to 0.5 T extra mean age. Also score 0 and 1 T. With generation on require an age reduction exceeding 0.5 ms for a gain. A rise exceeding 0.5 ms fails. Encoder quality is constant. These are provisional decision bands.

A strict gain also has zero observed decline in either mean FPS. Supported counts apply two paired standard errors in the adverse direction to each metric. This sensitivity test gives no statistical guarantee. A tradeoff is any failed guard. Secondary and flat cases are reported separately. Average seeds within a case and cases equally within a suite and mode. Overlapping traces and repeated sources make a single pooled win rate misleading.

## Experimental coverage

* Built-in and stress runs use 12 seeds. The randomized holdout uses 120 new cases starting at 51001, seeds 101 through 108, 26 ms return delay and +150 ppm period skew. Display rates vary. The other suites default to 20 ms return delay.
* Trace replays four off windows and one ×2 window at 100 Hz with historical service times and tracking when available. Matched uses those five game workloads at all three multipliers with modeled per-kind encoder service. Probe uses nine owner loopback captures with synthetic links. Link crosses 33 archived profiles with eight workloads. Default replay scales transit deviations around the median by 0.5. These windows cannot identify a causal gain on hardware. Recorded encode times can include waiting. Modeled link samples are indexed by time, recorded work by release, and the ordering and cost of real GPU work can change under a new policy.
* Control, raw, zero and eight share seeds 41 through 52. They compare the default four-slot, 4 ms poll configuration with full transit spread, 0 ms poll or 8 ms poll. Slots2 is the two-slot reference for feedback, offset, compositor and fault. Feedback adds 4% loss, jitter up to 2.5 T, a 1.5 s reverse outage at 12 s and up to 2 ms of clock error on estimated transit. Offset injects a +7 tick target error for 800 ms at 18 s. Compositor skips periodic single and double opportunities. Fault combines them. These are synthetic disruptions. A skipped submission is a hold proxy. Decoder failures and the Swift resubmission path are outside this model.
* Regression_clean and regression use the problematic field_023 profile with two slots, clean and combined faults respectively. To reproduce the earlier four-slot failure use the separate all panel below. The main loop panel excludes the unsafe eviction picker.

## Reproduction

Use a new output directory for each invocation. Rust and Python use no third-party dependencies. The full local command reads private files and writes timing extracts into the chosen directory. Omit unavailable inputs. The standalone package includes no recordings.

For commands using private data, set `FIELD` to the directory of recordings and `OWNER_RESULTS` to the archived harness results directory.

```sh
cargo test --release --offline --manifest-path tools/governor/Cargo.toml
python3 -B -m unittest discover -s harness -p 'test_governor*.py'
python3 -B harness/governor_loop.py /tmp/afx-loop-public --full
python3 -B harness/governor_loop.py /tmp/afx-loop-local --full --workers 8 \
  --field "$FIELD" --owner "$OWNER_RESULTS" \
  --profiles "$FIELD/minilab"
python3 -B harness/governor_loop.py /tmp/afx-loop-score \
  --rescore /tmp/afx-loop-local/runs --observed /tmp/afx-loop-local/field
for policy in evict protect
do
  /tmp/afx-loop-local/target/release/modes --panel all --suite profiles \
    --dir /tmp/afx-loop-local/fixture --seeds 6 --target-overflow "$policy" \
    > "/tmp/afx-loop-local/$policy.csv"
done
```

Use `tables/focus.csv` for the working budget and `comparison.csv` for all budgets. The same off runs appear at each budget. `cases.csv` gives reasons, deltas and diagnostic breakdowns. Positive changes in throughput help. Positive changes in age and disruption rates hurt. With field inputs, `calibration.csv` compares the floor's approximate timestamp-filtered report stream and raw picks with archive rows. In the eviction test count only `due` and `both` from the separate CSVs and multiply longest by period to obtain milliseconds.

## Runtime boundary

For Vision Pro carry epoch, output sequence, source identity, content kind, native pose stamp and intended target through the decoder and the queued surface. The earlier source check in `GOVERNOR_MODES.md` found that repeated pose timestamps could suppress consecutive completion reports. Keep compatibility reports separate. Log every opportunity, the selected output or hold reason, queue depth, submit result and best available presentation evidence, including resubmission. Keep the actual render pose timestamp distinct from any pacing stamp. For Quest derive the display tick independently of tracking. Start with observe-only reports, measure clock uncertainty and compare on matched capacity before enabling controls. Negotiate the feature and retain the legacy path on missing support. The tests here validate neither a wire protocol nor native headset behavior.
