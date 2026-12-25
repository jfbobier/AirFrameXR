# Why AirFrameXR 2.1 uses local frame policies

**Decision.** The user's frame generation setting selects the policy. Keep first-in, first-out (FIFO) headset selection as the default, the display clock and downstream phase correction. With generation off, keep today's host timing. With generation on, 2.1.0 adds five local rules taken from the faster host, each with an off switch ([audit](#what-the-audit-changed-2026-12-24)). Let the shim, host and headset make time-critical decisions locally. Use end-to-end telemetry offline to judge the result.

The [original governor proposal](PLAN_2_1_FRAME_GOVERNOR.md) asked whether one controller could consistently beat the ten existing rules. The experiments found faster alternatives, but even the best averages hid new hitches in smooth runs. That changed the design. The [2.1.0 architecture](ARCHITECTURE.md) records the implementation decision. The earlier governor documents describe experiments, including candidates that were subsequently rejected.

## What counts as an improvement

Count **distinct pictures reaching the viewer**. Fresh FPS includes new renders and new interpolations. Real FPS is the rendered subset. A re-send can be the first copy the headset sees. A new tracking timestamp alone proves neither new content nor a new presentation. Hold encoder quality constant.

| User setting | Goal | Cost we watch |
|---|---|---|
| OFF | Increase fresh FPS and reduce clusters of repeats. All new game pictures are real. | Accept some additional age only for a demonstrated cadence benefit. Preserve the frozen OFF behavior in 2.1.0. |
| ON | Preserve fresh FPS, prefer real pictures at equal throughput and reduce visible age. | Check for new hitches, uneven spacing and losses of real pictures, separately at ×2 and ×3. |

At a fixed refresh rate, fresh FPS and repeat share describe the same throughput. The **sequence** of repeats adds information. Three isolated holds and three consecutive holds cost the same number of pictures. Only the consecutive holds count as a hitch in the lab. A longer streak still counts once, so inspect its length too.

[The lab scorer](../tools/governor/src/outcomes.rs) measures age from game release to each modeled display tick, including holds. Interpolations use interpolated source times. This is a proxy for visible content age. Physical motion-to-photon latency requires device measurements. Earlier [workload comparisons](GOVERNOR_MODES.md) used tolerances, including 0.3 FPS for each rate and 0.2 hitches/min. A strict latency win also required no decline in either rate and more than 0.5 ms saved. The final study below instead reports paired changes and counts runs that gained or lost their first hitch.

## Evidence behind the ten rules

The [original inventory](PLAN_2_1_FRAME_GOVERNOR.md#1-today-ten-rules-nobody-owns-the-phase) gives the constants. The observations below come from earlier builds. They explain the failure each rule protects against. They do not establish that each constant is optimal on every device.

| Rule and owner | Evidence that shaped the policy |
|---|---|
| 1. Shim running start | **GPU rig.** Letting VDXR wake the game ahead of the shim defeated release timing. With that early wake disabled, median frame start to GPU completion fell from 55.1 to 41.8 ms in the capped GPU-bound case, at 46.2 vs 46.5 game FPS. Keep a single release decision in the shim. [Frame-start A/B][release] |
| 2. Shim GPU throttle | **GPU rig and code.** Limiting outstanding work bounds the queue when the GPU falls behind. Even with the release fix the measured 21 ms workload could have about 42 ms of work in flight. This supports checking actual completion. The experiment above did not isolate the throttle threshold. [Queue depth][release] |
| 3. Game cap and generation multiplier | **Quest 3.** Auto inherited a Vision Pro choice of one-third rate in Valor Mortis and never tried a sustainable half rate. In Dead Space it chose OFF and the headset repeated 10% of periods. Keep the user's divisor and output pattern together. [Auto sessions][auto] |
| 4. Intake gate | **GPU-bound lab scene.** When a frame stayed queued across boundaries, skipping one upstream release cut pose-to-display time from 43 to 32 ms at similar FPS and repeats. Spiky workloads could lose about 1 FPS. Require three consecutive boundaries with a frame left waiting before gating. [Intake A/B][gate] |
| 5. Keep-up window | **Host investigation.** A game arriving in bursts triggered 258 release skips in 82 seconds without reducing its queue hold. After an empty boundary, suspend gate and drain for 30 boundaries. [Counterexample][keepup] |
| 6. Drain fallback | **Host investigation.** Always taking the newest picture lost 15–30% of frames in heavy games. Draining after eight boundaries dropped 77 frames in 206 seconds in one jittery run. Preserve order and drop at most once a second if the queue still stands after 30 boundaries. [Drain history][drain] |
| 7. OFF late pick | **Headset A/B.** Giving an empty boundary up to 3 ms to accept a late arrival cut host wait from 4.7 to 1.4 ms on Vision Pro in Galactic Racer and 5.8 to 2.5 ms on Quest 3 in Gears. One pair per case. At the display rate Quest showed little change in wait. [December tests][late] |
| 8. ON output order and arrival wait | **Vision Pro.** Dropping an owed interpolation on a miss turned a hold into a hold followed by a double movement step. Preserve the pending sequence and bound the wait for the next render. The 4 ms arrival limit is inherited. [Missed outputs][sample] |
| 9. Tracking sample reserve | **Vision Pro.** Consuming the newest sample immediately left 7–14% of boundaries without a fresh sample in the affected runs. Predicted stamps reduced skips but introduced jitter. Keep one real sample in reserve when possible, bound the sample wait and handle tracking loss separately. [Tracking investigation][sample] |
| 10. Display clock and phase lock | **RTX 5090 and Vision Pro at 100 Hz.** A second decoded frame stood in the queue on 40–61% of generated-mode frames. Folding the wait modulo a period hid the extra 10 ms. Correcting the clock stopped drift. Changing the client pick reduced queue time but increased skips. Keep actual downstream wait in the feedback loop. [Timing campaign][phase] |

## Which decisions need the other end?

**Persistent phase error needs headset evidence.** A game and encoder finishing on time cannot distinguish an on-time decode from a decode just past the display opportunity. In the Vision Pro timing campaign, a target-based picker saved about 5 ms at the 8 ms phase setting, but skips rose from 8 to 15 per thousand. At 6 ms they rose to 23 per thousand. The measured queue and the cost of draining it both matter. The host targets an 8 ms 90th percentile of decoder queue wait. The client separately allows at most 8 ms to poll. Changing one does not set the other.

A laptop sensitivity test held the game and seed fixed and added 4 ms of forward transit at 15 seconds on a jittery 100 Hz link. Over 36 paired ×2 seeds, from 25 seconds onward, active phase correction delivered 96.48 fresh FPS against 92.65 with correction frozen after warm-up. Without the step, the gap was 1.50 FPS. Only about 2.33 FPS of the 3.83 FPS difference was specific to the step. This supports retaining the existing queue-wait signal. It gives no reason to block a current pick on a host reply.

**A current display decision needs local state.** The headset knows which pictures are decoded, which one is still in use and whether a submission is pending. [ALVR's logical streams](GOVERNOR_TRANSPORT.md) share Wi-Fi airtime. A separate TCP control connection provides no deadline guarantee. With 6 ms simulated miss detection and variable 1–5 ms delays in each direction, only [51.56% of replies](GOVERNOR_FINDINGS.md) arrived before the next poll. One millisecond each way was a favorable test input. The historical logs can estimate changes in report delay, but cannot establish absolute one-way latency. Never wait for a grant to present.

**GPU utilization stays diagnostic.** The shim already observes completion and the host knows which render arrived and which output it owes. Utilization alone cannot identify a missed headset deadline or distinguish useful work from a queue. No paired test established an incremental benefit from a utilization threshold. Reconsider it if it predicts an actionable miss earlier than those existing signals in held-out transitions.

## What changed our minds in the minilab

### OFF stays frozen

In [the tracking experiment](GOVERNOR_PREDICT.md), Center aimed release toward the middle of a tracking period and allowed a bounded wait for a new sample. It raised mean fresh FPS from 99.09 to 101.85 across [92 held-out workloads](GOVERNOR_FINDINGS.md), with 88 gains and no guard failures. Two simpler variants also earned 88 gains. This made tracking alignment a promising research direction. The product decision was to freeze the existing OFF path. Center remains a simulator candidate. **Re-measured on the policy panels (2026-12-24, below): with the production FIFO headset Center loses fresh FPS; its age gain belongs to the governor, not to the alignment.**

Would a smoothing buffer help? A separate replay took four archived OFF publication timelines, assumed every publication was distinct and picked the oldest available picture at an ideal 100 Hz. Each 58-second window used one second of pre-roll and 20 grid phases. Allowing one extra slot recovered **2.03 fresh FPS** (93.12 to 95.15) on the 95.71 FPS trace at **2.38 ms** more age from publication to pick. On the 48.62 FPS trace it recovered nothing. The 93.16 and 57.81 FPS traces gained 1.84 and 0.04 FPS respectively. A buffer can spread a burst across deadlines. It cannot fill a sustained source deficit. These private trace summaries exclude encode, network, decode, pose and compositor costs.

### ON favors simple timing and local recovery

1. **Adaptive timing looked promising.** [Guarded plus Close](GOVERNOR_FINDINGS.md) adjusted reserves using fresh status, fell back to fixed margins on stale reports and could take a picture one tick early at an otherwise empty poll close. With 2 ms report delays it gained 0.77 fresh FPS and saved 3.25 ms mean age. Only 29 of 58 workloads achieved strict gains, and 13 failed a guard.
2. **Holding the picker constant changed the ranking.** Under combined faults on [56 different workloads][selection], Fixed Reserve plus Close failed 24 cases, Guarded 32 and Fixed 33. At a 2 ms poll budget, Fixed had the fewest failures. On 99 combinations of recorded transit and simulated sources, Fixed Reserve saved 5.70 ms while losing real FPS in 98. Averages alone would have selected a risky change. All three still used frame receipts.
3. **The simulated reference client was wrong for the App Store build.** Early trials used a distance-based picker and a 4 ms poll. The inspected Vision Pro app [normally takes the oldest picture and can retry an unconfirmed pick][pick], [evicts the oldest on overflow][overflow] and [polls for at most 8 ms][poll]. It already preserves the oldest real picture ahead of an interpolation on a normal pop. We withdrew the projected gain from adding that behavior. The final model also restores phase settling and distinguishes a consumed miss from a retained picture. The five panels vary misses, clock skew and feedback delay. Their 2–7 ms base delays are simulation inputs.
4. **The information and the action have different risks.** In a separate screening run with the corrected FIFO, promoting a real picture over a waiting interpolation saved 5.33 ms and gained 0.47 real FPS, yet lost 1.57 fresh FPS and introduced hitches in 99 of 323 previously smooth runs. This exploratory result used 81 workloads and six seeds under combined faults. It motivated a narrower experiment at compulsory eviction only.

The transit step, smoothing replay and 81-workload screen are earlier laptop studies summarized here. Their inputs are outside the reproducible five-panel study below. Counts from different studies must stay separate.

### Final decision at ×2

The [paired study][study] tested what to do when three decoded pictures compete for two slots. In the sequence **real A, generated A–B, real B**, FIFO discards A. The experimental client discards A–B and keeps both real endpoints. It acts only after decode, without an additional wait. The one-bit variant can mistake a re-send for an original endpoint. Picking an older picture can change reported queue wait, which can alter later phase corrections and arrivals. This is one way cadence can change even when the pick deadline stays fixed. The experiment did not isolate the cause of each regression.

[Five CPU panels][results] produced 55,885 simulation rows and 40,325 paired comparisons over 15,560 baseline runs. Each ×2 row below shares the same 4,953 case, seed and panel combinations. Of those, 2,802 had zero FIFO hitches and 2,151 had at least one. Deltas are candidate minus FIFO. Negative age means newer content. **First hitch** counts runs going from zero to one or more hitches. **Cleared** counts the reverse. **More** counts any increase, including first hitches.

| Change from existing timing and FIFO | Fresh FPS | Real FPS | Mean age | First hitch / 2,802 | Cleared / 2,151 | More / 4,953 |
|---|---:|---:|---:|---:|---:|---:|
| Faster host plus typed eviction | +0.0935 | +0.4861 | −2.682 ms | 183 | 832 | 368 |
| One generated bit | −0.0029 | +0.3201 | +0.040 ms | 29 | 10 | 167 |
| Two-bit kind | −0.0001 | +0.3200 | +0.039 ms | 9 | 11 | 45 |
| Two-bit kind, first two decodes within 2 ms | ≈0 | +0.0094 | +0.002 ms | 1 | 2 | 1 |
| Two-bit kind, first two decodes within 1 ms | ≈0 | +0.0069 | +0.001 ms | 0 | 0 | 0 |
| Two-bit kind, interpolation waiting ≥1.1 periods | 0 | +0.0027 | +0.0003 ms | 0 | 0 | 0 |

The faster host changed release timing, render waits and the decision to omit a late interpolation together. It cleared many troubled runs but introduced a first hitch in 183 previously smooth ones. The unrestricted two-bit rule looked safe in the normal and stress panels. The mixed holdout exposed **four** new cases, validation **one** and the reverse clock skew panel **four**. Tightening the guard to 1 ms left less than 0.01 real FPS of gain. These results justify keeping the faster host in the lab and the two-bit preference in separate client builds.

OFF matched on fresh FPS, real FPS, mean and p95 age, hitches and repeats in 8,131 pairs. The same held for 2,476 ×3 pairs, where two interpolations normally separate the real endpoints. Those are controls for this particular eviction rule. They say little about other ×3 policies.

## What the audit changed (2026-12-24)

The audit of this study left four performance questions open: the standing period the 2.0.8 lab found at startup was not addressed, the faster host was judged only as a bundle, Center was never scored with first hitches, and ×3 had no candidate. Each is answered on the five policy panels above, with the same workloads, seeds, faults and FIFO headset ([the runner](../harness/fixes_lab.py), [results](POLICY_2_1_FIXES.csv)). Every arm is a change to today's rules in the minilab's model of them (`floor::Fixes`), paired against today's rules; `jumps` counts content steps (adjacent new pictures more than 1.5 periods apart).

**1. The standing period.** Today's rules leave 30 % of the ×2 rendered frames (66 % at ×3) waiting a period behind an owed output. On the steady games of the archived runs the cause is the shim's 4 ms cold envelope ([2.0.8 plan](PLAN_2_0_8.md)); in the random workloads, also a late frame or a load step. Starting the envelope at one game period removes it from the steady games (16 of 16 seeds) and saves 0.70 ms at ×2 and 1.15 ms at ×3 over the panels, with hitches unchanged (30 first hitches against 27 cleared at ×2). Removing every standing period is not a win: a resync on each standing frame saved 3.2 ms at ×2 but added 1.2 to 1.6 hitches per run, because the standing period is also a cushion for irregular games. The resync that shipped waits for 180 rendered frames that all waited at least a period less the arrival wait plus 1 ms: every one of them would have been on time a period sooner. It then leaves out one generated output (one double step). Shorter windows buy more age with more repeats; the shim moving its next release a boundary instead gave the same age with more first hitches (133 against 42 of 2,802 at a 90-frame window).

**2. The faster host, decomposed.** Its gain comes from three mechanisms the floor can partly copy: no standing period (its release loop and trim), a longer arrival wait (0.6 of a period against 4 ms), and its reserves. The arrival wait at 60 % of the period alone cuts ×2 hitches by 0.44 per run and repeats by 3.5. Together the three floor changes reach about two thirds of the faster host's age gain and two fifths of its hitch gain. Point 5 found most of the missing hitch gain.

**3. Center, scored with first hitches.** With generation off and the production FIFO headset, Center saves 5.7 ms of age but adds 8.1 repeats per run and loses 0.12 fresh FPS (287 first hitches against 304 cleared of 7,771). The governor's off path without Center saves 5.3 ms for 0.84 repeats: the gain is the governor's design, not the alignment. Neither the floor's cost envelope (faster decay, maximum or percentile of a window) nor its phase margin (4, 6, 10 ms against 8) recovers any of it. Nothing ships for OFF.

**4. ×3.** Every candidate was scored at ×3 too. The resync matters more there (a standing period is a third of the game period).

**5. Where the faster host's hitch gain came from.** Sorting every repeat by the headset's state at that tick showed that almost all hitches are pictures the host re-sent (×2: 1.90 of 2.01 per run): no rendered frame in time. The faster host re-sends as often as the first three changes but less often three times in a row, and it shows more rendered frames. (Since 2026-12-25 the host re-sends nothing: a late boundary stays empty and the headset repeats; docs/FRAME_GENERATION.md, "Removed: the re-send".) The cause is the order of the intake. Today's pick with generation keeps the newest waiting frame and drops the older ones (20 rendered frames a minute at ×2); the faster host shows them in order and catches up by leaving out a generated output. Ported as two rules on today's design: the boundary takes the oldest waiting frame, and a frame that waited the multiplier less 0.1 periods since its arrival (×2 1.9, ×3 2.9: behind another frame, not just behind an owed output) starts its pair one slot late. The margin is the trim margin below; the first build of these two rules used 0.4, then 0.3. At 1.53 periods for both multipliers (the faster host's value) ×3 lost: there a frame that only stood a period already waits that long. A missing tracking sample leaving its output out instead of sliding the pattern (the faster host's way) added hitches at both multipliers and was dropped, as on the headset on 2026-10-16. A smaller running-start margin (1 ms against 2) bought 0.55 ms at ×2 for 0.1 hitches per run less gained and added repeats with generation off: left to a headset A/B through the existing `video.running_start_ms`.

| Arm against today's rules | ×2 age | ×2 hitches (of 2.01) | ×2 repeats | ×2 first hitch / cleared | ×3 age | ×3 hitches (of 5.49) | ×3 first hitch / cleared |
|---|---:|---:|---:|---:|---:|---:|---:|
| Warm start | −0.70 ms | +0.01 | +0.08 | 30 / 27 | −1.15 ms | +0.04 | 23 / 9 |
| Arrival wait 60 % alone | −0.35 ms | −0.42 | −3.34 | 188 / 317 | −0.31 ms | −0.24 | 52 / 90 |
| Resync, 180 frames, alone | −1.44 ms | +0.01 | +0.11 | 25 / 22 | −2.29 ms | +0.07 | 34 / 4 |
| In order + trim (margin 0.4) alone | −0.89 ms | −0.28 | −2.86 | 83 / 259 | +1.67 ms | −2.85 | 30 / 222 |
| Warm start + arrival wait 60 % | −0.90 ms | −0.42 | −3.44 | 182 / 313 | −1.46 ms | −0.21 | 71 / 91 |
| Warm start + wait + resync (first build) | −1.70 ms | −0.42 | −3.48 | 180 / 319 | −2.88 ms | −0.16 | 87 / 81 |
| All five, trim margin 0.4 (second build) | −1.76 ms | −0.75 | −5.50 | 126 / 446 | −1.43 ms | −3.23 | 58 / 272 |
| All five, trim margin 0.3 (balanced) | −1.40 ms | −0.88 | −7.85 | 110 / 531 | −1.04 ms | −3.50 | 59 / 284 |
| **All five, trim margin 0.1 (2.1.0, smoother)** | **−0.68 ms** | **−1.15** | **−12.55** | **74 / 698** | **−0.31 ms** | **−3.88** | **49 / 323** |
| Faster host (governor) | −2.71 ms | −0.99 | −6.60 | 189 / 821 | n/a | | |

Smooth runs: 2,802 at ×2, 1,049 at ×3. With the 0.1 margin the five changes also add real pictures (+0.30 fps at ×2, +0.17 at ×3, against +0.17 for the faster host at ×2) and fresh pictures (+0.18, +0.18). Against the first build they give up 1.0 ms of the ×2 age gain for nearly three times its hitch gain (hitches 2.01 → 0.86 per run); at ×3 they give up 2.6 ms for twenty-four times its hitch gain (hitches 5.49 → 1.61). Holdout (2,096 ×2 and 928 ×3 unseen workload and seed pairs, three panels): ×2 −0.82 ms, hitches −1.09 of 2.10, 37 first hitches against 247 cleared; ×3 −0.84 ms, hitches −3.99 of 5.70, 11 against 111. By this study's strict rule (any first hitch in a smooth run counts against a change), the 2.1.0 combination would have been held back like the faster host. It was taken because it removes far more hitches than it adds and makes pictures younger on average. With the 0.1 margin that is an average, not most runs: at ×2 about as many runs get older as younger by more than 0.5 ms (1,897 against 1,953), at ×3 more get older (1,190 against 1,043). The 0.3 margin made most runs younger (2,677 against 1,068 at ×2). Each change has an off switch for the device A/B: `OVRSHIM_WARM_START=0`, `AIRFRAMEXR_FG_ARRIVAL_WAIT_MS=4`, `AIRFRAMEXR_FG_RESYNC_FRAMES=0`, `AIRFRAMEXR_FG_IN_ORDER=0`; the trim margin has its own test switch (below).

### What is left, and what to watch on the device

- **The gap to the faster host.** With the 0.1 margin the five changes remove more hitches than the faster host at ×2 (−1.15 against −0.99), with fewer first hitches (74 against 189) and fewer cleared runs (698 against 821), for a quarter of its age gain (−0.68 against −2.71 ms). The margin holds 1.1 ms of the difference (0.4 against 0.1, below); the faster host's release loop holds the rest, about 0.9 ms. That loop is the governor. It is not ported: that is the risk surface the local rules avoid.
- **The trim margin trades age for hitches.** Measured with the other four changes on. Runs older / younger count runs whose mean age moved more than 0.5 ms either way:

  | Margin (periods) | ×2 age | ×2 hitches | ×2 first hitch / cleared | ×2 runs older / younger | ×3 age | ×3 hitches | ×3 first hitch / cleared | ×3 runs older / younger |
  |---|---:|---:|---:|---:|---:|---:|---:|---:|
  | **0.1 (2.1.0, smoother)** | **−0.68 ms** | **−1.15** | **74 / 698** | **1,897 / 1,953** | **−0.31 ms** | **−3.88** | **49 / 323** | **1,190 / 1,043** |
  | 0.2 | −1.03 ms | −1.01 | 96 / 617 | 1,435 / 2,283 | −0.66 ms | −3.70 | 53 / 303 | 1,106 / 1,110 |
  | 0.3 (balanced) | −1.40 ms | −0.88 | 110 / 531 | 1,068 / 2,677 | −1.04 ms | −3.50 | 59 / 284 | 992 / 1,191 |
  | 0.4 | −1.76 ms | −0.75 | 126 / 446 | 725 / 3,042 | −1.43 ms | −3.23 | 58 / 272 | 874 / 1,291 |
  | 0.47 | −2.00 ms | −0.65 | 158 / 401 | 522 / 3,324 | −1.74 ms | −2.99 | 60 / 252 | 773 / 1,379 |

  A smaller margin trims less often: fewer hitches and repeats, older pictures. Each 0.1 step down removes about 0.13 more hitches per run at ×2 for about 0.36 ms of the age gain; fresh FPS rises slightly (+0.08 at 0.4, +0.18 at 0.1) and real FPS does not move. The line is straight from 0.1 to 0.4, with no cliff, and the holdout panels rank the margins in the same order. 0.1 is the smoothest end measured: the mean still gains, but at ×3 more runs get older than younger, and at ×2 it is nearly even. **2.1.0 ships 0.1 until the headset A/B (the owner, 2026-12-24): smoothness first.** It first shipped 0.3, the compromise between 0.2 and 0.4; `AIRFRAMEXR_FG_TRIM_MARGIN=0.3` brings it back.

  It is a fixed default, not a policy. No measured condition picks another value: the choice is the owner's weight on latency against smoothness. The margin already scales with the multiplier (a frame trims after 1.9 periods at ×2, 2.9 at ×3, at 0.1), and each 0.1 step costs about the same age at both (0.36 ms at ×2, 0.37 ms at ×3). A margin tuned from measured jitter would be a feedback loop, the governor the local rules avoid. `AIRFRAMEXR_FG_TRIM_MARGIN` (0.1 to 0.7, the range measured) is a test switch for the device A/B, not a user setting; the host reports it as `frame_gen.trim_margin`. It becomes a per-headset value only if the device shows that the Vision Pro and the Quest, whose clients buffer differently, or different refresh rates prefer different margins.
- **Frames in order need the trim.** Without it, frames in order stand behind each other: +6.7 ms of age at ×2 and +10.5 ms at ×3 in the minilab. The in-order pick tried on the headset on 2026-10-14 stood 2 to 3 frames deep (about 40 ms), which is why newest-wins existed. The device A/B therefore starts with `AIRFRAMEXR_FG_IN_ORDER=0` against the default, watching the decoder queue wait and the host's `trims`. With generation on the intake gate stays quiet, because frames in order wait in the intake by design and would otherwise trip it.
- **Errors fixed before these numbers.**
  - *Model:* a shortened ×2 pair whose first slot is the rendered frame was scored as a generated picture at t = 1. The host sends the rendered frame there. Age and hitches were right; real FPS and encode cost were not.
  - *Model (Codex review of 67c091d):* the minilab measured a frame's wait for the trim after the tracking sample wait (up to 3 ms); the host measures it before (`fg_plan_app`) and waits for the sample afterwards. The minilab now measures where the host does.
  - *Model (same review):* the minilab counted trims as resyncs; the host counts them apart (`frame_gen.trims`, `frame_gen.resyncs`). The results now carry a `trims` column next to `resyncs`, so they compare with the host's statistics directly.
  - *Host (same review):* the resync's 180-frame window started again at every change of the display period, including the display clock's corrections, which store a new period whenever the estimate moves 50 ns. Replaying the 88 corrections of the archived Resonance session of 2026-12-04 (largest 0.033 %) with frames that all qualified, the first resync came 11.62 s after the clock's first correction at ×2 and 13.41 s at ×3, against 3.58 s and 5.37 s for 180 frames. The window now starts again only for a new refresh rate (a change of more than 0.5 %, the tracking thread's own rate threshold). The minilab's period never moved with the clock, so it always behaved like the fixed host: its numbers do not change.

  The policy study's quick run still reproduces row for row after these fixes.
- **No more simulator rounds before device data.** Small rules for generation off, other cost envelopes and phase margins, the shim-side resync and porting the governor all measured flat, worse or too risky. Earlier rounds were overturned when the simulated client turned out wrong, so the next step is the headset: if it agrees with the minilab on direction (age and hitches down), tune the margin; if not, fix the model first.

### A pacing setting for users (proposed, waits for the headset)

Codex proposed a three-position setting for frame generation only (2026-12-24): Faster response (trim margin 0.3, running start 1 ms), Balanced (0.3, 2 ms) and Smoother motion (0.1, 2 ms). It would be resolved locally by the streamer and the shim, with no adaptation, and leave OFF unchanged. Checked in the minilab against Balanced on the five panels (the holdout agrees on the direction of every mean; [results](POLICY_2_1_PACING.csv)). Smooth runs here are those without a hitch under Balanced: 3,223 at ×2, 1,274 at ×3.

| Against Balanced (margin 0.3) | ×2 age | ×2 p95 | ×2 hitches (of 1.13) | ×2 first hitch / cleared | ×3 age | ×3 hitches (of 1.99) | ×3 first hitch / cleared |
|---|---:|---:|---:|---:|---:|---:|---:|
| Faster: running start 1 ms | −0.54 ms | −0.24 ms | +0.07 | 183 / 170 | −0.42 ms | +0.04 | 67 / 57 |
| Smoother: margin 0.1 | +0.72 ms | +1.16 ms | −0.27 | 19 / 222 | +0.73 ms | −0.38 | 4 / 53 |
| Arrival wait 80 % + running start 1 ms | −0.66 ms | −0.39 ms | −0.17 | 175 / 269 | −0.67 ms | −0.30 | 51 / 86 |
| Arrival wait 80 % | −0.14 ms | −0.11 ms | −0.19 | 192 / 254 | −0.21 ms | −0.31 | 55 / 101 |
| Arrival wait 90 % | −0.35 ms | −0.20 ms | −0.16 | 296 / 267 | −0.43 ms | −0.41 | 77 / 130 |

- **Smoother has the strong case.** A quarter fewer hitches at ×2 and a fifth at ×3, almost no smooth run made worse, for about 0.7 ms of age. It became the default.
- **Faster is weak.** Half a millisecond on the mean, little at p95, slightly more hitches, and at ×2 about as many smooth runs gain a hitch as troubled runs clear theirs (183 against 170; holdout 60 against 67). It is still the better way to be faster than a larger margin (0.47: −0.60 ms for +0.23 hitches and −0.06 fresh FPS). It takes headroom from the game, where a real GPU (shared with NVENC and the generator) differs most from the model. With generation off a 1 ms running start adds 1.85 repeats per run, so a setting would have to apply it with generation only: a host change, since the shim reads the margin from the IPC block every frame.
- **A longer arrival wait helps the means but has no optimum in the model.** Age and hitches keep improving up to 90 % while smooth runs gain first hitches faster (at 90 % alone, more than are cleared). At 100 Hz an 8 ms wait leaves 2 ms before the next boundary for a picture that takes 3 to 8 ms to generate and encode in these workloads, more at large stream sizes: the downstream timing the model knows least. The two effects add up: the wait removes hitches, the running start brings the age. The wait also lowers the resync's threshold (a period less the wait). The 60 % default stays until the headset has tried it.

**Decision (the owner, 2026-12-24): no setting before the headset A/B; Smoother is the default meanwhile.** Lab presets, all with existing switches:

| Preset | Switches |
|---|---|
| Smoother (default) | none |
| Balanced | `AIRFRAMEXR_FG_TRIM_MARGIN=0.3` |
| Faster | `AIRFRAMEXR_FG_TRIM_MARGIN=0.3` and `video.running_start_ms` 1 (this also changes generation off) |
| Arrival wait 80 % | `AIRFRAMEXR_FG_ARRIVAL_WAIT_MS`: 8 at 100 Hz, 8.3 at 96, 8.9 at 90, 6.7 at 120 (milliseconds, not a share) |
| Late pick 4.5 ms (generation off, next section) | `AIRFRAMEXR_LATE_PICK_MS=4.5` |

### OFXR's two pacing ideas, measured (2026-12-24)

OFXR-Bridge's nightly branch (v1350 to v1364, 2026-12-18 to 12-23; since v1357 it runs RIFE on our DLL) has two pacing ideas the owner
asked to try in the minilab. Results: `POLICY_2_1_OFXR.csv` (five panels and the holdout, against today's rules and against 2.1.0).

1. **A short grace for a late frame (v1350):** wait up to min(1.5 ms, period / 6) for a fresh frame before sending the last one again.
   Generation off already has a larger one, the late pick (3 ms, `AIRFRAMEXR_LATE_PICK_MS`, at most 5). Arm `lpN`: the window, N/10 ms.
2. **Catch up without leaving a picture out (v1353, v1364):** while frames keep arriving earlier than needed, release the game later in
   small steps (at most min(2 ms, period / 6), after 3 frames, never while nothing is queued) instead of dropping an output. Our trim and
   resync each leave a generated picture out, a double step. Arm `bleedT-H-C` (on top of `v210`): the release moves later while each of
   the last H rendered frames reached the host more than T/10 ms before the boundary that took it, by at most C/10 ms (and period / 6)
   a step; it moves back at once when a frame arrives after its boundary or a boundary has to send the last frame again; frames released
   before the last step do not count. `bleedr` takes the resync's headroom as the target: the release moves only while the queue stands.

| Late pick, generation off, against today's 3 ms | Age | p95 | Repeats per run | First hitch / cleared (of 7,771 smooth / 360 troubled) | Holdout age | Holdout repeats | Holdout first hitch / cleared |
|---|---:|---:|---:|---:|---:|---:|---:|
| Off | +0.35 ms | +1.36 ms | +15.8 | 455 / 225 | +0.38 ms | +15.3 | 152 / 93 |
| 1.5 ms (OFXR's) | +0.17 ms | +0.75 ms | +7.2 | 300 / 208 | +0.16 ms | +6.6 | 117 / 82 |
| 4.5 ms | −0.07 ms | −0.65 ms | −4.8 | 135 / 214 | −0.10 ms | −4.5 | 53 / 81 |
| 6 ms (past the host's limit of 5) | −0.06 ms | −1.09 ms | −8.3 | 120 / 249 | −0.11 ms | −8.2 | 52 / 98 |

| Release shift, against 2.1.0 | ×2 age | ×2 hitches (of 0.86) | ×2 first hitch / cleared | ×2 double steps per minute | ×3 age | ×3 hitches (of 1.61) | ×3 first hitch / cleared |
|---|---:|---:|---:|---:|---:|---:|---:|
| OFXR's shape, `bleed10` (1 ms, 3 frames, 2 ms steps) | −1.52 ms | +0.50 | 383 / 233 | +2.0 | −2.08 ms | +1.07 | 193 / 62 |
| **Calm, `bleed10-10-5`** (1 ms, 10 frames, 0.5 ms steps) | **−0.94 ms** | **+0.24** | **282 / 184** | **+1.0** | **−1.27 ms** | **+0.55** | **154 / 55** |
| Calm with a 3 ms target, `bleed30-10-5` | −0.63 ms | +0.18 | 229 / 161 | +1.1 | −1.00 ms | +0.54 | 145 / 62 |
| Standing queue only, `bleedr-3` | −0.95 ms | +0.27 | 296 / 241 | +2.0 | −1.66 ms | +1.05 | 160 / 68 |
| Standing queue only, resync off, `bleedr-3+nosync` | −0.75 ms | +0.26 | 296 / 241 | +1.9 | −1.15 ms | +1.02 | 153 / 77 |
| Trim margin 0.3 (Balanced), for comparison | −0.72 ms | +0.27 | 222 / 19 | +4.1 | −0.73 ms | +0.38 | 53 / 4 |

Holdout, calm form: ×2 −0.97 ms, +0.23 hitches (80 / 83), +0.9 double steps; ×3 −1.26 ms, +0.63 (52 / 20). Margin 0.3: ×2 −0.63 ms,
+0.25 (89 / 6), +3.5; ×3 −0.71 ms, +0.42 (18 / 1).

- **The late pick is already the better grace.** OFXR's 1.5 ms is worse than our 3 ms (7 more repeats per run). 4.5 ms is slightly
  better: 4.8 fewer repeats per run, 0.65 ms off the p95, 135 smooth runs gain a hitch while 214 troubled runs clear theirs; the
  holdout agrees. The GPU lab compared only 3 ms with off (`FOLLOW_THE_FRAME_LAB.md`, experiment 6), and a game below the display rate
  fires the rule often, which no GPU run has covered. The headset A/B can try 4.5 ms without a build (lab presets above).
- **No form of the release shift is smoother than 2.1.0.** Every one makes the pictures younger and adds hitches.
- **The calm form is a better way to be faster than a larger trim margin.** At ×2 it takes 0.94 ms off the age for 0.24 hitches per
  run, where margin 0.3 takes 0.72 ms for 0.27; it clears ten times as many troubled runs (184 against 19) and adds a quarter of the
  double steps. The holdout agrees. At ×3 it buys age at about the margin's rate, with more smooth runs gaining a hitch (154 against 53).
- **OFXR's own shape is no better than the margin.** Three frames and 2 ms steps take 1.5 to 2 ms off the age but give back half of
  2.1.0's hitch reduction, about where a margin of 0.5 would land.
- **Acting only on a standing queue (`bleedr`) is no better than the margin on the holdout.**

What a real version would take, and why it waits:

- **It never rests.** The calm form steps about 180 times later and 100 times earlier per minute at ×2 (135 and 67 at ×3), on top of
  the shim's cost envelope: a second feedback loop on the release. That is the part of the faster host 2.1.0 left out, and the "loops
  fighting" OFXR's own history warns about.
- **It moves the release far.** At the end of a run the release was a median 11 ms later than today's rule at ×2 and 21 ms at ×3, often
  a whole game period (its cap). The host can take at most 2 ms off the running start it already sends (`runningStartMs`; 0 means at the
  tick), and the game would have to be told the later display time: the shim and the IPC change too.
- **The simulator's GPU does not care when the game is released.** On a real GPU a later release changes what the game's frame
  competes with.

**Recommendation (the owner decides).** Nothing changes in 2.1.0. The calm release shift is the candidate mechanism for a faster position
of the pacing setting, if the headset A/B shows that people want less lag than Smoother gives; it needs the shim, the IPC and the host,
then a GPU and a headset run. The late pick at 4.5 ms can join the headset A/B as it is.

## What goes into 2.1.0

- **Pacing with generation.** The warm start in the shim; in the host the arrival wait at 60 % of the period, the resync, the frames in order and the trim (section above, [FRAME_GENERATION.md](FRAME_GENERATION.md)). OFF is unchanged.
- **Metadata.** [Native peers negotiate version 1][wire] in the existing ALVR v20 handshake. The 13-byte header keeps IDR in bit 0. Bits 1–2 distinguish unknown, real, generated and re-send (the host has sent no re-send since 2026-12-25; the value stays defined). One generated flag cannot distinguish an original from a re-send. Neither encoding provides a unique content ID. Legacy peers keep the original bytes. The [host][host] leaves OFF and ambiguous encoder outputs unclassified. There is no new round trip or larger video header. Physical interoperability with stock peers still needs testing.
- **Clients.** [Vision Pro][vision] discards callbacks from retired decoders and releases the last image on stop. [Quest][quest] protects the buffer borrowed by the renderer. These fixes address ownership. No performance gain is claimed. The Quest experiment obeys its existing buffering threshold and requires three ready images with unambiguous metadata. Vision Pro simulation cannot predict how often that happens on Android.
- **Observation.** The [offline observer][observer] joins unique host and client timestamps from telemetry builds. It has no authority to release, delay or drop frames. Seven historical sessions yielded 196,263 matches and 5,576 ambiguous timestamp groups set aside. The older logs lack picture kind. Missing reports cannot identify lost pictures. A pick, a completed submission and physical display are different events. Per-picture CSV probes stay out of release builds.

## How to challenge the decision

For the audit's arms: `python3 harness/fixes_lab.py build/fixes --arms fifo,warm,waitp60,h180,warm+waitp60+h180,inorder+trimm40,v210,bridge,center,elastic` (`v210` is `floor::Fixes::v2_1_0`, what the engine ships); add `--holdout` for the unseen panels and compare `build/fixes/comparison.csv` with [POLICY_2_1_FIXES.csv](POLICY_2_1_FIXES.csv) (the rows with panel `all` are pair-weighted over the five panels). The trim margin sweep is the arms `warm+waitp60+h180+inorder+trimmN` for N = 10, 20, 30, 40 and 47 (N hundredths of a period; 10 equals the `v210` rows). The pacing presets against Balanced: `python3 harness/fixes_lab.py build/pace --arms fifo,warm+waitp60+h180+inorder+trimm30,warm+waitp60+h180+inorder+trimm10,warm+waitp60+h180+inorder+trimm30+rs10,warm+h180+inorder+trimm30+waitp80+rs10,warm+h180+inorder+trimm30+waitp80,warm+h180+inorder+trimm30+waitp90 --base warm+waitp60+h180+inorder+trimm30` (`rsN`: a running start of N tenths of a millisecond), compared with [POLICY_2_1_PACING.csv](POLICY_2_1_PACING.csv).

For OFXR's ideas: `python3 harness/fixes_lab.py build/ofxr --arms fifo,v210,v210+trimm30,v210+bleed10,v210+bleed10-10-5,v210+bleed30-10-5,v210+bleedr-3,v210+bleedr-10,v210+bleedr-3+nosync,lp0,lp15,lp45,lp60`, then the same with `--holdout`, and each again with `--score-only --base v210` for the rows against 2.1.0; compare the `all` rows with [POLICY_2_1_OFXR.csv](POLICY_2_1_OFXR.csv) (column `set`: panels or holdout, `base`: fifo or v210). The five panels take about 5 minutes on 16 cores, the holdout 2.5.

The [published runner][runner] lives at streamer revision `9e7a68e` on the 2.1.0 line. From that checkout, run `python3 harness/policy_lab.py build/policy-full` and compare `build/policy-full/comparison.csv` with the [published panel rows][results]. For each ×2 alternative, weight each panel's delta by its pair count and sum the transition counts. Re-running the five panels at that revision reproduced all 40 published summary rows. Normal and stress reuse cases and seeds. These frequencies describe the panel and cannot predict the probability of a hitch for a user.

The [reference model](../tools/governor/src/floor.rs) omits the optional FPS lock, compatibility free waits, non-projection frames and dark-tracking fallback. The final panel assumes successful submission is known by the next poll and approximates decode timing. It cannot validate a 1 ms cutoff on a live decoder, GPU contention, wireless airtime or compositor behavior.

On NVIDIA hardware, first compare the previous release with 2.1.0 FIFO. Then alternate FIFO and endpoint builds on each headset separately, with identical host timing and telemetry. Include clean and stressed ×2, OFF and ×3 controls, turns, missed submissions, rate changes, tracking interruptions and reconnects. Measure first hitches, repeat streaks, fresh and real FPS, age and completion. Repeat with release to measure observer cost. Test host timing independently. Promote a change only when the device evidence explains both its gains and its regressions. For the 2.1.0 pacing, alternate the default with each off switch at ×2 and ×3 on the RTX 5090 and the Vision Pro, with head turns and a loading-screen transition, starting with `AIRFRAMEXR_FG_IN_ORDER=0`; then the lab presets of "A pacing setting for users" against the default. The host's stats JSON reports `resyncs`, `trims`, `in_order` and `trim_margin`.

[release]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/docs/PERFORMANCE_FINDINGS.md?plain=1#L502-L535
[auto]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/docs/PERFORMANCE_FINDINGS.md?plain=1#L438-L446
[gate]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/docs/PERFORMANCE_FINDINGS.md?plain=1#L22-L27
[keepup]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/tools/host/src/pipeline.rs#L346-L350
[drain]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/tools/host/src/pipeline.rs#L940-L954
[late]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/docs/progress.md?plain=1#L417-L430
[sample]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/docs/PERFORMANCE_FINDINGS.md?plain=1#L275-L301
[phase]: https://github.com/jfbobier/AirFrameXR/blob/1a4b7720827fce1d3094c735e9f68ecb7bf88c26/docs/PERFORMANCE_FINDINGS.md?plain=1#L620-L640
[selection]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/docs/GOVERNOR_SELECTION.md
[pick]: https://github.com/jfbobier/airframexr-visionos/blob/ba7ef26339e6847f7b1a14dc9c30cd26918e6afc/ALVRClient/EventHandler.swift#L518-L541
[overflow]: https://github.com/jfbobier/airframexr-visionos/blob/ba7ef26339e6847f7b1a14dc9c30cd26918e6afc/ALVRClient/EventHandler.swift#L787-L797
[poll]: https://github.com/jfbobier/airframexr-visionos/blob/ba7ef26339e6847f7b1a14dc9c30cd26918e6afc/ALVRClient/Renderer.swift#L712-L718
[study]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/docs/POLICY_2_1.md
[results]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/docs/POLICY_2_1_RESULTS.csv
[wire]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/alvr/packets/src/picture.rs
[host]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/tools/host/src/pipeline.rs#L1136-L1150
[vision]: https://github.com/jfbobier/airframexr-visionos/blob/feb0d95ef2ffeef24bdb4ab2dc0e8732cf5c967c/docs/PICTURE_POLICY.md
[quest]: https://github.com/jfbobier/airframexr-metaquest/blob/d827df8be85921bc2d3489dfe3acf90e05b9e8b0/AIRFRAMEXR_2_1.md
[observer]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/harness/policy_observer.py
[runner]: https://github.com/jfbobier/AirFrameXR/blob/9e7a68e19b55d2391341c63e07246262f8a6046a/harness/policy_lab.py
