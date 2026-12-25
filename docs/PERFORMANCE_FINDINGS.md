# Performance and smoothness: what we tried and what we learned

A map of the experiments behind the streaming pipeline, so nobody repeats the dead ends. Day-by-day detail with numbers is in
the archived progress log (docs/PERMANENT_RECORD.md); the older list of ideas is archived there too. Setup of all
measurements: an RTX 5090 PC streaming to an Apple Vision Pro (ALVR client 20.14.1), plus a headset-less lab (mock client, probe app, simrig).

Targets that shaped every decision: consistency before latency (a stable 90 fps beats a lower average with spikes), frame rate before latency,
and no optimisation under about 1 ms.

## What the pipeline looks like now

Game (OpenXR/LibOVR via VDXR + our shim) -> shim composes the ring slot -> host frame queue (`drain` pick) -> foveation pass or full frame ->
NVENC (3 strips on 3 engines for the full-frame profile) -> ALVR sockets -> headset. Head pose comes the other way and is stamped on each frame.

## Kept (measured, in the product)

| What | Result |
|---|---|
| **Realtime GPU scheduling class for the host** | removes the encoder queueing behind the game's GPU work (+5.7 ms under load measured before). Needs the elevated host. |
| **GPU keepalive for lightly loaded encodes** | an idle-ish NVENC loop sat in P8 (video clock 555 MHz, encode about 30 ms against 9 ms at P0). Any encode timing on a lightly loaded GPU is suspect; check `gpu.csv` p-state and clocks. |
| **Dedicated vsync thread following the headset's display rate** | the shim predicts display time from it. A double-ticking bug (about 107 Hz) was found and fixed; the host now follows the client's rate (100 Hz on the Vision Pro in some sessions, 90 in others). |
| **Phase lock** (`phase.rs`) + **display clock** (`display_clock.rs`), 1.5.1 | steers the headset's wait for its render tick (90th percentile at 8 ms, the wait taken as it is) on a grid at the headset's measured display period; until 1.5.0 it worked modulo one period, could not see a whole extra period of queue and never settled (2026-11-26 campaign below). |
| **Shim compose index fix** | the shim composed frame F-1's image under pose F (an off-by-two inherited from the reference runtime): any sample bunching became about 0.9 deg of error at 90 deg/s, which is why a still head looked fine and a moving one trembled. Found with the simrig and `stamp_check.py`. |
| **Split encoding (3 strips on 3 NVENC engines)** | full 7104x3200 10-bit encodes in about 8 ms; the wizard now reports whether it engaged (engines and strips per frame). |
| **High-resolution waitable timers** | streamer CPU 0.62 to about 0.50 cores with no visible precision loss. |
| **Intake gate** (`video.intake_gate`, default on, IPC v19) | when the host's queue has stood 3 boundaries in a row (the game runs a frame ahead of the stream), the shim skips one release of the game and stays quiet until the gap has reached the host: every rendered frame is shown, no hole, one render period saved. Lab (GPU-bound scene): pose-to-display 32 ms against 43 in-order and 33 with the drop-based drain, same fps and repeats; neutral on steady and jittery scenes; spikes pay about 1 fps. Headset run pending. |
| **`drain` pick policy (fallback)** | in-order delivery plus one resync drop when a queue has stood 30 boundaries (8 until the duplicate-timestamp re-stamp's jitter fired it 77 times in 206 s), at most once a second. On the headset (2026-10-13 morning, Cyberpunk) its earlier backoff (3 s doubling to 60 s) let the queue stand most of a run: hold 2.9 ms in one run, 9.9 ms in the next. It now only acts when the gate could not. |
| **Eye-height workflow (IPC v16)** | the head is published at y = 0 and the user's eye height is reported to games (`OVR_KEY_EYE_HEIGHT`). Fixes worlds sitting too low. Confirmed on the headset. |
| **Hand offset derived from VDXR's calibration** | fixes the reversed hand posture. Confirmed on the headset. |

## 2026-11-20: frame generation by picture preset (lab, 3080 Ti laptop)

Users saw generation slow down with 1.4. The generator and its host code are the same as 1.3.10's (no change in `framegen.cpp`, `pipeline.rs` or the
host's generation lines); what changed is the size: the generator renders every output at the full side-by-side stream frame, before the foveation, and 1.4's
presets size the stream (and the game) for a density. `optional/e2e_fg_size_*` (half rate, host 90 Hz, the app held to 45 fps on the CPU, each preset's
compiled foveation, idle GPU; `harness/fg_size_report.py`):

| Preset | Eye | Encoded (Mpx) | Stream fps | Encode p50 / p95 (ms) | Motion search / output pass (ms) | Generator GPU ms per s |
|---|---|---|---|---|---|---|
| 1.3's sizing | 1888 x 1696 | 5.72 | 89.9 | 9.1 / 14.6 | 2.45 / 0.27 | 113 |
| Performance | 1952 x 1760 | 3.70 | 89.6 | 6.6 / 12.1 | 2.52 / 0.29 | 115 |
| Balanced (default) | 2624 x 2368 | 6.77 | **79.6** | 10.6 / 17.5 | 3.75 / 0.74 | 171 |
| Sharp | 3648 x 3200 | 12.61 | **48.3** | 17.2 / 26.9 | 5.08 / 1.38 | 150 |

- With generation on the encoder encodes every display slot (90 here, 100 on the Vision Pro): 11.1 ms a frame at 90 Hz. On this laptop's single encoder,
  Balanced's encode (p50 10.6 ms) is at that budget and Sharp's beyond it: the encoder is the first limit, before the generator.
- The generator's own GPU time grows with the pixels: the output pass costs a steady 0.043-0.06 ms per Mpx, the motion search has a large fixed part
  (2.45 ms at 1.6 Mpx of flow input, 5.08 at 5.8). Balanced takes 1.5 x 1.3's GPU time (171 against 113 ms per second, 17 % of the GPU).
- Not in the lab: the game's own cost (it renders the same bigger size: SWGR 92.9 -> 73.7 -> 52.1 fps for 1.3 / Balanced / Sharp on the 5090, 2026-11-19),
  which half rate needs at half the display rate or more; a GPU with three encoders (the 5090, split encode); the headset.
- Performance is about 1.3's pixel count with a smaller encoded frame than 1.3's (its foveation is stronger): generation behaves as in 1.3 there.

Then (same day) **with a mask profile the generator draws only the visible polygon** (`docs/FRAME_GENERATION.md`): `optional/e2e_fg_mask_on` against
`_off`, Balanced, the shipped trade-off profile's mask (61.3 % / 57.4 % of the eyes visible), 3 interleaved pairs, idle GPU: output pass 0.74 -> **0.54 ms**
(beyond noise), generator 172 -> 153 GPU ms per second, stream 77.2 -> 80.4 fps, encode p95 17.8 -> 17.2 ms (each the same way in all three pairs, below
the 3 x spread rule). The pass saves less than the hidden share (27 % against 41 %): a part of its cost does not follow the pixels. On by default with a mask.

## Tried and removed or left off

| What | What happened | Lesson |
|---|---|---|
| **Latency modes "low" / "auto"** (pick `newest`) | superseded 15-30% of frames in GPU-bound games (Cyberpunk streamed 77-80 fps of 94-95 rendered; Dead Space 59 of 87). | When frame times jitter, two frames land inside one period and "newest" throws one away. Removed; the in-order queue is the only user-facing behaviour. `AIRFRAMEXR_PICK` stays a lab hook. |
| **Slot pacing v1-v6** (deliver exactly one frame per period at a fixed phase, hole filling) | each version regressed Cyberpunk: boundaries sat on the game's completion phase, frames were superseded just before their slot, bunching grew, the headset got about 60 fps with holes. | A compositor loop only works if the app is throttled at frame start; our `xrWaitFrame` released the app every tick regardless of GPU progress. Fixed later by the shim's GPU throttle and running start; the slot idea itself was dropped. |
| **Head stamp `newest` + exact homography warp, "compositor-like" mode** | duplicates fell to about 0 but the moving-head feel did not improve. | The frame deficit was not the root cause of the tremble. Removed. |
| **Predicting a missing head sample** (`video.predict_missing_head`, lab `OVRSHIM_INORDER_POSE`) | the predicted timestamp matched one of the client's own only 16% of the time (client timestamps jitter by tens of ns); the client looks the pose up by timestamp, so the picture came out misplaced (tilted, offset, even the head-locked title). | Never invent timestamps; the client's lookup is exact. Removed (shim, IPC and host) after 1.5.4. |
| **`video.head_in_order`** (consume head samples in order, wait up to 8 ms) | lab: duplicates 244 -> 11 and 3.7 ms less pose-to-display. Headset: Cyberpunk 13% -> 7% duplicates, Dead Space unchanged at 20%, and a one-frame flash of the Cyberpunk warning page, shifted out of place. | Tracking packets arrive unevenly (gaps over 12 ms on 13-19% of samples) so the wait often times out; the lab does not capture that. Removed in IPC v18. |
| **Send pacing variants** (`vsync`, slot, `asap`) | no visible gain over `asap`; `asap` stayed. | |
| **Optical-flow ROIs over the mask** (masked generation step 2, 2026-11-20, branch `1.4-foundation-fgroi`) | the engine takes a few rectangles on a coarse grid (x in 128 px steps at grid 4): over the trade-off profile's octagons they cover 93 % of the flow input with the margin a head turn needs (82 % with none). Measured against the whole frame (3 pairs, Balanced): the search got slower, 3.79 -> 3.95 ms, generator 159 -> 165 GPU ms per second, the same way in all pairs. | The engine's ROI mode costs more than the 7 % it skips. Not merged. |
| **Two queues in series on the send path** (the host's sender stage, then ALVR's queue and send thread; 2026-12-02) | the host's hop measured in three lab runs on the 3080 Ti (10,701 frames, `host_pipeline.csv`: end of the encode -> handed to ALVR): p50 0.013 to 0.014 ms, p99 under 0.1 ms, worst 2.8 ms once. | A queue and a thread wake cost about 0.01 ms: removing one cannot show in a latency figure. The host's stage was removed on `refactor` for one thread and one queue less, not for latency. ALVR's queue stays: it keeps about 250 socket sends per frame and a stalled link off the encoder thread; what mattered was its depth (1024 -> 6 frames). Sending from the encoder thread straight to the socket is not worth building. |
| **The shim's layer rectangle** (`OVRSHIM_LAYER_RECT`, 2026-12-02: a HUD or menu composed in linear light only inside a rectangle per eye, the rest of the frame in one pass) | never run on a GPU. The field logs decided it: in 222 multi-layer layouts of 7 games the quads cover 41 to 100 % of an eye (median 54 %; the path stopped at 50 %), and the one small HUD has 5 quads (the path took 4). | It would have run on about a quarter of the layouts to save a tenth of a sub-millisecond pass, with a seam to prove inside every game's process. Removed with its code on 2026-12-04 (owner). Count the field's layouts before building a layer path. |
| **Packet pacing** (`AIRFRAMEXR_PACKET_PACE_MS`, 2026-12-02: a frame's shards sent in groups over 1 to 4 ms) | never run against a headset. In the loopback at 2 ms one frame per run lost its exact pose match in 2 of 3 runs (cause not found). Frame-level send pacing had already shown no gain (above). | With a constant bitrate the network time is a property of the bitrate and the link (about 0.014 ms per Mbps on the owner's link, 2026-11-26): there was no field symptom for it to cure. Removed with its code on 2026-12-04 (owner). |
| **Intra refresh instead of key frames** (`AIRFRAMEXR_INTRA_REFRESH`, 2026-12-02: a refresh wave, the headset's key-frame requests not honoured after the first) | never run against a headset; the mock headset has no loss case. | A key frame is already capped at one frame's budget (`lowDelayKeyFrameScale` 1), so the spike it avoids is bounded, and a headset that lost the first key frame would have had nothing to decode. Removed with its code on 2026-12-04 (owner); it would need each headset's decoder checked first. |
| **Frame generation's direct output** (`AIRFRAMEXR_FG_DIRECT`, 2026-12-02: a generated frame drawn once, in the encoder's foveated layout, into NVENC's input, instead of at the stream size and then through the foveation pass) | headset (RTX 5090, Vision Pro, SWGR x2, 2026-12-03): 12,561 outputs drawn that way, no fault; encode p95 5.68 against 6.08 ms with the fields source but 6.48 against 6.25 with the flow source: no consistent gain. The pass it saves measures about 0.1 ms. | It needed a copy of the foveation mapping inside the generator's shader, a per-pixel mask test and a second output path for a gain under the 1 ms bar. Removed with its code on 2026-12-04 (owner: "keep it simple, the warp is an additional step, optional"). |
| **The network's prep reused at x3** (`AIRFRAMEXR_FG_NEURAL_PREP_CACHE`, 2026-12-02: the second output of a pair keeps the first one's downsized frames) | RTX 5090, `e2e_fg_neural_13`, two interleaved rounds: it engaged once per pair (1197 of 1197) and encode p50 read 3.97 against 4.05 ms, the network 1.25 against 1.24 ms, inside the runs' spread. | The prep is too cheap for its reuse to show. Removed with its code on 2026-12-04. |
| **The VBV held at the setting while the rate fill raises NVENC's target** (2026-12-04, one afternoon) | RTX 5090, 250 Mbps at 100 Hz, the whole frame with the QP map: frame sizes the same with and without it (p95 1.13, p99 1.20-1.22, largest 1.35-1.46 x the per-frame budget), and the loop needed x1.55 to x1.78 where x1.03 fills the same stream when the VBV follows the target. | NVENC's low-latency rate control does not treat the VBV as a hard frame limit, and a VBV smaller than a frame of its target makes it under-fill more. The VBV follows the target (1.1 frames of it), as before; the loop's cap went from 1.30 to 2 and it comes down in one step. |
| **The whole frame without the QP map** (encode profile `full-split`, until 1.5.4 the windows' "No foveation") | RTX 5090, 2026-12-04 (docs/QP_MAP_TUNING.md): the map costs no encode time (5.0 / 5.0 / 5.0 ms with no map, a flat map, the real map) and at equal bits gives the centre +3.3 dB for -1.5 dB in the periphery. | Nothing was left to choose it for. Retired in 2.0 (owner): the name is read as `qp-map`, the whole frame with the map and the mask, which is the windows' second Encoding choice. |
| **Zero-copy encoder input** | about 0.2 ms. | Below the 1 ms bar; it stays on by default (`AIRFRAMEXR_ZEROCOPY=0` disables) because it costs nothing. |
| **Lower render scale (0.75)** | did not help the moving-head feel. | The GPU budget is not what differs from SteamVR. |
| **HEVC QP-delta map** (foveal emphasis) | built and proven against a Python oracle, never judged on the headset. | Milder foveation plus a QP map is encode-bound on a one-engine GPU. **On by default** (center -3, edge +6; corrected 2026-10-26, this said opt-in). |
| **Client queue drain** (`video.client_queue_drain`) | never fired in the lab; untested on the headset. | Opt-in. |
| **Release alignment alone** (`OVRSHIM_ALIGN_RELEASE`) | no effect on duplicates. | Removed after 1.5.4. |
| **Duplicate-timestamp re-stamp** (shim-side wait for the next sample + rotation, and host-side compositor stamping, 2026-10-13) | duplicates 0, shown fps = host fps, headset gaps halved in the heavy games; but the Vision Pro trembles with host-side stamping (the Quest 3 is clean either way) and the shim-side wait moves Wi-Fi jitter into the frame arrivals. | The visionOS client handles stamped frames differently; wait for a recompiled client rather than work around it in the streamer. Parked on branch `exp/restamp-2026-10-13`; the product sends every frame with its render sample's timestamp. |
| **A smaller neural network input** (`AIRFRAMEXR_FG_NEURAL_SCALE` below 0.5; OFXR runs RIFE at 18 % of the eye by default, presets 10-36 %), 2026-11-24, judge on the RTX 3080 Ti Laptop, eye 1920x2368, 117 cases each | neural minus edge on the moving-edge band: **+0.82 dB** at 0.5 (better in 102 of 117), +0.30 dB at 0.36 (74), **-0.39 dB** at 0.25 (34, worse than edge); moving region +0.97 / +0.44 / -0.26 dB; blur against edge worse at every lower scale. The network's GPU time fell 43 % at 0.36 and 72 % at 0.25 (judge timing, which on this GPU includes waiting behind the judge's own rendering). | Below 0.5 the network loses most of what it adds over edge, so a GPU too slow for 0.5 is better served by edge, which is cheaper and now better. Owner: 0.5 stays fixed; the wizard's scene test switches a PC that cannot hold the rate with neural to edge. Results `harness/results/20261124T1332*`-`T1339*_fg_judge`. Still true for slow GPUs (RTX 3080 Ti, 2026-12-01: no scale that keeps an advantage holds the stream, edge does). Not the same thing as 1.5.4's rule (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8): that holds the network at the owner's density per degree, which a Sharp or supersampled stream exceeds, so its quality stays the owner's. |
| **Frame generation early hand-over** (2026-11-25, branch `perf-early-handover`: the generator takes the game's next frame as soon as the current pair owes nothing, instead of at the next boundary) | 5090 + Vision Pro, x2 and x3, 30 s alternation inside one session: host outputs later than a period 4.0 -> 0.7 % and 2.1 -> 0.9 %, and nothing the headset counts moved (repeated periods 1.0 %, displayed fps, the two queues). On the 3080 Ti lab (mock headset, 1248x1120 eye) it holds the rate: 87.9 -> 90.0 fps, repeated ticks 3.0 -> 0.4 %. No trembling seen or judged. | The 5090 was not missing slots the headset could see: its queue already hid 2-4 % of late outputs. Ported to 2.0.1 as a lab switch (`AIRFRAMEXR_FG_EARLY_INGEST`, 2026-12-11); at x3 it changes nothing alone (2026-12-15). **Removed from 2.0.3** (owner 2026-12-15): a second way into the generator with its own cross-thread state, for a margin the headset does not see. The code stays on the local branches `perf-early-handover` and `perf-lab-201` if a mid-range GPU ever shows the problem at a headset. Section 2026-11-25/26. |
| **Frame generation x3 early run** (2026-12-14/15, `AIRFRAMEXR_FG_X3_EARLY`, branch `perf-lab-201`: x3's 1/3 output runs its neural fields at the pair's start, as x2's 1/2 does) | RTX 3080 Ti, mock headset, 1248x1120 at 100 Hz and 1024x1024 at 60 Hz: the encode median falls 1.1 / 1.9 ms, but only together with the early ingest; alone 0.25 ms. Headset fps, repeated periods and the generator's GPU time unchanged in every arm. | It moves work earlier and adds nothing a headset sees. Removed (owner 2026-12-15: no complication the data does not justify). Section 2026-12-15. |
| **Just-in-time release, second look** (2026-11-26, lab switch `OVRSHIM_JIT_RELEASE`, branch `perf-experiments`) | 5090 lab: a GPU-bound app with a short CPU frame loses the frame it ran ahead (frame start -> GPU done 31.0 -> 19.3 ms) for 7 % of its fps; an app holding the generation cap with room: 2-3 holds in 2699 releases, nothing moves. | It cannot engage in what is played on the 5090: a game at its cap queues nothing, and a pipelined engine (Unreal: release -> submit about one GPU frame) leaves the rule nothing to hold, as on 2026-10-16. Parked. |
| **Re-sending the rendered frame on a boundary the game was late for** (generation on, from the first version 2026-10-14 to 2.1.0-pre.1) | never measured against sending nothing until 2026-12-25. Field logs: 0.2 to 30 % of the outputs (Dead Space 11-26, AC Black Flag cutscenes 10-30). Governor minilab against 2.1.0 with it: without it x2 -0.89 ms, hitches 0.86 -> 0.21 per run, x3 -0.70 ms, 1.61 -> 0.59, holdout agrees (docs/FRAME_GENERATION.md, "Removed: the re-send"). Removed without a switch (owner); no GPU or headset run yet. | The headset already repeats a picture by itself, turned to the display pose. Sending it again costs a resample, an encode and a decode, and in the model a slot of the headset's two-frame queue that the next rendered frame then waits behind. Before keeping a rule that came with a first version, check what the other end already does. |

## Findings that changed our mind

1. **Frames "sent but not displayed" are duplicate timestamps, not drops.** On the headset, displayed + same-timestamp frames equal sent (End of Abyss 175 + 5 = 180 per 2 s). The headset skips a frame whose head-sample timestamp equals the previous one. **Corrected in 1.3.10**: it does not; the client replaces the queued picture with the newer one for the same timestamp (`EventHandler.swift`, "the very last imageBuffer for a given timestamp") and shows it at the next tick, reprojected from that timestamp's pose (the strobe test, `docs/PLAN_1_3_10_FINISH.md` F3/F4); only the client's timestamp-keyed statistics skip it, which made "displayed" read low. Cyberpunk and Dead Space produce 7-20% of them because the game reads its pose in bursts (interval p05 7.9 ms, p95 24.5 ms), so two reads fall inside one 10 ms tracking sample. Not fixable by a pick policy; the game side decides.
2. **ALVR's client predicts the head by `headset.max_prediction_ms`.** With 0 (left over from experiments) the client rotated frames by the whole 90-130 ms latency. The default is 100, the personal sessions use 150. This, not our pacing, explained "visibly worse than SteamVR" in one stretch.
3. **SteamVR + ALVR is the right reference, and it is not perfect.** Packet captures show perfect 90 Hz send spacing there (p95 11.7 ms) because the compositor re-presents on a miss, and 3.8% duplicate-timestamp sends. Same-scene totals: ours 117 ms against stock 107 ms; the game stage and the headset's vsync queue (about 20 ms, ALVR's client, identical in both) account for most of it.
4. **A standing queue costs a whole period, and only the game can drain it for free.** The in-order queue at a steady rate held about 11.7 ms between arrival and encode start. Dropping a frame on the host (`drain`) removes it at the price of a rendered frame; skipping one release of the game (the intake gate) removes it with nothing rendered lost. A single left-behind frame is not a standing queue (a late frame paired with an on-time one, both shown in order); three boundaries in a row are.
5. **Pose path is exact.** Follow-the-frames and follow-the-pose harnesses show every hop (client sample, host, shim, app, layer, decoded pixels) stamped with the pose the frame was rendered with, for ours and for stock.
6. **Averages hide the loading screens.** "Game ended" fps includes seconds of loading; judge steady windows (`encoder_stats` per 2 s).
7. **Lab and headset disagree about uplink timing.** The lab replays recorded head traces and uplink delays, which helped, but only the headset showed the in-order wait failing and the flash.

## How we measure

`harness/` (live, frames, pose_compare, stamp_check, baseline), `harness/simrig` (headset-less rig and judge), the debug session logs (`logs\debug\<time>`: `host_events.jsonl`, `client_frames.csv`, `client_graph.csv`, `gpu.csv`, shim logs); `tools/pacing_table.py` and `tools/pipeline_report.py` read fields the host no longer writes and were removed in the 1.5.4 cleanup. Stock reference stats via ALVR's websocket (port 8082, header `X-ALVR: true`). See [DEVELOPMENT.md](DEVELOPMENT.md) for the telemetry build flag.

## Still open

- Duplicate timestamps (5-10% of the Vision Pro's frames in heavy games, 20% in Dead Space): **displayed** since at least 1.3.10 (see finding 1, corrected), each reprojected from its own pose, so re-stamping them would fix nothing on the headset (re-checked against the 1.4 client source on 2026-11-20: the video pass rotates from the frame's pose to a fresh display-time anchor). The re-stamp stays parked (`exp/restamp-2026-10-13`). What remains open on the Vision Pro is the stale ticks of a clean stream (10-14 %, `docs/VISIONOS_TELEMETRY_LEARNINGS.md`), mostly not same-timestamp frames.
- Headset decoder queue regimes (12-15 ms against stock 3 ms) when a frame goes missing.
- Whether foveated or full-frame looks better at the same bitrate on the headset (unjudged).
- The Vision Pro's two queues, about 31 of 57-67 ms at 100 Hz (2026-11-25/26): a decoded frame waits about 10 ms for the client's render loop, then about 20.5 ms pass between the client's submit and the display. **The first is explained and solved in the experiment** (a standing second frame; the target pick takes 5 to 6 ms of it, see the 2026-11-26 campaign below; not released). The second did not move with any arm of the campaign.

- **Following a frame through 2.0 (lab, RTX 5090, mock headset, 2026-12-04; per-frame files of the runs under `harness/results/20261204T*`):**
  without generation (`e2e_openxr_probe`, 90 Hz, a trivial app) a frame costs 0.3 ms of compose (p95 2.7: the wait for the GPU), 0.01 ms across the
  IPC, 2.4 ms of encode (p95 4.4) and 0.01 ms into the send queue; the rest of its time on the PC is **the wait in the host's intake for a boundary:
  4.3 ms at the median, but 29 to 36 % of the frames stand a whole period behind another one** (mean 7.0 to 7.7 ms). Cause, from the code
  (`pipeline.rs` `on_boundary`): after one late frame the queue holds two and frames go out in order, a period late, until the gate skips a release, and
  the gate only acts once no boundary was empty for `AIRFRAMEXR_KEEPUP_BOUNDARIES` (30); with a late frame every 60 to 90 boundaries that is most of the
  time. **One experiment, two runs per arm: at 5 instead of 30 the standing share falls to 9-10 %, the mean wait to 4.9-5.0 ms, the headset's latency
  from 15.8-16.2 to 13.0-13.8 ms, and no frame is dropped by the drain (10-11 before); empty boundaries rise from 19-21 to 29-30 of about 1800 and the
  late-frame share from 1.0-1.1 to 1.6-1.7 %.** Not judged: a GPU-bound game (where the gate fired uselessly, 2026-10-13), a headset.
  With generation (x2, `e2e_fg_neural_small`, `pace_fg_on`): **in 20 of 24 runs of two days the rendered frame arrives 4.8 ms before a boundary at which
  the previous pair's rendered frame is still due, waits there (`fg_queued` on every pair), and its generated frame leaves 16 ms after its arrival, the
  frame itself 27 ms after** (x3: 20 and 38 ms). In the other regime (one run held it, three were mixed) the generated frame leaves 4.7 ms after the
  arrival and the frame 16.5 ms after, with 229 re-sent frames in 1800 outputs against 1. The head pose is not affected (every output is stamped and
  turned to a fresh sample: the headset's latency figure reads the same, 28-31 ms); the game's content, stick and controller input are one display
  period older in the first regime. Which regime the field runs in is not known (the release flavour has no per-frame file; the ledger has
  `fg_repeats`, not `fg_queued`). Open: whether the release can aim at the generated frame's boundary with a margin that holds.
  The lab plan for these candidates: [FOLLOW_THE_FRAME_LAB.md](FOLLOW_THE_FRAME_LAB.md) (nothing in it run yet).

- **Lab plan from the threading review (Codex, 2026-12-10, on 0bf75a2; its bugs fixed in 2.0.1, see docs/progress.md). Not run yet; on the
  builder, in this order, each step only if the one before calls for it:**
  1. **Where a late output's time goes** (instrumentation first). One record per boundary in the telemetry flavour: boundary id, game frame
     counter, the output's position in its pair (real, 1/2, 1/3, 2/3), pose timestamp, and on one clock (QPC) the worker's pickup, the end of
     the arrival wait (`AIRFRAMEXR_FG_ARRIVAL_WAIT_MS`, 4 ms past the boundary), pair ingest, the pose wait (its own 3 ms, which can start
     after the arrival wait), the turn readback, NVENC submit and completion, ALVR's queue acceptance. Today `encode_ms` leaves out both waits
     and the ingest. Written by the logging thread (`logsink.rs`), never from the workers, with a count of records lost; the intake and the
     clock must not write under their queue lock (`fate` does today, telemetry flavour only). Scenarios `e2e_avp_tradeoff_qpmap_fg_x2` and
     `_x3` (the shipped combination). Read p95 / p99 and the share over one period per output position: an average hides a first generated
     output that is always late. Then check the cost: the same scenario without the records, interleaved, `ab_report.py`.
     **Before it, what debug capture costs today** (the logging review, Codex, 2026-12-10): some trace writes run on the threads being timed (a
     late-vsync event's JSONL on the clock thread, the client-frame and graph CSVs on ALVR's threads, the telemetry mirrors under a shared lock
     on the intake, clock and encoder threads, the sent-frame mirror flushed every 90 rows on the encoder). One telemetry build, capture off and
     on alternated in one session, the same scenarios: encoder pickup latency, late display ticks, `fg_repeats`, trace drops, output bytes. Then
     the bounded trace writer above against it, and the release baseline apart (`harness/baseline.py`). In the same change: on debug off, close
     the files a debug session opened (the host's `host_pipeline.csv` / `_fates.csv` and the shim's `shim_frames_*.csv` keep being written
     until the process ends; a harness path given by `AIRFRAMEXR_PIPELINE_CSV` stays open), tested on / off / on: markers, file sizes during
     off, one header after on; and the shim's debug-folder poll (every 90 submissions on the game's thread, `SetDebugDir`) tests for an
     unchanged folder before it takes the file lock, so a submission never waits behind a debug file's flush.
  2. **If the pose wait dominates:** A/B a pose deadline capped at the boundary + one period - the measured remaining render and encode time,
     keeping the one-sample reserve, the owed-output sequence and the tracking-blackout recovery. Passes on fewer late outputs with no more
     `fg_repeats` or `fg_no_sample` (a shorter wait can itself cost a repeat on the headset).
  3. **Early hand-over at the shipped combination** (branch `perf-early-handover`, see the row above), then its x3 variant: compute the
     network's 1/3 point during the early ingest (reuse only for the same pair, time and orientation; drop it on a turn correction, a mode change
     or a menu; the 2/3 stays at output time). Arms alternated every 30 s in one session (the 2026-11-25 method), the 3080 Ti first (where the
     lab gained), then the 5090. Read late outputs per position, `fg.neural.runs_per_pair`, the speculative runs thrown away, and on a headset
     the repeated periods: only a headset decides a release (on the 5090 its queue hid the host's gain).
  4. **NVENC completion on a thread of its own**, only if 1. shows work for the next pair waiting between submit and completion. Constraints
     for a prototype: each submission owns its input / output slot, frame identity, pose timestamp, IDR and configuration; the pending work is
     bounded and drained before a reconfiguration or teardown; the Rust callback mutates a shared `LiveCtx` and the C++ path assumes the send is
     done when the encode returns; NVIDIA's threading model for D3D11 devices. Track the p99 frame age, not only the throughput.
  Kept as it is: the clock's 600 us spin margin (the review's laptop measurement, no load: p99 wake lateness 131-140 us at 600 against
  271-424 at 300 and 418-573 at 150, for 69-75 % fewer cycles at 300; a change would need a loaded game on a headset).

- **Two additions for the 3080 Ti run, from the Virtual Desktop survey (`docs/IDEAS_FROM_OTHER_STREAMERS.md` 7.3.1, 7.3.2; owner
  2026-12-13). They continue the numbering of the list above:**
  5. **NVENC options, measured.** Today's settings (P3, low-latency tuning, one pass, spatial AQ) were set by eye and never swept.
     - **Built (lab commits 63515a0 and f5e74e2 on `perf-lab-201`; not yet run on a GPU).** The quality bench's `nvenc` plan passes the
       encoder settings it did not pass before: tuning (high quality / ultra-low latency), multi-pass (quarter / full), AQ mode (off /
       temporal / spatial + temporal, the last a lab-only encoder value), spatial AQ strength (3 / 8 / 15; today the driver's),
       reference frames (1 / 4), weighted prediction.
     - **Arms.** At the shipped combination's size, each option alone against today's settings. Then at equal encode time, e.g.
       P2 + two passes against P3 + one pass: the owner expects two passes to cost latency unless traded for a lower preset or half
       rate. The preset varies here on purpose; every other scenario stays at P3.
     - **Under motion.** Each sweep runs four times, with the camera on top of the scripted head (`--bq-motion`): look (the script alone,
       up to about 30 deg/s), turn (fast head turns up to about 150 deg/s), pan (a 90 deg/s stick turn), walk (a 1 m/s strafe).
     - **The judge.** The bench's own number (display-space luma PSNR, every 10th frame) cannot see clarity, perceptual masking or
       anything over time, so it does not decide. Each configuration's stream comes back with the encoder's input of the same frames,
       dumped once per sweep. `harness/nvenc_sweep.py` scores the decoded frames on the luma: XPSNR (weighted by local detail and
       motion), VMAF, SSIM, PSNR with its worst 5 % of frames, temporal PSNR (flicker, pumping) and the edge energy kept and added
       (clarity).
     - **Calibration first.** Each metric is checked against what the owner's eye already decided: spatial AQ clearer than temporal AQ,
       AQ on better than off. Only the metrics that agree rank the rest; the side-by-side clips (today | option, at full rate) give the
       eye the last word.
     - **Pass bar.** Better than today in every motion at equal encode time, or the same quality cheaper. A winner goes to the 5090 for
       latency, with a headset.
  6. **Frame generation across snap turns and teleports**, no new code.
     - **Runs.** `harness/fg_judge.py --pans 900,1800` (about 20 and 40 degrees across a 22.2 ms pair) and `--walks 50,100` (a 1 to 2 m
       jump), edge and neural (`--env AIRFRAMEXR_FG_JUDGE_NEURAL=1`).
     - **Caveat.** The pan's truth is the midpoint of a continuous turn, while a snap's truth is one of the two frames: read each
       synthesis against hold (repeat B) and look at the montages.
     - **Read.** Edge falls back to the still frame beyond `motionLimit` (0.10 of the eye width). If neural scores below hold there,
       the candidate is the same fallback for neural, judged again before any build.

## Future work on the ALVR visionOS client (why re-stamped frames tremble there and not on the Quest)

Observations, 2026-10-13 night (Cyberpunk intro, same host build, A/B by the user): shim-side re-stamp (nearly every frame stamped with the
newest sample and rotated to it) clean on both headsets; host-side stamping (only duplicates re-stamped, with the oldest sample newer than the
last sent) clean on the Quest 3, a mild tremble on the Vision Pro without the rotation and a strong one with it. The lab finds the host's
geometry exact; the simrig is clean in all modes. So the difference is in the client, not in the streamer.

What the two clients do differently. The Quest runs ALVR's Android client: the OpenXR runtime reprojects every frame from the pose the frame
declares (looked up by its timestamp) to the display pose, so any monotonic, real timestamp is fine. The visionOS app is a separate Swift
codebase rendering through Compositor Services: the display time, the device-anchor timestamps and the final reprojection belong to Apple; the
app's only lever is the device anchor it attaches to each drawable, and the timestamps on the wire are the client's own convention (they jitter
by tens of ns and must match exactly, see finding "predicting a missing head sample").

Hypothesis that fits all five observations: the visionOS client compensates the frame's declared pose less than a full per-frame
reprojection, so what matters is how close and how *steady* the declared pose is relative to the display pose. Shim-side stamping keeps
the staleness constant (every frame at the newest sample): clean. Host-side stamping alternates between the real render sample and the next
one, so the staleness jumps frame to frame: a mild tremble even with the picture unchanged. Rotating the picture to a pose the client does not
fully compensate turns the alternation into a strong tremble. A second feedback path: the client predicts its anchor query ahead by the
server's reported latency, and the stamp shortens the measured game stage, so the prediction horizon moves with the stamping mode.

What to check in the client source before changing anything:
1. Where the drawable's `deviceAnchor` comes from: the pose history keyed by the frame's timestamp (full compensation) or a fresh query at
   present time (none). If it is a fresh query, use the stored anchor; the shim-side re-stamp then becomes correct for the Vision Pro as it
   already is for the Quest.
2. How the prediction horizon is computed from the reported latency, and whether a change in the game stage moves it per frame.
3. Whether the per-sample timestamp the client sends carries the anchor's own time, so Compositor Services can extrapolate from it, or a
   client-side value with no relation to the anchor.

What the recorded sessions can and cannot tell: `client_frames.csv` of the Quest stamp-on run against the Vision Pro stamp-on run
(frame interval, decoder queue, vsync queue per frame) separates a display-timing reaction from a pose problem; it cannot show which pose
the client displayed with. The expectation is "pose problem" (the cadence was the same in all three host-side modes while the symptom scaled
with the rotation).

Plan when the client is recompiled: bring the shim-side path back from `exp/restamp-2026-10-13` first (clean on both headsets), then the
host-side one only if the shim-side wait's arrival jitter still matters.

## Branch fg-performance (2026-10-16): four changes from the latency and GPU-time assessment

Measured basis (RTX 5090, Vision Pro 100 Hz, nights of 2026-10-15/16): a GPU-bound game keeps 2 to 3 frames in its render queue (20 to 56 ms,
`fg_uncapped.csv` now - newest); the host's own GPU share per output is small (flow 2.2-3.3 ms of timeline, synthesis 0.4-1 ms, FFR + encode
about 3 ms, a copy about 50 us at 45 MB); the headset's tracking samples miss 1-2 % of boundaries (up to 13 % in the lab, where the phase is
random per run). Bandwidth is not the lever, serialization and queue depth are.

