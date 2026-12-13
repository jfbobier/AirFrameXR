# Ideas from other streamers, read against what we know

Written 2026-11-26. A survey of how other wireless VR and game streamers time their frames, and what each idea would mean for this
project given what is already measured here. Nothing in this document is built or tested by us. It is input for the frame timing
experiment (`docs/PLAN_E2E_FRAME_TIMING.md`), not a plan of its own.
Section 7 (2026-12-13) adds Virtual Desktop, read for performance and compatibility rather than frame timing.

Left out on the owner's decision: eye-tracked foveation (one line in section 5), and the Wi-Fi channel advice for Apple devices
(the owner's access point is already on channel 149 for that reason).

## 1. Sources, and how far to trust each

| Source | What was read | Trust |
|---|---|---|
| **WiVRn** (github.com/WiVRn/WiVRn, commit 2529e0bf) | the code of both ends: pacer, clock offset, packets, client pick, encoders | high: rules and constants read in code |
| **Steam Link**, through **OpenVRLink** (github.com/shinyquagsire23/OpenVRLink) | the authors' reverse-engineering notes (`docs/`) and their Swift client | medium: not Valve's code; nothing of the PC side; their main capture ran in an emulator on a wired LAN |
| **Moonlight / Sunshine** | the public code of the pacer, the video queue and the sender | high for what the code does |
| **NVIDIA CloudXR** | the public web client's bundle (message definitions, defaults), official docs | medium: the definitions exist, their use by native clients is not shown; no algorithm is published |
| **ClearXR** (github.com/clear-xr) | both repositories | high, and empty: a thin wrapper around NVIDIA's closed runtime and Apple's closed framework |
| **Meta Link / Air Link, GeForce NOW, Parsec** | engineering blogs, documentation, release notes | low on pacing: little is public |
| **Virtual Desktop** | release notes, the developer's posts, Qualcomm's blogs, and the VDXR source we build (section 7) | medium for what changed, low for how: no mechanism is published |
| **Patents** (Sony US10974142B1 and US11110349B2, NVIDIA US11700402B1, AMD US12170801B2) | the claims | a design on paper, not proof that it ships or works |
| **oxrsys** (an independent Vision Pro streaming client, PR 47) | one pull request with measurements | one developer's numbers |

## 2. What we know here that every idea must be read against

From `docs/PLAN_E2E_FRAME_TIMING.md` (sections 2 and 10.1), `docs/PERFORMANCE_FINDINGS.md` and `docs/VISIONOS_TELEMETRY_LEARNINGS.md`:

- **Where the time is** (5090 + Vision Pro, 100 Hz, Dead Space x2): game 6.3 ms, encode 3.0, decode 6.0, a decoded frame waits about
  10 ms for the client's pick, client render 6.7, GPU done to display 20.5. Apple's own part, rendering deadline to display, was
  measured at about 17.7 ms: at most 3 ms of the last leg is ours.
- **Finding A, a standing second frame.** In the saved field logs 30 to 54 % of frames wait more than a period, in runs of up to 288
  frames. The client picks the oldest queued frame and never drops one (catch-up off since 1.3.9), so a second frame stays once it
  is there. Ending those runs is worth at most 1.8 to 5 ms of mean wait.
- **Finding B, the phase lock cannot reach its target.** `phase.rs` folds the arrival phase at half a period, so a true 7 ms reads
  -3 ms. The lock slides the host's grid earlier for ever (-0.2 to -0.7 ms/s in all 19 field logs), the host delivers about 0.05 %
  more frames than the display shows, and that surplus is what stands in the queue. The effective margin in the field is 0 to 4 ms,
  not 7.
- **The grid's period is not the display's**: 10.0 ms (or the rate estimator's sticky 10.0145 ms) against a measured 9.9941 to
  10.0009 ms, and the two clocks differ by 30 to 180 ppm.
- **The arrival spread is 8 to 9 ms of a 10 ms period.** With frame generation the two kinds of output differ: rendered ones are
  ready 2.6 to 3 ms after the boundary, generated ones 3 to 8 ms (6 to 10 ms without the early hand-over).
- **The early hand-over** cut the host's late outputs (4.0 -> 0.7 %) and the headset counted nothing of it: a fixed margin cannot
  turn a narrower spread into latency.
- **Repeated display periods are about 1 %** and the owner's link loses no packets (0 in every window of 2026-11-25).
- **What failed before, and stays out**: touching the tracking-sample path (re-stamping, predicted samples) trembled on the Vision
  Pro; the Auto controller of October oscillated and was removed; "newest frame wins" threw away 15 to 30 % of frames in GPU-bound
  games; the 1.3.8 catch-up rule cost 1.1 points of fresh frames.
- **Fix candidates already on the experiment branch** (`exp-frame-timing`): lock v2 (the wait without the fold, plus a rate term),
  lock v3 (steered by the client's signed slack), `catchup = sustained`, a wait that ends at the latest safe pick.

## 3. The design the others converge on

WiVRn (code), Steam Link (notes) and CloudXR (message definitions) do the same four things. The patents describe them too.

### 3.1 A target display time on every frame; the client shows the nearest, not the oldest or newest

- **Others.** WiVRn stamps each frame with the display time it is meant for, in the headset's clock, keeps three decoded frames,
  and at each tick shows the one whose target is nearest (`client/scenes/stream.cpp`). Steam Link does the same, deletes older
  frames and holds one that is more than half a period early (`docs/svl-video/decode-handoff.md` in OpenVRLink). CloudXR's
  feedback message carries a target and an actual display time.
- **Here.** Our pick is "the oldest queued frame", which is exactly what lets a second frame stand (Finding A). A pick by target tick
  cannot keep a standing frame: a frame whose tick has passed is skipped, a frame that is early waits its turn. It replaces the
  `sustained` heuristic (wait for N picks at depth 2, then drop) with a rule that has no N.
- **We may not need a new field on the wire.** A frame already carries the headset-clock timestamp of the tracking sample it was
  stamped with, and that timestamp is the presentation time of the tick the sample was taken in. So "target tick = frame timestamp
  + L periods" needs one number, L, which either the streamer sends once by message or the client learns as the smallest distance
  seen over the last half second. This is my inference from the code; it needs a check that the timestamps step by exactly one
  period per output in every mode (generation off, x2, x3, a boundary without a fresh sample).
- **What it would also steady.** The total latency flips between two values a period apart (57 / 67 ms) because the same frame can
  be shown on one tick or the next. A pick by target tick makes that distance constant. The Vision Pro is known to tremble when the
  staleness of the declared pose alternates, so a constant distance is in the right direction; whether it is visible is unknown.
- **Risk.** In the Steam Link capture 13 % of decoded frames were never shown and frames waited 15 ms for a slot. That is an
  emulator on a LAN, so it proves nothing either way, but a nearest-match pick can discard more than ours. Count frames never shown.
- **Test.** The lab rig runs the real `EventHandler.swift`: a third value for the `catchup` switch (`target`) against `off` and
  `sustained`, on the rig's stall scenario that reproduces Finding A.

### 3.2 Lock to the headset's tick, and keep the margin out of the fold

- **Others.** WiVRn's server tracks the instant of the headset's render tick from the client's reports, wraps only that phase into
  plus or minus half a period (gain 0.1), and subtracts the margin afterwards (`server/compositor/pacer.cpp`). A margin above half a
  period is therefore representable. Valve's client still has a loop with our fold; current hosts no longer act on it.
- **Here.** This is Finding B's cause, seen from the other side: we fold the quantity that contains the margin. Lock v2 (no fold) and
  v3 (signed slack) already remove the fold. WiVRn confirms the direction and adds one rule worth copying: reports from frames that
  were shown more than once, or never shown, are left out of the statistics. Our input today reads the wrong way in exactly those
  cases (a frame caught by the wait reports "on the tick", a frame behind another reports only its excess).

### 3.3 The margin is a measured percentile, not a number of milliseconds

- **Others.** WiVRn: the 99.5th percentile of "scheduled send to decode done" over the last 5,000 frames, plus 1 ms, recomputed
  every 100 frames. NVIDIA's patent: the 99.7th percentile of transmission plus presentation wait. Sony's: the offset at which
  about 99.99 % of frames make the next tick.
- **Why it cannot oscillate.** The statistic is the transit time of the pipeline, which does not depend on where in the period the
  host aims. Setting the lead from it is not a feedback loop on the thing being steered. That is the difference from the October
  Auto controller and from a margin that reacts to late frames.
- **Here, without a shared clock.** The client's signed slack (latest safe pick minus decode done, for the tick the frame was meant
  for) is that same statistic seen from the headset, and it needs no clock offset. Lock v3 already steers on it. Two changes would
  make it WiVRn's rule: steer a high percentile of late-ness (the share of frames allowed to miss) instead of a level in
  milliseconds, and make the slack unambiguous with the target tick of 3.1.
- **What to expect, honestly.** The rule does not create a gain. It gives the smallest wait for a chosen share of late frames. With
  an 8 to 9 ms spread, the 99th percentile sits 5 to 6 ms above the mean transit, so the mean wait would be about 5 to 6 ms at
  today's 1 % of repeats, against 10 ms now. Most of that difference is the standing frame of Finding A, already counted in the
  plan's upper bound. The new part is that **any narrowing of the spread becomes latency by itself**: this is what would let the
  early hand-over, a lower bitrate or a paced send show up at the headset, which the fixed margin prevented.
- **Our rule against automatic modes.** This is a statistic with one fixed parameter (the allowed share of late frames), not a mode
  the user sees. If the experiment finds one constant that suits every game, the constant ships and this stays in the drawer.

### 3.4 Lock the rate, not only the phase

- **Others.** Sony's patents tune the server's frame period until the client's decode-ready times stop drifting. A merged Sunshine
  fix (PR 5282) describes the symptom of a 0.1 % mismatch: the client's queue grows and shrinks by one frame every 8 seconds.
- **Here.** That is our measured state: the grid at 10.0 ms against a display at 9.9941 ms, a slide of half a millisecond per
  second, a surplus frame every 20 seconds. The plan's v2 adds a rate term to the lock. The lab already showed that integrating on
  the folded estimate runs away.
- **A safer form (my proposal).** The host receives the headset's tick times with every tracking sample, on the headset's clock, with
  an exact cadence; the plan measured the display period from them to four digits. A straight-line fit of arrival time against
  those timestamps over a minute gives the display period in the host's clock to a few parts per million, with no loop at all. Feed
  that period to the grid, and leave the lock a slow phase trim. To check: the fit's noise under real Wi-Fi bunching (tracking
  samples arrive with a p95 gap of 11 to 18 ms), and that the sticky rate estimator in `vision.rs` is what it replaces.

### 3.5 A clock offset between PC and headset

- **Others.** WiVRn pings over UDP (100 samples, drops any with a round trip over three times the mean). Steam Link uses no extra
  messages: both ends keep the minimum of "arrival minus send" on timestamps already in the traffic and exchange their estimates.
  CloudXR's server stamps its frame start and pose receipt in headset time in each frame.
- **Here.** ALVR v20 has none, which is why its "network" figure is a remainder and not a measurement. But section 3.3 shows the
  margin does not need it. A clock offset would buy diagnostics: the real transit, split into send, air and decode, per kind of
  output. Steam Link's form fits us best, since frame timestamps and tracking timestamps already ride on UDP both ways and the
  estimates can travel once a second on the existing message channel.
- **Verdict.** Worth adding to the experiment's telemetry if cheap, because it finally measures the network leg. Not a prerequisite
  for anything else.

### 3.6 A report per frame, with several timestamps

- **Others.** WiVRn: ten timestamps per frame from encode start to display, plus how many times it was shown, sent after the client's
  submit so the report can never delay a frame. Steam Link: four timestamps, repeated four times so they survive loss.
- **Here.** The plan's `va_time` (percentiles per 10 s) and `va_slack` (once a second) carry what the experiment needs, computed off
  the render thread. A per-frame report is only needed if the per-kind split of section 4.1 has to be measured on the headset.

## 4. Other ideas, each against our facts

### 4.1 Different lead for generated and rendered outputs (derived here, not found elsewhere)

One lead has to cover the slower kind. Generated outputs are ready up to 5 ms later than rendered ones, so every rendered output
waits that much longer at the headset than it needs. With a target tick per frame the host could start a generated output's work
earlier than the grid boundary instead: the pair it interpolates already exists, and the early hand-over is what makes the frame
available early. Expected: the two kinds arrive with the same slack, and the spread the margin must cover shrinks toward the
narrower of the two. Unmeasured; the host's per-kind "ready after the boundary" lines exist to size it.

### 4.2 A standing-queue trim (Moonlight)

Moonlight's pacer keeps half a second of queue depth and trims to one frame only if the depth never fell to one in that window. It
is `catchup = sustained` with N = 50 picks at 100 Hz; the plan starts its search at N = 10. Take 50 as the other end of the range.
If 3.1 works, this rule is not needed.

### 4.3 Frames in flight (oxrsys)

One Vision Pro client gained about a frame by holding two frames in flight instead of three, and measured 20 to 30 ms from decode to
display. Our queue holds at most two decoded frames and Apple's part is the measured 17.7 ms. So the only frame we hold too many is
the standing one of Finding A. Nothing further to gain here; it confirms the floor.

### 4.4 Release the game from its measured CPU and GPU time (WiVRn)

- **Others.** WiVRn wakes the game at "display time minus smoothed CPU and GPU time minus 1.5 ms", and at once when the game itself
  is the bottleneck.
- **Here.** Our just-in-time rule acts only while the GPU is still busy, so it held nothing in a game at its cap (Dead Space x2) or
  in Unreal games (Gears: release to submit as long as the GPU frame). WiVRn's rule covers the capped case: Dead Space's frames
  arrive about 6 ms before the boundary that uses them. It would do nothing for Gears either.
- **Verdict.** It shortens the age of the pose the game rendered with, which the headset does not count and rotation correction
  hides. A late release that misses its boundary costs a repeat. Low priority; it belongs with the parked just-in-time work.

### 4.5 No queue in front of the encoder (WiVRn drops instead)

We tried the equivalent ("newest frame wins") and it discarded 15 to 30 % of frames in GPU-bound games. The in-order queue and the
intake gate are measured choices. No.

### 4.6 Loss recovery without IDR spikes

- **Others.** Moonlight asks the encoder to invalidate the lost reference frame before it ever asks for an IDR. Steam Link sends
  light parity always (8 data + 2 parity packets, interleaved), a budgeted selective retransmit, and an IDR only on a counter.
- **Here.** ALVR v20 answers a lost packet with an IDR request and has no parity or retransmit (read in `client_core`). NVENC
  supports reference invalidation. The owner's link lost no packet in any window, so this is for testers' networks.
- **Verdict.** Later, and only after counting IDRs and lost packets in tester logs.

### 4.7 Packet pacing inside a frame

- **Others.** Sunshine and the GeForce NOW client send in batches against a per-millisecond budget. Steam Link sends a frame's
  packets back to back.
- **Here.** ALVR sends one blocking call per packet on a thread of default priority, and how long a frame takes to leave the host has
  never been measured. Pacing spreads a frame out, which adds latency unless it prevents queuing or loss, and we have no loss.
- **Verdict.** Measure first: first-to-last packet time per frame on the host and on the client. That also settles whether the
  7.6 ms "network" leg is air time or something of ours. Add it to the experiment's lines.

### 4.8 Extrapolation on the headset for short bursts of late frames (Meta Air Link)

A new feature on the client, not a tuning. Our client already reprojects the last frame on a late tick. Only worth a thought if the
experiment's count of hitches (runs of three or more non-fresh ticks) shows bursts are what the owner sees. No for now.

### 4.9 Bitrate that backs off on late presentation (Steam Link's key names)

An automatic mode on a setting the owner sets by hand. The measured lever is known: 150 instead of 275 Mbps saves about 4 ms of
decode and remainder. No.

### 4.10 Prediction horizon from the measured loop

CloudXR derives it from the measured pose-to-render latency, Steam Link's host extrapolates to the display time the client
reports, WiVRn's server tells the headset which horizons to sample. This is the tracking-sample path, which is out of bounds here.
A constant tick distance (3.1) would steady the horizon as a side effect. No change proposed.

### 4.11 Decoder and radio settings

Already in place: Apple's low-latency streaming entitlement in our Vision Pro client; the low-latency Wi-Fi lock, the maximum
operating rate and Qualcomm's low-latency decoder key in the Quest client. Apple documents its decoder session as real-time by
default. Nothing to add.

### 4.12 Dropping to an integer fraction of the display rate when the game cannot hold it (CloudXR)

That is our x2 / x3 frame generation, chosen by hand. Already there.

## 5. Not pursued

- **Eye-tracked foveation** (Steam Frame, WiVRn, Apple's foveated streaming framework): out of scope by the owner's decision.
- **ClearXR**: nothing of its own on timing.
- **CloudXR's dejitter profiles** (fast, smooth, disabled): names only, no algorithm published.

## 6. Summary

| Idea | From | Meets which fact | Verdict |
|---|---|---|---|
| Target tick per frame, client shows the nearest | WiVRn, Steam Link, CloudXR | the standing second frame (A); the 57 / 67 flip | **test in the rig first**, as a third `catchup` value |
| Lock on the tick, margin outside the fold, repeats left out of the statistics | WiVRn | the fold (B) | **adopt in lock v2 / v3**: the "leave repeats out" rule is the new part |
| Margin as a percentile of signed slack | WiVRn, patents | the fixed 7 ms; the hand-over's unused gain | **test** as lock v3's target |
| Rate from the headset's tick timestamps, fed forward | Sony, Sunshine | grid 10.0 against display 9.9941 ms | **test** in place of v2's rate term |
| Clock offset from timestamps already in the traffic | Steam Link | "network" is a remainder | add to telemetry if cheap |
| Different lead per kind of output | derived here | generated outputs up to 5 ms later | size it from existing host lines, then decide |
| First-to-last packet time per frame | Sunshine, Steam Link | the unmeasured send path | **measure** in the experiment |
| Standing-queue trim over half a second | Moonlight | A | a value for N (50); not needed if the target tick works |
| Game release from measured CPU and GPU time | WiVRn | capped games; parked just-in-time | later |
| Reference invalidation, parity, retransmit | Moonlight, Steam Link | IDR on every loss | later, with tester evidence |
| Burst extrapolation, automatic bitrate, drop before encode, prediction horizon | Meta, Steam Link, WiVRn, CloudXR | features or paths we closed by measurement | no |

**What the first four add up to, if they work:** a decoded frame's mean wait of about 5 to 6 ms instead of 10 at the same share of
repeated ticks, which is the plan's existing upper bound reached by rules instead of heuristics, plus a chain in which a narrower
spread turns into latency by itself. They do not touch Apple's 17.7 ms.

## 7. Virtual Desktop (added 2026-12-13)

Virtual Desktop is the commercial streamer VDXR was written for: the same OpenXR runtime as ours, its own LibOVR runtime and streamer
behind it. Read for performance and compatibility, from public sources only:
- **Release notes:** full text on GitHub for 1.34.0 to 1.34.22 only; older versions through UploadVR, Mixed-News, Road to VR and AVSIM
  forum reposts.
- **The developer's own posts:** Steam forums; X through search snippets only.
- **Qualcomm's two developer blogs:** SSW and SGSR.
- **The VDXR source we build:** the code paths that run only when Virtual Desktop is the backend.
- **VDXR's history:** its 632 upstream commits, its wiki and its 217 revisions, its 9 pull requests, and its author's forum posts.
  The issue tracker and discussions are disabled on GitHub; only archived titles survive.

Nothing of Virtual Desktop's software was installed, run or inspected, by the owner's choice: black-box and public only. Gaps: Reddit
could not be fetched, which leaves out most of the developer's explanations under release posts. No public statement of its NVENC
parameters or its loss recovery was found. Its notes say what changed, almost never how.

### 7.1 What VDXR's source says about the streamer behind it (high trust: code we build, at the fork's pin `da4a414`)

- **Virtual Desktop takes over our runtime when its streamer runs.** VDXR's standalone build (ours) looks for a running
  `VirtualDesktop.Server.exe` and, if it finds one, loads Virtual Desktop's LibOVR instead of the one in its own folder
  (`virtualdesktop-openxr/system.cpp:316`). Our fork does not change this, and nothing in the launcher or the windows checks for it.
  A user with Virtual Desktop running would stream through Virtual Desktop, or see no headset. Code read, untested. The fix would be
  to load our own LibOVR always (about one line in the fork). **Owner 2026-12-13: not pursued.**
- **The game's GPU time per frame.** VDXR times each frame of the game on the GPU and hands the value to the streamer at every submit.
  The timer queries run on the application's device, always on (`frame.cpp:294`); the hand-over is
  `ovr_SetFloat(session, "AppGpuTime", ...)` (`frame.cpp:537`). It is sent only when Virtual Desktop is the backend, so our shim never
  receives it. Two open items need exactly this value:
  - the VR guard's GPU-bound selector (PLAN_VR_GUARD point 5: the encode ratio is tried first, the GPU-load average next);
  - the game release from measured GPU time (4.4).

  Limits: the figure runs from `xrBeginFrame` to `xrEndFrame` on the game's own context or queue, so it is partial for engines that
  render outside that window or on several queues, and it lags by the timer ring (`k_numGpuTimers` frames). VDXR's author on the
  MSFS forum: "No code other than the game code itself can measure accurately frame times" (MSFS pipelines its frames). **Owner
  2026-12-13: transmit it, in 2.0.3.** It needs a fork commit (one more `ovrshim_Trace` kind) plus a field to the host (IPC).
- **Two flags we ignore.** VDXR tells the streamer that the app is VDXR (`IsVDXR`) and whether it is OpenComposite (`IsOpenComposite`),
  `system.cpp:451`. What Virtual Desktop does with them is not public. Ours accepts both and ignores them (OVRNull `api.cpp`). Nothing
  to do.
- **The runtime name.** Virtual Desktop's VDXR answers `VirtualDesktopXR`, ours `AirFrameXR (VDXR)`. Both answer `Oculus` to OVRPlugin
  apps (the OculusXR compatibility mode, inherited). A game or mod that keys a workaround on the exact name `VirtualDesktopXR` would
  miss ours; none is known.

### 7.2 Already here: Virtual Desktop reached the same place

| Virtual Desktop | Ours |
|---|---|
| Foveated encoding with the bits at the centre (2019; on NVIDIA 10-bit codecs since 1.34.2, 2025) | the QP map, on by default |
| Sliced encoding (2019, default since 1.20, 2021) | split encode, 3 strips on 3 engines |
| Adaptive quantization on NVIDIA (1.34.8, 2025); it also ended a 10-bit gradient complaint of 1.30.3 | spatial AQ on by default (`nvidia_profile.rs`) |
| HEVC 10-bit as the NVIDIA default (Automatic since 1.30, 2024) | HEVC Main10 |
| Contrast adaptive sharpening before the encode (1.34.10) | CAS in our Vision Pro app after the decode (`client_sharpen`, on by default), which spends no bits on sharpened detail |
| FOV tangent sliders (1.34.1; testers: about 85 % gave more fps and no black edges) | FoV restriction since 1.0.1, the FoV contract since 1.4 |
| Quad eye-visibility flags in VDXR (1.34.22) | the eye-visibility patch, composed by the shim |
| Player height with UEVR / REFramework (1.30.0) | the eye-height workflow (IPC v16) |
| Alternate-eye-rendering mods (2022; custom FOV in them, 2024) | `docs/OPENXR_APP_BEHAVIORS.md` row 11 |
| Reprojection stutter in some Unity (OVRPlugin) games (1.34.16) | VDXR's pose cache per display time for OVRPlugin (`space.cpp:725`), inherited |
| NVIDIA driver 591.44 breaks `nvEncGetEncodePresetConfig` (workaround in 1.34.14) | not affected: our encoder overwrites that call's result with the checked `...Ex` call, which still works (NVIDIA developer forum thread 353613) |
| PC on Ethernet, a 5 or 6 GHz access point for the headset | the README's recommended setup |
| Stream encryption made optional on the LAN ("several milliseconds") | ALVR v20 sends the stream unencrypted on the LAN |
| Depth never streamed; VDXR ignores the game's depth by default since WRC submitted bad depth (2024) | the same build switch (`IGNORE_DEPTH_SUBMISSION`); measured: perfect depth adds 0.02-0.04 dB at edges for generation |

### 7.3 Candidates, each against our facts

**7.3.1 Two-pass NVENC when the GPU has room.**
- **Others.** 1.34.2 (10-bit) and 1.34.8 (H.264): "Only enable when you have lots of performance headroom."
- **Here.** `multi_pass` is Disabled in every profile and was never measured. The 5090 encodes a frame in 3 to 5 ms at 100 Hz on three
  engines, so it has room; the 3080 Ti laptop has none.
- **Owner 2026-12-13.** One pass, P3 and spatial AQ came from a lot of tinkering by eye, but the options were never compared in a
  measured way. The owner expects two passes to cost latency unless traded for a lower preset or half rate.
- **Verdict.** Measure in the 3080 Ti lab run (quality and encode ms; `PERFORMANCE_FINDINGS.md`, lab plan step 5), then on the 5090
  for latency. Compare at equal encode time, which tests that trade directly. The bench already passes preset, AQ and split to the
  encoder; tuning, multi-pass, temporal AQ, reference frames and weighted prediction are existing encoder settings it does not pass yet.

**7.3.2 No generation across scene changes (Qualcomm's SSW for Virtual Desktop, 2022 blog).**
- **Others.** The headset's extrapolation detects scene changes (snap turns, fades, menus and UI) and does not synthesize across them.
  It also filters edges around hands and controllers.
- **Here.**
  - Frames with no projection layer pass through (menus made of quads).
  - The rotation compensation handles head turns; the camera-turn estimator handles stick turns.
  - A snap turn, a teleport or a fade inside a projection layer is interpolated like any motion, and the lab has no snap-turn
    scenario.
- **Verdict.** Judge first, in the 3080 Ti lab run (lab plan step 6). The judge's `pan` and `walk` scenarios at snap-like rates need no
  new code. Edge already falls back to the still frame beyond `motionLimit` (0.10 of the eye width); the run shows whether neural
  output across a snap is worse than holding the frame. Build a cut rule only if it is.

**7.3.3 Quest decode time at high bitrates (1.33.3, 2024).**
- **Others.** 5 to 6 ms less decode on XR2 Gen 2 headsets at high bitrates (press: about 30 % at 200 Mbps). The developer: it saves
  11 ms only "if it's enough to cross a frame", nothing otherwise. The mechanism is not published.
- **Here.** Our Quest client sets Qualcomm's low-latency decoder key (4.11). The guard's model takes 12 to 15 ms as a Quest's usual
  decode, a figure from Virtual Desktop users. Our own Quest 3 decode against bitrate is not in our findings.
- **Verdict.** The evidence so far shows a reasonable decode time on the Quest (owner, 2026-12-13). Measure at 100 / 200 / 300 Mbps
  only if a Quest report points at decode. The "cross a frame" remark is the same grid effect as ALVR's 10 ms latency median
  (section 2).
- **V4L2 instead of MediaCodec (owner's question).** Our Quest client decodes through Android's MediaCodec
  (`client_core/src/video_decoder/android.rs`), not Vulkan. A Quest store app cannot open the V4L2 devices: Android keeps them for its
  media service. MediaCodec on Qualcomm already runs on the same hardware decoder through that driver. The Steam Frame client uses
  V4L2 because native Linux has no MediaCodec, not for speed. Not pursued.

**7.3.4 Wired Quest streaming through USB networking (1.34.19 beta, 2026-08).**
- **Others.** Streaming over USB without adb, through the headset OS's USB network (NCM) permission, on recent Quest OS versions.
- **Here.** Quest over USB means tethering or ADBForwarder + 127.0.0.1, with a hint in the UI.
- **Verdict.** A Quest client item: check the permission's API and minimum OS version. If the PC sees a plain network interface, the
  streamer needs no change.

**7.3.5 Software that breaks streaming.**
- **Others.** Virtual Desktop warns about RivaTuner and NetLimiter (2021), Kaspersky (1.34.1) and Smart App Control (1.34.22). Its FAQ
  adds VPNs, some antivirus suites, HDR, Night Light and hybrid-GPU laptops left on the integrated GPU.
- **Here.** The guard's category 8 knows NVIDIA Smooth Motion only.
- **Smart App Control matters more to us.** It blocks unsigned binaries without reputation, and our releases are unsigned until
  SignPath accepts the project (`docs/CODE_SIGNING.md`). Whether it blocks our runtime DLLs inside a game is not known.
- **Verdict.** Owner 2026-12-13: Smart App Control is a minor problem, not pursued; no paid signing for an open-source project. The
  rest: no list without a tester report.

**7.3.6 AV1 (1.29, 2023).**
- **Others.** AV1 10-bit gives better quality per bit and "more stable frame times… fewer hiccups when locomoting", at more GPU cost.
- **Here.** AV1 is a manual switch at most, and only after a 5090 bench (owner, 2026-11-27). The Quest 3 decodes AV1; the first Vision
  Pro (M2) has no AV1 hardware decoder, so check the later model.
- **Verdict.** Unchanged. Add the claim to that bench: encode p95 and the spread of frame sizes, not only quality.

**7.3.7 Corroboration, nothing new.**
- **Burstiness and routers.** In 2020 a "more bursty" stream stuttered on some routers (see 4.7: measure, tester networks).
- **Video buffering.** Turning off "video buffering" lowers latency but drops frames (Finding A's trade).
- **Black edges on fast turns.** The 1.34.22 overlay change "reduces black edges when turning your head fast" by using the true total
  latency (4.10: the tracking-sample path).

**7.3.8 Headset OS regressions, for support.**
- **Quest OS.** Virtual Desktop worked around several Meta regressions:
  - v42/v43 latency (2022);
  - v77 MediaCodec freezes and audio (2025);
  - a Quest 3/3S frame-rate issue, until Meta's fix of 2026-11-23.
- **Use.** A Quest tester's frame-rate drop reported before that date may be Meta's.

**7.3.9 One title routed away from VDXR.**
- **Others.** Virtual Desktop uses VDXR for every OpenXR game by default since 1.34.8 (2025). It still sends Into the Radius (Steam) to
  its LibOVR runtime, with no reason given.
- **Verdict.** Test that title on ours if a tester asks.

### 7.4 From VDXR's history (code, wiki, pull requests)

**7.4.1 OpenXR 1.1 and old loaders.**
- **Fact.** Since VDXR 1.1.0 (2026-08, in our pin) the runtime refuses a loader whose highest API version is below its own 1.1
  (`framework/entry.cpp:137`; d2r-pcvr PR #335 hit it with -6).
- **Here.** The Khronos loader that games ship offers every 1.x version (`maxApiVersion = XR_MAKE_VERSION(1, 0x3ff, 0xfff)`, read in the copy OpenComposite
  carries), so it passes. Only a home-made loader that offers 1.0 alone fails.
- **Verdict.** Nothing to build. A game that will not start, with `xrNegotiateLoaderRuntimeInterface validation failed` in
  `OpenXR.log`, is this case.

**7.4.2 Two VDXR switches never tried here.** Both are in the VDXR we build and off by default:
- **`defer_frame_wait`** ("app Turbo mode", 2024): `xrWaitFrame` stops waiting for the submission thread
  (`frame.cpp:167`). That wait is the throttle our pacing relies on (the slot-pacing lesson in `PERFORMANCE_FINDINGS.md`), so a standing
  queue is the expected result. Leave off.
- **`quirk_use_application_device_for_submission`** (D3D11): saves a fence sync per frame. Expected under the 1 ms bar. No.

**7.4.3 "Boost game priority".**
- **Others.** Virtual Desktop's setting, recommended on the MSFS forum for a frozen headset picture. Its mechanism is not published.
- **Here.** We set the host's GPU scheduling class, never the game's priority.
- **Verdict.** Try it only against a hitch report.

**7.4.4 Anti-cheat, for support.**
- **Others.** BattlEye blocks `virtualdesktop-openxr.dll` in War Thunder, unresolved upstream. Roblox's anti-cheat rejected VDXR's
  Detours hooks; VDXR skips them for `RobloxPlayer`, which we inherit.
- **Here.** Our DLLs are unsigned too (7.3.5).
- **Verdict.** A support answer, nothing to build.

**7.4.5 Per-game launch flags.**
- **Others.** The VDXR wiki's Application Compatibility page lists the launch flag each game needs for OpenXR (`-hmd=openxr`,
  `-vrmode oculus`, `--force-openxr` and others). Our runtime is the same VDXR, so the page applies to us.
- **Here.** `docs/GAME_SETTINGS.md` does not point to it.
- **Verdict.** A one-line link there (docs only).

### 7.5 Not pursued

- **H.264 / H.264+ at 400 to 500 Mbps for racing games:** declined by the owner (2026-11-27).
- **Generation on the headset (SSW):** the PC renders and encodes half the frames, which doubles the bits per frame. It is tied to
  Qualcomm's motion engine on the Quest; ours generates on the PC by design.
- **Upscaling on the headset (SGSR):** a smaller stream upscaled after decode. It runs against the density presets and would need a
  judge comparison with the stream at full size.
- **Eye-tracked foveated streaming (1.34.16):** out of scope (section 5).
- **Other scope:** AMD, Intel and macOS items, desktop mode, and forwarding body and face tracking.

### 7.6 Summary

| Idea | From | Meets which fact | Verdict |
|---|---|---|---|
| Never hand our runtime to Virtual Desktop | VDXR source | `system.cpp:316` | not pursued (owner) |
| The game's GPU time from VDXR | VDXR's hand-over to Virtual Desktop | the guard's GPU-bound selector; 4.4 | **2.0.3** (owner) |
| NVENC options incl. two-pass | 1.34.2, 1.34.8 | P3 / one pass / spatial AQ set by eye, never swept | **3080 Ti lab** (quality), then the 5090 (latency) |
| No generation across scene changes | Qualcomm SSW | snap turns are interpolated | **3080 Ti lab**: judge pans at snap rates |
| Quest decode at high bitrates | 1.33.3 | decode reasonable so far; V4L2 unreachable on the Quest | only on a decode report |
| USB networking on the Quest | 1.34.19 | the ADBForwarder hint | Quest client: check the API |
| Smart App Control | 1.34.22 | unsigned releases | not pursued (owner) |
| AV1's steadier frame times | 1.29 | the owed AV1 bench | measure the spread in that bench |
| Other software that breaks streaming | the FAQ | guard category 8 | only with a tester report |
| Link VDXR's per-game launch flags | VDXR wiki | `GAME_SETTINGS.md` has no such list | **add the link** (docs) |
| Game priority boost | VD setting | never tried | only against a hitch report |
| `defer_frame_wait`, app-device submission | VDXR switches | the frame-start throttle; the 1 ms bar | no |

Sources: [releases 1.34.x](https://github.com/guygodin/VirtualDesktop/releases),
[Qualcomm on SSW](https://www.qualcomm.com/developer/blog/2022/09/virtual-boost-vr-rendering-performance-synchronous-space-warp),
[Qualcomm on SGSR](https://www.qualcomm.com/developer/blog/2023/04/using-super-resolution-boost-resolution-virtual-reality),
[1.33.3 decode](https://www.uploadvr.com/virtual-desktop-desk-passthrough-reduced-latency-first-class-environment/),
[VDXR runtime in VD](https://www.uploadvr.com/virtual-desktops-vdxr-runtime/),
[VDXR wiki](https://github.com/mbucchia/VirtualDesktop-OpenXR/wiki),
[NVIDIA 591.44 thread](https://forums.developer.nvidia.com/t/drivers-591-44-broke-nvenc-getencodepresetconfig-no-longer-works/353613),
[the developer on the 2020 router stutter](https://steamcommunity.com/app/382110/discussions/0/1861615779183753368/),
[d2r-pcvr PR 335](https://github.com/bearstonem/d2r-pcvr/pull/335).
