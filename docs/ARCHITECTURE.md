# AirFrameXR frame pipeline and scheduling policies

## Target architecture for 2.1.0

**The user chooses frame generation. That setting selects one of two jointly designed policies.** Each thread owns its immediate decisions. There is no central controller in the shipping frame path. The display clock, completion throttle, pose association, bounded queues and existing phase feedback remain part of normal operation. The rules respond to their local measurements without automatically switching modes. A multiplier change is an explicit user action. Apply it at a scheduling boundary and retire incompatible pair and decoder history.

| Owner | Generation OFF | Generation ON |
|---|---|---|
| Game and shim | Preserve the frozen OFF design, useful render throughput and stable pose cadence. | Release at the selected divisor with bounded lead. Limit outstanding GPU work. |
| Host | Keep the intake gate, late pick, ordered delivery and drain safeguards. | Own the interpolation pattern, real endpoint and bounded waits; a boundary the game was late for sends nothing (no re-send since 2026-12-25). The multiplier sets pattern length. |
| Headset | Preserve current selection, pose and resubmission semantics. | Decide from decoded pictures on the device. Avoid an extra wait or a network request. Prefer real pictures at a compulsory eviction only when measured safe. |
| Clock | Use actual downstream queue wait to correct persistent phase error. | Keep the same loop. No per-poll permission from the host. |

Measure distinct displayed content, its real subset, repeated periods, hitches and source-to-visible age. With generation OFF, prioritize fresh throughput and smoothness within the latency allowance. With generation ON, reduce latency while preserving throughput, real content and cadence. Inspect newly introduced hitches separately from those removed. Averages can hide the first hitch in a previously smooth session. A successful pick, GPU completion and physical presentation are different events.

**Optional picture metadata.** Native peers negotiate a version in the existing ALVR v20 capability and configuration JSON before video starts. The legacy path keeps the original header and payload boundary. A negotiated native header keeps the timestamp intact and uses an unsigned byte for IDR and picture kind (unknown, real, interpolation or re-send; the host has sent no re-send since 2026-12-25, the value stays defined). Associate metadata with the actual encoded output and carry it through decode. Keep keyframe recovery independent of kind. A re-send can be a picture the headset has never shown. Do not infer a repeat from tracking time or infer kind from position in the stream. Reset negotiated state on reconnect. An unmodified client stays on the legacy path.

**Telemetry-only observer.** The lab correlates release, arrival, encode, send, decode, queue, choice and completion records off the frame path. Count missing records and preserve uncertainty. Never wait for the observer or let it approve a frame. Compile its probes and state out of release builds. Retain the normal feedback used by the running policy. Keep GPU utilization and windowed GPU timing as optional diagnostic evidence, with no new GPU query or saturation threshold on a scheduling thread.

The historical governor experiments in `tools/governor` are an offline comparison lab. They are not a shipping runtime dependency. Verify the client baseline, both streamer build flavours and the legacy negotiation path independently. The release decision needs headset and NVIDIA measurements, including the first new hitch and turns with a moving head.

### 2.1.0 build decision

