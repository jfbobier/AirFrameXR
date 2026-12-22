# AirFrameXR 2.1: the frame governor

**Plan, written 2026-12-22. The rules of sections 4 and 5 are derived on paper from the reward of section 3; what is built and what it showed is in section 11.**

**This is not an experiment** (owner, 2026-12-22): one governor is a better design than ten rules scattered over the program, and we do what it takes to get it right. **The ten rules are the floor: the governor must beat them consistently**, on every scenario, before it replaces them. Order of business: (1) design the optimal governor algorithm, (2) make its implementation as efficient as possible across the pipeline, the headset included.

Owner's decisions (2026-12-22):

- One governor for the whole frame path, instead of the fixes the [2.0.8 lab](PLAN_2_0_8.md) would have produced. It is a policy on the host's clock thread, written in Rust, not a new thread between the stages. Audio keeps its own lane.
- The governor must not amplify intermittent pacing. "Stability before frame rate before latency" is a **working order, not a decision** (owner: "I'm making this up, not sure if we should enshrine [it], if it can be defined actually at all"): section 3.2 says what can be defined and what the order rests on.
- **The pacing ratchets up and down by itself, gradually, never brutally.** Games are not steady: long stable stretches, short unstable ones, and transitions between scenes. An unstable stretch must not set the behaviour of the stable hours around it. A move to a new pace must not itself be seen.
- CPU and GPU signals may guide the ratchet (headroom to speed up, for example), if that stays general (section 4.8).
- Stability must not depend on frame generation being on.
- Engine edits are allowed on branch `2.1`. The headset apps are in scope, the Vision Pro first. The ALVR v20 wire may be broken if a measurement asks for it.
- The lab's job is turned around: it verifies that the schedule is optimal and prices what would improve it.
- **A minilab on the laptop** (the only machine for the next days): generated scenarios (a game under heavy load, then light, then heavy again), Gaussian variations of the network's and the headset's times, with parameters taken from the real runs we keep (section 7.1).

## 1. Today: ten rules, nobody owns the phase

| Rule | Where | Constant | What it protects |
|---|---|---|---|
| Running start | shim `WaitForVsync` | 2 ms + a cost envelope that starts at 4 ms | the frame is ready before its boundary |
| GPU throttle | shim | at most 1 frame completing, 50 ms | no bunches from a GPU-bound game |
| Game fps lock, period multiplier | shim, IPC | `appMinPeriodUs`, `appPeriodMul` | the cap, x2 / x3 |
| Intake gate | host `on_boundary`, shim | 3 standing boundaries | a queue that stands |
| Keep-up window | host | 30 boundaries | no gate for a game that delivers in bunches |
| Drain | host | 30 boundaries, once a second | the gate's fallback |
| Late pick | host intake | 3 ms | a frame just after an empty boundary |
| Generation's owed pattern, arrival wait | host encoder | 4 ms | order of S(A, B), B; no flip around the boundary |
| Stamp sample: one in hand, sample wait, dark | host encoder | 3 ms, 100 ms | every output carries a fresh, real sample |
| Phase lock, display clock | host | p90 of the headset's wait at 8 ms | the frame is decoded before the headset's pick |

Each rule reacts to what its own stage sees. The phase between stages is what is left over, and it has two or more stable values a period apart: the generation's tight and standing regimes, the headset's 57 / 67 ms, the pose latency that flips between 25 and 35 ms for seconds at a time. Which one a session runs in is decided by an accident (two late frames at start, in the 2.0.8 archive), and a flip between them is the intermittent pacing the eye sees.

## 2. The idea in one paragraph

Every game frame gets a **ticket** when it is released: the display tick its first output is meant for, and the deadlines that follow backwards from that tick. The ticket travels with the frame. Every stage acts on the ticket, not on its queue. The governor sets the tickets from two things: one **reward** defined at the display (section 3), and the measured duration of each stage for this game and this network. The rules of section 1 become consequences (section 4). The same output schedule runs with and without frame generation (section 5).

## 3. The reward

### 3.1 Defined at the display

Everything the wearer can perceive of the schedule is in which picture each display tick shows and how old it is. No stage has a reward of its own. The code is `tools/governor/src/metrics.rs`.

- **Picture**: an output with new content. A rendered frame, or a generated one. A frame sent again is not a new picture.
- **Content time** of a picture: the display time its game frame was told to render for (what a game animates to). The cadence is judged on it.
- **Input time** of a picture: the release of its game frame (the game reads the controllers, the stick and its clock after that). The age is measured from it. Both are interpolated for a generated picture S(A, B, t).
- **Cadence** of a stream: the ticks one picture is held, as most pictures are. A game locked to half the display rate and shown two ticks per frame is as even as one at the full rate: the measure separates steadiness from frame rate, which a count of repeated ticks does not.

### 3.2 Three quantities, and a working order

**What can be defined, and what cannot.** Stability and latency are exact. Frame rate at the display is kept as its own line because a held release or a dropped frame lowers it. What cannot be derived is the order between them: that is a judgement of the eye. So the lab always reports the lines separately; the order ranks arms, and **a result where the lines disagree goes to the owner with the numbers**.