1. **REMOVED 2026-10-17 (never engaged on any headset: virtualdesktop-openxr calls WaitToBeginFrame right before the submit, so there was nothing to hold; the setting, tick, IPC field and lab A/B scenarios are gone, IPC v30).** Just-in-time release (`ipc.h appPacingJit`, settings `video.game_pacing` jit | queue, default jit; `--game-pacing`, `AIRFRAMEXR_GAME_PACING`).
   The shim's queue throttle let the game start a frame while one was still on the GPU, so a GPU-bound game ran 2-3 frames ahead. Now the
   release is also held until the newest submitted frame is predicted to finish on the GPU (last GPU completion + frames pending x the EMA of
   the GPU time per frame, measured from the per-slot GPU-done events) minus the app's CPU time envelope (release -> submit) and a 1 ms lead:
   the frame the app starts reaches the GPU as it frees up, one frame in flight, no idle GPU. With the GPU idle nothing is held. The shim's
   pacing line reports `pacing just-in-time (holds N, mean X ms), app cpu, gpu ms/frame`. This is what the manual fps cap approximated.
2. **Flow only without vectors** (`FrameGen::computeFlow`): the optical flow of a pair is computed by the first render that has an eye without
   game vectors, not at ingest; with vectors for both eyes the two preparation passes and the engine are skipped (`gen.flow_skipped`), zero
   flow and maximum cost are bound so the flow path falls back to the crossfade where a vector does not decide.
