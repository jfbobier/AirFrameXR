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

Everything the wearer can perceive of the schedule is in which picture each display tick shows and how old it is. No stage has a reward of its own.

- **Picture**: an output with new content. A rendered frame, or a generated one. A frame sent again is not a new picture.
- **Content time** of a picture: the release time of its game frame (the game reads the controllers, the stick and its clock after that). For a generated picture S(A, B, t) it is interpolated: `c = c_A + t (c_B - c_A)`.
- **Onset age** of picture n: `a_n = (display time of the first tick that shows it) - c_n`.

A perfectly paced stream has a constant onset age. This holds at any regular cadence: a game locked to half the display rate and shown two ticks per frame is as flat as one at the full rate. So the measure separates steadiness from frame rate, which a count of repeated ticks does not.

`fg_age.py` (2.0.8) takes B as the reference of a generated output and differs by a constant per position; it gets the interpolated form in phase 0.

### 3.2 Three quantities, and a working order

**What can be defined, and what cannot.** Stability and latency are two readings of one measured thing, the onset age: its level is the latency, its flatness is the stability. Both are exact. Frame rate at the display is not a third axis of the schedule: at a given regime a frame the governor loses is a step in the onset age. It is kept as its own line because a held release lowers it without making the age uneven. What cannot be derived is the order between them. That is a judgement of the eye, and the only evidence is one evening (below). So the lab always reports the three lines separately; the order is used to rank arms and to define the best causal policy, and **a result where the lines disagree goes to the owner with the numbers, it is not settled by the rule**. The safeguards of section 4.3 (the governor never causes a step) do not depend on the order.

| Tier | Quantity | What it catches |
|---|---|---|
| **1. Stability** | **hitches** per minute: runs of 3 or more ticks without a new picture (`stale3`, 30 ms and more at 100 Hz) | freezes |
| | **shifts** per minute: the median onset age of a 1 s window moves by half a period or more against the window before | the flip between two regimes |
| | **wobble** (ms): the spread (p95 - p5) of the onset age inside a 1 s window, averaged over the session | a beat, bunching, a stretch of uneven pacing |
| **2. Frame rate** | rendered frames shown per second | releases held, frames dropped |
| **3. Latency** | `mean onset age + J x steps per second`, a step being `abs(a_n - a_(n-1)) / T` when it exceeds 1 ms | age, and the isolated late frame |

Schedule X beats Y if it is better on tier 1 beyond the runs' spread; if they are equal there, on tier 2; then on tier 3. Equal means inside the lab rule of `ab_report.py` (the same direction in every pair, a difference above three times the larger within-arm range), 0.5 fps on tier 2, 1 ms on tier 3.

**Why the isolated step sits in tier 3.** A single late frame in a hundred does not move the wobble (it is outside p5 to p95), and the owner's eye passed it: on 2026-11-26 the target pick raised the hiccups from 8.3 to 15.0 per 1000 frames and "I didn't notice any stutter". What the eye does see is a stretch of uneven pacing, a freeze or a flip, and those are tier 1, never traded. The same evening reads correctly in the tiers: today's arm sat at 57 ms in 13 of 45 windows and at 67 in the rest (shifts), the shipped arm at 57 in 52 of 60 (steadier, and 4.6 ms younger); the 6 ms arm had a minute with 5 to 10 % of frames dropped (wobble) and was not kept.

### 3.3 The exchange rate J

J prices an isolated step in milliseconds of age, inside tier 3 only. The two decisions of [evening 3](PLAN_E2E_FRAME_TIMING.md) are consistent with a hiccup (a repeat and a skip, 2 steps) worth between 1.2 and 6.9 ms·s: 4.6 ms for +0.67 hiccup per second was shipped, 1.0 ms for +0.85 was not kept. Tier 1 alone also explains both, so they do not pin J. **Start value: J = 1.5 ms·s per step**, fixed in the code, to be set by blind blocks between arms that are equal on tier 1 (section 7).

### 3.4 Guards

1. **Order.** Pictures leave in order with timestamps that only grow. A rendered frame is dropped only by a counted rule (the intake's bound).
2. **The stamp is a real tracking sample**, chosen by generation's rule (newer than the last frame sent, one kept in hand). Its age at the display (the headset's latency figure) is reported beside the three tiers and must not flip: an alternating sample age trembles on the Vision Pro.

### 3.5 Left out, and why