| Tier | Quantity | What it catches |
|---|---|---|
| **1. Stability** | **hitches** per minute: runs of 3 or more ticks without a new picture (30 ms and more at 100 Hz) | freezes |
| | **uneven seconds**: the share of 1 s windows in which more than 5 % of the pictures carry a step | a stretch of uneven pacing, a beat |
| | **cadence judder** per minute: five or more swings in a row, alternating, each at least half a period, in the time from one picture to the next or in the age of the tracking sample the shown frames carry (the owner's counter, 4.8) | a regime that flips: the 25 / 35 ms pose age, the 57 / 67 ms latency |
| **2. Frame rate** | rendered frames shown per second | releases held, frames dropped |
| **3. Latency** | `mean age + J x steps per second` | age, and the isolated late frame |

A **step**: a picture held a tick more or less than the cadence, or a content jump that differs from the cadence (a difference under 1 ms is none). A repeated tick is 1, a skipped frame is 1, a repeat and a skip (a hiccup) are 2.

Schedule X beats Y if it is better on tier 1; if they are equal there, on tier 2; then on tier 3. Better means: over the seeds of a scenario, the mean difference is beyond a tolerance (0.2 hitches or judders per minute, 1 point of uneven seconds, 0.3 fps, 0.5 ms) and beyond twice its standard error.

**Why the isolated step sits in tier 3.** A single late frame in a hundred does not make a second uneven, and the owner's eye passed it: on 2026-11-26 the target pick raised the hiccups from 8.3 to 15.0 per 1000 frames and "I didn't notice any stutter". What the eye does see is a stretch of uneven pacing, a freeze or a flip, and those are tier 1.

**What the minilab took out.** A line for a lasting change of the age's level was in the first draft. It fired on a latency that follows the game's load by a few milliseconds over a second, which nobody sees, and it is shown in the tables without being judged.

### 3.3 The exchange rate J

J prices an isolated step in milliseconds of age, inside tier 3 only. The two decisions of [evening 3](PLAN_E2E_FRAME_TIMING.md) are consistent with a hiccup worth between 1.2 and 6.9 ms·s: 4.6 ms for +0.67 hiccup per second was shipped, 1.0 ms for +0.85 was not kept. Tier 1 alone also explains both, so they do not pin J. **Start value: J = 1.5 ms·s per step**, fixed in the code, to be set by blind blocks between arms that are equal on tier 1.

### 3.4 Guards

1. **Order.** Pictures leave in order with timestamps that only grow. A rendered frame is dropped only by a counted rule.
2. **The stamp is a real tracking sample.** With generation: generation's rule (newer than the last frame sent, one kept in hand). Without: the sample the frame was rendered with, unless the owner takes the hold variant (5.3).

### 3.5 Left out, and why

- **Picture quality** (encoder preset, bitrate, synthesis, the network's scale): the user's settings, constraints of the plan.
- **Which level** (section 5: the ticks per game frame, the fill): the user's choice by default; whether it may move by itself is section 5.4.
- **Learning by trial.** The reward never makes the governor try a schedule on the wearer to see what happens. It scores runs, and it sets margins from measured distributions. The October Auto controller reacted to outcomes and oscillated.

### 3.6 Regret: what "optimal" means

The tiers judge a session: game, settings, network and governor together. The governor is judged against references computed from the same run:

| Level | It knows | Status |
|---|---|---|
| **The floor**: today's ten rules | what they know today | built (`floor.rs`); the governor must beat it on every scenario |
| Best causal policy | the distributions only, like the governor | not built: the gap to it is our regret |
| Oracle | every duration in advance | not built: the gap from the best causal policy to it prices each stage's jitter |

## 4. The design the minilab arrived at

Sections 4.1 to 4.7 are what is in `tools/governor/src/governor.rs`. It differs from the first draft of this plan where the minilab showed the draft wrong; 4.9 lists those turns.

### 4.1 One mechanism: the slack loop

A loop watches one deadline. For every frame it measures the **slack**: how long before the deadline the frame was ready (negative when late). It keeps the durations that slack has to cover over two windows, 2 s and 20 s.

```
target slack = the margin m that minimises   m + cost of a late frame x frames per second x share of frames later than m
               over each window (the larger wins), the share at most 1.5 %, plus 0.5 ms
```

- **A late frame's cost** is its step and what follows it: with frames kept in order, the frames behind it wait a period more until that has bled away (a triangle: `J + period^2 / (2 x rate)`, 6.5 ms·s at 100 Hz).
- **The target rises at once and falls slowly** (0.5 ms per second), so a margin is not given up on one quiet second. With the 20 s window, an unstable stretch is forgotten in about half a minute (a test holds it to that).
- **A lowering that was followed by a late frame raises the target by 1 ms**, and the raise decays in half a minute. This replaces the first draft's hold: no rule that only ever backs off, no memory beyond the raise.
- **What the loop steers moves at most 10 ms per second**, either way: the game's content runs 1 % fast or slow meanwhile. A late frame adds a period of slack by itself; it bleeds at that rate, a second per period.
- **The game's own stalls count neither way**: a cost over three game periods, the first 15 s after a start, a game that cannot hold the cadence (4.4).

The input is how long stages take, which does not depend on where we aim. That is how the plan differs by game and by network with no mode.

### 4.2 Without generation: no host queue, one loop end to end ("direct")

A frame carries the tracking sample it was rendered with, so nothing ties it to a tick of the host. The host encodes it when it arrives. The headset shows the frames in order, one per tick, never before their target tick. **One loop**: the frame's decode against its target tick at the headset, steering the game's release. One margin covers the game, the encoder and the link together, where today two margins stack (the frame before the host's boundary, the stream before the headset's pick) and a wait at the host can cost the frame its tick at the headset anyway.

The gate, the keep-up window, the drain and the late pick have nothing left to do: there is no intake queue to stand.

Direct keeps the frame's own sample, and with it the flip of 4.6. Once the judder counter was in the reward, the hold variant (5.3: the paced path of 4.3 with nothing generated) beat it, and hold is the minilab's default without generation (`AFX_DIRECT=1` runs direct). Which of the two the product takes is the owner's decision (section 12).

### 4.3 With generation: one output per tick, two loops ("paced")

Every output needs a fresh tracking sample at its own tick, so the host sends one output per tick. Two loops:

- **The game loop**: the frame's arrival against the host tick that takes it, steering the release. A frame that arrives after its tick is waited for 3 ms (the latest start), then the tick gets the newest frame again and the frame takes the next tick.
- **The headset loop**: the output's decode against its target tick, steering the host's grid.

**The outputs of a frame belong to their ticks.** A tick the encoder missed is not made up for: its output is dropped and the pattern goes on with the tick that is due. A saturated encoder then costs ticks without a new picture, not a schedule that falls behind.

### 4.4 Admission, and shedding

- A game that asks for its release after its time, three frames in a row, cannot hold the cadence (GPU-bound, CPU-bound): it is released at once and the loops leave the release alone. The first draft tested the frame's cost against the period; a pipelined game costs more than a period and holds the rate.
- Direct: more than one frame waiting for the encoder means the encoder is behind; the newest goes out and the older are dropped before they cost an encode.
- The headset drops only past a bound: more than three frames whose tick has come.

### 4.5 The headset: target ticks, in order, and the host owns the offset

Every output carries its **target display tick**. The headset shows the oldest decoded frame whose tick has come, one per tick, and reports for each frame when it was decoded against its own tick, and whether it was shown later (it stood behind another frame). It keeps no offset of its own: when frames stand, **the host moves its later targets** by that much, and the queue becomes margin the loop sees and bleeds. After a long stall the frames that follow are on their ticks again and nothing has to be undone.

The margin has no fold: on a link that needs it, it is longer than a period and the headset holds a frame in hand. `headset_cap_ms` bounds it (40 ms; the trade is in section 11).

Today's phase lock holds the 90th percentile of the headset's wait at 8 ms on every link. Its statistic cannot tell frames that wait 8 ms from frames that straddle the pick.

### 4.6 The release and the tracking samples

Without generation, a release that sits close to the instant the tracking samples arrive takes the same sample twice and then skips one: the sample's age flips by a period (the 25 / 35 ms of the lab; in the minilab under the floor and under the governor alike). The governor keeps the release 2 ms clear of that instant by asking for that much more slack, at the loop's rate. It cannot stop the flips a late sample causes, nor the ones of a bleed that carries the release through that instant; the hold variant (5.3) can, because it stamps as generation does. (Crossing the instant in one frame was tried: the release then jumped back and forth on the noise of the measured place, and the judder rose six times.)

### 4.7 Today's rules, after the change

| Today | Becomes |
|---|---|
| Running start, cold envelope | the release steered by a slack loop; no cold constant (a start is 15 s of grace) |
| Gate, keep-up window, drain, late pick | gone without generation (no host queue). With generation: frames in order and the latest start |
| Owed pattern x2 / x3, arrival wait | outputs tied to their ticks; the latest start |
| Fps lock, period multiplier | the ticket's cadence |
| Phase lock target (p90 at 8 ms) | the headset loop's target, from the link's own spread, without a fold |
| GPU throttle | stays in the shim |
| Stamp sample rules | stay as built |
| Headset's target pick | target ticks in order; the host owns the offset |

### 4.8 Signals from the CPU and the GPU: earlier, not different

The reward stays at the display: the wearer does not see a GPU load. The signals are inputs. They let the governor act before the display shows a problem, and they are the only way to see room above the pace it is holding. Without them the same rules work from arrival times alone, later. **None of them is in the minilab yet**: its stages are mocks that draw durations.

| Signal | Exists today | Use |
|---|---|---|
| The game's GPU time per frame | VDXR's measure, through the shim (IPC 42 `gameGpuMsSum` / `gameGpuFrames`, a running sum: the window's mean) | room on the GPU: `1 - (game + generator + foveation + encode) / period`; a rise toward the period lifts the release's target before a miss |
| The game's CPU time per frame | VDXR's trace (`xrWaitFrame` return and `xrBeginFrame` to `xrEndFrame`; p50 / p95 in the debug log) | the same for the CPU; says which of the two binds |
| The GPU throttle's wait | shim (2.0.8's release trace, telemetry only) | the game is GPU-bound now |
| The host's own GPU time | generator, foveation (`nvh_last_ffr_gpu_ms`), encode | its share of the period |
| NVML load, clocks, power state | `gpu.csv` in debug sessions | diagnostics only: sampled, not per frame |

**Four more, from the owner (2026-12-22, read against what a stutter meter looks for).** None needs ETW or a driver; all are per second or cheaper.

| Signal | Source | Use |
|---|---|---|
| Wake lateness on several threads at once | the clock thread's is measured (`vsync_late`); the same number on the encoder and intake threads | every thread late at the same instant is a stall of the system (a DPC, an interrupt storm, a context-switch stall): the miss is charged to "CPU or system", left out of the windows (4.1), and the deadlines widen. One thread late alone is that stage's own work |
| Cadence judder | release and arrival timestamps the host already has | a counter of alternations: five or more swings in a row, each at least half the interval. In the record of 6.5 for the guard. **In the minilab's reward since 2026-12-22 (3.2)**, where it found the flip of 4.6 at once |
| Video memory against its budget | `IDXGIAdapter3::QueryVideoMemoryInfo` (current usage, budget), once a second, in the host | the host, the game, RIFE and NVENC share the video memory (the RTX 3080 Ti). Over the budget, the game's spikes are evictions: they count as stalls and stay out of the windows. The guard can say so |
| Why the GPU slows | NVML's clock throttle reasons and power state, once a second | a power cap or a thermal limit explains a GPU time that climbs. A label on the record, not an input of the ratchet |

**Is it general?** The per-frame times are: they come from our own runtime for any OpenXR game on D3D11, with no knowledge of the game. A libOVR title or a stock VDXR has none, and falls back to arrival times.

**What October says.** The Auto controller stepped up on "cost under 80 % of the budget" and was back 5 s later: the cost it had (release to GPU done) read 5 to 10 ms at x3 for every game, the tail of work already queued. "It never measured a capability", and the readout was removed (IPC 31). VDXR's GPU time is a different measure and has never been tested as a predictor. So before any rule leans on it, the lab answers two questions: does a rising GPU or CPU time lead the first late frame by a second or more, and does the time measured at one level predict whether the level above holds.

**The CPU.** When the CPU is the limit it chokes the game, the tracking and our own threads together, and nothing in the schedule gives it back. The governor widens its deadlines by the wake lateness it measures and charges the misses to the CPU in the record, so the guard can say so. Its own cost is the part it controls: the shim's release spin (1.5 ms at most, on the game's thread) and the clock's spin (0.6 ms). Whether they should shrink when the game is CPU-bound is a lab question, not assumed.

### 4.9 Where the minilab turned the first draft

| The draft said | The minilab showed | Now |
|---|---|---|
| every move at 1 ms per second | a period of slack then takes 10 s to bleed, and a late frame costs 50 ms·s of age; and a slow move through the samples' arrival flips the stamp for seconds | 10 ms per second (1 % of the content's rate) |
| a lowering followed by a hitch is held off 30 s, doubling | every late frame during a bleed counted; a game was held a period late for minutes | a raise of 1 ms that decays |
| the tick waits 3 ms for its frame (the latest start) | a frame saved at the host by starting late then missed its tick at the headset: a hiccup in place of a late frame | without generation there is no host tick to wait at; with generation the wait is priced |
| the headset keeps the frames in order and shifts its targets itself | after one long encode it held every later frame for seconds | the host owns the offset (4.5) |
| a frame's cost over its period means the game cannot be paced | a pipelined game costs more than a period and holds the rate | the game asking late, three times (4.4) |
| a level-change line in tier 1 | it fired on a latency that follows the load | shown, not judged (3.2) |
| synthetic link: a Gaussian with rare bursts | the recorded links have a p99 about 10 ms over the median and p99.9 about 20 ms | recorded sessions replayed (7.1) |

