# AirFrameXR 2.1.0 policy decision

The explicit frame generation setting selects a policy. Preserve OFF. Keep the tested host pacing, waits, admission, phase lock and GPU completion throttle with generation ON. Deliver native frame metadata and decoder lifetime fixes. Keep the ordinary FIFO choice in the default builds of both clients. The alternative endpoint rule is a build-time A/B experiment.

This is a candidate for hardware testing. The CPU simulation found a real trade-off. No arm dominated the existing local rules.

**Superseded for generation ON (2026-12-24).** The audit after this study changed the host pacing with generation: five local rules taken from the faster host, each with an off switch. OFF and the FIFO default are unchanged. See [What the audit changed](POLICY_DESIGN.md#what-the-audit-changed-2026-12-24). The tables below are the study as published.

## Why

On the visionOS model a third completion forces an eviction. When the three pictures are real, generated and real, the experiment evicts the middle picture. All other triples preserve FIFO. Unknown and resend are distinct because the first copy of a resend may never have been shown. There is no new poll, buffering slot, request, deadline or round trip. The Android experiment instead uses the existing buffering threshold and requires three ready images after release of the previously borrowed buffer. It matches by timestamp with a bounded, decoder-local history and falls back to FIFO on a miss, duplicate, reordering or contention.

Picking an older picture can change the decoded queue wait that feeds the clock. The next phase correction and subsequent arrivals can therefore differ, even if the first choice changes no display deadline. The study measures the resulting changes, without claiming this mechanism explains every regression.

The fixed host challenger uses the existing offline predictive controller with constant reserves, its game-release and trim rules, and the FIFO client. It is a joint alternative. Its result cannot be attributed to adjusting a single arrival wait. It removed more hitches than it added, but the risk to previously smooth sessions was large.

## Paired evidence

The random study used 15,560 workload and seed combinations across five panels. It produced 55,885 simulation rows and 40,325 comparisons. The normal and stressed panels share workloads and seeds. Rows and panels are correlated. Counts describe these trials and are not population risks.

The ×2 table uses 4,953 trials per arm. Of these, 2,802 had zero baseline hitches. A first hitch means at least one hitch on the alternative in such a trial. Cleared means reaching zero from a nonzero baseline. More counts any increase. FPS and age columns are mean paired changes. Positive age means older pictures.

| Candidate | Fresh FPS | Real FPS | Age ms | First hitch | Cleared | More |
|---|---:|---:|---:|---:|---:|---:|
| Faster host and endpoint eviction | +0.0935 | +0.4861 | −2.6817 | 183 | 832 | 368 |
| One-bit eviction | −0.0029 | +0.3201 | +0.0404 | 29 | 10 | 167 |
| Typed endpoint eviction | −0.0001 | +0.3200 | +0.0392 | 9 | 11 | 45 |
| Typed, first two decodes within 2 ms | ≈0.0000 | +0.0094 | +0.0017 | 1 | 2 | 1 |
| Typed, first two decodes within 1 ms | ≈0.0000 | +0.0069 | +0.0006 | 0 | 0 | 0 |
| Typed, middle already waiting 1.1 periods | 0 | +0.0027 | +0.0003 | 0 | 0 | 0 |

The unrestricted typed rule caused no first hitch in the first two panels. It then caused 4 in the mixed holdout, 1 in validation and 4 with opposite clock skew. The 2 ms bound also failed in that last panel. The gains from the safer bounds are too small to justify a new cutoff without device evidence. The model enforces serialization of decode completions with a 0.05 ms floor. It cannot validate sub-millisecond timing on VideoToolbox or MediaCodec.

All six scored measures were unchanged on 8,131 OFF control pairs and 2,476 ×3 pairs. The control detects accidental intervention with generation disabled. The usual ×3 pattern has two intermediates, so the eligible triple is rare. These are not ×3 hardware results. A separate replay of 60 OFF and 15 ×2 baseline cases on the local trace grid is excluded from the random totals.

## Reproduction

Run from the streamer checkout with Python 3 and Rust. The scorer rejects unpaired keys, missing arms, duplicate trials and OFF drift. It gives each workload and seed equal weight. The local grid and personal logs are excluded from version control.

```sh
cargo test --release --manifest-path tools/governor/Cargo.toml
python3 harness/policy_lab.py build/policy --quick
python3 harness/policy_lab.py build/policy-full
python3 harness/policy_lab.py build/policy-full --score-only
python3 harness/policy_observer.py path/to/session --pairs build/pairs.csv
```

The policy panel uses the production 8 ms maximum poll, two decoded slots, FIFO, retry of a consumed but unsubmitted picture when fewer than two have arrived, and the host phase estimator's settling interval. A successful submission is assumed complete at the next poll. The older comparison panels retain their historical assumptions. The minilab does not reproduce an actual GPU queue, presentation compositor, Wi-Fi airtime or the Android running average.

The [comparison CSV](POLICY_2_1_RESULTS.csv) includes per-panel baseline means and deltas. The arms are `fifo` (reference), `fifokind` (experiment), `fifoflag` (one bit), `bridgefifokind` (host challenger), `burst1`, `burst2` and `standing`. The 1–2 ms limits measure the completion separation of the two possible victims. Feedback delays in these panels range from 2 to 7 ms. These are sensitivity inputs, not measured Wi-Fi constants.

## Wire and telemetry

An optional exact v1 offer and confirmation use the extensible JSON portions of the ALVR v20 handshake. The data header remains a duration followed by one byte. Bit 0 is IDR, bits 1–2 encode unknown, real, generated or resend, and the remaining bits are reserved. No extensions are sent without a recognized offer. A missing confirmation decodes only legacy 0 or 1. Tracking timestamps, NAL data and keyframe recovery keep their existing roles. Unlabelled, idle, passthrough, OFF and ambiguous buffered batches carry unknown. The App Store fork carries this change in a patch on the pinned ALVR submodule. Rebuild its native header and library together.

The observer runs offline. Existing bounded, nonblocking trace writers record the host and the client's ALVR reports in a telemetry session. Host rows include the callback timestamp and candidate picture kind before per-peer masking. Release drops the per-frame CSV probes. Operational timing and aggregate statistics remain. The observer joins exact integer timestamps only when unique on both sides, exposes missing, invalid and ambiguous records, counts host fate events if available and reports stage percentiles. Use one continuous stream per input. `send_to_report_ms` includes return traffic. ALVR reports cannot certify physical scanout. Never equate absent reports with dropped pictures or an output timestamp with distinct content.

An archive check over seven historical sessions matched 196,263 host/client pairs and set aside 5,576 ambiguous stamp groups. Old logs lack picture kind. They test the observer's coverage handling and cannot establish a real-frame win.

## Before promotion

Build both PC variants with the manual Windows workflow and the packages option. Its historical name for telemetry is `debug`. The default headset builds use FIFO. See the [visionOS comparison](https://github.com/jfbobier/airframexr-visionos/blob/2.1.0/docs/PICTURE_POLICY.md) and [Quest comparison](https://github.com/jfbobier/airframexr-metaquest/blob/2.1.0/AIRFRAMEXR_2_1.md) for the optional experiment. The build variant is fixed for the session.

On NVIDIA and each headset separately, alternate FIFO and endpoint builds with matched telemetry settings. Repeat clean, stressed and recovery blocks across OFF, ×2 and ×3. Include head turns, missed completions, reconnects, tracking loss, refresh changes and a missing real endpoint. Record the first new hitch, repeat streaks, distinct content, real content, decoder queue waits and visible age. Compare release and telemetry costs separately. Check a stock v20 peer in both directions. Keep the endpoint alternative experimental until the device results justify the trade-off.