- **Picture quality** (encoder preset, bitrate, synthesis, the network's scale): the user's settings, constraints of the plan.
- **Which level** (section 5: the ticks per game frame, the fill): the user's choice by default, and the tiers of a finished session feed the VR guard's advice. Whether the level may also move by itself is section 5.4, an open decision with October's record against it.
- **Learning by trial.** The reward never makes the governor try a schedule on the wearer to see what happens. It scores runs, and it sets margins from measured distributions. The October Auto controller reacted to outcomes and oscillated.

### 3.6 Regret: what "optimal" means

The tiers judge a session: game, settings, network and governor together. A 70 fps game on a 100 Hz display wobbles whatever we do. The governor is judged by **regret** per tier, against two references computed from the same run's recorded stage durations:

| Level | It knows | What the gap says |
|---|---|---|
| Oracle | every duration in advance | the floor for this run |
| Best causal policy | the distributions only, like the governor | best causal minus oracle = the price of jitter, per stage: what narrowing that stage's spread is worth |
| The governor | its own estimates | governor minus best causal = our regret, to remove |

**Optimal, as the lab checks it: on every run of the corpus, tier 1 and tier 2 equal to the best causal policy's, and tier 3 within 1 ms of it.** The second gap is how the lab informs the next gain: it prices a faster encode, the early hand-over or a steadier link before anyone builds them.

## 4. What the reward makes of the rules

### 4.1 A margin has a price, and a ceiling

A margin m in front of a deadline costs m of age on every frame and saves misses. With f frames per second through the deadline, a miss worth b steps, and D the stage's measured duration beyond its typical value:

```
cost(m) = m  +  J x b x f x P(D > m)       target = the m that minimises it over a window of samples (4.2),
                                           raised until P(D > m) <= 1.5 %
```

The minimum is tier 3's trade. The ceiling is tier 1: 1.5 % is the level of evening 3's shipped arm, the highest share of late frames the owner's eye has passed. A margin never needs to exceed one game period; a frame later than that is a miss whatever the margin.

Checked against what we have, at 100 frames per second (a hiccup: raise while one more ms removes more than 0.33 point of misses; a single step: 0.67):

- Lock 6 to 8 ms: 0.85 point of hiccups for 1.0 ms: raise. The owner kept 8.
- The standing frame at the headset: 0.67 point for 4.6 ms, 0.15 per ms: not worth it. The target pick shipped.
- Host intake, lab 2026-12-04, keep-up 5 against 30: 0.6 point of late frames for about 2.4 ms: the shorter wait wins.

This is how the plan differs by game and by network with no mode: a tight distribution gets a small margin, a jittery one a large margin. Its input is how long stages take, which does not depend on where we aim.

### 4.2 The release lead moves both ways, gradually

Today the lead from a frame's release to the tick that uses it has two values a period apart, and the rules of section 1 move between them. The standing regime has no re-sent frame and about 10 ms more age. The tight one is 10 ms younger, and the one lab run that held it re-sent 229 frames in 1800 outputs (2026-12-04).

With a ticket the governor knows the tick, and the lead is one continuous number: `lead = typical cost + margin`.

- **Two windows.** 4.1's target is computed over the last 2 s and over the last 20 s, and the lead follows the larger. A scene that gets heavier lifts the short window within a second or two. When the unstable stretch ends, the short window clears in 2 s and the long one in 20 s: a burst is forgotten in about half a minute, it does not set the session.
- **The lead moves at most 1 ms per second, up or down**, by releasing each frame a little earlier or later. That is under the 1 ms bar inside every 1 s window, so the move is neither wobble nor a shift: the new pace arrives without being seen. A whole period takes 10 s at 100 Hz.
- **A miss adds a period by itself.** The late frame takes the next tick and the frames behind it wait a period more. This is the only fast move, and it is the miss, not the governor. The governor never removes that cushion with a skipped output or a dropped frame; it lets it bleed at the same 1 ms per second, down to the target.
- **So a stretch that misses every second keeps its cushion** (stable and a period late, today's standing regime, now chosen), **and the calm stretch after it is back at its own target within half a minute.** A steady game loses its startup cushion in seconds. 2.0.8's question has both answers: the standing period is right in the first case and wrong in the second.
- **Earlier than the miss.** When the CPU or GPU time of the game's frames climbs toward the period, the lead can rise before the first late frame (4.8).
- **The target may lie between today's two regimes**, where today's rules cannot stay.
- **Start.** The first tickets aim one game period further than the cost known so far (the game's record from its last session, else nothing), and bleed from there. This replaces the 4 ms cold envelope.

**Admission.** If the game's typical cost exceeds its period (GPU-bound, the Cyberpunk case), no lead helps and any hold costs shown frames: the game is released at once and its frames go out in arrival order, as today.

### 4.3 The ratchet's safeguards

The ratchet goes both ways for the whole session. Four things keep it from amplifying what it reacts to:

1. **It never causes a step.** Every move of its own is a slew of at most 1 ms per second. Every step in a run is charged to a stage that was late. The lab tests it: after one injected late frame the run has one step, no hitch, no shift.
2. **A failed move is held off, and the hold expires.** A lead that was lowered and is followed within 10 s by a hitch or a shift goes back, and is not lowered again for 30 s. A second failure at the same value doubles the hold (4 minutes at most); a hold that passes clean halves it. Nothing is remembered longer: the next calm stretch is tried again. The rate of failed attempts is bounded by construction, so the governor cannot produce a periodic hitch.
3. **The game's own stalls count neither way.** A second in which the game delivered less than a quarter of the frames its level expects, a frame without a projection layer, and the first 15 s after the game starts are left out of the windows and out of rule 2. October's Auto controller read loading bursts and 4 s stalls as pacing failures and stepped down on them; this is the fix it got then.
4. **The level** (ticks per game frame, the fill) does not move unless the user chose Auto (5.4).

### 4.4 The margin at the headset

The second continuous number: where the host's grid sits against the headset's tick. Today the lock holds the 90th percentile of the headset's wait at 8 ms. It becomes 4.1's target over the headset's per-frame reports, where a miss is a hiccup, moved at 1 ms per second. A clean link gets a smaller margin, a jittery one a larger. The lock's mechanics and the measured display period stay.

### 4.5 When the planned picture is not there

One order, for every tick:

1. Wait until the tick's **latest start**: `send-by - encode budget (- generation budget)`. This replaces the late pick's 3 ms and the arrival wait's 4 ms by one computed time, later on a fast encoder than on a slow one.
2. Then the fill of the regime in force (section 5): the newest rendered frame again, turned to a fresh sample; or, in today's passthrough, an empty tick that the headset re-presents.
3. The late frame takes the next tick, in order. A frame is dropped only past the intake's bound, counted. "Newest wins" stays out (it lost 15 to 30 % of the frames of GPU-bound games).

### 4.6 The ten rules after the change

| Today | Becomes |
|---|---|
| Running start, cold envelope | the release lead (4.2) |
| Gate, keep-up window, drain | gone: the cushion bleeds; admission covers the bunching game |
| Late pick, arrival wait | the latest start (4.5) |
| Owed pattern x2 / x3 | the ticket's outputs: one per tick, same order |
| Fps lock, period multiplier | ticket times; out of the IPC |
| Phase lock target | the headset margin (4.4); the lock and the display clock stay as the clock model |
| GPU throttle | stays in the shim: a mechanism, reported to the governor |
| Stamp sample rules | stay as built |
| Headset's target pick | stays; the target tick comes from the ticket |

Two continuous numbers and one order, in place of seven rules and about a dozen constants. New constants: J, the 1.5 % ceiling, the 1 ms bar (which also sets the 1 ms per second of every move), the two windows (2 s, 20 s), the hold (30 s, doubling to 4 minutes).

### 4.7 Games and networks

The governor never knows a game's name. Two measured quantities place it:

| Game | Cost (release to GPU done) against its period | Plan |
|---|---|---|
| Holds its cadence with room (a capped game, x2) | well under, tight | small margin; the startup cushion bleeds away |
| Pipelined engine (Unreal: a frame spans more than a period) | over a period, tight | same rule; the lead spans periods; costs matched to their release, as the shim's release queue does |
| Jittery | under, wide | large margin, or the cushion kept |
| GPU-bound, bunches | over, wide | admission fails: free run, in order |
| Submits each picture twice (mods) | as its real frames | the compatibility mode's free waits stay in the shim; tickets count real pictures |

The network enters only through 4.4.

### 4.8 Signals from the CPU and the GPU: earlier, not different

The reward stays at the display: the wearer does not see a GPU load. The signals are inputs. They let the governor act before the display shows a problem, and they are the only way to see room above the pace it is holding. Without them the same rules work from arrival times alone, later.

| Signal | Exists today | Use |
|---|---|---|
| The game's GPU time per frame | VDXR's measure, through the shim (IPC 42 `gameGpuMsSum` / `gameGpuFrames`, a running sum: the window's mean) | room on the GPU: `1 - (game + generator + foveation + encode) / period`; a rise toward the period lifts the lead before a miss |
| The game's CPU time per frame | VDXR's trace (`xrWaitFrame` return and `xrBeginFrame` to `xrEndFrame`; p50 / p95 in the debug log) | the same for the CPU; says which of the two binds |
| The GPU throttle's wait | shim (2.0.8's release trace, telemetry only) | the game is GPU-bound now |
| The host's own GPU time | generator, foveation (`nvh_last_ffr_gpu_ms`), encode | its share of the period; the latest start of 4.5 |
| Wake lateness of the host's clock thread | measured at every tick for nothing (`vsync_late` is its extreme) | the CPU is short for everything: the deadlines widen |
| NVML load, clocks, power state | `gpu.csv` in debug sessions | diagnostics only: sampled, not per frame. The one known effect, the encoder slowing on an idle GPU, has its keepalive |

**Is it general?** The per-frame times are: they come from our own runtime for any OpenXR game on D3D11, with no knowledge of the game. A libOVR title or a stock VDXR has none, and falls back to arrival times.

**What October says.** The Auto controller stepped up on "cost under 80 % of the budget" and was back 5 s later: the cost it had (release to GPU done) read 5 to 10 ms at x3 for every game, the tail of work already queued. "It never measured a capability", and the readout was removed (IPC 31). VDXR's GPU time is a different measure and has never been tested as a predictor. So before any rule leans on it, phase 1 logs it per frame and the lab answers two questions: does a rising GPU or CPU time lead the first late frame by a second or more, and does the time measured at one level predict whether the level above holds.

**The CPU.** When the CPU is the limit it chokes the game, the tracking and our own threads together, and nothing in the schedule gives it back. The governor widens its deadlines by the wake lateness it measures and charges the misses to the CPU in the record, so the guard can say so. Its own cost is the part it controls: the shim's release spin (1.5 ms at most, on the game's thread) and the clock's spin (0.6 ms). Whether they should shrink when the game is CPU-bound is a lab question, not assumed.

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

Both choices are the user's (3.5). The governor's code is the same in every cell: tickets, the two leads, the order of 4.5.

### 5.3 What the governor has when generation is off

| Tool | Status |
|---|---|
| The release lead and its cushion (4.2), the headset margin (4.4), the latest start (4.5), the in-order intake, the GPU throttle | the plan's core; they need no generation |
| The lock to 2 or 3 ticks with hold | candidate regime, the user's choice |
| Hold at 1 tick: the metronome for a game that runs at the display rate | **hypothesis, lab switch first** |

The hypothesis is that a metronome stream steadies the headset without synthesis. For it: the owner's experience that generation always helps the pacing, and the open finding that the headset's queue changes regime when a frame goes missing. Against it:

- The headset already re-presents its last frame with its own reprojection, so hold adds nothing to the picture itself.
- Host-side stamping without generation was tried twice in October: the Vision Pro trembled (the re-stamp of 10-13, parked), and the "compositor-like" mode did not change the feel (removed). Both predate the shim's compose index fix and the one-in-hand rule that generation's stamping has run on since.
- It costs the generator's output pass on every frame (0.27 to 1.38 ms by picture preset, 3080 Ti laptop, 2026-11-20), a history copy, and an encode on every tick.

So: an A/B in the lab and on the headset before it becomes a choice, passthrough the default until then.

**The game below the display rate with no lock** stays a free run. Holding its releases to even out its frames is what slot pacing v1 to v6 and the gate tried on GPU-bound games; it lowered the frame rate and steadied nothing. The tiers will show its wobble, and the guard can advise the lock or x2.

### 5.4 The level by itself (Auto): designed for, decided later

Section 4's ratchet moves the leads. This is the other meaning of "ratchet the pace": the level itself, from 1 tick per game frame to 2 or 3 and back, with the user's fill.

**What the ticket makes possible.** A change of level can be made without a step:

- With hold, at any frame boundary: the frame before the change is shown one tick, the next one two, and the onset age stays flat.
- With a generated fill, the level above is a period younger (interpolation waits for the next frame). Going to generation, the lead first grows by that period at 1 ms per second, then the level changes. Coming back, the level changes and the period bleeds.

**The rule it would follow.** Down when the tier 1 lines say the level does not hold: 3 of the last 5 seconds over the ceiling, stalls left out (4.3). Down early when the signals of 4.8 say the game's time has reached the period. Up when they show room for the level above for a dwell of 30 s, with 4.3's expiring hold on a failed attempt.

**October's record.** The Auto controller did this and was removed on 2026-10-17 with the decision "the engine does not change the level during a run, ever". What went wrong, from the findings: the cost could not judge a faster level (4.8); the game's stalls were read as failures; a trial up was the measurement, so every probe was seen; and a level remembered from one headset was wrong on the other. The first three have an answer above. Whether the answers hold is unproven.

**Proposal.** Build sections 4 and 5.1 to 5.3 first; they need no level change. Auto is the last phase, a choice next to off / x2 / x3 that the user takes, and only if the lab shows the game's GPU and CPU time predicting the level above. Until then the level is the user's, with the guard's advice.

## 6. Implementation

### 6.1 The pieces

- **`tools/governor`**, a Rust crate with no dependency: the timeline, the estimators, the policy. One entry, `on_event(event, &mut actions)`, no clock read and no lock inside: the same code runs in the host and in the simulator.
- **Driver**: the host's clock thread (`clock.rs`). It waits for the next deadline or the next event, calls the governor, carries out the actions. The intake and encoder threads become executors: a job with its deadline in, a completion event out.

```rust
struct Ticket { id: u64, tick: u64, release: Time, display_s: f64 }             // host -> shim, per game frame
struct Output { tick: u64, kind: Real | Synth(f64) | Again, frame: u64,         // governor -> encoder, per display tick
                latest_start: Time, send_by: Time }
enum Event { Tick, Released, Arrived, Encoded, Sample, Shown, Throttled }       // with their times and ids
```

### 6.2 Estimators

Per stage a ring of the last 20 s of durations (the game's cost per level, the encode per output kind, the headset's wait), 4.1's target recomputed once a second over its last 2 s and over the whole ring (4.2). The game's CPU and GPU time per frame go into rings of the same kind (4.8). Loading screens and frames without a projection layer are left out. The game's record (`games.rs`) keeps the lead that held per regime, so the next session starts from it.

### 6.3 IPC 44

- Host to shim: the ticket under a seqlock. Out: `runningStartMs`, `intakeWaiting`, `intakeGate`, `appPeriodMul`, `appMinPeriodUs`.
- Shim to host: the ticket id with each frame, the actual release, the throttle's wait.
- The shim keeps the precise sleep and spin, the GPU throttle, the free waits, the publisher. With no ticket (host gone) it releases at the tick, as its path without running start does today.
- The libOVR bridge follows the version.

### 6.4 The headset

No wire change to start: v20's per-frame statistics already say which outputs were shown and how long each waited, and the target tick is the frame's timestamp plus a constant, as the 1.5.1 pick uses it. Phase 4 adds one line per frame over the Reserved message (signed slack to the target tick, times shown), on the Vision Pro first. A stock client keeps today's input.

### 6.5 The tiers in the release build

Per 10-second window in the game record, from counters only: hitches, shifts, wobble, frames shown, the host's part of the age, steps, the two leads, and which stage each step is charged to (the game late, the encode late, the headset late). The VR guard can then name the stage. The absolute age needs the clock offset between PC and headset; comparisons inside one connection do not.

## 7. The lab

### 7.1 The minilab (`tools/governor`, no GPU, no headset)

One Rust crate with no dependency holds the policy and a model of the pipeline around it, so the code that is judged is the code the host will run.

- **The pipeline model**: the game (CPU then GPU time per frame, the GPU throttle), the host's grid, the intake, the encoder (one output at a time), the network and the decoder, the headset's ticks and its pick, the tracking samples on their way back. Event by event, on one clock.
- **Scenarios**: phases of game load (heavy, light, heavy), each with a mean and a Gaussian spread, spikes and stalls; the same for the encode, the network and the headset. Seeded, so a run repeats exactly.
- **Two policies behind one interface**: `floor`, the ten rules ported from `driver.cpp`, `pipeline.rs` and `phase.rs` with their constants, and `governor`.
- **The reward** of section 3, computed from what the modelled headset shows.
- **Real data.** The scenarios' numbers come from the runs we keep (`harness/results`, the field debug sessions): a fit of each stage's distribution, stored as small profile files. The floor model is trusted only once it reproduces what those runs did (the standing period of the 2026-12-18 runs first).

What the minilab cannot say: GPU contention between the game and the host, the real headset's pick, anything the eye judges. The rigs and the headset come after it, not instead of it.

### 7.2 Rigs and headset

1. **Corpus.** The archived runs (the six of 2026-12-18, the follow-the-frame runs of 12-03 / 12-04, the pacing scenarios), new captures with the probe's replayed loads (`pacing_load.py`), field debug sessions that have per-frame files.
2. **The tiers, the oracle and the best causal policy** from a run's recorded durations (`harness/`, no GPU).
3. **Simulator**: the governor crate fed with the same durations. Its assumption, to check on the rigs: a stage's duration does not depend on the schedule. GPU contention breaks it to some degree.
4. **Invariants** as tests over generated traces: the safeguards of 4.3, among them a bounded rate of failed attempts under any trace; a lead within 1 ms of its target once the cushion has bled; a burst forgotten within a minute; no frame waits a period beyond the cushion; timestamps only grow.
5. **Rigs** (3080 Ti, 5090): governor against 2.0.7, interleaved, the tiers and the regret.
6. **Headset**: blind blocks, as on 2026-11-26. They decide a release, set J (arms equal on tier 1), and check the two numbers taken from the owner's eye: the 1.5 % ceiling and the wobble's p5 to p95.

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
| 0 | The minilab: the pipeline model, the floor (the ten rules), the reward, scenarios from real data. The governor algorithm designed in it, against the floor, the oracle and the best causal policy. No engine edit | The floor model reproduces the archived runs. The governor beats the floor on every scenario: no tier worse, at least one better |
| 1 | The crate, the simulator, the invariants. Shadow mode in the telemetry build: tickets computed and logged beside today's rules, the signals of 4.8 per frame | The simulator's prediction of a shadow run matches what the run did (tiers 1 and 2 equal, tier 3 within 1 ms). The two questions of 4.8 answered |
| 2 | The host follows the plan: one output schedule, the latest start. The shim unchanged | Rigs: no tier worse |
| 3 | Tickets to the shim, IPC 44: the release lead and its cushion | Rigs, then the headset: no shift left in a steady game, no tier worse |
| 4 | The headset margin from per-frame reports; the visionOS line | Headset, blind blocks |
| 5 | Lab switch: hold at 1 tick, the lock at 2 and 3 ticks with hold (5.3) | Lab, then headset; kept as choices only if tier 1 gains |
| 6 | The retired rules and switches removed; docs; 2.1.0 | The full suite |
| later | Auto level (5.4), only on the owner's go and if the signals predict the level above | Lab with scripted scene transitions, then headset |

## 10. Open questions and risks

- **The order of the three lines is a working assumption** (3.2). If blind blocks show the eye preferring a younger, slightly less even stream, tier 1 shrinks to hitches and shifts and the wobble moves to tier 3 with a price.
- **A two-way ratchet can hunt.** The hold of 4.3 bounds it; the lab must show it on traces with scene transitions (the probe's replayed loads, 2.0.8), which the corpus does not have yet.
- **The signals may not lead.** October's cost did not measure a capability. If VDXR's GPU time does not either, the ratchet runs on arrival times and the Auto level is dropped.
- **Three numbers come from the owner's eye on one evening**: J, the 1.5 % ceiling, the wobble's p5 to p95. The margins move with the first two.
- **Stage durations may depend on the schedule** (GPU contention). The simulator assumes they do not.
- **Pipelined engines.** The just-in-time release could not engage on them (2026-11-26). The lead rule is not the same rule, but its cost samples must be matched to the right release, and that is unproven.
- **The constants being retired hold field lessons** (gating on one boundary skipped 16 % of the releases; the keep-up window came from Cyberpunk). Those sessions have no per-frame file in the release flavour: the corpus needs debug captures of the same games.
- **A release that moves 1 ms per second** is assumed invisible to games (it is far smaller than today's release jitter). Unmeasured.
- **A cushion at the headset.** A standing second frame there is removed today by the target pick, with a skip. Sliding the grid a period later at 1 ms per second should empty it with no step. The 2026-11-26 lab note says grid slides never emptied a queue; that was with slides under a period and the old pick. To test in the client rig before it is relied on.
- **Hold without generation changes the stamp of a real frame** (5.3). It is the path that trembled in October.
- **It replaces a frame path that works.** Hence shadow mode, and a gate after every phase.

## 11. Built so far

Nothing yet.