## 5. Stability with and without generation

### 5.1 Why generation steadies the pacing

Three separate things, and only the third is synthesis:

1. **The game is locked to a whole fraction of the display rate, with room.** At x2 it has two periods for a frame it could nearly render in one: its cost is far from its deadline and it rarely misses.
2. **The host sends one output on every tick, each with a fresh sample.** The headset sees a metronome: its queue, its pick and its pose age do not change with the game's timing, and a head turn stays at the display rate when the content stalls.
3. **A missing picture is concealed**: interpolated, or the last frame turned to the new sample.

Without generation today, none of the three holds: the game runs at whatever it reaches, a tick with no frame is left empty, and a frame carries the sample it was rendered with, whose age follows the game's timing (the 25 / 35 ms flip).

### 5.2 One output schedule, the regime as two choices

| | Fill: neural / edge | Fill: hold | Passthrough |
|---|---|---|---|
| **1 tick per game frame** | | candidate (5.3) | today's generation off |
| **2 ticks** | today's x2 | candidate: a locked half rate, each frame shown twice | |
| **3 ticks** | today's x3 | candidate | |

- **Ticks per game frame** is tool 1 without synthesis: the lock. A game that cannot hold the display rate and whose user does not want generated frames gets a steady half rate in place of an uneven 70. Oculus offers the same choice ("45 fps forced, ASW disabled"). Today's fps lock takes any value; on the grid it is a divisor.
- **Fill: hold** is tools 2 and 3 without synthesis: every tick sends the newest rendered frame turned to a fresh sample, by the generator's existing real-frame output (`Plan::Fg`, mode 0). No optical flow, no network.
- **Passthrough** stays as it is: the frame goes straight to the foveation pass, the cheapest path.