3. **Tap copies retired by GPU completion** (`NgxTap::GpuDone`): a replaced or dropped shared copy is freed when the frame after its last use
   completed on the GPU (the shim's GPU-done event, which for a D3D12 game sits after the runtime's fence wait on the game's queue), the 3 s
   age limit stays as the fallback. Deterministic where the timer was a guess.
4. **Predicted sample on a miss** (removed 2026-10-16 evening): a boundary with no tracking sample within the wait stamped the output with a
   pose extrapolated one period past the last timestamp. The lab showed it as TREMBLE under a turn (its viewer matches poses by exact
   timestamp); the headset showed jitter with it on (user, 2026-10-16: "it induces jitter"). Removed with its setting, tick and live
   command. The cause of the misses was found instead, see "Headset night 2026-10-16" below.

Lab A/Bs. Item 1 needs a GPU-bound app: the `fps:lo:hi` scenarios are a CPU busy-wait (a CPU-bound game, where the rule correctly holds
nothing), so `gpu_unc` / `gpu_unc_queue` / `gpu` / `gpu_queue` drive the probe with 2 ms of CPU and 50 x 128 MB GPU copies per frame
(3080 Ti: 13 ms of GPU, 72-78 fps, GPU 91-96 %). Measured per frame from the shim's own release and publish times:

| pacing | release -> GPU done (p50 / p95) | frames in flight at the host (p50) | content lag | app fps | holds |
|---|---|---|---|---|---|
| queue throttle | 28.0 / 34.3 ms = 2.0 game periods | 34.1 ms | 58.5 ms | 72 | none |
| just in time | 16.2 / 21.4 ms = 1.2 game periods | 22.6 ms | 45.8 ms | 71 | 4497 of 4673 releases, 12 ms each |

Same frame rate, one game period less in the queue, 12-13 ms less content lag at 13 ms frames (it scales with the frame time: Carma's
25 ms frames would give back about 25 ms). Generation off, the same app: 25.0 ms (queue) against 15.0 ms (just in time), 80 fps either way.
The full scenario suite is the regression gate (2026-10-16: every verdict equal or
better than before with items 1-3 in, flow skipped on 100 % of vector outputs). Headset check: the shim pacing line's holds and `app cpu` / `gpu` numbers, the
`frame generation perf` line's in-flight proxy, and the feel against the 2026-10-15/16 recordings.


## Headset night 2026-10-16: the regression and the tracking-sample rule

Every mode of the build above (rates 1/3 and 1/2, auto, just-in-time or queue pacing) was judged inferior to the night before on the
5090 + Vision Pro. The logs (`logs/debug/20261016-174349`) gave the mechanism:

- The headset sends one tracking sample per display period (90 Hz, exact on its own clock) and Wi-Fi delivers them bunched: at the host,
  with no game running, the spacing between samples was p50 11.0 ms, p95 18-20 ms, max 23-38 ms, and 25-30 % of the gaps were over
  15 ms (night 1 on the 15th: p95 16.3, 17 % over 15 ms; so the character is the headset's, the degree the evening's).
- The pipeline stamped each output with the newest sample newer than the last sent frame and waited up to 3 ms for one. Taking the
  newest sample as it lands leaves nothing for the next boundary, which then depends on the next sample arriving within 3 ms: 15-30 % of
  the boundaries waited (mean 2.6 ms) and 7-14 % found none and were skipped (`no_sample` 12-24 per 180 boundaries at 1/2, 11-33 at
  1/3; 94-168 during a UEVR shader compilation that starved the receive thread).
- The rates commit of the morning (879094b) had made a skipped synthetic output dropped rather than delayed (the lab's 1/3 case): on
  the headset each miss became a frozen frame and then a double step (the rendered frame right after the repeat), where the night
  before each miss was one repeat with the pattern sliding a boundary. At 1/2 the generator produced 396 synthetic frames for 424
  rendered ones in 10 s, at 1/3 505 for 570 owed; the stream ran at 79-85 fps against a 90 Hz display.
- The predicted-sample tick (item 4) removed the skips (0-1 per 180) at the price of 70-141 predicted stamps per 180: jitter.
- Not the cause: the just-in-time release held nothing in the UE games (their CPU time, release to submit, 25-46 ms, exceeds their GPU
  time, so the rule has nothing to hold); the lazy flow and the tap lifetime left no trace (0 errors, vectors used on 100 % of eyes).

Fix (same evening): one sample in hand (`fg_pick_sample_now`: when two samples at the display cadence are waiting, the older one is
stamped and the newest kept for the next boundary; a miss then needs a sample a whole period late), the delayed output is back for the
rare miss, the predicted sample is gone, and the misses are logged (`frame generation samples` line, game summary). A side finding on the
shim's frame cost: `PendingFrame.releaseS` took the last release at compose time, which for a pipelined engine (UE submits frame N after
frame N+1's release) is the wrong release; the cost read 2 ms at 1/3 and Auto stepped up on it. The releases are now queued and matched to
the frames in order. For a pipelined engine the cost (release to GPU done) is then about two of its frame intervals, which is its real
latency; Auto's step up compares it with the next budget and will not fire for such engines (conservative), the step down on repeats is
unaffected.

## Headset night 2026-10-16, later: the fix verified, the just-in-time A/B, the frame cost at 1/3, Auto by trial

Session 20:38-21:11 on the 5090 + Vision Pro after the user changed the Wi-Fi channel (the 17:43 session had also suffered an exceptional
neighbour's interference, confirmed with stock ALVR; the analysis above stands, its mechanism was in the counters). User verdict on f2ec33a:
"yesterday's performance was restored or enhanced"; Valor Mortis and Carma need 1/3 to be smooth; just-in-time pacing a modest plus.
Per run (`logs/debug/20261016-203858`, `-205821`; client_frames.csv, first 8 s skipped; latency = the client's total; repeats over the
whole run, level loads included):

| run | game / stream fps | missed display periods | repeats per 100 outputs | client latency p50 / p95 ms |
|---|---|---|---|---|
| Valor Mortis 1/2, just-in-time | 43.1 / 98.1 | 2.7 % | 15 | 57.1 / 67.1 |
| Valor Mortis 1/2, queue | 42.6 / 97.7 | 2.7 % | 17 | 66.6 / 67.2 |
| Valor Mortis 1/3, just-in-time | 32.8 / 99.4 | 1.2 % | 7 | 67.0 / 77.1 |
| Valor Mortis 1/3, queue | 33.3 / 99.1 | 2.2 % | 5 | 67.0 / 67.2 |
| Carma 1/3, just-in-time (Auto) | 31.8 / 98.7 | 2.1 % | 9 | 67.0 / 77.0 |
| Dead Space, Auto 1/3 -> 1/2 -> 2/3 | 49.4 / 99.4 | 1.2 % | 0 | 67.0 / 67.2 |
| Lies of P, Auto 1/3 -> 1/2 -> 2/3 -> 1/2 | 53.2 / 98.9 | 1.4 % | 4 | 67.0 / 77.1 |
| Callisto Protocol, generation off | 69.2 / 69.2 | 31 % | - | 86.9 / 97.0 |
| Valor Mortis, generation off | 39.1 / 39.1 | 52 % | - | 87.1 / 97.1 |

- **The tracking-sample rule works.** Boundaries skipped for want of a sample: 0.6-2.4 % per game (80 of 3 400 at Valor Mortis 1/2)
  against 7-14 % in the 17:43 session, with the same bunched tracking (p95 14-18 ms, 7-25 of 200 gaps over 15 ms). The stream runs
  above the display rate (94-99 fps of 90) because a delayed output and the next boundary's own go out together: the client shows one.
- **Just-in-time pacing**: at 1/2 the client latency is one display period lower (p50 57 against 67 ms) at the same fps and the same
  missed periods; at 1/3 no gain (both 67, the p95 one period higher with it). The shim's line reports holds 0 in both UE runs, so the
  gain at 1/2 is not from the hold itself (open; the release lands differently relative to the submit, see the cost readings below).
- **The frame cost cannot judge a faster rate.** At 1/3 every game read p95 5-10 ms with "app cpu 0.5 ms" (the envelope's floor: the
  frame is composed within 0.5 ms of the release it is matched with, so release -> GPU done is the tail of GPU work already queued, 4-9
  ms), at 1/2 with queue pacing 41-47 ms (cpu 22-27, gpu 17-19: two frame intervals, the standing queue), with generation off 14-22 ms
  of CPU. Which release a UEVR game's frame belongs to depends on the rate and the pacing mode (xrWaitFrame right before xrEndFrame is
  the likely order; unverified, a per-frame trace would tell). Consequence tonight: Auto stepped Valor Mortis and Carma 1/3 -> 1/2 on
  "cost 7 ms under 80 % of 20 ms" and back 5 s later on repeats 10.7 %; Mortal Shell 2 and Lies of P reached 2/3 and came back to 1/2;
  Dead Space held 2/3 (49 fps). End of Abyss reached 1/2 in 27 s before the user quit; it renders near 90 fps without generation, where
  generation off is the right level: not a level Auto had.
- **Three step downs were the game's stalls, not the rate's** (user: "for some games like Callisto Protocol the gain is hard to see").
  Callisto held 1/2 (frame interval p50 20.0 ms, p95 21.5 against the 22 ms cap, repeats 0-1 per 2 s for 24 s) and was sent back to 1/3
  by a 4 s stall in which the shim released 6 then 0 frames per 2 s (184 and 75 repeats): a hitch of the game, read as 5.8 % repeats
  over 5 s. Lies of P at 2/3 the same (releases 38, 0, 0 per 2 s; 136, 200, 54 repeats). And every game that started at a remembered
  1/2 (End of Abyss, Lies of P, Callisto) was stepped down within 5 s by its loading burst (58-111 repeats while the shim's release
  counter had just reset). Valor Mortis and Carma at 1/2 were genuine: 16-43 repeats in every 2 s window with the game delivering 82-87
  frames, frame interval p50 23-26 ms against the 22 ms cap. So Callisto sat at 1/3, rendering 30 fps where it can render 69: little to
  gain over no generation. Fix in the controller: a step down needs 3 of the last 5 seconds with repeats over 5 % while the game
  delivers at least a quarter of the frames the level expects (shim releases); seconds in which it does not count neither way; 15 s of
  grace after a game start. Each false step down had also counted as a failed trial, doubling the dwell.
- **Auto redesigned (this commit): the trial is the measurement.** Levels 1/3, 1/2, 2/3, off; down on what the stream shows (repeats;
  with generation off, display periods without a frame); up by trying the next level after a dwell with no repeats, back within 5 s if
  it does not hold; a failed trial doubles the dwell, the third settles the game (remembered). docs/FRAME_GENERATION.md "Auto".
- **Pose match by display time fails almost everywhere**: the shim's "no pose for display time" counter reads 850-900 of 900 frames at 1/3
  for every game and at 1/2 for all but Valor Mortis (131 and 0 of 900). Not 1/3-specific as first thought; the fallback (the newest of the
  tied poses) is in force nearly always. Open: what VDXR stamps as SensorSampleTime against what the shim records per pose.

### Second Auto session the same night (21:54-22:25): manual 1/3 "felt smoother", End of Abyss at generation off

User: manual 1/3 felt smoother than Auto on The Darken and Valor Mortis; End of Abyss "generates close to 90 fps", what did Auto decide.
The phase table (client_frames.csv, split at every level change):

| game, phase | duration | headset missed periods | client latency p50 ms |
|---|---|---|---|
| Valor Mortis 1/3 (Auto, after the trial) | 49 s | 2.0 % | 66.9 |
| Valor Mortis 1/2 trial | 6 s | 1.7 % (host repeats 12.5 %) | 66.9 |
| Valor Mortis 1/3 by hand | 127 s | 1.7 % | 66.9 |
| The Darken 1/3 (Auto) | 46 + 68 s | 1.9 / 1.8 % | 67.0 |
| The Darken 1/2 trials (two) | 6 s each | host repeats 18-23 % | 67.1 |
| The Darken 1/3 by hand | 117 s | 1.9 % | 67.1 |
| Callisto 1/2 trial | 27 s | 2.0 % | 57.1 |
| End of Abyss 2/3 | 26 s | 3.7 % | 67.0 |
| End of Abyss generation off (second trial, held) | 399 s | 14.0 % | 86.9 |

- **Manual 1/3 and Auto at 1/3 are the same stream** (missed periods 1.7-2.0 %, same latency). What the user felt is the trials: each
  one is 6 s of 12-23 % repeats, and Valor Mortis, Carma and The Darken each paid one or two per session without ever settling, because
  the failed-trial count lived in the session while the doubled dwell was remembered. Now the dwell carries the count (the third failure
  settles the game for good) and a young trial is judged on 3 s, so a wrong level costs 3-4 s.
- **Callisto held 1/2 for 24 s** (frame interval p50 20.0 ms, repeats 0) and was stepped down by a 0.4 s hitch (frame interval max 407 ms)
  that spread 63 repeats over 3 seconds: 3 of 5 failing. Hence 4 of 5 now.
- **End of Abyss: Auto chose generation off and the headset says that was wrong.** The host streamed every rendered frame (91.3 fps) and
  its own count saw no periods missing, but the headset repeated 14.0 % of its display periods for 399 s, with 87 ms of latency (a
  free-running game queues at the client), against 3.7 % and 67 ms at 2/3. The off level is now judged on the headset's per-frame
  statistics (frames displayed, periods repeated), which would have sent it back to 2/3 within 5 s. Whether 2/3 also *feels* better than
  off there is the user's call; the numbers say so.

### Third session the same night (22:43-23:19): Unity games, DLSS vectors, the 2/3 level at length, Zelda's menu

User followed the blind-spot list: Dead Space and Callisto at 2/3 by hand (just-in-time ticked), End of Abyss at 2/3 for 10 min, Unity
titles (Mouse: P.I. For Hire with the OptiScaler fork, Gunman Contracts native with DLSS, End of Abyss), Silas, and Zelda Breath of the Wild
through Cemu + BetterVR (Vulkan). Phase table (client_frames.csv):

| game, level | duration | headset missed periods | client latency p50 |
|---|---|---|---|
| Dead Space 2/3 | 121 s | 2.4 % | 67.0 ms |
| Callisto 2/3 | 67 s | 2.6 % | 67.0 ms |
| End of Abyss 2/3 | 608 s | 1.6 % | 67.0 ms (off the night before: 14 %, 87 ms) |
| Mouse 2/3 (Auto, two off trials inside) | 172 s | 4.3 % | 66.1 ms |
| Silas 2/3 -> 1/2 (Auto) | 152 s | 2.8 % | 66.2 ms |
| Gunman Contracts 1/2 -> 2/3 (Auto) | 185 s | 3.0 % | 66.3 ms |
| Zelda (Cemu) 2/3 -> 1/2 -> 1/3 (Auto) | 78 s | 7.0 % | 66.4 ms |
| Zelda (Cemu), generation off | 36 s | 28.2 % | 76.1 ms |

- **2/3 holds for 10 minutes** on End of Abyss with 1.6 % missed periods; the per-game memory now says "two_thirds" for it.
- **Just-in-time never engages, in any engine.** Dead Space (Frostbite), End of Abyss (Unity), Callisto (UE): holds 0, 0 and 2 in 8 000+
  releases, and the shim's "app cpu" sits on its 0.5 ms floor for all of them, UE and Unity alike. So the "frame submitted right after its
  release" pattern is not UEVR's: it is where virtualdesktop-openxr calls ovr_WaitToBeginFrame for every OpenXR app, right before the
  frame's submit. The shim never sees an app's frame start and the just-in-time rule has nothing to hold. The setting is inert; the gain
  measured at 1/2 the night before came from elsewhere. A real frame-start hold would have to live in the OpenXR layer (xrWaitFrame).
- **DLSS vectors**: Mouse (OptiScaler fork `dxgi.dll`, one DLAA stream 2560x1440, dx11): 3 274 evaluates, 0 copy failures, vectors used on
  three eyes in four (`used_eyes` 6 965 for 4 527 frames), the flow engine still ran for the eye without them (`flow_skipped` 0). No A/B
  without vectors in the logs, so no claim of improvement. Gunman Contracts: the fork attached but saw **0 DLSS streams and 0 evaluates**
  in 3 min: the game's DLSS does not pass through it (Unity's NGX plugin loads its own path, or DLSS was off in the game). Vectors did
  not work there.
- **Auto tried generation off on Mouse, Silas and Gunman** (55-64 fps at the 2/3 cap) and the headset sent it back each time within
  4-7 s (9-28 % periods repeated): the client-side verdict works, but each try is a visible 4-7 s hiccup for a game that obviously
  cannot hold 90. Gate added: the off trial needs the game to fill the 2/3 cap (at least 93 % of 66.7 releases per second) for the
  whole dwell.
- **Zelda's menu / world oscillation** (BetterVR, Vulkan): the mod renders the inventory and the scope as a single quad layer with no
  projection layer. Such frames go through the pipeline as **passthrough** (sent as they are, 60 per 2 s in the menu), but the generator
  kept the last world frame as its held frame, and every boundary without a new arrival re-sent it rotated to the head ("repeat"): the
  stream alternated menu quad, stale world, menu quad (`passthrough 100` and `repeats 100` per 2 s window, `same_ts 52`). Without
  generation the quad frames simply stream. Auto then read the repeats as the rate failing (2/3 -> 1/2 -> 1/3, "99.4 % repeats").
  Fix: a passthrough frame drops the held frame (nothing to repeat until the next projection frame).

## Quest 3 session 2026-10-16/17: the host paced at 241 Hz

First Quest 3 session on the frame-generation build (logs/debug/20261016-234945). User: "frame generation creates a lot of artifacts, and
even pacing issues", not solved by DLSS vectors off or the pacing setting; Dead Space without generation was perfect.

The cause was the host's, not the headset's. The display-rate estimator (`vision::RateEstimator`, `--no-follow-rate` to disable) infers the
client's display period from the spacing of its tracking samples, built for the Vision Pro, which sends one sample per displayed frame (it
is how the host follows the AVP's 90 / 100 Hz switch). The Quest 3 tracks at 270 Hz (gap p50 3.67 ms) whatever its display rate. The
estimator dropped gaps under 4 ms and took the median of the rest: 4.1 ms, "client display rate 241.2 Hz: host clock follows it", three
minutes into the session. From there every boundary, budget and pattern ran at 241 Hz: 139-242 frames per second streamed to a 90 Hz
headset (Valor Mortis 1/3: 30 030 streamed in 3m35s), Auto's budgets read 8.3 ms at 1/2 and 6.1 ms at 2/3, "the game does not hold a third
of the display rate", the headset repeated 7-16 % of its periods and received two or three frames per period: the artifacts. With
generation off the host streams the game's own frames and the clock does not matter, hence the clean Dead Space.

Fix: a cadence is only followed when it is within 3 % of one of the refresh rates the headset declared at the handshake (ALVR's client
capabilities, `supported_refresh_rates`: Vision Pro 100 / 96 / 90, Quest 3 72 / 80 / 90 / 120; a generic list of display rates is the
fallback before the handshake has been seen); otherwise one line, `client tracking cadence 270.0 Hz is none of the headset's refresh rates
(72 / 80 / 90 / 120): several samples per frame, host clock stays on the nominal 90.0 Hz`, and the nominal grid stays. The estimator's floor is 2 ms so the Quest's true cadence is what gets judged. Not a headset exception: a sanity check
on an inference. The Quest findings of that night are void; the headset needs a new session on this build before anything is said about
its artifacts. Separately, the eye-height override (made for the Vision Pro's unreliable floor estimate) displaced the user in Valor Mortis
on the Quest, which reports its floor correctly: the launcher now greys the knob out and hands the host 0 (the headset's floor) for any
headset that is not an Apple one; the saved value stays for the Vision Pro.

## 2026-10-17: the Auto controller removed, game profiles in the launcher, the frame cost gone

Quest 3 session on the corrected build (logs/debug/20261017-003318): the display-rate guard held (`client tracking cadence 270.1 Hz is
none of the headset's refresh rates`), the stream stayed at 86-89 fps. Auto still lost to the user's hand: Valor Mortis started "at third,
settled" from the Vision Pro's memory and never tried 1/2, which it holds on the Quest (39 fps by hand); Carma's inherited 80 s dwell outlived
the run; Dead Space reached "off" and the Quest repeated 10 % of its periods there, as the Vision Pro had on End of Abyss. Decision (user):
the engine does not change the level during a run, ever; it records one honest line per run (games.json: headset, level, fps, the headset's
repeated share as the median and 90th-percentile 10-second window) and the launcher proposes from the records ("Recommended" tick, greyed
slider, nothing proposed without a record). The shim's frame-cost readout (release to GPU done, CPU / GPU envelopes, IPC fields, headroom
line, launcher text) is gone with it (IPC v31): it never measured a capability. Recenter: a generic host command, sent by the launcher at
game start for non-Apple headsets (Valor Mortis started facing the room's forward on the Quest).

## 2026-10-17, 02:30: the phase margin (3 -> 7 ms), found through the debug tick

The user felt Valor Mortis at 1/3 smoother with debug logging on than off, and said so. The counters agreed with neither feeling until the
client data was compared: with debug on every frame left the host 4.6 ms later in its display period (encode p95 9.0 ms against 4.3, send
after tick 8.6 ms against 3.9), arrived later at the headset, waited 3 ms longer in its decoder queue (p50 10.8 against 7.3-8.5) and almost
never missed its tick (0.5 % repeated periods against 1.2-2.3 % in the earlier runs), at the same measured latency (67 ms p50: the headset
displays at its next tick either way). The phase lock had been aiming the earliest arrivals 3 ms before the render tick with an arrival
spread of 8 ms, so a share of the frames landed after the tick and were shown a tick late: that is the "lower performance" of the evening.
`AIRFRAMEXR_PHASE_MARGIN_MS=7` with debug off reproduced the cure by hand ("visual frame generation aspect was MUCH BETTER"); the default is
now 7 ms. Open: why debug mode costs 5 ms per frame (the CSV writers are buffered; the NVML sampler or the event writer are the suspects).

Same margin with generation off (checked right after): the phase lock's arrival spread is 7.9-9.0 ms without generation (End of Abyss 372
evaluations, Cemu, Gunman Contracts) and 8.2-9.5 ms at every level with it, so the spread is the host-to-headset path (encode variance and
Wi-Fi), not the interpolation, and one default serves both. **Deep dive to do (counter-intuitive, the user's words):** the arrivals cover
8-9 ms of a 10 ms period, nearly all of it, so a margin can only move the cluster, never shrink it; a frame will be late whatever the margin
unless the spread itself comes down. What makes it: the encode's own variance (p95 4.3 ms, max 6-7), the send's position in the period, the
network's jitter (the tracking samples show the Wi-Fi bunching: p95 11-18 ms for a 10 ms cadence), the headset's decode. Measure each leg
on one night (debug on costs 5 ms per frame, so that bug comes first), then decide whether a send-side change (a fixed send phase, a
smaller encode variance) can narrow the cluster so the margin can come back down. The 3 -> 7 ms change buys smoothness with the headset's
own latency quantum; the deep dive is about buying it for nothing.

## 2026-10-23: a GPU-bound game at the 1/2 cap (the Gears of War case), OFXR-Bridge's pacing ideas tried in the rig

Headset (5090, Vision Pro at 100 Hz, so 1/2 = 50 fps): Gears renders 36-50 fps, GPU 94-99 % at the power cap, and frame generation is
"sometimes perfect, sometimes bad", switching after a hiccup or a graphics change. None of the host's or headset's numbers followed the
user's impression; the encoder's reference frames were not the cause (docs/FG_REFERENCE_FRAMES.md). OFXR-Bridge's active fork
(djules75/OFXR-Bridge, 0.2.13-0.2.14) describes the same symptom ("the release moment was wherever the session landed") and fixes it with a
closed loop on the release phase, a one-refresh buffer ("Prefer FPS over latency") and display-time placement of generated frames.

Rig (3080 Ti, `harness/simrig` scenarios `gpu_fg` / `gpu_fg_spikes`, `SIM_GPU_COPIES` = the GPU load, stream 3520x1600 at 100 Hz):
- The edge reproduces: 60 copies 50.0 fps SMOOTH; 66 copies 48.9 fps, 2 % repeats; 70 copies 45-47 fps, JUDDER, 5-10 % repeats. Near the edge the
  app moves between ~48 and ~49.7 fps at the same load within one run (late releases 95 % vs 70 %). The last ~20 s of every run read good
  whatever the setting: an end-of-run artefact of the rig, not a state change.
- In the slow state the app's frame is released ~20 ms before the previous one is GPU-complete: release -> done = 40 ms = two game periods
  for a ~20 ms GPU frame. The 50-90 ms envelopes seen on the headset are that queue.
- Capping the running-start lead below one game period (so the release can never be "already past"): no effect at all, the app itself
  asks late (GPU-bound). Not kept. A release held until the previous frame is done is the just-in-time pacing removed on 2026-10-17
  (VDXR calls WaitToBeginFrame right before the submit).
- Our own GPU cost: at 7104x3200 on the 3080 Ti synthesis 2.3 ms and flow 4.1 ms per generated frame (flow mostly on the optical-flow
  engine). Flow scale 0.25 instead of 0.5 cut flow 2.2 -> 1.6 ms and changed nothing else (49.2-49.3 vs 48.8-49.4 fps, same repeats).
- A one-refresh buffer cannot help a game below the cap: two outputs per game frame at 47.5 fps are 95 per 100 refreshes, the rest are
  repeats whatever the buffer. What helps is placing each output at its content time: the uncapped mode.

| 3520x1600, 100 Hz | fixed 1/2 | uncapped |
|---|---|---|
| 70 copies (game 45 fps, under the cap) | JUDDER, frozen 10.2 %, repeats 10 % | SMOOTH, frozen 1.8 %, repeats 0.2 %, lag 70 ms |
| 60 copies (game holds the cap) | SMOOTH, frozen 1.2 %, step_cv 0.23 | SMOOTH, frozen 1.2 %, step_cv 0.46, lag 62 ms |

Fixed 1/2 is better while the game holds the cap (even steps, no content lag), uncapped clearly better when it cannot: the 2026-10-15
headset verdict again. A game swinging around the cap (Gears at 100 Hz) sits on the line; next is a headset A/B of uncapped
(`video.frame_gen_rate: "uncapped"`, optionally `frame_gen_cap_fps`) against 1/2 on the same section. (Not done: the uncapped mode was removed in 1.5.0, docs/FRAME_GENERATION.md "Rates"; a game that cannot hold x2's cap goes to x3.)

## 2026-10-23: the game's frame start was never gated (VDXR's own running start)

Every attempt to hold the game at frame start (the shim's GPU throttle, the just-in-time release of 2026-10-16, the lead cap tried in the
rig) reported the same thing: holds 0, app CPU on its 0.5 ms floor, the layers already waiting when the shim released. The cause is in
virtualdesktop-openxr, not in the shim. Its async submission thread calls the shim's `ovr_WaitToBeginFrame`, but the game's `xrWaitFrame`
does not wait for that call to return: `waitForAsyncSubmissionIdle(m_useRunningStart)` wakes the app at the earlier of "the shim released"
and "one display period minus 2 ms after the previous release" (VDXR's running start, `session.cpp`, on by default). So in every GPU-bound
game, at every generation rate, the CPU side ran a frame ahead of the release, the frame was submitted before the shim's throttle could look
at the GPU, and the render queue sat at 2-3 frames. The rig's per-frame trace shows it directly: `xrWaitFrame` returned 10-13 ms before the
shim's release of the same frame, and `xrWaitFrame` blocked 8.5 ms per frame = the 10 ms period minus VDXR's 2 ms, not the shim's schedule.

VDXR reads `quirk_disable_running_start` (DWORD under `HKLM\SOFTWARE\VirtualDesktop-OpenXR`), so the A/B needed no code: the same host, shim
and probe build (0.6 branch, 3080 Ti, stream 3520x1600 at 100 Hz, 40 s runs, `SIM_GPU_COPIES` = the GPU load):

| scenario | VDXR running start (stock) | off (xrWaitFrame waits for the shim's release) |
|---|---|---|
| gpu_fg, 70 copies (GPU-bound under the 1/2 cap): app fps | 46.2 | 46.5 |
| frame start -> GPU done p50 / p95 | 55.1 / 66.2 ms | **41.8 / 50.4 ms** |
| xrWaitFrame returned before the shim's release (p50) | 12.3 ms | 0.0 ms |
| release -> submit (the app's CPU work after the release) | 0.1 ms | 2.3 ms (the probe's real CPU time) |
| host repeats / motion | 7.5 % JUDDER frozen 8.1 % | 6.9 % JUDDER frozen 7.4 % |
| gpu_fg, 60 copies (holds the cap): fps, start -> done p50, motion | 50.0, 22.4 ms, SMOOTH 0.9 % | 49.9, 25.2 ms, SMOOTH 1.3 % |
| gpu, 70 copies, generation off: fps, start -> done p50 / p95 | 55.1, 46.5 / 56.5 ms | 55.1, **35.9 / 45.3 ms** |

One display period less between the game's frame start and its GPU completion (13 ms at the cap, 11 ms free-running), same frame rate,
same repeats, same verdicts; the 60-copy pair is within the run-to-run noise (yesterday's 60-copy runs read 34-38 ms with stock VDXR, so the
22 ms stock run was a lucky phase). The pose a frame is rendered with is read at `xrWaitFrame`, so this period comes straight off the
pose-to-photon latency. What remains (42 ms for a 21 ms GPU frame) is the shim's own rule, "at most one frame still completing on the GPU
at the release": double buffering, two GPU frames when the GPU is the bottleneck. The just-in-time hold removed on 2026-10-17 (release when
the previous frame is predicted done, minus the app's CPU time) was built for exactly this and was inert only because of the early wake; it
is the next candidate, now that a release is a frame start (the 0.6 plan, archived).

Verified with the patched DLL and the registry at stock: gpu_fg 70 copies 42.1 / 51.0 ms, gpu 70 copies 36.6 / 46.0 ms, xrWaitFrame returning
at the release in both. Shipped as VDXR patch 5 (`tools/remote/build_vdxr.ps1`): running start off by default; `ovrshim_vdxr_running_start` = 1 in the same registry
key restores VDXR's behaviour for an A/B. Metrics script of the A/B: the shim's per-frame CSV (`t_release`, `t_submit`, `t_publish`) joined with
the probe's `app_timing.csv` on the display time.

## 2026-10-23/24: first headset night of the 0.6-alpha build (frame-start gate on, stamp-regime hold on)

Vision Pro, 5090, full-frame encode profile, 90 and 100 Hz, debug off (one 68 s End of Abyss session with debug at the end). Gears of War
E-Day 4 h 39 at 1/2 (plus 30 min), Borderlands 4 at off / 2/3 / 1/2, End of Abyss at off for about 3 h. The user: no bad behaviour.

- **The gate (VDXR patch 5)**: Gears held 49.0 fps median (slowest tenth 44.9, 81 % of releases late, GPU at the power cap) against a 50 fps
  cap, where the day before read 36-49; headset repeats 2.5 % typical. End of Abyss 89.2 of 90, Borderlands 34 fps GPU-bound. No fps loss
  anywhere, so the CPU-overlap risk did not show. The latency gain is not isolated: every session had the gate, and the full-frame profile
  (encode 9 ms, decode 9 ms) makes the 16 October references incomparable (End of Abyss off: 95 ms total now, 87 then, foveated). The End of
  Abyss debug session: game stage 29.7 ms, encode 9.5, network 9.4, decode 9.1, decoder queue 8.3, vsync queue 22.9, total 94.9 (p95 106);
  shim envelope 6-10 ms (one frame's work: what a gated frame start looks like), 57 % late releases, 6.9 % missed periods. A game at the
  display rate with GPU to spare is the wrong place to see the gate; the clean A/B is a GPU-bound game with `ovrshim_vdxr_running_start` = 1
  for the reference run.
- **The hold (`frame_gen_hold_age`) answered the regime question, against itself.** With it on, the 10 s samples lines over the Gears
  sessions read 5.5-7.3 regime switches a second, hold skips 2.4-2.9 a second = 97 % of all skipped boundaries (2.6-3.4 % of boundaries
  against 0.6-2.4 % with the old rule on earlier nights), the bypass engaging about once a second; tracking spacing p95 13-14 ms, 3-4 % of
  gaps over 15 ms. So a sample late by more than a period happens about three times a second on this link: the 67/77 ms reading is not a
  slow cycle but a Wi-Fi fact the pipeline can only trade between a repeat and a pose-age jump. The old rule (jump) is the default again;
  the counters stay.
- **A crash loop found**: a resolution scale of 1.21 made an 8576-pixel-wide frame, NVENC (8192 at most) refused it, the host exited with
  code 4 and the streamer window restarted it three times per attempt. Now a setup error with the limit in words, and the scale button
  refuses the value.
- Also: ten `stall detected` warnings, all within seconds of a game start or end (loading screens); six 100 ms tracking blackouts over the day.

## 2026-11-25/26: where the time is on the 5090 + Vision Pro, and three ideas measured

One evening, one setup: RTX 5090, Vision Pro at 100 Hz, release flavour (the telemetry flavour adds latency of its own), 10 s windows
written to the game's log by an experiment build (1.5.0 + the early hand-over, alternating on / off every 30 s inside the session so
both arms see the same scene). Logs: `private/logs/exp-early-handover-2026-11-25` and `-2026-11-26-150mbps`. Lab: the 3080 Ti laptop
with a small eye (1248x1120: it does not hold more with generation on) and the 5090 with the mock headset. The code is on the branches
`perf-experiments` (three lab switches) and `perf-early-handover` (the experiment build, its report `harness/exp_early_report.py`),
kept in the worktree `openxr-perf` and not on GitHub at the time of writing.

**Where the time is** (Dead Space, generation x2, 275 Mbps, medians of 44 windows, as the headset reports it): game 6.3 ms, encode 3.0,
network 7.6, decode 6.0, decoded frame waiting for the render loop 10.2 ("decoder queue": ALVR measures it from the end of the decode
to the compositor's pick, not before the decode), client render 6.7, submit to display 20.5 ("vsync queue"). The host is 9 ms of it,
the headset's two waits 31.

**How to read the total.** The host's window figure is the median of per-frame totals that sit one display period apart (57 or 67 ms),
while the parts are means. At x2 the two groups are near half and half, so the window figure flips by 10 ms on a shift of a few
frames; at x3 it reads 67 in nine windows of ten. A change is real only if the parts move.

**1. Early hand-over (host).** What it does: once an output's packets are queued and the current pair owes nothing, the generator
takes the frame the game already published instead of waiting for the next boundary, so the pair's first generated output no longer
pays the flow and the camera-turn readback inside its own slot.

| Per 10 s window, off -> on | Dead Space x2 (22 / 22 windows) | Gears of War: E-Day x3 (45 / 44) |
|---|---|---|
| Outputs later than a display period | 4.0 -> 0.7 % | 2.1 -> 0.9 % |
| Generated outputs, encoder thread p50 | 6.3 -> 3.4 ms | 6.7 -> 6.2 ms |
| Generated outputs ready after the boundary, p95 | 10.3 -> 8.6 ms | 9.5 -> 8.3 ms |
| Headset: display periods repeated | 1.04 -> 0.97 % | 0.95 -> 1.00 % |
| Headset: decoded frame waiting / submit to display | 10.0 -> 10.4 / 20.5 -> 20.5 ms | 9.8 -> 9.7 / 20.6 -> 20.6 ms |

The host's gain is outside the quartiles in both games; the headset's figures are inside them. The owner saw no trembling. Lab,
3080 Ti, two runs per arm: x2 neural 87.9 -> 90.0 fps with repeated ticks 3.0 -> 0.4 %, x3 89.4 -> 90.0 fps, the stick-turn rows better
or equal with the camera-turn counters unchanged; the stability rows pass with it on (tracking blackouts, host freeze, reconnect
storm, client freeze); the simrig judges the head path CLEAN in 5 of 5 runs with it on (edge synthesis only: the rig fails with the
neural synthesis, an encoder error not investigated). Not tested: a headset on a mid-range GPU. The 1 % of repeated periods that
remains follows neither the late outputs nor, window by window, the boundaries skipped for lack of a tracking sample: unexplained.

**2. Bitrate 275 -> 150 Mbps (a test of "the decoder has no slack").** Decode 6.0 -> 3.9 ms, network 7.6 -> 5.8 ms; the decoded
frame's wait 10.2 -> 9.8 ms and the submit-to-display time unchanged; repeated periods 0.95 -> 0.70 %, inside the quartiles. The
window total read 57 ms in 52 of 65 windows against 23 of 65, which is about 4 ms of real gain (the two parts) tipping the median
(see above). So the 10 ms wait is not the decoder: it is the phase margin (7 ms since 2026-10-17) and the arrival spread it covers.
Picture quality at 150 Mbps was not measured.

**3. Just-in-time release (shim, lab only).** 5090, mock headset at 90 Hz, probe app, a 1920x1184 eye, two rounds with the same
numbers. GPU-bound app with a 2.7 ms CPU frame, generation off: frame start -> GPU done 31.0 -> 19.3 ms (p95 31.2 -> 22.5), a hold on
every release (mean 12.2 ms), 64.3 -> 59.9 fps. App holding the x2 cap with a GPU frame of about 14 ms: 15.7 -> 15.6 ms, 2-3 holds in
2699 releases. The field logs of the same evening say which case the real games are: Dead Space held its 50 fps cap in every window
with the GPU 75 % busy (release -> submit 2.6 ms, nothing queued); Gears spends about 33 ms from release to submit, the length of its
GPU frame, so the rule has nothing to hold. What it would shorten is the age of the pose the game rendered with (hands, translation,
animation), not the headset's latency figure.

**What is left, as questions and not as promised gains.** On the streamer: the arrival spread behind the 7 ms phase margin (the
2026-10-17 "deep dive to do"; the hand-over narrows the host's part of it, a lower bitrate the network's and the decoder's), the send
path (one blocking send per packet on a thread of default priority: never measured), and why the phase lock never settles. On the
client: how much of the 20.5 ms between its submit and the display is its own slack before Apple's rendering deadline, which only a
client build that logs the frame's timing (optimal input time, rendering deadline, presentation time) can tell.

## 2026-11-26: the end-to-end frame timing campaign (streamer + visionOS TestFlight 98)

Four sessions on the 5090 + Vision Pro at 100 Hz with an experimental bundle whose settings changed by themselves every 40 s while
the owner played (Gears of War: E-Day x3, Dead Space x2, AC Black Flag without generation), and a TestFlight client that took its
switches from the streamer. Plan, tables and method: `docs/PLAN_E2E_FRAME_TIMING.md` sections 2.2, 10.2 and 10.3; logs
`private/logs/exp-frame-timing-2026-11-26-*`; code on the branches `exp-frame-timing` (engine worktree `openxr-timing`, client on
kteque).

- **The 10 ms the decoded frame waits in the headset was a standing second frame** (40 to 61 % of the frames with generation), not
  the phase margin. The phase lock folds the wait at half a period, so it cannot see the extra period, and it slid the host earlier
  for ever (−0.6 to −0.8 ms/s in every log). No host setting removes it: a lock that does not fold (v2) with the display's rate fed
  forward from the headset's timestamps stops the slide but leaves the latency unchanged.
- **The client's pick removes it.** Showing the newest frame whose display tick has come and dropping the older ones ("target pick",
  after WiVRn's and Steam Link's per-frame target time) cuts the decoder queue from about 10 to 3.5-5 ms: **about 6 ms less on average
  with the lock at 6 ms, 5 ms at 8 ms**, in both games with generation; nothing in a game below the display rate without it. With
  the standing frame gone the lock settles for the first time.
- **The cost is skipped frames**: 15 per 1000 at 8 ms, 23 at 6 ms, 8 today; the owner saw no stutter in any session. The lock at
  6 ms let frames reach the pick at the last moment (one minute of 5 to 10 % drops in Dead Space); 8 ms gives them 1.4 ms more.
- **How to read the total, again**: ALVR's window total is a median of per-frame totals on a 10 ms grid, so the first readings showed
  57 against 67 ms, a whole period, for what the parts measure as 5 to 6 ms. Read the sum of the parts. The 1.5 ms the median showed
  for the new lock in Black Flag was the same effect (parts: 0.2 to 0.5 ms).
- **Not measured**: the blind blocks against today, a game at the display rate without generation, 90/96 Hz, the Quest.

## 2026-12-15: HEVC unidirectional B-frames cost much more live than in the bench (RTX 3080 Ti)

- **Live chain** (`e2e_hevc_unidir_b` against `e2e_full_frame`, full frame 3520x1600, 90 Hz, P4, one NVENC engine, only the flag differs in
  the encoder's report, 3 alternating pairs): encode p50 8.9 / 9.3 / 9.2 ms off, 12.4 / 12.9 / 12.7 ms on: **+3.5 ms (+38 %)**, p95 +3.6 ms.
- **Offline bench** (2026-12-14, the same GPU, one frame at a time): +0.15 to 0.3 ms for +0.24 to +0.5 dB at P4; the 5090's bench: +0.3 to 0.6 ms.
- **RTX 5090, live chain** (2026-12-14 night, branch `perf-p3p4`, mock headset, 3 runs per arm, three NVENC engines): `pace_scene` encode p50
  P4 2.48-2.52 ms, with the B-frames 2.90-2.92 ms (**+0.4 ms, +16 %**); the shipped combination (`e2e_avp_tradeoff_qpmap_fg_x2`: QP map,
  frame generation x2) 5.11-5.25 -> 5.58-5.70 ms (**+0.5 ms, +10 %**). (Corrected 2026-12-15: these runs had been overlooked.)
- **So the cost is Ampere's** (or the single engine): +38 % on the 3080 Ti, +10 to 16 % on the 5090. The setting stays off by default and
  its text says the encode takes longer.

## 2026-12-15: frame generation x3 early run, A/B at 1024 x 1024 per eye, 60 Hz (RTX 3080 Ti)

The x3 early run (`AIRFRAMEXR_FG_X3_EARLY=1`, branch `perf-lab-201`): x3's first output (1/3) runs its neural fields at the pair's start, as
x2's 1/2 already does. Measured at a load the 3080 Ti sustains (owner: 1K at 60 Hz; neural x3 at half size, the game held to 20 fps), mock
headset, scenarios `pacing/exp/ab_x3_1k60_*`, 4 rounds base / x3 / both interleaved, then 3 rounds early ingest / both:

| Arm | Encode p50 | Encode p95 | Headset fps | Repeats |
|---|---|---|---|---|
| Shipped | 6.45 ms | 15.35 ms | 57.9 | 0.3 % |
| Early ingest alone (`AIRFRAMEXR_FG_EARLY_INGEST=1`) | 6.47 ms | 15.42 ms | 57.9 | 0.6 % |
| x3 early run alone | 6.19 ms | 15.12 ms | 57.9 | 0.7 % |
| Both | 4.56-4.64 ms | 14.76-14.90 ms | 57.9 | 0.6 % |

- **The gain needs both switches**: -1.9 ms on the encode median in every pair (spread 0.3 ms; under the 2 ms floor of `ab_report.py`'s
  rule), the same pattern as at 1248 x 1120 / 100 Hz on 2026-12-14. Neither switch alone does it.
- **Nothing reaches the headset**: fps, repeats and the generator's GPU time are the same in every arm (the work moves earlier, none is added).
  The latency median is no use here: it moves 6 to 14 ms from run to run with where the 20 fps frames fall against the 60 Hz display.
- **Same as the x2 early hand-over** (2026-11-25): a host-side margin. It could only matter where generated frames are late.
- **Removed** (owner 2026-12-15): no complication the data does not justify. The switch is reverted on `perf-lab-201`.

## 2026-12-16: the camera-turn measurement's arithmetic (2.0.4, from the audit's candidate patch)

`harvestTurn` in `framegen.cpp` reads the pair's block vectors back and turns each into an azimuth change. Two changes, same results: one
`atan2` of the sine and cosine of the difference instead of two `atan2` and a wrap, and two `nth_element` instead of a full sort for the
10th-to-90th percentile spread. The audit measured both formulas on the same 712,197 blocks: no block accepted or binned differently.

A/B on the RTX 3080 Ti, two debug-flavour hosts from the `2.0.4` tree that differ only by this (`runs\turnab`), the judge at 1024 x 1024 per
eye, 36 cases (scene, head, both, pans at 60 deg/s, pan stops and reversals), twelve runs in the order A B B A B A A B A B B A:

| | Camera-turn CPU time per pair, median of each run | Median of the six |
|---|---|---|
| Before (A) | 0.55, 0.49, 0.44, 0.52, 0.47, 0.44 ms | 0.48 ms |
| After (B) | 0.29, 0.28, 0.31, 0.25, 0.31, 0.24 ms | 0.29 ms |

- Every run after is below every run before; case by case (median of the six runs of each arm) **-0.12 ms**, 34 of 36 cases faster.
- The measured angle differs by 0.0013 deg at most, the corrections are the same in all 36 cases. The pictures: median PSNR difference
  under 0.0001 dB for both syntheses; the pan-stop cases move by up to several dB between two runs of the same host, in both arms.
- What it is not: a latency measurement. It is 0.1 to 0.2 ms of the encoder thread's CPU per rendered pair, on a laptop CPU, at the
  judge's size; nothing was measured on the 5090 or in a game.

## 2026-12-24: today's rules against candidate changes in the governor minilab (2.1.0)

CPU only: the five policy panels of harness/policy_lab.py (15,560 workload x seed pairs, FIFO headset), every arm paired against today's
rules (harness/fixes_lab.py, `tools/governor` `--arms`, `floor::Fixes`). Results: docs/POLICY_2_1_FIXES.csv; why and what shipped:
docs/POLICY_DESIGN.md "What the audit changed".

- **Kept in 2.1.0.** The shim's warm start (x2 -0.70 ms, x3 -1.15 ms of age, hitches unchanged; the steady games no longer stand a period),
  the arrival wait at 60 % of the period (x2 hitches -0.44 per run, repeats -3.5), the host resync after 180 standing frames with 1 ms of
  headroom (x2 -0.8 ms, x3 -1.4 ms more). Together: x2 -1.70 ms, hitches 2.01 -> 1.59 per run; x3 -2.88 ms.
- **Resync on every standing frame** (the governor's trim, or the shim moving its next release a boundary): x2 -3.2 ms but +1.2 to +1.6
  hitches per run. The standing period is also a cushion for irregular games; only a whole window of frames with headroom earns a resync.
  Shorter windows (20, 45, 90 frames) buy more age with more repeats; 180 adds no first hitches over the warm start and the wait.
- **The shim moving its release a boundary** instead of the host leaving one output out: same age, more first hitches (s90 133 of 2,802
  against 42 for the host's), and it needs the host to tell the shim. Not built.
- **A fixed 6 ms arrival wait**: as good at 90 and 100 Hz, but 72 % of the period at 120 Hz; the share is used.
- **The cost envelope** (faster decay, maximum or percentile of a window) and **the phase lock's margin** (4, 6, 10 ms against 8): no age
  gain with generation off or on, some variants older. Not the source of the governor's lead.
- **Center** (generation off; docs/GOVERNOR_PREDICT.md): with the production FIFO headset and 8 ms poll, -5.7 ms of age but +8.1 repeats per
  run and -0.12 fresh fps, 287 first hitches against 304 cleared of 7,771. The governor's own off path without Center (`elastic`) gets -5.3
  ms for +0.84 repeats: the gain is the governor's design (release loop, headset loop, re-stamp), not Center's alignment. The +2.76 fps of the
  earlier study came from its distance picker and 4 ms poll.
- **The faster host** (the governor with constant reserves, `bridge`): x2 -2.71 ms, hitches -0.99, cleared 821 against 189 first hitches. The
  first three changes recover about two thirds of its age and two fifths of its hitches.
- **Second round, same day: the frames in order and the trim (kept).** Attribution: nearly all hitches are host re-sends (x2 1.90 of 2.01 per
  run). The faster host's edge was the intake order: today's pick drops the older of two waiting frames (20 a minute at x2), the faster host
  shows both and leaves out a generated output. Ported: oldest first, a pair shortened when its frame waited the multiplier less 0.4 periods.
  All five changes: x2 -1.78 ms, hitches 2.01 -> 1.26, +0.30 real fps, 126 first hitches against 446 cleared; x3 -1.45 ms, hitches 5.49 ->
  2.27, 57 against 271. Holdout agrees. Without the trim, in order alone holds frames: x2 +6.7 ms, x3 +10.5 ms (the 2026-10-14 in-order
  pick's 40 ms). A trim at 1.53 periods for x3 too: hitches +0.30 (a frame that only stood a period waits that long there). Dial: 0.2 to
  0.47 periods trades hitches for age (x2 -1.00 / -1.05 ms at 0.2, -0.64 / -2.03 ms at 0.47).
- **Left out of the second round.** No slide for a missing sample (x2 and x3 hitches worse; the 2026-10-16 headset rule stands). A 1 ms
  running start (x2 -0.55 ms more, 0.1 hitches per run less gained, generation off +1.8 repeats per run): headset A/B only, through
  `video.running_start_ms`. A model error found on the way: a shortened x2 pair's output was scored as a generated picture at t = 1 (now
  the rendered frame, as the host sends it); age and hitches were right, real fps and encode cost were not.
- **The trim margin, 0.1 to 0.4 (same day, the owner's choice: 0.3).** A straight line, no cliff, the holdout in the same order. x2 age /
  hitches / first hitch / cleared: 0.1 -0.68 ms / -1.15 / 74 / 698, 0.2 -1.03 / -1.01 / 96 / 617, 0.3 -1.40 / -0.88 / 110 / 531, 0.4 -1.76 /
  -0.75 / 126 / 446. At 0.1 the average still gains but more x3 runs get older than younger (1,190 against 1,043 by more than 0.5 ms).
  2.1.0 ships 0.3 as a fixed default with a test switch (`AIRFRAMEXR_FG_TRIM_MARGIN`): no measured condition picks another value.
- **Codex review of 67c091d (same day).** The minilab measured a frame's wait for the trim after the tracking sample wait (the host:
  before) and counted trims as resyncs (now a `trims` column). Fixed and re-run: the numbers with the trim moved 0.03 ms and 0.01 hitches
  per run at most (the figures above are after the fix; the second-round figures before it). The host's resync window started again at
  every display clock correction (a new period whenever the estimate moves 50 ns): on the archived Resonance session of 2026-12-04, 88
  corrections, the first resync came 11.6 s after the clock's first correction at x2 (13.4 s at x3) instead of 3.6 s (5.4 s). It now
  starts again only for a period change of more than 0.5 % (a new refresh rate).
- **A user pacing setting (Codex's proposal, same day; not built, waits for the headset A/B).** Faster (running start 1 ms) / Balanced
  (margin 0.3) / Smoother (margin 0.1), generation only. Minilab against Balanced: Smoother x2 +0.72 ms, hitches -0.27 of 1.13, 19 first
  hitches against 222 cleared (x3 +0.73 ms, -0.38 of 1.99): the strong case, now the default. Faster x2 -0.54 ms, p95 -0.24, hitches +0.07,
  183 first against 170 cleared, and +1.85 repeats per run with generation off unless limited to generation: weak. Arrival wait 80 %:
  -0.14 ms, hitches -0.19 alone, -0.66 / -0.17 with the 1 ms running start; but the means keep improving to 90 % while smooth runs gain
  first hitches faster (90 % alone: 296 first against 267 cleared), no optimum in the model and the downstream timing it knows least:
  the 60 % default stays until the headset has tried 8 ms. Lab presets: docs/POLICY_DESIGN.md "A pacing setting for users".