Keep FIFO in the headsets. The host timing keeps its rules with five changes from the audit of the study ([POLICY_DESIGN.md](POLICY_DESIGN.md#what-the-audit-changed-2026-12-24)):
with frame generation the shim starts its cost envelope at one game period, the arrival wait is 60 % of the display period, the host
resyncs a queue that has stood a period for 180 frames with headroom, and the waiting frames go in order, a frame that waited behind another
shortening its pair (a generated output left out instead of a rendered frame dropped) once it waited the multiplier less 0.1 periods. Each has an off switch for the device A/B. What follows is the
decision of 2026-12-23, before those changes: keep FIFO and the existing host timing as the defaults. The [paired policy study](POLICY_2_1.md) found that the faster host introduced a first hitch in 183 of 2,802 previously smooth ×2 runs. Preferring endpoints on every eligible overflow also introduced nine. Both headset repositories therefore provide an explicitly built endpoint experiment. Neither side changes policy autonomously.

The native clients negotiate v1 independently of the frame generation switch. OFF and ambiguous encoder outputs are unlabelled. The default visionOS client rejects stale decoder callbacks and releases the last image on stop. The default Quest client protects the renderer's borrowed hardware buffer during producer overflow and acquisition errors. The optional preference uses decoded pictures only. Quest preserves its own buffering threshold and removes the experimental history from its default build.

The lab observer is [harness/policy_observer.py](../harness/policy_observer.py). It joins telemetry files offline, leaves ambiguous matches unresolved and reports coverage. The shipping host retains operational ALVR reports and the phase feedback they drive. It compiles out the per-picture CSV probes. Direct physical scanout measurement, a common clock for all devices and a stable end-to-end content identifier remain future instrumentation work.

## 2.0 baseline and implementation history

AirFrameXR replaces the SteamVR + ALVR chain (three processes: the game, `vrcompositor`, `vrserver` with ALVR's driver)
with one runtime and one streamer process. What the multi-process chain gets for free, a thread and a one-deep buffer at
every boundary, each stage keeping its own clock, v0.2 reproduces with threads. The principles come from what every working
VR stack does (SteamVR's running start, Meta's Phase Sync, the OpenXR `xrWaitFrame` contract, ALVR's own send rule), see
`docs/progress.md` 2026-10-10 and the research notes:

1. **The display is the master clock and the game is throttled at frame start**, never more than one frame ahead.
2. **Exactly one frame per display period leaves the host**; an empty period is left empty and the headset re-presents its
   last frame (what the SteamVR compositor does with a late app frame).
3. **Poses are predicted for the real display time, late, and never over-predicted** (prediction amplifies tracking noise).

**The following baseline describes 2.0** (the `refactor` branch, then `1.6`, now `2.0`; from `release-1.5.4`, 2026-12-02 to 12-04): the same pipeline as 1.5.4 with its foundations
reworked. ALVR's code is in this repository and cut down to what the streamer uses (`alvr/`, the encoder in `nvenc/encoder`), the large
files are split by responsibility ("Source layout" below), the send path has one queue instead of two, the bitrate is constant by
construction, the settings have one order of precedence and atomic writes, and the headset's statistics travel as typed records instead of
log text. The v20 wire protocol and the session schema are unchanged, so every existing headset app connects as before. What of this has
been tested and how is in `docs/progress.md` (a fact lives in one place); where a paragraph below says "built, not run", no GPU or headset
has executed it yet. How it was tested: `docs/progress.md` (the plan, closed: `docs/REFACTOR_TESTING_PLAN.md`).

## Processes

| Process | Role |
|---|---|
| the game | OpenXR app → VDXR (our fork of upstream, `docs/UPSTREAM.md`; Oculus-emulation mode) → `LibOVRRT64_1.dll` = **OVRShim** (`ovrshim/driver.cpp`), which composes the layers into a side-by-side texture and hands it to the host |
| `alvr_host.exe` | the streamer (`tools/host`, Rust, with the C++ library `nvenc/hostlib` + `nvenc/encoder` linked in): compositor boundary clock, frame generator, encoder (NVENC with its QP map, after the warp pass when the warp is on), and ALVR's `server_core` for the connection, tracking, audio and the network. The ALVR crates are this repository's code (`alvr/`, `alvr/README.md`): no web server, no adb mode, no OSC exporters, no adaptive bitrate, no SteamVR driver |
| `AirFrameXR.exe` | the one window (C#, 2.0): the Streamer page (starts the host, status, live settings), Statistics, Settings (the setup wizard, the single tests), Advanced (the field of view, the runtimes); pairing; discovery is done by the host (`--discover`) |
| `mirrordesktop.exe` | the desktop mirror: an OpenXR app the streamer starts between games. **Not part of the engine**: it talks to it through OpenXR like any game (the handover when a game starts is the shim's signal), so it is changed without touching the frame path. Its beam and mouse follow a controller only once that controller is confirmed in use (an input, or an aim pose that moves away from the head) |
| the calibration (a dialog of `AirFrameXR.exe`) + `bench\xr_probe.exe` | the field of view calibration: a dialog that starts the probe's tool scene (`XR_PROBE_TOOL=fit`), an ordinary OpenXR app on the PC streamed like a game. Not part of the engine either (see "Field of view in 1.4") |

Shim and host share one memory block (`ovrshim/ipc.h`, IPC v42): host → shim config (eye size, FoV, the game's restricted FoV and render quality; since v38 no render ceiling; the
compatibility mode and, since v39, the lab's frame-identity arm), poses, display ticks, compositor pacing, the ring-slot ownership mask, controller input (since v42 also the d-pad,
View and bumpers, and the controller model VDXR offers the games: `controllers.rs`, docs/PLAN_CONTROLLER_DPAD.md); shim → host frame announcements (seqlock),
heartbeat, haptics, diagnostics, the render size it told the app, since v40 the VR guard's findings, and since v42 the game's GPU time (VDXR's measure, its fork's `ovrshim_Trace` kind 10).

VDXR and the shim also talk past the libOVR API, inside the game process: the shim exports `ovrshim_Trace`, which VDXR's fork resolves and
calls from the app's `xrWaitFrame` / `xrBeginFrame` / `xrEndFrame` with what libOVR cannot carry (kinds and arguments:
`virtualdesktop-openxr/airframexr_trace.h` in the fork): when the app's frame really started, and per frame how many swapchain slices had
an image released since the previous frame (none = the app resubmitted its last picture) and how many went through VDXR's copy into a
second OVR swapchain (texture arrays, MSAA). Stock VDXR and libOVR games never call it. Since 1.5.0 the shim decides with it which submits are
repeats (next section); the debug log's `app frames (VDXR)` line every 900 submits reports it (resubmits, discarded frames, slices
released/copied/skipped, `xrWaitFrame` return → `xrEndFrame` and `xrBeginFrame` → `xrEndFrame` p50/p95). The fork also copies and commits a slice
that goes through that second swapchain only when the app released a new image since the last frame (upstream did it every `xrEndFrame`): a
resubmitted frame costs no GPU copy, and an OVR commit always means a new picture. The shim also exports
`ovrshim_Capabilities` (bit 0: it reads texture-array slices in place when a layer's flags carry `0x400000`, eye e's slice at bits 24 + 4 e);
only the experiment on fork branch `airframexr-slices` sets that flag (`docs/PLAN_VDXR_FORK_LAB.md`). Every 2D swapchain image is composed
through an array view, so a single-pass stereo swapchain (OpenXR `arraySize` 2) is read slice by slice.

**Layer composition** (`SubmitFrame`, `ComposeLayers`; the two paths are counted at the end of the debug log's `frames` line). A frame with
one composed layer is drawn in **one pass** straight into the ring slot (`ReprojectPS`: FoV mapping, sRGB encode, colour correction, output
gamma). A frame with several layers is blended in linear light: every layer into an FP16 target, then an encode pass into the slot (**two
passes** over the whole frame). A path that composed a HUD only inside a rectangle per eye was built in the refactor after 1.5.4 and removed
before it ran (docs/PERFORMANCE_FINDINGS.md, "Tried and removed").

**Pose reads** (`ReadHostHead`, `ReadHostHand`): the host publishes the head and the hands under one seqlock in the IPC block. A read retries
for 200 microseconds; when the host's writer is preempted in mid-write for longer, the read returns the last pose it got successfully (the
same sample the game would have had if the host had not published since) instead of the identity pose or "hand not tracked" (refactor after
1.5.4, built, not run; counted in the `frames` line).

## Source layout

Four languages, each where it has to be: C++ inside the game's process and around NVENC / D3D11 / CUDA, Rust for the streamer and the
network, C# for the windows, Python for the lab. The repository's folders and how they are built: `docs/DEVELOPMENT.md` ("How the build
fits together", "Repository layout"). The code, by module:

| Module | Language | Files | What it owns |
|---|---|---|---|
| **Shim** `ovrshim/` | C++, HLSL | `driver.cpp` (one file: it is loaded into every game, and VDXR's `OVRNull` project is its build), `ipc.h` + `ipc_win.h` (the shared block, also compiled into the host), `render_size.h`, five shaders (`ReprojectVS/PS`, `LayerVS/PS`, `LayerCubePS`) with `constantsbuffer.h` / `layerconstants.h` | the libOVR driver VDXR loads: layer composition into the ring, the game's frame start (running start, intake gate, fps lock), poses to the game, frame identity, the VR guard, its log lines into the IPC ring |
| **IPC** `ovrshim/ipc.h` | C++ header | one struct per direction, a version (`kVersion`, 43), a log ring | the only contract between the game's process and the streamer: a field added or removed moves the version, and a shim and host of different versions refuse each other |
| **Host library** `nvenc/hostlib/` | C++ | `nvh.h` (the C interface Rust calls) and `nvh_internal.h`; `nvh.cpp` (encoder set-up, encode paths, QP map, mask), `nvh_ipc.cpp` (the host's side of the shared block), `nvh_fg.cpp` (the generator's entry points), `nvh_gpu.cpp` (NVML, GPU priority); `framegen.cpp/.h` (the generator: history, optical flow, camera turn, synthesis shaders), `neural.cpp/.h` (the network's prep and CUDA hand-over); lab only: `bench.cpp` + `bench_scene.h`, `simviewer.cpp` | everything that touches D3D11, NVENC, CUDA or the shared block on the streamer's side |
| **Encoder** `nvenc/encoder/` | C++ | `platform/win32/VideoEncoderNVENC.cpp`, `NvEncoder*.cpp` (NVIDIA's sample classes), `FFR.cpp` (the foveation pass), `d3d-render-utils/`, `alvr_server/shader/` (the two foveation shaders, sources and the `.cso` the build embeds), `alvr_stubs.cpp/.h` (settings and logger glue) | NVENC and the foveation pass. From ALVR v20.14.1, now ordinary code of this repository: no build-time patching |
| **Neural network** `nvenc/rife/` | CUDA C++ | `airframexr_rife.cu/.h`, `build.ps1` | RIFE 4.4 as one DLL (`airframexr_rife.dll` + weights), loaded by name at run time (docs/NEURAL_RIFE_CUDA.md) |
| **Host** `tools/host/src/` | Rust | `main.rs` (start-up and the 2 ms main loop), `pipeline.rs` (intake, clock, encoder threads, the generator's schedule), `encoder.rs` (NVENC through `nvh`, the rate fill loop), `codec.rs` / `bitstream/` (the codec table, HEVC's and AV1's bitstreams), `frame_gen.rs`, `tracking.rs` (ALVR's events: poses, buttons, IDR requests), `controllers.rs` (the controller model VDXR offers the games), `clock.rs` / `display_clock.rs` / `phase.rs` / `timing.rs` (the display grid and precise waits), `args.rs` / `settings.rs` / `session.rs` / `nvidia_profile.rs` / `fov.rs` (configuration: one order of precedence, the forced session values, the encode profiles), `control.rs` (stdin commands), `logs.rs` / `logsink.rs` / `events.rs` (logging and the events the windows read), `stats.rs` / `client_stats.rs` / `games.rs` (statistics, the per-game record), `watchdog.rs`, `discovery.rs`, `system.rs`, `nvh.rs` (the C interface), `annexb.rs`, `vision.rs` (the version, the headset message); lab only: `simrig.rs`, `fg_judge.rs`, `bench_quality.rs`, `bench_network.rs`, `telemetry.rs` | the streamer process: threads, clocks, configuration, logging; it calls the host library for every GPU operation and ALVR's `server_core` for the network |
| **ALVR** `alvr/` | Rust | a Cargo workspace of 11 crates: `server_core` (connection, tracking, statistics, haptics, the constant bitrate), `sockets` (the stream socket: shards over UDP / TCP), `packets` and `session` (the v20 wire types and the session schema: **frozen**), `audio`, `events` (events and the typed records the host receives), `common`, `filesystem`, `server_io`, `system_info`, `client_core` (the lab's mock headset only); members outside the folder: `tools/host`, `tools/mock_client` | the protocol to the headset. Changed like any other code, except the wire and the schema, which the released headset apps depend on |
| **Windows** `tools/gui/` | C# (WinForms, .NET Framework 4.8) | one program, `AirFrameXR.exe` (2.0): `MainForm.cs` (the window, its navigation, the notice bar, the footer, the entry point), its pages `AirFrameXR.cs` (Streamer), `GameStats.cs`, `Configure.cs` (Settings), `Advanced.cs`, its dialogs `Wizard.cs`, `Calibrate.cs`, the FOV manager, Find headset; shared: `Settings.cs` + `SettingsValues.cs` (`airframexr.json`), `SessionCompiler.cs` + `PipelineModel.cs` (the session compile), `Host.cs` (starting the host, its events and error output), `Ui.cs`, `Common.cs` (JSON, log, paths), `Lang.cs` + `L.cs` + `i18n/` (the window's languages, below), `OpenXr.cs`, `Firewall.cs`, `GameRecords.cs`, `VrGuard.cs`, `Advice.cs`, the FOV files (`FovCard`, `FovPanel`, `FovFit`, `UserFovProfiles`, `Profiles`); `UiTest.cs` (the self-tests the harness runs) | everything the user sees. Never on the frame path: they write the two settings files, compile the session, start the host and read its events |
| **Clients of the engine** `tools/mirrordesktop/`, `tools/probe/` | C++ | the desktop mirror; `xr_probe` (the lab's OpenXR app, also the calibration scene) | OpenXR apps like any game |
| **Build and checks** `tools/remote/`, `tools/wsl/`, `tools/builder.sh` | PowerShell, bash | one script per build target, named by what it builds (`build_host.ps1`, `build_shim.ps1`, `build_vdxr.ps1`, `build_gui.ps1`, `build_neural.ps1`, `package.ps1`, `bundle.ps1`, ...); `tools/wsl/*.sh`: the checks that need no builder (compile, link and unit tests, the loopback replay, MSVC, shaders) | builds run on a Windows PC through `tools/builder.sh` (over SSH, or `AIRFRAMEXR_BUILDER=local` on a PC that is its own builder) |
| **Lab** `harness/` | Python (stdlib) | `run.py` (build, scenarios), `lib_builder.py` / `lib_run.py` / `lib_artifacts.py` / `lib_analyse.py` / `lib_evaluate.py` (`lib.py` re-exports them), `scenarios/**.json`, the check scripts, `stability/`, `simrig/`, `live_test_report.py` | every automated test (`harness/README.md`) |

**Seams that keep a change local.** The game's process and the streamer meet only in the shared block (`ipc.h`). Rust and C++ meet only in
`nvh.h`. The streamer and the headset meet only in ALVR's v20 packets. The windows and the engine meet only in three files and one pipe
(`airframexr.json`, `session.json`, the host's stdin commands and its stdout events). A headset type is known to the windows and the
profiles, never to the engine.

### The window's languages (2.0.2)

The window is in English, Simplified Chinese, French, Spanish, Italian, Russian and Portuguese, with .NET Framework's own localization: every
text is a resource (`tools/gui/i18n/Strings.resx`, English, embedded in `AirFrameXR.exe`; `Strings.<culture>.resx`, compiled into the satellite
assembly `bin\<culture>\AirFrameXR.resources.dll`, found through `AirFrameXR.exe.config`'s probing path), read through the generated `L.Key`
(the chosen language) or `LE.Key` (English, for what also goes to a log). The language is chosen once at start (`Lang.cs`: `system.ui_language`
in `airframexr.json`, a windows-only key the host does not read; the first start offers Windows' display language). Only our texts change:
the thread's culture is left alone, so number formats, the logs and the `.json` files are what they were; what is shown and also logged keeps
an English copy (`LE`, `Lang.InEnglish`). The length rule (a translated text no wider than its English, no more lines; a few short labels are
wider where they have room) keeps the layout, so the UI matrix runs in full in English and once per translation (nothing may be cut off or
overlap that is not in English). How to change or add a text: `docs/TRANSLATING.md`.

## Frames, repeats and the pose each eye is shown at (1.5.0)

OpenXR gives each view of a frame its own pose and leaves it to the runtime to "map the view and FOV to the system display"; it has no notion
of "the same picture again". The shim (`ovrshim/driver.cpp`, `SubmitFrame`) follows that, using the fork's per-frame facts:

- **A repeat** is a submit whose projection slices released no new image since the previous frame. The head poses do not decide: OFXR's
  generated frames carry the real frame's render poses, and a mod can draw a new picture under old poses. Without the facts (stock VDXR, a
  libOVR game) no submit is a repeat.
- **The timestamp** a frame leaves with is the tracking sample its picture was rendered with (pose matching, `FrameClientTimestamp`). A repeat
  leaves with the previous frame's timestamp: the headset shows the same picture under the same pose instead of turning an old picture to a new pose.
- **Each eye at its own pose.** When the projection layer's two eyes carry head orientations more than 1e-4 rad apart (alternate-eye rendering
  mods submit one eye a frame older than the other), the frame is stamped with the newer eye's sample and the older eye is drawn rotated from
  its own render orientation to the newer one (qRel = qSrc⁻¹·qOut in `EyeHomography`, inside the projection pass every eye already goes through
  for the FoV change: no extra GPU work); quad layers follow. In a normal game both eyes share one orientation and the rotation is the identity.
  ALVR v20 carries one pose per frame; for a rotation, mapping in the shim is equivalent and keeps every client working.
- **Nothing is dropped on purpose**: every submit is composed and published, with two counted exceptions on the shim's pacing line: a frame
  for which no ring slot came free within 50 ms (`no free slot`), and a frame the GPU had not finished when the session ended (`GPU unfinished`).
  A frame published and then replaced in the host before a boundary took it is the host's `superseded`.
- **Maximum OpenXR compatibility mode** (`video.drop_duplicate_frames`, Advanced, off by default): when the repeats form a pattern (windows of 40
  submits: 1-2 repeats per real picture, 40-70 % of the submits; two windows to start, one to stop), the waits that follow a real picture return
  at once (a free wait: no boundary, one release token), so a client that submits each picture two or three times is paced once per picture.
  Off is OpenXR's letter: `xrWaitFrame` "should block until the beginning of the next frame interval".
- **Counters:** the debug log's `identity:` line (arm, re-stamped, without runtime facts, with several facts; eyes mapped by their own poses, with
  the angle), the pacing line's `duplicate frames seen N dropped 0 (pacing fix on|off, K duplicates per real frame, free waits W)`, and at game
  exit, in every flavour, `eyes mapped by their own poses in N submits`.
- **Lab switch** `lab_identity` 0-3 (host `--lab-identity N` or stdin `lab_identity N`, harness `AIRFRAMEXR_LAB_IDENTITY`; IPC `labIdentity`; no
  GUI, no config file): 0 = 1.5's rule (a repeat = the previous submit's exact poses), 1 = same poses and nothing released, 2 = nothing
  released and the re-stamp, **3 = 2 and each eye at its own pose (the default)**. The design and the measurements: `docs/PLAN_UNIVERSAL_OPENXR.md`
  (sections 6 and 6b); the frame-identity matrix: `harness/scenarios/identity`, `run.py identity`.

**VR guard** (`VrGuardCheck`): once when the game creates its session (`SetSubmissionDevice`) and once at its first submit, the shim looks for
NVIDIA Smooth Motion in the game's process (`NvPresent64.dll`, the driver's frame generation for flat games: it doubles a VR mod's submits and
later presents from its own thread). A finding goes to the run log (WARN), to the IPC (`shim.vrGuard`, bit 0), to the host's `game_ended` event
(`"vr_guard": ["smooth_motion"]`) and to the streamer's footer: a red line after the game, cleared by the next clean game. Nothing runs per frame.

## Threads (v0.2)

| Stage | Thread | Clock / rule | Blocks on |
|---|---|---|---|
| Game render → VDXR async submission → shim `ovr_EndFrame` compose into a ring slot | VDXR submission thread | the game's own loop | `PickSlot()`: never a slot the host holds, one still on the GPU, or the last published |
| Shim `ovr_WaitToBeginFrame` (**running start**) | VDXR submission thread | release = next host boundary − app frame-time envelope − `running_start_ms` (2 ms); one release per boundary; a game slower than a period free-runs. The release time is met by a sleep that stops 1 ms short, then a spin of at most 1.5 ms (since 2.0; against the millisecond-granular wait alone: late frames 1.19 against 1.77 %, lab, RTX 5090). The game's `xrWaitFrame` waits for this release (VDXR patch 5, 2026-10-23: VDXR's own running start woke the app a period earlier). With the compatibility mode acting, the waits after a real picture return at once (free waits, see "Frames, repeats and the pose each eye is shown at") | the boundary grid (host ticks); GPU throttle ≤ 1 frame in flight |
| Shim GPU-complete wait → IPC publish | shim publisher thread (time-critical) | DXGI completion event per slot; a frame is published only once its event fired (see "A frame the GPU has not finished" under Buffers) | the GPU |
| Shim display clock (predicted display time to the game) | shim server thread (time-critical) | host vsync event | the host tick |
| **Host clock**: display ticks to the shim, **compositor boundary** pick (newest complete frame → encoder mailbox; green idle frame at 30 fps with no game; empty boundary left empty) | host vsync thread (HIGHEST, sleep-then-spin) | ALVR's `duration_until_next_vsync` grid at the headset's refresh | nothing (one-deep mailboxes, newest wins) |
| **Field of view**: the headset's FoV (ViewsConfig) is the stream frame's and the composition target's; the game is told a per-edge restricted FoV and a recommended size reduced with its area (shim `GetEyeFov` / `GetRecommendedResolution`, host `fovScale`, taken at the app's start). 1.4: our Vision Pro app declares the box the host sent it (`video.client_box`, Reserved message), so the restriction scales nothing and the game's frame is the stream's | shim, host | the FOV card's profile | nothing |
| **Host intake**: IPC frame event → frame queue (three deep, oldest first), slot marked busy for the shim | host intake thread (HIGHEST) | the shim's publish event | nothing |
| **Host encoder**: NVENC on the picked slot, after the warp pass when the warp is on (slot released when its copy is done); with frame generation on, the generator's passes first (see "Frame generation"). When the encode has returned, the same thread hands the frame's packets to ALVR (`send_video_nal`: a `try_send` into ALVR's queue, never a wait). The host had a sender thread and a queue of its own behind the encoder, from the time it held frames until a send time (`asap` \| `vsync` \| `phase`); the hold measured no gain and was removed, and the stage, which then paced nothing, went in the refactor after 1.5.4 (built, laptop checks only) | host encoder thread (HIGHEST) | encoder mailbox | the encode itself only; the main loop rebuilds the encoder under the same lock, only when no game runs |
| Network send (shards over UDP/TCP) | ALVR video send thread (`server_core`, `alvr-video-send`; HIGHEST since the refactor) | ALVR's queue of encoded frames: 6 frames, forced at the host's start (`nvidia_profile.rs` `VIDEO_QUEUE_FRAMES`; the session ships 1024, about 10 s behind a stalled link). A full queue drops the frame and asks for a key frame | socket |
| Tracking receive → head/hand poses into the IPC block (seqlock), PLL residual statistics | ALVR stream receive thread (`alvr-stream-recv`) → ALVR tracking receive thread (`alvr-tracking-recv`) → host event thread (`events`); all three HIGHEST and named since the refactor (they ran at the default priority, below the clock, intake and encoder threads) | the headset's one sample per display frame | nothing |
| Headset statistics → the phase lock, the status windows | ALVR statistics thread (`alvr-statistics`) → the host's record hook (`logs.rs` `alvr_record`), typed and outside the statistics lock since the refactor (it was JSON text in log lines, parsed back by the host's logger under that lock) | one report per displayed frame | nothing |
| Game audio capture → audio packets | ALVR game-audio thread (`server_core`, WASAPI loopback callback) | the audio device clock (10 ms batches) | nothing |
| Headset discovery (mDNS `_alvr._tcp` + UDP 9943) → `headset_seen` events | host discovery thread (`discovery.rs`) | | nothing |
| Settings, haptics, connect (the negotiated stream checked against the one built at the start: refused when it differs, never rebuilt), status and statistics windows, scripted input | host main thread | 2 ms loop | nothing in the frame path |

Compared with v0.1, where one host thread at normal priority did IPC wait → synchronous encode (p95 12 ms, more than a display
period under GPU contention) → send → statistics, so a long encode blinded the intake and shifted the whole chain's phase: now
the boundary cadence belongs to the clock thread alone, encode time only moves the send time within the period, and the game is
paced against the same boundaries. The host also asks for the realtime GPU scheduling class (class 5, elevated host),
the one SteamVR's compositor runs with, so the encoder's copy never queues behind the game's GPU work.

## Buffers

- **Ring of 6 side-by-side textures** in the game process (`kSlots`), shared with the host by handle. Ownership: the shim
  writes a slot only if it is not in `slotBusyMask` (set by the host's intake for the newest published frame and by its encoder
  while it reads one), not still completing on the GPU, and not the last one published. Up to two frames can be in flight on the
  GPU; the host holds up to three arrived frames (`INTAKE_DEPTH`), the one a boundary picked, the one its encoder reads and, with frame
  generation, the ones whose history copy the GPU has not executed yet; six slots rarely wait (`slotBusyWaits` counts when they do). With every slot excluded the shim waits
  50 ms at most, then does not send the frame (`no free slot` on the shim's pacing line; until 2.0.1 it took the next slot anyway, one the host
  could be reading).
- **Who owns a slot, at every moment** (2.0.4, from the audit of 2026-12-16; built, lab results in `docs/progress.md`). Three gaps closed,
  and one owner. *The division*: the C++ library has the mechanisms that need the block's layout or the GPU (take a frame, clear a mark,
  say whether a read has run); the Rust host's `slots.rs` owns every slot's lifetime: one `SlotLease` per frame taken, and the slot goes
  back to the shim when the lease is released or dropped, on every path a frame can take (encoded, superseded in the intake, replaced in
  the encoder's mailbox, discarded on an error, left over at the stop). No other code clears a mark; until 2.0.4 the pipeline did it by
  hand at each of those places.
  *The claim*: the host sets a frame's bit in `slotBusyMask` inside its read of the frame, before it checks that the read was stable
  (`nvh_ipc_take_frame`, the only place a bit is set), and the shim marks a slot "last published" inside its publication and reads that
  mark before the mask (`PickSlot`): a slot is covered by one or the other without a break. Until then the bit was set after the read
  returned, and an intake thread descheduled there left the slot uncovered once the shim had published again. *The release*: with frame
  generation the host's history copy of a slot is only queued when `nvh_fg_ingest` returns; the lease is kept, with a marker queued behind
  the copy in the encoder device's command stream (`nvh_gpu_marker`), until the GPU has reached the marker (asked after every encode and
  before the next ingest), not dropped at the return. The library knows nothing of slots: the lease list in `slots.rs` is the one record
  of what is being read. *What outlives a process*: the block lives as long as either side holds it. A host that starts takes its side
  explicitly (`nvh_ipc_begin_host`, not part of opening the block: a tool that only looks must not reset it): it clears `slotBusyMask` and
  makes `headSeq` even (a host killed while it held slots, or in the middle of a pose publication, left them set or odd for the game that
  outlived it); a host that stops gives back the slots it still holds.
- **One writer of the frame fields** (2.0.4, IPC 43, `ShimToHost::ringWriter`, `ovrshim/ipc_win.h`). The frame fields are a seqlock, which
  has one writer; the block had none appointed. A starting app takes the ring (`TakeFrameRing`): it waits up to a second for the app before
  it to be gone (the desktop mirror, told to leave when a game starts), then writes its token (its pid and creation time). The app before
  gone, it is the only writer and may put the fields in a known state: the sequence even, the counter 0. An app that finds another
  token stops publishing (`OwnsFrameRing`, at every `PublishFrame`); an app whose session ends gives the ring up. This is what tells a
  writer that died from one that is slow: until 2.0.4 a game killed in the middle of a publication left the sequence odd, the next game's
  publications (two increments each) all ended odd, and the host read no frame until it restarted; and the mirror on its way out and a
  game on its way in both wrote the fields. A previous app still running after the second keeps the sequence as it is (it may be in the
  middle of a publication) and loses the ring all the same: the newest app's frames are the ones sent. The host's reader is a plain
  seqlock: a sequence that stays odd for 2 ms is given up for that call, nothing more.
- **A frame the GPU has not finished** (2.0.1, from the code review; compared with other implementations 2026-12-10). The ring has no keyed
  mutex: the completion event is the only fence before the host reads a slot. OpenXR hands a released image over with the game's GPU work
  possibly still running and leaves the wait to the runtime (the D3D12 binding: the image is "available for read/write on the queue";
  `xrEndFrame` "may return immediately"), and the Oculus SDK says the same of a commit (the runtime "will synchronize with the app's graphics
  context", `OVR_CAPI.h`): in our chain the shim is that runtime. So the shim never publishes an unfinished frame. The publisher waits in
  50 ms steps until the event or the session's end and publishes late; the sync mode (`OVRSHIM_SYNC_SUBMIT=1`, or a failed
  `EnqueueSetEvent`) waits on the submission thread, a 50 ms spin then sleeps, 1 s at most, then drops the frame. Until 2.0.1 the publisher
  published after 50 ms, finished or not: every frame of a game under 20 fps on the GPU could be encoded half drawn. The shim's pacing line
  counts completions over 50 ms and frames not sent (GPU unfinished, no free slot).
  The same choices elsewhere, read in their sources: Monado's multi compositor waits for the client's fence on its own thread in 100 ms
  steps with no limit, the display keeping the last complete frame (`comp_multi_compositor.c`); its D3D11 client without a shareable fence
  blocks `xrEndFrame` 500 ms at most, then drops the frame (`comp_d3d11_client.cpp`); WiVRn, the open-source OpenXR streamer built on
  Monado (Linux), skips a new frame when its encoder still holds every image (`server/compositor/compositor.cpp`); ALVR v20's SteamVR
  driver waits 10 ms for SteamVR's keyed mutex, then skips the frame (`OvrDirectModeComponent.cpp`); VDXR's own sync option waits
  without a limit (`d3d11_native.cpp`). Two differences, kept for now: with two finished frames waiting Monado keeps the newer and drops
  the older, while we (and WiVRn) drop the new one, rare with six slots (the `no free slot` count shows whether it happens); and WiVRn and
  VDXR can make the consumer wait on the GPU (a shared fence), while our host must know on the CPU which frames are finished, because it
  picks the newest finished one for pacing and frame generation (Monado also waits on the CPU for D3D11: `ID3D11DeviceContext4::Wait`
  has no timeout). The 1 s bound is not measured (Monado: 500 ms; both are far above a real frame and below Windows' 2 s GPU reset).
  Built and checked on a laptop only; the GPU runs owed are in `docs/progress.md`.
- **Intake queue and gate.** The host's intake holds up to three finished frames in order (`INTAKE_DEPTH`); a boundary takes the oldest. When the game
  delivers one frame per period but runs a frame ahead of the stream (after a bunch: two frames completed in one period), the queue
  never empties and every frame waits a period more than it needs to (a standing queue, measured at 10-12 ms on the headset). Once
  the queue has stood three boundaries in a row (one left-behind frame is jitter: a late frame paired with an on-time one, both
  shown in order) the host publishes the count (`intakeWaiting`) and the shim's `WaitForVsync` skips one release of the game: the
  game renders one frame fewer, the gap reaches the host's intake a lead later (release to completion, several periods for a
  pipelined engine) and the boundary there empties the queue. Every rendered frame is shown and no hole reaches the headset; the
  gate then stays quiet until that gap has arrived (`gate_holds`, `gate_suppressed` in the statistics; `video.intake_gate`, default
  on). The `drain` pick policy is the fallback when the gate could not act (a queue standing 30 boundaries drops its older frame, at
  most once a second).
- **One-place mailbox, newest wins**, from the clock to the encoder (the intake → clock side is the ordered queue above, three deep); an encoded frame leaves at once, from the encoder thread into ALVR's queue (6 frames at most; see the threads above).
  A frame superseded before a boundary (`superseded`) means the game ran faster than the display; an encoder overrun means an
  encode took longer than a period.

- **Phase lock** (`tools/host/src/phase.rs`, rewritten in 1.5.1): from the headset's own reports of how long a decoded frame waited for its render tick, it slides the host's display grid in steps of at most 2 ms, no more than one per two evaluations, until the 90th percentile of the waits sits at 8 ms; the game's release, the pick, the encode and the send all follow that grid. The wait is taken as it is: a frame that waited more than a period stood behind another in the headset's queue, which the grid cannot empty (the client's pick does: the Vision Pro's target pick, the Quest's buffering limit), so those frames stay out of the statistic. Until 1.5.0 it folded the wait into one period, which made its 7 ms target unreachable at 100 Hz: it slid the grid earlier for whole sessions. **Display clock** (`tools/host/src/display_clock.rs`, 1.5.1): the grid's period is the headset's display period measured from its sample timestamps, times the two clocks' ratio (the lower envelope of arrival minus timestamp, per second over a minute); the first estimate after about 50 s of tracking, applied when within 0.2 % of the session's period. With both, the lock settles (field, 2026-11-26: 10 corrections a minute, no slide). Measurements: `docs/PLAN_E2E_FRAME_TIMING.md` 10.2-10.3.

## Frame generation (1.5.0: x2 / x3, neural or edge)

For a game that cannot hold the headset's refresh rate (docs/FRAME_GENERATION.md). Two fixed regimes and two ways to draw the frames in
between, nothing adaptive: a regime that follows the game's jitter amplifies its hitches, and the network places the picture right only at
fixed moments (docs/NEURAL_RIFE_CUDA.md "Output time"). The 2/3 rate and the uncapped mode (a content clock asking for any moment) and the
classic / edge-blend syntheses were removed in 1.5.0.

**Pacing (shim + host).** The rate (`video.frame_gen_rate`: `half` = x2, `third` = x3) sets the IPC's `appPeriodMul` = m: the shim releases
the game every m-th compositor boundary, so its frames come one game period (m display periods) apart and each is rendered for the boundary
it will be shown at. The user's game fps lock (`appMinPeriodUs`, `video.frame_gen_cap_fps`) applies on top, in every mode. The host's encoder
thread keeps a fixed pattern per game period (`pipeline.rs` `FgState`): rendered frame B arrives, A being the previous one, and the
boundaries get S(A, B, 1/m), ..., S(A, B, (m-1)/m), then B itself. A frame C that arrives while any of these is still due waits in the intake
(the clock thread does not pick it), so the schedule never shifts and every rendered frame is shown in order; if the encoder fell a boundary
behind, the late B is dropped and C's pattern starts at once (the motion stays continuous). A boundary with nothing due waits up to 60 %
of the display period for the expected frame (`fg_wait_arrival`), else sends nothing: the headset repeats B through its own reprojection,
as with generation off (through 2.1.0 the host re-sent B rotated to the new head sample; docs/FRAME_GENERATION.md, "Removed: the re-send").
Every output is stamped with a tracking sample
newer than the last sent frame, one sample kept in hand, and rotated to it (head turns stay at the display rate); no such sample: the
boundary is skipped and what it owed stays owed. A frame without a projection layer (a loading screen, a menu of quads) goes out as is and
the generator's history restarts. The streamer's x2 / x3 buttons change the rate live (stdin `frame_gen_rate`: the pattern and
`appPeriodMul` change together, the game record starts a new segment).

**The generator** (`nvenc/hostlib/framegen.cpp`) runs on the **host encoder thread**, on the encoder's D3D11 device and immediate context:
no thread of its own, no extra copy of the stream frame on the way to NVENC. Per rendered frame it copies the slot into a short history
(3 frames) and turns the older frame of the pair into the newer frame's camera (the head's rotation and the measured camera turn removed).
Per output boundary it draws the picture (mode 0 = a real frame re-rotated, mode 1 = a generated one at time t = k/m) and encodes it.
Two syntheses (`video.frame_gen_synthesis`): **neural** (default, below) and **edge**, the fallback: NVIDIA Optical Flow on the pair (the
driver's `nvofapi64.dll`), its vectors with a 3 x 3 median, the vector solved where the content comes from, a per-pixel choice at motion
boundaries, doubtful motion shrinking toward the real frame (ideas studied in VectorXR, re-implemented).

**The optical flow runs only for the edge synthesis** (since 2.0). Under neural it used to run for every pair with one consumer left, the
camera-turn measurement (a turn of the game's own camera with the stick, which the head pose does not carry); that measurement reads the
network's fields (the per-block record the estimator takes is built from them, same layout and thresholds), and the flow engine runs only
when an output is drawn by the edge synthesis. The measurements, and the two things the same refactor built and then removed (the prep reused
at x3, the output drawn straight into the encoder's input): docs/FRAME_GENERATION.md "Passes per pair".

**The neural fields** (synthesis `neural`, the default since 1.4.2; `nvenc/hostlib/neural.cpp`, `nvenc/rife/`, docs/NEURAL_RIFE_CUDA.md), per network run:

| Step | Where | What |
|---|---|---|
| prep | D3D11 compute pass | both frames of the pair at the network's scale of the eye (half at most, `video.frame_gen_neural_scale` since 1.5.4; padded to multiples of 32), the older one in the newer camera, as planar floats into structured buffers registered with CUDA. |
| map | CUDA driver API (`nvcuda.dll`, no toolkit), the D3D11 adapter's primary context, one stream | `cuGraphicsMapResources` orders the network after the D3D11 work |
| network | `bin\neural\airframexr_rife.dll` (our CUDA + CUTLASS, loaded by name, interface number checked), weights `rife44.afxw` | RIFE 4.4: per block a pack kernel (the warp computed only where the downscale reads), 10 implicit-GEMM convolutions, the last one, an upscale-and-add into the fields (flow to each frame, blend mask) |
| unmap | CUDA | orders the D3D11 output pass after the network |
| camera turn | D3D11 pixel shader (`PSTurnNeural`), once per pair | the per-block record the camera-turn estimator reads, from the fields (the backward vector newer to older, a match cost on the small prep pictures, a has-detail flag), then the staging copy the estimator harvests on the CPU |
| output | the edge synthesis's pixel shader (`neuralSynth`) | one sample of each original frame through the fields and the rotation chain, the older frame outside the newer view, still content kept exact |

The fields belong to one output time: x2, one network run per game frame at t = 1/2 (run as soon as the pair exists); x3, one per output,
at 1/3 and 2/3. The edge synthesis draws every output when the user picks `edge`, when the network's files are missing, on a GPU before
compute capability 8.0 (RTX 30) or after a failure (logged in debug mode). The network enqueues in a fraction of a millisecond of the encoder thread's CPU and
costs GPU time on the shader cores the game also uses (docs/NEURAL_RIFE_CUDA.md "Checks"); its buffers are allocated once.

## Field of view in 1.4

One rule holds the design together: **the engine never knows the headset type.** Everything headset-specific is computed by the launcher's session compile (from the headset profile in `profiles\`) and reaches the engine through the parameters it already reads (`session.json`, `airframexr.json`, host stdin commands), or lives in our own headset apps. The plan and its measurements: `docs/FOV_CONTRACT_PLAN.md`.

### Every headset

- **What the game is told** (shim and host): one box for both eyes (IPC `fovScale`, mirrored), the headset's declared field of view with each edge scaled by the host's fraction (`video.fov_override` and the four tangents `fov_outer` / `fov_inner` / `fov_upper` / `fov_lower`, capped at what the headset declares). The host takes the restriction from the settings only, when it starts (1.4-foundation, IPC v38: a `fov_override` line on stdin is ignored and logged as `command_ignored`, the render ceiling is gone; lab flag `--settings <file>`). The shim answers `GetEyeFov` and the recommended size (`ovrshim/render_size.h`, the area rule over the eye size) when the game starts; VDXR latches both at that moment, so a change is for the next game. Composition keeps the headset's frame and leaves what the game does not draw black.
- **The message to the headset app**: the host sends one JSON line over ALVR's `ServerControlPacket::Reserved`, with the first real-time update of every connection and again when it changes (`set_headset_view_message` in `alvr/server_core`; `vision::client_message`):
  `{"airframexr":1,"view":{"left":[outer,inner,upper,lower],"right":[...]},"sharpen":true}`, from `video.client_box` (no `view` when absent) and `video.client_sharpen` (default on; `client_sharpen on|off` on stdin, forwarded live by the streamer window; lab flag `--client-box`). The host logs it at connection (`sent to the headset app`). A stock ALVR client ignores Reserved packets. When the app declares the box it was sent, the host's scale is 1 on every edge: the game is told exactly the stream's box and renders the stream's own size, so the compose pass copies pixel for pixel. The lab's mock headset takes the message too (in `alvr/client_core`, plain code since ALVR is in this repository; scenario `e2e_fov_client_box`).
- **Profiles** (`config\user_fov_profiles.json`, `UserFovStore` in `tools/gui/UserFovProfiles.cs`): per profile the four tangents (`tan`, the larger value of the two eyes per edge), optionally per eye (`tan_left` / `tan_right`), the measured window of a sweep, and since 1.4 the **mask** (`mask`: per eye four corner fractions, upper-outer, upper-inner, lower-inner, lower-outer; `FovMask`). A corner fraction f is a straight line across that corner, perpendicular to the direction from the view axis to the rectangle's corner, at f times the corner's distance (1 = nothing cut); the rectangle and its four lines make an octagon per eye. The FOV card and the map show it. **The mask is stored only**: nothing sends it to games yet (planned: the shim's `ovr_GetFovStencil`, which VDXR already maps to `xrGetVisibilityMaskKHR`).
- **The mask in the encoder and the frame generator** (1.4-foundation, `docs/PLAN_1_4_FOUNDATION.md`): when the profile in force has a mask and the encoding is `qp-map` (the default) or `foveated` (the warp), the session compile (`MaskEncoding` in `tools/gui/PipelineModel.cs`) writes `video.encode_mask` (`polygon_uv_v1`: per eye the octagon in the stream eye's uv over the box the stream covers, u = 0 at the outer edge, v = 0 at the top); none with `full-frame` ("As rendered", under Advanced), without a mask, or when the restriction was changed by hand after the profile was chosen. The host hands the polygons to the encoder library (`nvh_set_mask`) before the encoder starts: the QP map gives every 32 x 32 block whose whole footprint, through the inverted foveation, lies outside its eye's polygon a QP that climbs from its normal value to +51 across a band of 10 % of the eye past the outline, and +51 beyond (blocks that touch the outline keep their normal QP; `nvidia_profile::MASK_QP_BAND`, since 2026-11-21: +51 at once was too abrupt), an optional flat fill clears the blocks at +51 to black (lab switch `mask_fill`, off), and the frame generator's output pass draws only each eye's polygon plus that band (`docs/FRAME_GENERATION.md`). ALVR's six foveation numbers stay the separable two-level foveation (it cannot follow cut corners); on the Vision Pro the launcher computes them and shows them read-only, and the Encoding check box reads "Reduce peripheral resolution with the mask of <profile>" (2.1.1). Lab: `e2e_qpmap_mask`, `e2e_qpmap_mask_fill`, `harness/mask_compile_check.py`.
- **The calibration** is a scene of the probe (`tools/probe/xr_tool.h`, `XR_PROBE_TOOL=fit`; its interaction `tools/probe/fit_model.h`, unit-tested on Linux), the same for every headset: four yellow edge lines and four dotted blue corner lines, one eye at a time (the other black), and a pointer ring moved by the mouse. The line in the pointer's direction is lit (white); a press grabs it (green, it follows the ring), the release or a second click drops it, a right click puts it back at the start (a place the wearer surely sees); Space or Enter ends an eye, the second eye starts at the first one's result pulled in to 85 %. A corner line keeps its distance from the view axis when an edge moves and is stored as a fraction of the final corner. Nothing is written in the headset except "Saved". The tool window (`tools/gui/Calibrate.cs`) starts the streamer if needed, waits for the headset (the streamer page's events inside `AirFrameXR.exe`, the log when it runs alone), starts the scene on 75 % of the trade-off profile for a Vision Pro (`XR_PROBE_START_BOX`, `XR_PROBE_START_CORNERS`, else 85 % of the declared view) with `XR_PROBE_PARENT_PID`, stops the desktop mirror, sets the restriction aside while the scene runs, and covers its screen with a black capture window that hides and holds the Windows cursor and sends the mouse to the scene over stdin (`XR_PROBE_STDIN_MOUSE`), so nothing on the PC is clicked; it keeps the result as a new profile with both eyes' edges and corners. Lab: `e2e_fov_tool_fit`, `e2e_fov_tool_mask` (scripted mouse, `XR_PROBE_KEYS`).

### Apple Vision Pro only

Detected by the headset's name (`AppSettings.Kind == HeadsetKind.VisionPro`); the numbers come from `profiles/apple-vision-pro.profile.json` (Apple's rasterization rate map: full rate = 2292 px per tangent unit, 40 px/deg at the centre of the view).

- **Picture presets** (`video.stream_density`, the FOV card's *Picture (Vision Pro)*; `PipelineModel.StreamDensity`): the stream size follows the golden resolution (Settings, 3648 x 3200 by default) and the box the app declares, not the bitrate. *Performance* = 3/4 of the default density; *Balanced* (default) = the default resolution's density over the Vision Pro's whole box (about 23 x 25 px/deg); *Sharp* = the default resolution's pixels over the declared box. All capped at Apple's full-rate density and NVENC's width. The game renders the stream's own density over its box (1.3's "Spend the savings" and the stream fit do not apply). The bitrate is a result: the bits per pixel it leaves are shown and logged. `bitrate` (the 1.3 sizing) is only taken when set by hand.
- **Foveation** (`PictureEdgesFoveation.Apply`, `RateMapFoveation.Milder`): ALVR's two-level foveation from Apple's map, never stronger than ALVR's defaults; with a preset the full-density band follows the map inside the restriction too (`insideFollowsMap`), and outside the window, which the game does not draw, compresses up to the cap.
- **The box sent to the app**: with a preset and a restriction, the compile writes `video.client_box` = the restriction capped at the Vision Pro's own box at FoV 1 (`StreamDensity.AvpBoxAtFov1`, 1.79 / 1.02 / 1.22 / 1.02: the client circumscribes the canted views), a derived value like the render quality. With the stock vendor view (no restriction) no box is sent and the app declares its whole frustum.
- **Our visionOS app 1.4** (`kteque/alvr-visionos`, branch `1.4-fov`; TestFlight, internal testers): a `client_core` patch (`patches/client_core-reserved-message.patch`) turns the Reserved text into an event; the app declares the box it was sent (per eye, never wider than its circumscribed frustum; logs `[view] declared ...` to the streamer), has no FoV sliders any more, and sharpens the magnified picture when told to (AMD FidelityFX CAS in its single video pass, luma only, a shader function constant). With an older streamer it declares its whole frustum. A 1.3 app still declares its sliders' box: the streamer window then warns that the app did not take the box (`CheckCompiledBox`, which also takes the warning back when a later declaration matches, since a reconnect starts with a transient first declaration).
- **The readout**: the FOV card shows what the next start gives at the centre (stream and game px/deg, the headset's 40, encoded size, bits per pixel at the session's bitrate and refresh) and the slider values a 1.3 app would need; the `session compiled` log line carries the same numbers and where the box came from. `harness/density_check.py` runs the real compile through `uitest.exe` against the Python model (`harness/fov_contract_model.py`).

### Meta Quest and other headsets

- No preset, no box for the app, no rate map: `PictureEdgesFoveation` and `StreamDensity` run for the Vision Pro only, and the compile writes no `client_box` (the host's message carries only `sharpen`, which a stock app ignores).
- The restriction works as in 1.3.5: the game is told the profile's box, the stream covers the box the headset declares (the Quest 3's own lens window, 54 / 40 / 44 / 55 degrees), and the margin is black; the game's GPU saving is the gain. The stream size is the resolution in Settings; the foveation numbers are the session's (the headset profile's).
- The FOV card keeps 1.3's rows for these headsets (the render percentage, the stream fit, the pipeline preview); the calibration and the mask storage work the same as for the Vision Pro.
- Our Quest app (`external/alvr-quest`) does not take the message yet (plan items Q1-Q3: the same `client_core` patch, the box declared from `xrLocateViews`).

## Settings: golden master and compiled session

Three files, three roles. Nothing but the first two is edited by a person or a window.

| File (`config\`) | Role | Written by |
|---|---|---|
| `airframexr.json` | AirFrameXR's own settings: the restriction (`video.fov_*`, the profile in use `video.fov_profile`), the Vision Pro's picture preset (`video.stream_density`) and the app's sharpening (`video.client_sharpen`), the stream fit switch and its density reference (1.3, other headsets), "Spend the savings" percentage, hand-edit flags, display, audio | the windows (Settings, wizard, FOV panel, Advanced) |
| `session.base.json` | **the golden master** of the ALVR settings: the resolution the user chose, fps, bitrate, codec, the foveation numbers the user typed, audio, chroma, the pairing | the windows only (`Session.Load()` / `Session.Save()`) |
| `session.json` | **transient**: what ALVR and the host read for this streamer run | `SessionCompiler.Compile` before every streamer start (`tools/gui/PipelineModel.cs`), then ALVR itself while it runs |

The compile step (`RuntimeForm.StartHost`, before `host.Start`) is a pure function of the golden master, `airframexr.json` and the headset's declared box (`airframexr_views.json`):

1. Clone the golden master.
2. **Stream size.** The golden size is the user's resolution. A Vision Pro with a picture preset: the size follows the preset and the box the app will declare (see "Field of view in 1.4"; the fit tick and the typed-size flag do not apply). Without a restriction that box is the headset's own (2.0.5: `own_fov_tan` in `airframexr_views.json`, which the host writes from views declared with no box sent; until 2.0.5 the file kept only the last views, and after a restriction they were its box: `docs/AUDIT_2026-12-17.md` Q1). Other headsets: with the stream fit on, the size becomes `FitEye(reference eye, reference box, declared box)` (the same pixels per tangent unit over the smaller box the client declares), capped at what NVENC takes; otherwise it stays as typed.
3. **Foveation** (a Vision Pro with a mask, either layout: the QP map follows the centre's size and shift, the warp uses all six numbers, and the whole-pixel alignment of 2.1.1 runs for the warp only): `PictureEdgesFoveation.Apply` computes the geometry from the picture edges, Apple's rate map and the restriction window, over the size from step 2 (with the 1.3 `bitrate` sizing it also sizes the stream for the bitrate). Foveation numbers the user edited by hand (`video.foveation_manual`) are left as they are. With a preset and a restriction it also writes `video.client_box`, and removes it otherwise (hand-edited numbers included since 2.0.5).
4. Write `session.json` atomically. The launcher then adds what depends on the audio route (ALVR's `mute_when_streaming`) to that file, and the host applies to it what it forces at every start (`nvidia_profile.rs`: the NVIDIA encoder profile, the encode profile, a constant bitrate, ALVR's video queue of 6 frames), each logged when it changes a value.

What follows from it:

- **The restriction, the fit and the bitrate never change the resolution the user chose.** They change the compiled size, at every start, and the FOV panel shows the compiled size (`SessionCompiler.Preview`); Settings shows the golden one. Before 2026-11-08 the fit, the foveation and the FOV panel wrote the stream size into the only session file, over the user's resolution.
- **A hand edit of `session.json` is lost at the next start**, on purpose. Edit the settings in the windows (or `session.base.json`).
- **ALVR's own state is the one thing that flows back.** A headset ALVR trusted while the streamer ran is in the live file only; the next compile takes `client_connections` into the golden master (as Disconnected) when the live file is newer than the master, so a pairing made in a window in between wins.
- **The stream is set once per streamer start (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md 4.2).** The host builds its encoder at its start from
  the compiled session's settings, the way ALVR will negotiate them (`session::stream_from_settings`): the eye size (`transcoding_view_resolution`
  Absolute, floored to 32 as ALVR's `align32`), the refresh rate (`preferred_fps`), the foveation (warp on or off, its six numbers) and the codec
  (`preferred_codec`, written at the start from `video.codec`), and says so (`stream_built` event). It is never rebuilt: at a connection ALVR
  negotiates with the headset and hands the result over directly (`alvr_server_core::negotiated_stream`, set before `ClientConnected`); a headset
  whose negotiation differs (another refresh rate, no foveated encoding, no AV1) gets no stream, and the log and the streamer window say what to
  change (`stream_refused`); changing any of these needs a streamer restart. A session with a Scale resolution cannot be resolved before a headset
  connects and is refused at the start ("run the wizard"); the windows always write Absolute sizes.
- **`openvr_config` is ALVR's own business.** It is ALVR's cache of the last negotiation (a field of its session file, from ALVR v20's SteamVR driver).
  Since 2.0.3 nothing of ours reads or writes it: not the host (the negotiated stream comes from server_core), not the windows' compile, not the
  harness (its oracles read the host's `stream_built`). server_core still keeps it for itself. Until 1.5.4 a changed stream made ALVR drop the first
  connection (it tried to restart SteamVR); since 1.5.4 it goes straight on.
- **`session.json` stays** while the streamer is on ALVR v20: ALVR sends the whole session to the headset at every connection, and the pairing lives
  in it (docs/PLAN_CODEC_GENERIC_ENCODER.md section 10).
- **Derived values live outside `session.json`**, in `airframexr.json`, because the engine reads them from there: the render quality (`video.fov_render_quality`, from the "Spend the savings" percentage and the compiled size; 0 with a Vision Pro preset), for a Vision Pro with a preset and a restriction the box the host sends to the app (`video.client_box`), and since 1.5.4 the neural network's input scale (`video.frame_gen_neural_scale`, `PipelineModel.StreamDensity.NeuralScale`: the network held at a reference density per tangent, half the default Balanced density, over the box the stream was sized for, at most 0.5; a headset without a box, a Quest, keeps 0.5; the compile's log line and the host's "frame generation ON" line give the network's size; docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8).
- **Upgrade**: an install without `session.base.json` gets one from its `session.json`, with the stream size put back to the resolution the user chose (`stream_reference_eye`) instead of the fit size the old code had written.
- **Lab and harness** start the host on a `session.json` they write themselves; the compile step belongs to the launcher, so those runs are unaffected. `harness/session_compile_check.py` tests the compile (fit, no-fit, hand edit, pairing both ways, migration, idempotence, the neural scale of the owner's settings, of Sharp and of a Quest).

### Who wins, and what a save may not destroy (the refactor after 1.5.4)

- **One order for every setting the host reads**: command-line flag, then environment variable, then `airframexr.json`, then what the
  encode profile implies, then the built-in default (`args.rs`, one table, tested over every combination of sources). The host logs the
  outcome once at start (`effective configuration: ...`: every value not at its default with its source, and every `AIRFRAMEXR_*` /
  `OVRSHIM_*` variable in its environment), and what reading the file had to say: invalid JSON, a value it cannot use, a key it does not
  know. Start values outside their bounds are clamped with a warning.
- **Encode profiles** (2.1.1). The QP map is the foveation; the warp is the fallback for a pipeline that cannot carry the whole frame (owner,
  2026-12-25): an encoder that misses the period (fewer NVENC engines, older GPUs; NVENC also rejects a frame wider than 8192 px), or a user who
  puts latency first (RTX 5090, split 3, at the Vision Pro size: encode p50 2.4 ms warped against 6.1 ms whole, lab 2026-12-04; centre PSNR equal, the
  periphery better whole: docs/QP_MAP_TUNING.md; the headset decoded the warped frame about 1.5 ms faster: the Vision Pro profile's note
  through 2.1.0). The launcher defaults to `qp-map`. This preserves every source sample, applies the encoder's QP map
  and keeps the active mask. The **Reduce peripheral resolution** checkbox selects `foveated` and adds the ALVR warp. Advanced settings
  retain `full-frame` for the original pixels with neither map nor mask. Explicit profiles survive upgrades, including `session` for
  hand-edited settings. The standalone host still follows the session by default. The retired name `full-split` resolves to `qp-map`.
- **Every writer is atomic** (a temporary file, flushed, renamed over the target): the windows' two files, the host's files, ALVR's
  `session.json`. A crash or a power cut leaves the old file or the new one, never half of one.
- **A file that cannot be read is never overwritten silently.** Before the first save over an unreadable `airframexr.json`,
  `session.base.json` or `user_fov_profiles.json` the windows copy it to `<name>.bad-<date>-<time>` (five kept) and say so once.
- **Two windows do not undo each other.** A change to `airframexr.json` is applied to the file as it is on disk at that moment
  (`AppSettings.Change`), not written back from a copy read when the window opened.
- **The same keys and defaults on both sides.** `harness/fixtures/settings_parity.json` lists every key the host reads with its default;
  the host's unit tests and the windows' self-test (`harness/settings_parity_check.py`) both read it, so a renamed key or a moved default
  fails a test on the side that did not follow.

## Encoding and rate control

- **One NVENC encoder per streamer start, HEVC or AV1, 10-bit** (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md): preset P4 with the low-latency
  tuning (the NVIDIA profile the host forces at every start, `nvidia_profile.rs`), split encode in three strips where the GPU has the engines. The
  codec is a setting (`video.codec`); AV1 only when this GPU's NVENC encodes it (asked before anything is built, `nvh_codec_supported`), else HEVC
  with a WARN and a `codec_fallback` event. What differs between the codecs is data, in one table per language (`CodecTraits.h`, `codec.rs`): the
  NVENC GUID, the QP map's block (HEVC 32 px CTB, AV1 64 px superblock) and range, the bitstream (HEVC Annex B with its VPS/SPS/PPS as the decoder
  config; AV1 low-overhead OBUs, the sequence header on key frames, an empty decoder config: ALVR's contract, no IVF), the split count (HEVC slices,
  AV1 tile rows from the frame header: `bitstream/`). The NVENC wrapper does not wait for a frame NVENC holds back (`NV_ENC_ERR_NEED_MORE_INPUT`), and
  a lost frame's teardown is bounded (5 s).
- **One submission path** in `nvenc/hostlib/nvh.cpp`. Shared textures and generated frames go to `encodeTexture`. Only warped streams
  create a pass. The warp writes directly into the NVENC input when available. Mask fill acts on the selected texture in either layout.
  The packing shader, block map and benchmark use the same C++ geometry. See [QP map and alignment](QP_MAP_TUNING.md).
- **Constant bitrate by construction.** NVENC runs CBR with a VBV of 1.1 frames, an endless GOP, and a key frame only when the headset
  asks for one (a lost packet, a new connection, a full queue), capped at one frame's budget (`lowDelayKeyFrameScale` 1). ALVR's adaptive
  bitrate is removed (`alvr/server_core/src/bitrate.rs` hands the setting and the frame rate to the encoder, once per connection and on
  change); a session that still says "adaptive" is rewritten to its constant value at start. The **rate fill loop** (`encoder.rs`) raises
  NVENC's target by up to 2 so the bits produced meet the setting (NVENC under-fills its target with a 1.1-frame VBV, and the QP map's
  deltas come on top), and brings it down in one step when the content gets harder. Lab, RTX 5090, 250 Mbps: 248 produced with either profile.
- **QP map**. Centre and edge deltas of −3 and +6 for HEVC, −12 and +24 for AV1, over a source-space ramp: 0.25 on the whole frame
  (`QP_MAP_TRANSITION_FULL_FRAME`, measured better there on 2026-12-04), 1.0 on the warp (`QP_MAP_TRANSITION`: 0.25 was measured on the whole
  frame only, and on the warp a narrow ramp puts the QP step on the line where the resolution starts to drop; owner 2026-12-25; bench plan `ramp`).
  The visibility penalty increases outside the mask. For warped streams the encoder maps the entire block footprint back to source space.
- **After the encoder**: the encoder thread hands the frame to ALVR's queue (6 frames), ALVR's send thread cuts it into shards and sends
  them (see "Threads").

## Telemetry

**Two builds of the same code, and the split is the performance guarantee.** The *stock* build (what people stream with) is compiled without the per-frame telemetry: the host without the
cargo feature `telemetry` and the shim with `AIRFRAMEXR_RELEASE`. Nothing in the frame path writes a per-frame record, so the telemetry costs the stock streamer nothing. The *telemetry*
build keeps all of it; it is the lab's and the harness's flavour (`harness/run.py build` without `--release`), the one `harness/frames.py` and debugging a judder use, and a support tool
(a debug package says so in its zip name and its windows). What the stock build records is per game and per 10-second window (the host's `game_run` record), and the VR guard
(`tools/gui/VrGuard.cs`, [PLAN_VR_GUARD.md](PLAN_VR_GUARD.md)) reads only that, after every game.

From 1.3 to 1.5.3 the telemetry build also shipped to users as the **Black Box**, a second install with a recorder (the streamer window with a recording panel) and an analyzer.
**Retired in 1.5.4** (owner, 2026-12-01: it had become dead code once the VR guard diagnoses every session from the stock build's own record); its plan and UI spec are archived
in `docs/permanent_record/` (TELEMETRY_PLAN.md, BENCH_UI.md), its measured probe costs are kept in [PLAN_VR_GUARD.md](PLAN_VR_GUARD.md) (appendix).

What the telemetry build writes (the engine's own files): `host_events.jsonl` (`encoder_stats` every 2 s with a `pipeline` block: slots filled/empty, superseded, overruns, send_late,
encode envelope, shim running-start envelope and late releases, GPU class), `host_frames.csv` per frame (boundary, arrival,
encode start, encode ms, send time), `tracking.csv`, the shim log (`pacing:` line every 900 frames), and `client_frames.csv` /
`client_graph.csv` (the headset's per-frame report, from the typed records ALVR hands the host). The pacing lab (`harness/run.py pacing`) measures
the same things against an emulated Vision Pro display without the headset; `harness/live.py` drives real headset runs.

## Logging (1.3.10)

**One writer thread per process owns the log files; everything else only queues lines.** The code is `tools/host/src/logsink.rs` (std only, no ALVR types; its unit tests run on their own with `rustc --test`) behind the `logs::` API of the host (`general`, `run_line`, `game_start`, `game_end`, `set_level`, `flush`).

```
host code / ALVR's log crate ──► Sink::log ──► bounded queue ──► log-writer thread ──► logs\AirFrameXR.log
 (any thread, never blocks)       stamp + level check (one          (format, batch, flush        logs\games\<exe>\<yyyymmdd-hhmmss>.log
                                  atomic read), try_send            every 200 ms and at once     logs\debug\<time>\...  (debug level only)
                                                                    for warnings, roll, prune)
```

- **Callers never wait for the disk.** `log` stamps the line, `try_send`s it and returns. A full queue drops the line and counts it; the writer then writes `N log lines dropped (queue full)` once. A log that stalls a frame is worse than a gap. The frame path logs nothing at the default level: it increments counters, and the writer's side prints the summary lines. The one exception is a run's start and end (`game_start`, `game_end`, from the host's main loop): they wait for room, 2 s at most, so no line lands in the wrong run's log (2.0.1; dropped with the lines before, the next game's lines went to the previous game's file).
- **Verbosity is one scale** (`logsink::Level`): `error`, `warn`, `info` (default: events, warnings, errors), `verbose` (the periodic detail lines: phase lock, tracking samples), `debug` (the debug session folder with its CSVs and raw streams). It is set by `log_level` in `airframexr.json`, `--log-level`, the stdin command `log_level <level>` (live), and the old `debug` switch is kept as an alias for the `debug` level (turning it off returns to the chosen level). The filter is one atomic read on the caller's side, so a line that is filtered out costs no allocation.
- **Line format** (unchanged, so the old readers keep working): `yyyy-mm-dd hh:mm:ss.mmm [component] LEVEL message`.
- **Two destinations.** `AirFrameXR.log` has what matters later, small: start and stop, headset connect, negotiated stream, game start and end, the run record, warnings and errors. The **run's own log**, `logs\games\<exe>\<yyyymmdd-hhmmss>.log`, opens at `game started` and closes at `game ended`; it has the run's timeline lines (frame generation perf every 10 s, memory every 30 s; `verbose`: phase lock, tracking samples), which are not written to the main log. Lines meant for the run (`Dest::RunOnly`) are dropped when no game runs. The desktop mirror does not get a run log.
- **History.** `AirFrameXR.log` rolls over at midnight to `AirFrameXR.<yyyy-mm-dd>.log` (and past 10 MB to `AirFrameXR.<yyyy-mm-dd>-<n>.log`); the last 7 days are kept. A run's log is named by its start time, so a game's folder sorts as its history; the last 20 runs per game are kept. A failed rename (another process holds the file) keeps appending to the same file.
- **A panic or exit flushes**: the panic hook, `host stop` and every other exit (`events::exit_now`, since the refactor after 1.5.4) wait (up to 2 s) until the queue is on disk, and since 2.0.1 write out the debug CSVs' buffered rows (they flush every 90 rows; `process::exit` runs no destructor, so the last ones were lost), as switching debug off does. A fatal error at start (the encode profile cannot be written, the IPC block cannot be opened, NVENC cannot be re-created) is an ERROR line as well as a line on stderr (`events::fatal`); only a bad command line, which is read before the log folder is known, stays on stderr alone.
- **What goes through the log, and what does not** (the refactor after 1.5.4; built, checked on the laptop: unit tests and the loopback run). ALVR's text lines go through the `log` crate to `[alvr]` lines; the headset's own log messages now carry the level the headset gave them (they were all INFO). ALVR's statistics, the headset's per-frame report and its capabilities do **not** go through the log any more: the core hands them to the host as typed records (`alvr_events::Record`, `logs.rs` `alvr_record`), so the status windows and the phase lock no longer depend on the log level. The warning for a dropped video packet is one line a second with a count.
- **Lines for putting things on one timeline.** `clock: local <time> <UTC offset>, unix <s>, qpc <s>, run <id>` (and a `clock` event) at the host's start and at every game start (then in the run's log too): the logs are in local time, the events carry `t_ms` and `unix_s`, the CSVs QPC seconds; the run id (16 hex digits, random per host start) is also in the `host_start` and `listening` events. `effective configuration: ...` (and an `effective_config` event) once at start: every setting that is not at its built-in default with its source (flag, env, json, profile), and every `AIRFRAMEXR_*` / `OVRSHIM_*` variable of the environment.
- **What reading the settings had to say** is logged once the log exists (the settings are read first: the log level is one of them): a file that is not valid JSON, a known key with a value the host cannot use (WARN), the keys it does not know under the sections it reads (INFO; a misspelled key), a start value outside its bounds. Until the refactor these were silent, and the two lines the loader did write (`settings ignored (removed in 1.0.1 ...)`, `settings carried over ...`) were lost for the same reason.
- **The once-a-minute `client frame gaps` line** is in the run's log only since the refactor (it was about a third of the main log's lines in a real session).
- **The measurement rows have their own writer** (2.0.4, `tools/host/src/trace.rs`; audit R10). The debug session's per-frame CSVs, its
  event stream and side files, and the telemetry build's frame traces (`host_pipeline.csv` and its fates) are queued by the thread that
  makes the row (one `try_send`, no shared lock, no file) and written by one `trace-writer` thread, which creates the files, buffers and
  flushes every 200 ms and at every exit. A full queue (16,384 rows) drops the row, counts it, and the general log says the files have
  gaps. Until 2.0.4 the producers wrote the rows themselves under shared mutexes: the intake thread formatted a frame's fate inside the
  intake queue's lock, which the clock thread takes at every boundary, so a slow disk could delay the display clock of the run being
  measured. A queue of its own, not the log's: a burst of rows cannot push a warning out.
- **The shim's lines reach the host without a lock** (2.0.4, IPC 43, `ovrshim/ipc.h` `LogReserve` / `LogCommit` / `LogTake`; audit R10).
  A game-side thread reserves the tickets of its message's lines with one compare-exchange, writes them and commits each; the host takes
  them in ticket order. It never waits for another producer. A line whose producer died in the middle of it is given up by the host after
  0.5 s (counted lost) and the lines behind it go on. Until IPC 42 the producers took a spin lock in the shared block: a game thread could
  spin behind a producer that had been descheduled, and a lock "taken over" after 50 ms let two producers write the same slot.
- **The telemetry build uses the same framework.** It differs only in what it sends to it (the per-frame traces and CSVs at `verbose` and `debug`); there is no second logging path. The stock build keeps the frame path free of per-frame records, as before ([Telemetry](#telemetry)).

**What each file keeps** (2.0.1, read from the code; the review that checked it: 2026-12-10):

| File | Written by | Queue full | Debug switched off | Orderly exit |
|---|---|---|---|---|
| `AirFrameXR.log`, a run's log | the host's writer thread (host, ALVR, the shim's lines through the IPC ring); the windows' own writer; the shim alone when no host drains its ring | the line is dropped and counted; a run's start and end wait for room | unchanged | flushed, 2 s at most |
| `logs\debug\<time>\*.csv` (`client_frames.csv`, ...) | the thread that has the row, under one lock (`logs::csv`), buffered, flushed every 90 rows (`sched.csv` every row) | no queue | no new rows; the buffered ones flushed | flushed |
| `logs\debug\<time>\host_events.jsonl` | the events thread, one unbuffered append per event | the events queue's own drop count | closed | the events queue drained, 2 s at most |
| `host_pipeline.csv`, `_fates.csv` (telemetry flavour only) | the intake, clock and encoder threads, buffered | no queue | **still written** until the host stops (open: the lab plan in PERFORMANCE_FINDINGS.md) | flushed at the pipeline's stop |
| `logs\ui\<time>-<component>.log`, `logs\mirrordesktop\<time>.log` | the process's own writer thread | dropped and counted | unchanged | flushed |

**Two logs that deliberately stay outside this framework** (decided 2026-11-12):
- **`mirrordesktop`** is an OpenXR client like any game, so it has its own writer, its own files and no channel to the host: `logs\mirrordesktop\<yyyymmdd-hhmmss>.log` per run (last 20 kept), the same line format, its own in-process queue and thread so its render loop never waits on the disk. The host does not open a run log for it either. (Until 1.3.10 it wrote the single `logs\mirrordesktop.log`; the export still takes that file when it exists.)
- **The UIs** get a log of their own for pure UI problems (windows, DPI, layout, unhandled exceptions, host launch and exit, the commands a user action sent): `logs\ui\<yyyymmdd-hhmmss>-<component>.log`, one file per process and run (no concurrent appends), last 20 per component. The lines that tell the host's story (host launched, host exit code, errors the user must see) stay in `AirFrameXR.log`. Built in 1.3.10; the export takes the newest three (2.0.1). The windows write their `AirFrameXR.log` lines through an append-only handle (`FILE_APPEND_DATA`, as the shim's fallback does): with ordinary write access (until 2.0.1) a batch went where the file ended when it was opened and overwrote a host line appended since.

**Status on 2026-11-12** (what is built, what is not):
- Built, unit-tested alone and on the builder (25 host tests): the writer thread, levels, drop on overflow, midnight roll, size roll, day pruning, run logs and their pruning.
- Tested on the 3080 Ti builder (debug/telemetry flavour): the host's lines through the writer, `log_level`, run logs, `[alvr]` lines in the unified log with the raw stream only in the debug folder, the shim's lines through the ring buffer in the IPC block (`ipc.h` v37), `mirrordesktop`'s per-run log file; scenarios `e2e_installed_layout`, `e2e_log_level_info`, `e2e_log_level_verbose`, `e2e_mirror`; `log_timeline_check` on a run log; `ui_matrix` (one case, 64 renders) with its UI log. One run of `e2e_log_level_info` failed because the host never started (builder shared with another session); it passed when repeated.
- Built, **not tested**: the shim's fallback when no host is alive (direct append), a game crash with lines still in the ring, the UI log's window/DPI/exception capture in the real windows (the matrix only exercises the per-case lines), the export zip with run logs, the release flavour, the full suite.
- **Not through the writer:** the GUIs' `AirFrameXR.log` lines go through their own in-process writer thread (batched appends, no host needed); they are not routed through the host.
- **Not done:** one-line-per-minute summaries at `info` (gap/tick histogram, decoder queue, encode time), the header line at start and on roll-over, the redacted "export for sharing", `tools/log_summary.py`.