Both choices are the user's (3.5). The governor's mechanism is the same in every cell: tickets and slack loops (4.1).

### 5.3 What the governor has when generation is off

| Tool | Status |
|---|---|
| Direct (4.2): no host queue, one loop from the release to the headset's tick, the release kept clear of the samples' arrival (4.6), the GPU throttle | the plan's core, built in the minilab; it needs no generation |
| The lock to 2 or 3 ticks with hold | candidate regime, the user's choice; not in the minilab yet |
| Hold at 1 tick: the metronome for a game that runs at the display rate | **built in the minilab as a switch (`Tuning::restamp`): section 11. A hypothesis on a real headset** |

The hypothesis is that a metronome stream steadies the headset without synthesis. For it: the owner's experience that generation always helps the pacing, and the open finding that the headset's queue changes regime when a frame goes missing. Against it:

- The headset already re-presents its last frame with its own reprojection, so hold adds nothing to the picture itself.
- Host-side stamping without generation was tried twice in October: the Vision Pro trembled (the re-stamp of 10-13, parked), and the "compositor-like" mode did not change the feel (removed). Both predate the shim's compose index fix and the one-in-hand rule that generation's stamping has run on since.
- It costs the generator's output pass on every frame (0.27 to 1.38 ms by picture preset, 3080 Ti laptop, 2026-11-20), a history copy, and an encode on every tick.

So: an A/B on the rigs and on the headset before it becomes a choice. The minilab's answer, with its mocked headset: hold takes the pose flip of 4.6 away entirely and costs 2 to 4 ms of age (section 11).

**The game below the display rate with no lock** stays a free run. Holding its releases to even out its frames is what slot pacing v1 to v6 and the gate tried on GPU-bound games; it lowered the frame rate and steadied nothing. The tiers will show its uneven seconds, and the guard can advise the lock or x2.

### 5.4 The level by itself (Auto): designed for, decided later

Section 4's loops move the release and the grid. This is the other meaning of "ratchet the pace": the level itself, from 1 tick per game frame to 2 or 3 and back, with the user's fill.

**What the ticket makes possible.** A change of level can be made without a step:

- With hold, at any frame boundary: the frame before the change is shown one tick, the next one two, and the onset age stays flat.
- With a generated fill, the level above is a period younger (interpolation waits for the next frame). Going to generation, the release first moves a period earlier at the loop's rate, then the level changes. Coming back, the level changes and the period bleeds.

**The rule it would follow.** Down when the tier 1 lines say the level does not hold: 3 of the last 5 seconds over the ceiling, stalls left out (4.1). Down early when the signals of 4.8 say the game's time has reached the period. Up when they show room for the level above for a dwell of 30 s, with 4.1's decaying raise on a failed attempt.

**October's record.** The Auto controller did this and was removed on 2026-10-17 with the decision "the engine does not change the level during a run, ever". What went wrong, from the findings: the cost could not judge a faster level (4.8); the game's stalls were read as failures; a trial up was the measurement, so every probe was seen; and a level remembered from one headset was wrong on the other. The first three have an answer above. Whether the answers hold is unproven.

**Proposal.** Build sections 4 and 5.1 to 5.3 first; they need no level change. Auto is the last phase, a choice next to off / x2 / x3 that the user takes, and only if the lab shows the game's GPU and CPU time predicting the level above. Until then the level is the user's, with the guard's advice.

## 6. Implementation

### 6.1 The pieces

- **`tools/governor`**, a Rust crate with no dependency (built, section 11): the policy behind one interface (`sim::Policy`: the release, the arrival, the tick, what the encoder thread plans, the headset's report), with no clock read and no lock inside. The minilab drives it; the host will drive the same code.
- **Driver** (not built): the host's clock thread (`clock.rs`). It waits for the next deadline or the next event, calls the governor, carries out the actions. The intake and encoder threads become executors.

```rust
struct Frame  { n, release, arrival, stamp, told, ticket }                  // a game frame; the ticket is the host tick it was released for
struct Output { kind: Real | Synth(f64) | Again, b, a, stamp, tick, target } // what a tick sends; the target is the headset's display tick
struct Report { tick, target, shown_at, slack_ms, early_ms }                 // the headset, per frame it decoded
```

### 6.2 Estimators

Per loop a ring of the last 20 s of durations, 4.1's target recomputed four times a second over its last 2 s and over the whole ring. The game's CPU and GPU time per frame would go into rings of the same kind (4.8). Loading screens and frames without a projection layer are left out. The game's record (`games.rs`) keeps the lead that held per regime, so the next session starts from it.

### 6.3 IPC 44

- Host to shim: the ticket under a seqlock. Out: `runningStartMs`, `intakeWaiting`, `intakeGate`, `appPeriodMul`, `appMinPeriodUs`.
- Shim to host: the ticket id with each frame, the actual release, the throttle's wait.
- The shim keeps the precise sleep and spin, the GPU throttle, the free waits, the publisher. With no ticket (host gone) it releases at the tick, as its path without running start does today.
- The libOVR bridge follows the version.

### 6.4 The headset

The design of 4.5 needs two things of the headset app that it does not do today: show frames in order by a target tick the host gives (today: its own target pick), and report per decoded frame its margin to that tick and whether it was shown later. Both fit ALVR's Reserved messages; the frame's video packet is unchanged if the target travels as "timestamp plus an offset the host sends". Whether v20 carries it well enough, or a wire change is cleaner, is open (section 12). A stock client keeps today's phase lock: the governor runs with `Headset::Newest`, and the minilab says what that is worth (section 11).

### 6.5 The tiers in the release build

Per 10-second window in the game record, from counters only: hitches, uneven seconds, cadence judder, frames shown, the host's part of the age, steps, the loops' targets, and which stage each step is charged to (the game late, the encode late, the headset late). The VR guard can then name the stage. The absolute age needs the clock offset between PC and headset; comparisons inside one connection do not.

## 7. The lab

### 7.1 The minilab (`tools/governor`, no GPU, no headset)

One Rust crate with no dependency holds the policy and a model of the pipeline around it, so the code that is judged is the code the host will run. Built 2026-12-22; results in section 11.

```sh
cd tools/governor
cargo test --release                                         # the reward, the scenarios, what must stay true (tests/minilab.rs)
cargo run --release --bin minilab                            # the built-in scenarios, floor against governor, 16 seeds
cargo run --release --bin minilab -- --random 300 --seeds 6  # scenarios drawn at random
python3 ../../harness/minilab_profile.py <sessions> <out>    # profiles from the debug sessions we keep
cargo run --release --bin minilab -- --profiles <out> --link-scale 0.5
```

- **The pipeline model** (`sim.rs`): every stage is a mock that takes a drawn duration. The game (CPU then GPU time per frame, the GPU throttle), the host's grid, the intake, the encoder (one output at a time, a mailbox where the newest job wins), the link and the decoder, the headset's ticks and its pick (three client designs: today's, target ticks, in order), the tracking samples on their way back. Event by event, on one clock.
- **Scenarios** (`scenario.rs`): phases of game load (heavy, light, heavy), each with a mean, a Gaussian spread and spikes; the same for the encoder, the link and the samples. Ten built in, any number drawn at random (refresh rate, generation off / x2 / x3, loads from 30 to 120 % of the period, CPU-bound or GPU-bound). Seeded: a run repeats exactly.
- **Recorded sessions** (`harness/minilab_profile.py`): the per-frame encode and link times of 33 sessions of real headsets (2026-10-27 to 12-04, 6,700 to 48,000 frames each), replayed in order under the built-in games. ALVR's network figure is a remainder that also holds the tracking sample's way up, so its spread is too wide; shrunk to half around its median (`--link-scale 0.5`) the floor's model shows the share of stale ticks the real headsets showed (0.7 to 2.9 % against 0.3 to 1.9 % on the clean sessions). Both scales are run: 0.5 as the calibrated link, 1.0 as a harsh one. The profiles stay out of the repository.
- **Two policies behind one interface**: `floor.rs`, the ten rules ported from `driver.cpp`, `pipeline.rs` and `phase.rs` with their constants, and `governor.rs`.
- **The reward** of section 3 (`metrics.rs`), computed from what the modelled headset shows, and a verdict per scenario over its seeds.

What the minilab cannot say: GPU contention between the game and the host (a stage's duration does not depend on the schedule here), the two clocks' drift, pipelined engines, the real headset's pick and compositor, anything the eye judges. The rigs and the headset come after it, not instead of it.

### 7.2 Rigs and headset

1. **Corpus.** The archived runs (the six of 2026-12-18, the follow-the-frame runs of 12-03 / 12-04, the pacing scenarios), new captures with the probe's replayed loads (`pacing_load.py`), field debug sessions that have per-frame files.
2. **The tiers, the oracle and the best causal policy** from a run's recorded durations (`harness/`, no GPU).
3. **Simulator**: the governor crate fed with the same durations. Its assumption, to check on the rigs: a stage's duration does not depend on the schedule. GPU contention breaks it to some degree.
4. **Invariants** as tests (`tests/minilab.rs` has the first: a run repeats, the floor shows the archive's standing period, the governor leaves none, drops nothing and freezes nothing on the built-in games, an unstable stretch is forgotten). To add: timestamps only grow; one injected late frame costs one step.
5. **Rigs** (3080 Ti, 5090): governor against 2.0.7, interleaved, the tiers and the regret.
6. **Headset**: blind blocks, as on 2026-11-26. They decide a release, set J (arms equal on tier 1), and check the numbers taken from the owner's eye: the 1.5 % ceiling, the 5 % of an uneven second, the 1 % of the content's rate a loop may move.

## 8. Components

| Component | Change |
|---|---|
| `ovrshim/driver.cpp` | `WaitForVsync`'s policy becomes a ticket executor |
| `ovrshim/ipc.h` | version 44 (6.3) |
| `tools/governor` (new) | timeline, estimators, policy |
| `tools/host` | `clock.rs` drives the governor; `pipeline.rs` `on_boundary`, the intake rules and `FgState`'s schedule become executors of one output schedule; `phase.rs`, `display_clock.rs` stay as the clock model; `games.rs`, `stats.rs` carry the tiers |
| `nvenc/` | per-step timings reported; the generator's real-frame output usable without a pair (5.2) |
| `alvr/` | the headset's typed record extended (phase 4); wire types unchanged |
| visionOS app | the per-frame line (phase 4) |
| `harness/` | tiers, oracle, simulator, invariants; `fg_age.py` with the interpolated age |
| Windows | the regime's two choices, if 5.3's A/B keeps them |
| Settings, docs | the lab switches of the retired rules go; `ARCHITECTURE.md` threads, `PERFORMANCE_KNOBS.md`, `EXPERIMENTAL_SWITCHES.md` |

## 9. Phases and gates

| Phase | Work | Gate |
|---|---|---|
| 0 | The minilab: the pipeline model, the floor (the ten rules), the reward, scenarios from real data. The governor algorithm designed in it, against the floor. No engine edit. **In progress: section 11** | The floor model reproduces the archived runs. The governor beats the floor on every scenario: no tier worse, at least one better |
| 1 | The crate, the simulator, the invariants. Shadow mode in the telemetry build: tickets computed and logged beside today's rules, the signals of 4.8 per frame | The simulator's prediction of a shadow run matches what the run did (tiers 1 and 2 equal, tier 3 within 1 ms). The two questions of 4.8 answered |
| 2 | The host follows the plan with generation: outputs tied to their ticks, the game loop. The shim unchanged | Rigs: no tier worse |
| 3 | Tickets to the shim, IPC 44: the release steered by the loops | Rigs, then the headset: no standing period left in a steady game, no tier worse |
| 4 | The headset app: target ticks in order, the per-frame report; then direct without generation, and the headset loop | Headset, blind blocks |
| 5 | Lab switch: hold at 1 tick, the lock at 2 and 3 ticks with hold (5.3) | Lab, then headset; kept as choices only if tier 1 gains |
| 6 | The retired rules and switches removed; docs; 2.1.0 | The full suite |
| later | Auto level (5.4), only on the owner's go and if the signals predict the level above | Lab with scripted scene transitions, then headset |

## 10. Open questions and risks

- **The order of the three lines is a working assumption** (3.2). If blind blocks show the eye preferring a younger, slightly less even stream, the uneven seconds move to tier 3 with a price.
- **A two-way ratchet can hunt.** The targets rise at once and fall slowly, the slack is a median, the moves have a dead band; the minilab's headset loop hunted by 2 to 4 ms before that. Scene transitions in the minilab are synthetic steps of load; the probe's replayed loads (2.0.8) are not in it yet.
- **The signals may not lead.** October's cost did not measure a capability. If VDXR's GPU time does not either, the ratchet runs on arrival times and the Auto level is dropped.
- **Numbers that are judgements**: J and the 1.5 % ceiling (one evening), the 5 % that makes a second uneven, the 1 % of the content's rate a loop may move (assumed unseen, unmeasured), the 3 frames the headset may hold behind.
- **Stage durations may depend on the schedule** (GPU contention). The simulator assumes they do not.
- **Pipelined engines.** The just-in-time release could not engage on them (2026-11-26). The lead rule is not the same rule, but its cost samples must be matched to the right release, and that is unproven.
- **The constants being retired hold field lessons** (gating on one boundary skipped 16 % of the releases; the keep-up window came from Cyberpunk). Those sessions have no per-frame file in the release flavour: the corpus needs debug captures of the same games.
- **The headset's part is a mock.** The in-order pick with target ticks, the per-frame report and the host-owned offset are a design, not the app's code; the 1.5.1 target pick is mocked as "the newest decoded frame". The client rig (the real `EventHandler.swift` on Linux) is where it is checked first.
- **The floor's model is checked on one finding only**: the standing period of the 2026-12-18 runs (section 11). The rest of it is a port by reading.
- **Hold without generation changes the stamp of a real frame** (5.3). It is the path that trembled in October.
- **It replaces a frame path that works.** Hence shadow mode, and a gate after every phase.

## 11. Built so far (2026-12-22, on the laptop: no GPU, no headset)

**What exists.** `tools/governor` (7.1): the pipeline as mocks, the reward, the floor, the governor, 20 tests. `harness/minilab_profile.py` and 33 profiles of recorded sessions (kept outside the repository). Nothing in the engine or in a headset app has been touched.

### 11.1 Do the ten rules work in the model?

| Check | The real system | The floor's model |
|---|---|---|
| The standing period with generation, steady x2 (the 2026-12-18 owner runs) | every frame waits a period in the intake from the second frame on: `queued / reals` 0.99, 13.1 to 13.4 ms from arrival to the boundary that takes it, in six runs of six; 20 of 24 runs on 12-03 / 04 | the same cause (the 4 ms cold envelope: frames 2 and 3 arrive 10 ms after their targets): `queued / reals` 1.00, 10.8 to 12 ms, in most of 16 seeds; the others start in the tight regime (2 ms) |
| Stale ticks at the headset on the recorded links | 0.3 to 1.9 % in the clean sessions | 0.7 to 2.9 % with the link's spread at half (the calibration of 7.1); 7 to 22 % with the raw figure |
| The pose age flipping without generation | 25 / 35 ms for seconds at a time (lab, 2026-11-24); 7 to 20 % of frames with a repeated timestamp in heavy games | 7 to 17 % of frames with an irregular stamp; the judder counter fires |
| Everything else | | a port by reading; not checked against a run |

### 11.2 The governor against the floor

A scenario is won when, over its seeds, a tier is better and no tier before it is worse (3.2). The game start's first 5 s are left out.

| Scenarios | Wins / ties / losses | Hitches per minute | Cadence judder per minute | Uneven seconds | Ticks with a new picture | Age (ms) |
|---|---|---|---|---|---|---|
| Built in, 10 x 16 seeds | **10 / 0 / 0** | 0.01 -> 0.00 | 14.5 -> 0.0 | 22.0 % -> 0.0 % | 95.8 % -> 99.9 % | 74.0 -> 75.0 |
| Random, 300 x 6 seeds | **297 / 1 / 2** | 2.76 -> 0.06 | 24.1 -> 0.0 | 70.4 % -> 0.2 % | 90.7 % -> 99.8 % | 75.5 -> 85.8 |
| Recorded sessions, calibrated link, 264 x 4 seeds | **246 / 7 / 11** | 12.4 -> 0.48 | 26.3 -> 12.6 | 45.3 % -> 20.5 % | 90.1 % -> 94.9 % | 79.8 -> 95.4 |
| Recorded sessions, raw link figure (harsh), 264 x 4 seeds | **264 / 0 / 0** | 15.1 -> 0.57 | 37.1 -> 12.8 | 85.4 % -> 20.5 % | 84.2 % -> 94.8 % | 79.5 -> 101.9 |

Floor -> governor, means over all scenarios of the row. The governor here: hold without generation, the in-order headset with target ticks, the headset's margin capped at 40 ms.

**Reading it.**

- **The gain is stability, and on a bad link or an encoder with long tails it is paid in latency**: about 1 ms on the built-in scenarios, 10 on the random ones, 16 on the recorded sessions. Capping the headset's margin at 10 ms brings the recorded sessions to 90.0 ms (+10) with 242 / 7 / 15; at 20 ms, 93.8 ms with 249 / 7 / 8.
- **With generation on a steady game the standing period is gone**: 87.4 -> 80.8 ms at x2, 102.7 -> 91.4 at x3 (built in), with fewer steps.
- **The 11 losses on the recorded sessions** are three sessions. Two have an encoder that is saturated when their encode times are replayed at 100 outputs a second (encode median 9.3 and 9.6 ms): the governor has far fewer hitches there (27 to 66 per minute down to 0 to 13) and less judder, but 2 to 10 points more uneven seconds and 22 to 38 ms more age. The third loses on latency alone, 2 to 5 ms, with the stability counted equal (0.5 to 0.9 % of uneven seconds against none).

### 11.3 Where the gain comes from

| Variant | Built in | Random 300 | Recorded, calibrated |
|---|---|---|---|
| The governor as above (hold) | 10 / 0 / 0 | 297 / 1 / 2 | 246 / 7 / 11 |
| Direct in place of hold (the frame keeps its render sample) | 8 / 1 / 1 | 277 / 1 / 22 | 224 / 9 / 31 |
| Hold, the headset drops a late frame in place of keeping the order | | | 243 / 11 / 10 |
| **Today's headset app** (no target tick, today's phase lock), the host's side only | 8 / 1 / 1 | 190 / 69 / 41 | 150 / 37 / 77 |

- **Most of the gain needs the headset app.** With today's app the governor removes hitches (2.76 -> 0.42 per minute on the random scenarios) and loses about one scenario in five to seven: the uneven seconds stay where the headset's pick puts them.
- **Hold against direct**: direct is 1 to 3 ms younger; hold has no cadence judder at all (0.0 against 6.6 per minute on the random scenarios), which is what decides once the judder counter is in tier 1.
- **In order against dropping**: within a few scenarios of each other. An A/B for the headset, not for the minilab.

### 11.4 Not in the minilab

GPU contention (a stage's duration does not depend on the schedule), the two clocks' drift, pipelined engines, frames without a projection layer, the CPU and GPU signals of 4.8 and the system-stall rule, the locked half and third rates with hold, the level moving by itself, the oracle and the best causal policy, recorded game costs (the recorded sessions give the encoder and the link; the games are the built-in ones). The headset's side is three mocks, none of them the app's code.

## 12. Decisions for the owner

1. **Without generation: hold or direct.** Hold wins in the minilab and makes generation off behave like generation on. It restamps real frames on the host, the path that trembled on the Vision Pro in October (before the compose index fix and the one-in-hand rule), and costs the generator's output pass and an encode on every tick. Direct needs none of that and keeps the pose flip.
2. **How much latency a bad link may cost.** The cap on the headset's margin: 10, 20 or 40 ms (11.2). It is the one knob that trades the last hitches for age.
3. **The headset app's part**: target ticks shown in order with a per-frame report, on the Vision Pro first. Without it the host's side alone is not consistently better (11.3). Whether it rides on v20's Reserved messages or on a wire change.
4. **The numbers that are judgements** (section 10): J, the 1.5 % ceiling, the 5 % of an uneven second, the 1 % of content rate. Blind blocks set them; until then they are mine.
5. **What comes next on the laptop**: more of the minilab (recorded game costs from the lab runs, the system-stall and signal rules, pipelined engines, the oracle), or the client rig (the real `EventHandler.swift` against the in-order pick), or the host's shadow mode (an engine edit, phase 1).
6. **The level by itself** (5.4) stays open.
