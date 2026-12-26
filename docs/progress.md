# Progress

Current status only. The day-by-day log of 2026-10-07 to 2026-10-28 and the entries of 1.3 to 1.5.4 (2026-10-10 to 2026-12-01, `docs/permanent_record/progress-entries-2026-10-10_to_12-01.md`) are archived (see `docs/PERMANENT_RECORD.md`; do not read them unless you must revisit a past decision).
Add a line here for anything a user would notice; write what was tested and how, and say what was not.

Legend: **source-verified** (read only) | **built** (compiles) | **tested-pass** | **tested-fail** | **blocked**.

## 2.1.1 (development)

- **Quest timing details under HMD.** Check HMD in the footer and reconnect a compatible Quest. In the active game log,
  `headset ticks (quest)` adds mean image wait, p95 decode, queue and CPU submission time, the matched frame count,
  late submissions and queue trims and overflows. CPU submission ends at swapchain release. PC debug logging can stay off.
  Direct-sampling Quest builds also report direct draws, import errors, peak decoder images in flight and waits
  at the GPU submission limit. Older clients keep the same timing line.
  Tested on Arch WSL with both log parsers and six exchanges using the Quest and streamer packet libraries.
  The default, release-feature and simrig Windows-target Rust checks passed with `NVH_SKIP_CC=1`.
  A native host build and a live Quest run remain open.

- **Independent PC and HMD debug logging.** The footer saves **PC** in `debug` and **HMD** in `logs.hmd_debug`.
  PC changes local logging immediately. HMD requests extra visionOS telemetry at the next connection.
  At launch, `AIRFRAMEXR_HEADSET_TELEMETRY=1` checks HMD and `0` clears it without changing the saved value.
  The checkbox can override either for subsequent connections. The host reads the flag at startup and accepts
  `hmd_debug on|off` on stdin. A compatible client adds
  average wait, GPU p95, missed deadlines and late finishes, full queue and catch-up counts, texture reuse and
  requested quality to the existing ten-second `headset ticks` report. Older peers keep their original reports.
  The Windows GUI built with Roslyn. The Vision Pro replay passed all 15 snapshots, including all four logging states.
  The footer fit at 760 and 1040 px in all seven languages. Sixteen combinations of saved settings and launch overrides
  passed. On Arch WSL the packet tests, isolated log parser and 40 command sequences with the visionOS packet reader
  passed. Windows-target Rust checks passed for default, release features and simrig with `NVH_SKIP_CC=1`.
  Native host linking and a physical headset run remain open.

- **No re-send with generation (2026-12-25, owner; built; minilab tested-pass; no GPU, no headset).** A boundary the game was late for sends
  nothing, as with generation off, and the headset repeats its picture through its own reprojection; until now the host re-sent the
  rendered frame rotated to a fresh sample (a second resample, an encode and a decode for the same picture; it was never measured against
  sending nothing). No switch (the owner's choice). The count is kept (`repeats`, `fg_repeats`, `host_repeats_typ`: the boundaries the game
  was late for); the window says "game was late" instead of "host repeats" in seven languages, and the recommendation ranks levels that are not
  clean by the larger of the headset's and the game's count (the headset now counts those periods too). **Numbers that drop without the
  picture changing:** the streamed fps and the headset's displayed fps counted the re-sends (a new stamp, no new content), so in a game under
  its level's cap both now read lower by the share the game was late (Gears 11-21: about 8 %). Minilab (`v211` against `v210`):
  x2 age -0.89 ms (p95 -1.38), hitches 0.86 -> 0.21 per run, first hitch 46 / cleared 864; x3 -0.70 ms, hitches 1.61 -> 0.59; holdout agrees;
  2.1.0 against 2.0.7 is now x2 -1.57 ms with hitches 2.01 -> 0.21, x3 -1.01 ms with 5.49 -> 0.59 ([details](FRAME_GENERATION.md#removed-the-re-send-2026-12-25-210)).
  Checked: host `cargo check` in three flavours with no warning, the host's 100 unit tests (+ 2 server core) run on Windows from WSL, the
  minilab's 65 tests and the lab's 38 Python tests, the GUIs compile (Roslyn through WSL), `i18n.py check` and `widths --strict` (all ui / wrap
  texts fit; the tool tip `Streamer_RecLastRun` wraps in five languages, a free text). Not built on the builder or in CI; not run on a GPU or a
  headset. To watch on the device: head turns while a game runs under its level's cap, the headset's repeated periods, and the stability
  scenarios `tracking_blackout_frame` with generation on (real frames still carry the last pose there, so recovery should not need the re-send).
- **The warp keeps its QP ramp of 1.0** (owner, 2026-12-25; 2.1.1 had moved it to the whole frame's 0.25 on an x265 replay only). Built;
  `tools/wsl/check_msvc.sh`: the 12 HEVC / AV1 QP maps equal the reference with 1.0 on the warp and 0.25 on the whole frame. New bench plan
  `ramp` (not run) compares the two on the warped frame on NVENC.
- **Full-frame QP-map by default with optional aligned warp.** See [geometry and measurements](QP_MAP_TUNING.md). The launcher offers reduced peripheral resolution and retains unmodified full frames in Advanced. The streamer's submission function handles both captured and generated frames. The wire format is unchanged.
- **Built and tested locally through Arch WSL.** MSVC compiled and linked the C++ library, Windows FXC compiled the packing and metric shaders and the launcher compiled with all languages. All 12 HEVC/AV1 block maps agreed with the reference. Windows host and server-core suites passed 100 and 2 tests. The GUI passed 62 save, 47 parity, 7 mask and 158 geometry cases. A simulated host exercised the wizard's fast and slow paths with and without automatic retry.
- **Geometry and D3D11 readback passed.** On 100,000 randomized inputs the Swift and C++ code agreed on the packed dimensions and all four shader vectors. The earlier Swift code differed on 29 sizes. On a Radeon 780M, an offscreen test rendered signed stereo coordinate ramps through the production D3D11 pass and read back 26,105,856 pixels across five cases including Balanced and Sharp. Maximum axis error against the CPU reference was 0.004916 source pixels, with no eye crossings or non-finite coordinates. At 3264 × 1824 a separate pattern gave byte-identical direct and intermediate textures in RGBA8, RGB10A2 and RGBA16F. These tests exclude NVENC and Metal.
- **Pending hardware checks.** Compare both layouts at the same delivered bitrate, refresh rate and frame-generation mode. Check direct NVENC input and copy fallback, encode/decode tail latency, missed frames, eye seams, motion shimmer, passthrough borders and headset sharpening.

## 2.1.0 (branch 2.1.0, pre-release 1)

- **Pre-release v2.1.0-pre.1 (2026-12-24, the owner: "my users can try"; 2.0.7 stays Latest).** Built by GitHub Actions (windows-build,
  packages) from the tag's commit, the zip's layout checked; **never started on a PC** (both builders offline): no GPU, no headset, no game.
  The window says 2.1.0. Notes: docs/releases/v2.1.0-pre.1.md. The Vision Pro app 2.1.0 is with Apple (manual release).

- **Frame pacing with generation: five changes from the audit of the 2.1 study (built; minilab tested-pass; no GPU, no headset).** The shim starts
  its cost envelope at one game period (`OVRSHIM_WARM_START`); the host's arrival wait is 60 % of the display period (6 ms at 100 Hz, was 4 ms),
  it resyncs a queue that has stood a period for 180 frames with headroom (`AIRFRAMEXR_FG_RESYNC_FRAMES`, `frame_gen.resyncs`), and it takes the
  waiting frames in order, a frame that waited behind another shortening its pair (`AIRFRAMEXR_FG_IN_ORDER`, `frame_gen.trims`; margin 0.1
  periods, smoothness first until the headset A/B, test switch `AIRFRAMEXR_FG_TRIM_MARGIN`, 0.3 = balanced).
  Governor minilab, 15,560 paired workload x seed cases on the five policy panels (harness/fixes_lab.py, docs/POLICY_2_1_FIXES.csv): x2 age
  -0.68 ms (p95 -0.98), hitches 2.01 -> 0.86 per run, repeats -12.6, real fps +0.30; x3 age -0.31 ms, hitches 5.49 -> 1.61; first hitch in 74
  of 2,802 smooth x2 runs, cleared in 698 of 2,151 (x3: 49 of 1,049 against 323). Margin 0.3: x2 -1.40 ms, hitches 2.01 -> 1.13. Holdout of 3,024 unseen pairs agrees. The steady games of
  the archived runs no longer stand a period (16 of 16 seeds).
  Checked: host `cargo check` both flavours and the host's 99 unit tests run on Windows from WSL (clang-cl / rust-lld, not the builder's
  MSVC), the shim's clang-cl check, the minilab's 64 tests (the margin's change to 0.3 and the review fixes of 67c091d: host check in three flavours,
  the 100 host tests in both, the minilab's tests and its five panels plus the holdout). Review fix: the resync's window no longer starts
  again at each display clock correction (first resync 11.6 -> 3.6 s at x2 on the archived Resonance session's 88 corrections). Not built on the builder or in CI, not run on a GPU or a headset. Each change has
  an off switch for the device A/B (docs/EXPERIMENTAL_SWITCHES.md). [Why](POLICY_DESIGN.md#what-the-audit-changed-2026-12-24).
- **Picture metadata and client fixes (built; streamer packages built in CI at d839221; visionOS app built with Xcode 27.1 at 406e551).**
  Native peers negotiate v1 picture kinds in the v20 handshake; the default visionOS and Quest builds keep FIFO. visionOS: stale decoder
  callbacks dropped, last image released on stop (Linux protocol harness 37 of 37 scenarios and 64 of 64 picture triples, 2026-12-23).
  Quest: the renderer's borrowed buffer is never recycled. No headset run yet; interop with a real old peer not tested.

## 2.0.7 (released 2026-12-18)

- **Released 2.0.7** (owner: "yes push to main, release the bundle and build the personal zip"): GitHub release v2.0.7, Latest, zip built on the
  RTX 5090 from main, test-zip 12/12 on the published zip; the personal zip is in the 5090's Downloads (not installed). Notes: [v2.0.7](releases/v2.0.7.md).

- **FP8 RIFE (tested-pass on RTX 5090).** The Windows neural build uses layout 208 weights and native sm_89 and sm_120 kernels.
  RTX 30 and earlier cards use edge synthesis. The built DLL matched the checked-in pair bit for bit on the stereo fixtures.
  CUDA graph replay passed at batch sizes 1 through 4. The FP8 candidate also ran six P4 loopbacks with the 2.0.6 host across both builds.
  Native RTX 40 and physical headset tests remain open. See [FP8 findings](RIFE_FP8.md).
- **FP8 against FP16 at the owner's settings (tested-pass on RTX 5090, loopback, 2026-12-18).** Network 960 x 1184 at x3: 1.64 -> 1.21 ms of GPU per run in every
  pair, encode p50 5.52 -> 5.10 ms, 100 fps and latency unchanged; judge 378 paired cases -0.012 dB on the moving boundaries (none below -0.5 dB).
  [Details](RIFE_FP8.md#the-owners-settings-on-the-rtx-5090-2026-12-18). No headset, no real game.
- **Keep alive on the Vision Pro (tested-pass in the field, 2026-12-19).** Headset off: the app stays in the background up to 30 minutes with the game audio going
  (host log: "holding the connection (audio only) for up to 1800 s"); on again, the picture returns. Confirmed by the owner and by users: the implementation is the right one.
- **FP8 RIFE in the field (tested-pass, owner's headset, RTX 5090 + Apple Vision Pro, Gears x3, 2026-12-19).** Owner: clearly smoother; the installed logs agree:
  long runs 33.1-33.2 fps rendered (old network 30.0-32.5), slowest tenth 33.2 (old 27.6-31.1), headset "no new frame" 95th percentile 1.1 % (old 1.9-2.6 %).
  Not a back-to-back A/B and latency not measured. [Table](RIFE_FP8.md#field-result-gears-of-war-e-day-on-the-rtx-5090-and-the-apple-vision-pro-2026-12-19).
- **Edge on GPUs before the RTX 40 series (built; uitest PASS with a stand-in Ampere GPU).** The window reads the GPU architecture from its system check:
  on an older GPU the Advanced synthesis list holds edge only, greyed, with a note; the setup wizard writes edge and its Littlest Tokyo scene test runs
  with `--frame-gen-synthesis edge` (RIFE is never loaded there). Not run on a real RTX 30 yet. The 3080 Ti lab rig checks the edge fallback
  in the neural scenarios (`harness/rigs.json`).

## State at 2.0 (2026-12-09)

- Released: **2.0.7** (2026-12-18, FP8 RIFE on RTX 40/50, edge on older GPUs; section above). Before it, **2.0.6** (2026-12-18, owner: "commit, push and make it main", then "please push the release too": frame generation fills the border a turn
  uncovers before the motion search, the ALVR import and the wizard's existing-configuration choice removed; `docs/releases/v2.0.6.md`; IPC 43).
  Before it: **2.0.5** (2026-12-17, owner: "push both releases, make 2.0.5 main": the fixes from the audit of 2.0.4 and the Settings page's
  unsaved changes, lab-tested on the RTX 3080 Ti only, no headset, `docs/releases/v2.0.5.md`; IPC 43 unchanged); **2.0.4** (2026-12-16, owner: "it's tested enough": the fixes from the audit of 2.0.3, lab-tested on the RTX 3080 Ti only, no
  headset, `docs/releases/v2.0.4.md`; IPC 43); 2.0.3 (2026-12-15: AV1, one NVENC encoder per streamer start, the Encoding and foveation settings,
  the Steam Frame's d-pad, `docs/releases/v2.0.3.md`); 2.0.2 (2026-12-12: the window in seven languages, `docs/releases/v2.0.2.md`);
  2.0.1 pre-release 1 (2026-12-09/10: the calibration with the mouse, the review fixes, `docs/releases/v2.0.1-pre.1.md`); 2.0.0 (2026-12-05,
  `docs/releases/v2.0.0.md`). Earlier releases: `docs/releases/`. IPC version 43 since 2.0.4, 42 in 2.0.3 (`ovrshim/ipc.h`): host,
  shim and package come from the same build.
- Chain: game (OpenXR/UEVR via VDXR + our shim) -> host (frame generation, foveation, NVENC) -> ALVR streaming -> visionOS client (Apple Vision Pro), Quest 3 also works. See `docs/ARCHITECTURE.md`, `docs/FRAME_GENERATION.md`, `docs/PERFORMANCE_FINDINGS.md`.
- Lab: `harness/` (see `harness/README.md`).
- Below: the changes of 2.0 and after, newest first, each with what it was tested with and what is still owed; then what is known open.

## Not yet tested on a headset

- **2.0.6 RIFE update (2026-12-18, e8037eb).** The revised ZIP changes only the neural DLL. CUDA Graph replay and FP16
  feature sums in blocks 2 and 3 reduced median two-eye inference from 3.57 to 3.00 ms at 672 × 576 per eye on the RTX 3080 Ti
  Laptop GPU. **Tested-pass** on that GPU with the native replay check (batches 1–4), 88 neural judge cases at 1/2, 1/3 and
  2/3, all 12 ZIP checks and seven neural outputs with the extracted release host. See `docs/NEURAL_RIFE_CUDA.md`.
  No game, headset, 5090 or PyTorch comparison for this update. The original `v2.0.6` tag is unchanged.

- **2.0.6: the border a turn uncovers, and less ALVR in the window (branch `2.0.6`, main fast-forwarded to it 2026-12-18 on the owner's go;
  released the same day).** Owner, 12-17: "can we implement edge fill before optical flow? ... Engine modification OK targeted to this";
  12-18: remove the ALVR session.json import ("a user tried that and it didn't work"), then the wizard's "I have an existing ALVR configuration".
  - Engine (the granted scope only): the prep pass (`nvenc/hostlib/framegen.cpp` PSPrep) and the network's input (`neural.cpp` CSPrep) take the
    newer frame's pixel where the older frame, turned into the newer view, has nothing (was black). Idea: OFXR-Bridge v1317.
  - Window: *Import ALVR settings...*, *Import my working ALVR session.json...* and the existing-configuration choice are gone; Check my setup
    keeps the settings-as-they-are path (`KeepSettings`). 18 texts out of the 7 languages.
  - Harness (merged from `harness-2.0.5`): the prune, the views-file and legacy-QP-map scenarios, `trace_complete`; the judge finds the
    network in `out\neural` and warns when it did not run; two optional scenarios recalibrated on the 5090.
  - Tested: **headset** (owner, Vision Pro 100 Hz, Gears of War: E-Day, FG x3 neural, 21 min: "seems it worked well"; 98.7 fps streamed,
    0.8 % repeated); **judge A/B on the 5090** (docs/FRAME_GENERATION_JUDGE.md: neural +1.4..1.6 dB on stick turns, +0.3..0.45 on head turns,
    no case worse); **22 scenarios on the 5090** pass (FG, AV1, full size, network benchmark, the 2.0.5 scenarios, baseline); window: compiles,
    settings checks PASS, ui_matrix setup page + Settings 0 findings. Owed: the full suite (3080 Ti, 12-18), the window changes by hand,
    a Quest.
- **2.0.5: the fixes from the audit of 2026-12-17, and the Settings page's unsaved changes (branch `2.0.5`, released 2026-12-17 on the owner's go, main fast-forwarded to it; owner: "let's
  create a 2.0.5 where you are allowed to make the required engine changes", plus a save ribbon for the Settings tab, harness tests for
  setting changes, and the personal bitrate at 240 Mbps):** a second outside review (Codex) of 2.0.4. Each finding was checked against the
  code first; the record is `docs/AUDIT_2026-12-17.md`, the user's view `docs/releases/v2.0.5.md` (draft). IPC stays **43** (no layout
  change). What changed:
  - *Vendor after a restriction* (Q1): the host keeps the headset's own views apart in `airframexr_views.json` (`own_fov_tan`, `sent_box`) and
    the window sizes a start with no box from them (2.0.4: the first Vendor start after the owner's restriction streamed 1920 x 2368 per eye
    instead of 3648 x 3200). A box left by hand-set foveation numbers is removed (Q2b).
  - *Full frame and a leftover `video.qp_map`* (Q2): the settings file's key no longer brings the map back; the lab's flag and env still do.
  - *The ring's hand-over* (T1): the owner puts right a sequence the app before left odd (`SettleFrameSeq`), the handles are written once the
    ring is taken, a held frame keeps the handle it was read with, the reader tells frames apart by counter and writer (a writer of 0 never
    makes a frame new: the first build sent an app's last frame twice at its exit, the lab's `e2e_baseline` caught it).
  - *The encoder callbacks' context* (T2): one raw pointer, no reference across an encode (`encoder::LiveBox`).
  - *Trace files* (L2): rows that do not reach their file are counted and said; *the quality bench* (H2); *the evaluator* (H1): an empty
    check block and a misspelled key inside one fail.
  - *The window*: the Settings page's unsaved values put the notice bar up on every page, with Save and Discard; after Save it offers the
    restart as before. Two new texts in the seven languages.
  - Left: T3 and L1 (no consequence, see the record).
  **tested-pass** (2026-12-17; RTX 3080 Ti, lab root `VisionALVR_205`, debug flavour, rustc 1.100.1):
  - host unit tests 97/97 (two new: the own views through a restriction, a trace file that cannot be created), `check_cpp`, `check_host` in
    the three flavours, `check_gui`, `harness_selftest` (the audit's cases inside a block; every scenario file's nested keys known), Codex's
    `nested.py` (its two false passes now fail);
  - `harness/ipc_reader_check.py` 29/29 on the builder (four new: a timed takeover then the old writer killed in mid-publication, 6 of 6
    frames read; a new app's frame 1 after the old app's frame 1; an app leaving the ring after its last frame does not make it new again,
    which fails on the first build's reader; a frame keeps its handle);
  - `harness/settings_change_check.py` (new, this PC): 12 steps and 9 ribbon checks pass; **with the 2.0.4 sizing code put back, five steps
    fail** (Vendor after a restriction at 1920 x 2368, the stale box kept); also `density_check`, `settings_parity_check`,
    `mask_compile_check`, `host_errors_check`, `settings_save_check`;
  - scenarios, first build: `e2e_slots_returned_at_stop`, `e2e_input_released_on_disconnect`, `e2e_game_killed`, `e2e_mirror_handover`,
    `e2e_mirror_handover_chain`, `e2e_fg_edge`, `e2e_fg_neural_small`, `e2e_qpmap_on`, `e2e_qpmap_off`, `e2e_full_frame`,
    `e2e_fov_client_box`, `e2e_fov_client_box_early`, `e2e_avp_late_views`, `e2e_session_compiled`, `e2e_daemon_reconnect`,
    `e2e_m1_fg_neural_small_verbose` pass; `e2e_baseline` failed (the app's last frame twice, fixed; and its flaky cadence check);
    after the fix (`4a0df51`): `e2e_baseline` 3 of 3 (cadence 11.09 / 11.38 / 11.10 ms, the counter strictly increasing), `e2e_app_lifecycle`,
    `e2e_openxr_probe`, `e2e_mirror_handover`, `e2e_heavy_app_async` (83.9 fps), `e2e_openxr_input` pass;
  - the evaluator: the 980 saved results that still evaluate give the same failing checks with the 2.0.4 and the 2.0.5 evaluator.
  - the release zip: `test-zip` 12/12 (the tested zip has the same 48 files as the published one); the libOVR bridge synced (89db806) and
    rebuilt for 2.0.5 with Visual Studio 2026, released as bridge 1.1.0 (built, not run with a game).
  Not tested: **a real headset, a real game, the RTX 5090**, the Settings ribbon by hand (the self-test drives the real window without a
  screen), a 1.x settings file with `video.qp_map` in the field, the libOVR bridge (IPC 43 still: it works, without the hand-over repair
  until its next sync).

- **2.0.4: the fixes from the audit of 2026-12-16 (branch `2.0.4`, released 2026-12-16 on the owner's go; owner: "we'll implement the findings in 2.0.4,
  engine modification allowed there", then "let's make it clean" and a proper refactor of the ring and the log path):** an outside review
  of 2.0.3 (Codex) with 13 streamer findings, a candidate patch and a visionOS client review. Each finding was checked against the code
  first; the record, finding by finding, with the design that came out of the owner's review, is `docs/AUDIT_2026-12-16.md`; the user's
  view is `docs/releases/v2.0.4.md`. **IPC 43** (the log ring's layout, `ShimToHost::ringWriter`): host, shim and package from
  the same build; the libOVR bridge has to be synced. What changed:
  - *The frame ring* (R1, R2). One writer: a starting app takes the ring (`TakeFrameRing`), and with the app before it gone it puts the
    sequence right; an app that lost the ring stops publishing (2.0.3: a game killed in the middle of a publication left the next game
    without a picture until the streamer restarted, and the mirror and a starting game both wrote the frame fields). One owner of a slot's
    lifetime: `tools/host/src/slots.rs` holds every slot through a lease, claimed inside the read, given back on every path, and with
    frame generation only when the GPU has reached a marker queued behind the history copy. A host that starts clears what a killed host
    left; a host that stops gives its slots back.
  - *Reconnection* (R3): the controllers are published at rest on disconnect, the recent pose samples cleared.
  - *Transport* (R6): a send that fails part-way consumes its packet index (ALVR v20's code), so the headset sees the gap and asks for a keyframe.
  - *Logging* (R10): the shim's log ring has no lock (reserve, write, commit); the host's measurement rows (debug CSVs, events, the telemetry
    build's frame traces) are queued and written by one thread (`trace.rs`).
  - *Build and lab* (R4, R5): an edit to `ovrshim/ipc.h` rebuilds the host; the bench does not "fit" without a measured frame; the evaluator
    fails a missing measurement and an unknown check name.
  - *Small ones* (R11, R12, R13): the mask fill's views, the windows' child-process time limits, a failed session compile keeps the previous pair.
  - *Camera turn*: the audit's candidate (one `atan2`, two `nth_element`). *The encoder loop*: split into named steps, no logic changed.
  **tested-pass** (RTX 3080 Ti, lab root `VisionALVR_204`, debug flavour, rustc 1.100.1, 2026-12-16; the tree at `139907c` unless said):
  - host unit tests 95/95 (six new: the first stamp after a reconnect, four on the slot lease, the trace writer), `alvr_sockets` 1/1 (new:
    the failed send), `harness_selftest` 22/22 (14 before), `check_cpp`, `check_host` in the three flavours, `check_gui`; `run.py build
    host shim package` on the builder (`build gui` and the window's `session_compile_check`, `firewall_check`, `host_errors_check`,
    `settings_save_check` on the build of the morning: the window has not changed since);
  - `harness/ipc_reader_check.py` (new): 25/25. Frame ring, with a second process for another app: a starting app waits for a previous
    one that still runs, **a previous app killed in the middle of a publication is seen gone and 6 of 6 frames of the next app are read
    (2.0.3's reader: 0 of 6)**. Log ring: order, a full ring, a producer that dies in the middle of a line (given up after 0.5 s, the
    next lines go on), four producers against one consumer (240,000 lines, every message's lines together, taken + lost = sent);
  - `e2e_input_released_on_disconnect` (new): the mock headset leaves holding a trigger, a grip, a button and a stick while the OpenXR app
    goes on. **2.0.4: the app's last 90 frames read all six inputs at rest. 2.0.3 (lab root `VisionALVR_203`): trigger 0.48, grip 0.38, X
    and the stick held to the end**;
  - `e2e_slots_returned_at_stop` (new): the host stops, the app goes on. **2.0.4: the shim's lines written with the host gone say busy
    mask 0x0. 2.0.3: 0x10** (the slot the host had in hand stayed marked);
  - the IPC header alone: two builds with nothing changed finish in 0.2 s, `ovrshim\ipc.h` touched alone recompiles `alvr_host` (49 s);
  - scenarios: `e2e_fg_neural_small`, `e2e_fg_neural_13`, `e2e_fg_edge`, `e2e_openxr_input`, `e2e_openxr_foveated`, `e2e_mirror_handover`,
    `e2e_mirror_handover_chain`, `e2e_mirror_handover_scan`, `e2e_daemon_reconnect`, `e2e_app_lifecycle`, `e2e_game_killed`,
    `e2e_log_level_verbose`, `e2e_m1_baseline_verbose`, `e2e_refuse_refresh` pass; `slot_busy_waits` 0 in every run;
  - the evaluator: the audit's five incomplete reports all fail now (all five passed), and the old and the new evaluator give the same
    verdict on the 1,006 saved results that still have a scenario.
  **Measured** (same laptop):
  - the camera-turn CPU time per rendered pair **0.48 -> 0.29 ms** (run medians, twelve alternating judge runs of two hosts that differ
    only by it; angles within 0.0013 deg, corrections identical; `docs/PERFORMANCE_FINDINGS.md`);
  - 2.0.3 against 2.0.4, alternating runs the same hour (the two lab roots): `e2e_baseline` encode p50 11.45 / 11.16 / 11.22 ms (2.0.3)
    and 11.15 / 11.41 / 11.15 (2.0.4); `e2e_heavy_app_async` app fps 76.4 / 83.1 / 83.5 (2.0.3) and 82.9 / 84.5 / 82.8 (2.0.4): no
    difference between the builds.
  **Flaky on this laptop, both builds** (about one run in four): `e2e_baseline`'s and `e2e_m1_baseline_verbose`'s cadence check, when the
  encode median passes 11.44 ms (the laptop's encoder sits at the 11.11 ms period: 2.0.3 failed it once in the A/B, 2.0.4 once in a
  batch), and `e2e_heavy_app_async`'s 80 fps floor (once on each build, the same figure: 76.4 and 76.7). `e2e_baseline` also missed the
  host clock's tick p99 once (12.73 ms against 12.5, straight after a compile; three repeats 11.3).
  **Not tested:** a headset, a game, the RTX 5090, the release flavour and its zip (`test-zip`), the full suite (about 20 scenarios of
  200), a desktop mirror that does not leave when a game starts. The R1 and R2 windows cannot be hit on purpose in a real game: R1 is
  shown with a model publisher and a killed process, R2 by reading and by the claim's check. The windows' hang cases (R12) and the failed
  second save (R13) are built, not reproduced. The failed send (R6) is a unit test with a fake socket. A host that is killed now loses up
  to 200 ms of the end of a debug file. **Left open** (the audit page says why): R7 (pictures before the first keyframe at the start: a
  client-side question), R8, R9, the shim's own debug-level file, and the audit's experiments and protocol proposals. The visionOS
  client's side of the audit is on that repository's local branches (`resume-after-sleep`, and its port to the shipped line).
  **The sim rig** (`harness/simrig`, last used in October; a fresh install from the 2.0.4 package, `simrig_install_204` on the laptop): the
  flavour builds on the builder (host with the viewer, shim, probe) and its null case runs, verdict **CLEAN** (`ideal`, 20 s, the
  Vision Pro's size). **tested-fail, on 2.0.3 as well**: its frame-generation scenario (`stutter_fg`) ends after 2 to 6 s of the game with
  `nvEncLockBitstream returned error 4` and the host aborts at its exit ("Rust cannot catch foreign exceptions": a C++ exception out of
  the encoder's shutdown), at 3552 x 3200 and at 1248 x 1120 per eye, the same on a 2.0.3 sim rig built from `ffe1e2c` in a copy of its lab
  root (`VisionALVR_203sim`). So the rig's generation path was already broken with 2.0.3's encoder on this laptop; not looked into
  further (the rig's viewer draws on the encoder's device from its own thread). The rig's `--eye` option edits fields 2.0.3 no longer
  reads: the size was set through the session's `transcoding_view_resolution` by hand.

- **2.0.3: the frame generation early hand-over removed (2026-12-15, owner: "the code must remain elegant and maintainable"):** the lab
  switch `AIRFRAMEXR_FG_EARLY_INGEST` (off by default, carried from `perf-lab-201`) and its cross-thread prepared frame are gone from
  `pipeline.rs`; the split of the generator's intake into `fg_ingest` / `fg_plan_ingested` stays. Its data (streamer-side margin only on the
  5090 + Vision Pro, nothing alone at x3) is in `docs/PERFORMANCE_FINDINGS.md`; the x3 early run went the same day.

- **2.0.3: HEVC unidirectional B-frames as a setting (2026-12-15, owner: "propose it as an option in the UI"):** `video.hevc_unidir_b`
  (flag `--hevc-unidir-b on|off`, the lab's env `AIRFRAMEXR_NVENC_UNIDIR_B` still read), **off** by default; a box under the codec in Settings,
  Encoding and foveation, greyed with AV1 or when NVENC reports no support (`caps.hevc_unidir_b` in `airframexr_gpu.json`, HEVC's capability
  whatever the session's codec). **tested-pass** (3080 Ti): `e2e_hevc_unidir_b` (the encoder's report says it is on, the stream decodes in order
  through the whole chain), `e2e_full_frame`, the settings parity, save and radio checks; laptop: `test_host`, `check_host` x3, `check_msvc`,
  `check_gui`, i18n check and widths, `harness_selftest`. **Measured** (3080 Ti, live chain, full frame 3520x1600, P4, one NVENC engine, 3
  alternating pairs): encode p50 **8.9 / 9.3 / 9.2 ms off, 12.4 / 12.9 / 12.7 ms on, +3.5 ms (+38 %)**, every pair the same way. The offline bench
  of 2026-12-14 had measured +0.15 to 0.3 ms on this GPU and +0.3 to 0.6 ms on the 5090 (quality +0.24 to +0.5 dB): the gap between bench and
  live is not explained; the 5090 live chain of 2026-12-14 (overlooked until the evening): **+0.4 to 0.5 ms (+10 to 16 %)**. **Not tested:**
  a headset with this build (both decoded the experimental build of 2026-12-14).

- **2.0.3: the Steam Frame d-pad, View and bumpers; the game's GPU time; IPC 42 (2026-12-15, branch `2.0.3`):** the seven inputs pass through
  ALVR for any client (`passthrough_extra_inputs`), the host turns them into click bits and gives the games VDXR's Steam Frame controller
  (`HmdModel` 12) when the connected client is a Steam Frame (`controllers.rs`, one row per controller); the shim sets LibOVR's d-pad, Back and
  shoulder bits and answers `HmdModel`; Touch-only games keep Touch (docs/PLAN_CONTROLLER_DPAD.md). The VDXR fork's `6364782` (owner's go) hands the
  game's GPU time to the shim; the host's statistics windows and the run record carry it (`game_gpu_ms`, for the VR guard's GPU-bound selector,
  which is not built). The wizard proposes Full frame with QP map on a GPU with 2 or more NVENC engines and falls back to Foveated when the whole
  frame does not encode in time. **tested-pass** (3080 Ti): `e2e_dpad_frame` (a mock "Steam Frame": model 12, the shim answered 12, the probe got
  `frame_controller_valve` and read each of the seven inputs; the game's GPU time in the host's windows, 0.25 ms for the probe), `e2e_dpad_other_client`
  (model 0, Touch kept, the bits in the shim, no Frame input read), `e2e_openxr_input`, `e2e_baseline`; laptop: `test_host` 89 + 2, `check_msvc`,
  `check_gui`, the i18n check and widths. **Not tested:** a real Steam Frame (a game with the Frame profile, a Touch-only game), the wizard on a
  2-engine GPU, a game's real GPU time against another measure. **The libOVR bridge** (the separate Lone Echo experiment, synced to IPC 41) needs
  its sync to 42 before it runs with this streamer.

- **2.0.3: one NVENC encoder per streamer start, HEVC and AV1 (2026-12-15, owner's plan `docs/PLAN_CODEC_GENERIC_ENCODER.md`; branch
  `2.0.3`):** the encoder is built once, at the start, from the session's settings (eye size floored to 32, refresh
  rate, foveation, codec), never rebuilt; a headset whose negotiation differs gets no stream and the reason, in the log and the streamer
  window (`stream_refused`); ALVR's `openvr_config` is no longer read or written by the host, the windows or the harness (the host reports
  `stream_built`). The codec is a setting (`video.codec`, `--codec`): AV1 only when this GPU's NVENC encodes it, else HEVC with a WARN and a
  `codec_fallback` event; AV1 leaves NVENC as low-overhead OBUs (no IVF), the QP map on AV1's 64 px superblocks at four times HEVC's
  constants (5090 calibration); AV1's split count reads the tile rows. A third foveation choice, `full-frame` (no warp, no QP map, no mask).
  Settings, **Encoding and foveation** (both forms): Codec (HEVC / AV1, with a line on the GPU and the last headset) and Foveation, "Foveated:
  fewer pixels at the edges (default)", "Full frame with QP map (more bits for the centre)", "Full frame (high bitrate recommended)", with the
  line that says the first two are computed from the mask profile in use (owner's labels); the wizard proposes AV1 when the GPU and the
  headset can. Codec traits in one table per language (`CodecTraits.h`, `codec.rs`); the wrapper no longer waits for a frame NVENC holds
  back (the 2026-12-14 stall's path), and a lost frame's teardown is bounded (5 s); a test compares the bench's Rust and C++ structs.
  **tested-pass** (3080 Ti, lab root `VisionALVR_203`): HEVC byte-identical to 2.0.3 (the standalone encoder test, 3 settings, before and
  after; the quality bench cannot judge it: its scene renders 500 to 750 pixels differently each run); 32 of 35 scenarios around the
  encoder, the QP map and mask, the FoV and the session compile on the first run (`e2e_qpmap_foveated_mild` 16.16 ms against 16, then pass;
  the two `avp_tradeoff_qpmap_fg` lacked the neural DLL in the fresh root and are 5090 scenarios); then on the full branch `e2e_full_frame`,
  `e2e_stale_cache`, `e2e_refuse_refresh`, `e2e_refuse_foveation`, `e2e_live_nvenc`, `e2e_qpmap_only`, `e2e_qpmap_mask_fill`,
  `e2e_session_compiled`, `e2e_vrg_encoder_fullsplit`, `e2e_loopback_hevc10`; `e2e_live_nvenc_av1` and `e2e_refuse_codec` BLOCKED (no AV1
  encoder; the host fell back and said so); `settings_save_check`, `encoding_radios_check`, `settings_parity_check`, `mask_compile_check`,
  `vr_guard_check` (62), `pipeline_model_check` (148); `ui_matrix.py` (513 renders + one case per language): the same 78 FAIL and 37 warnings
  as 2.0.3's own GUI on this laptop (the key-colour button 7 px short at 100 %, the streamer tile's latency line, sideways scroll bars: all
  predate this work; the Settings panels got narrower, 839 / 814 px against 885 / 863), no language adds a finding. Laptop: `check_cpp`, `check_msvc` (9 QP maps equal the port, 3 of them AV1),
  `test_host` 87 + 2, `check_gui`, `harness_selftest`, `i18n.py check` and `widths` (every changed text within its English in six languages).
  **Not tested:** AV1 through the streamer on an AV1 GPU (the 5090: the chain, the refusal, `--file` AV1 replay, the AV1 map encoded), any
  headset with this build, the full suite on either rig, the bounded teardown with a lost frame injected, the wizard's foveation rule (not
  built then, see the entry above).

- **2.0.2: the window in seven languages (2026-12-12, owner's request; branch `2.0.2` on `2.0.1`):** English (default), Simplified Chinese,
  French, Spanish, Italian, Russian, Portuguese (Brazilian wording), with .NET Framework's own localization: `tools/gui/i18n/Strings*.resx`,
  `L.Key`/`LE.Key` (generated `L.cs`), satellite assemblies `bin\<culture>\AirFrameXR.resources.dll` (`AirFrameXR.exe.config` probing path
  `bin`), the choice `system.ui_language` (windows-only section: no engine change), the first start's question, Settings, System, Language
  (next start), `--lang` for screenshots; the thread culture untouched (numbers, logs, `.json` unchanged); what is shown and logged keeps an
  English copy (VR guard findings, restart notice, wizard test notes, host start errors). 1,412 texts; the Chinese started from Hally Chou's
  1.5 table (504 texts). Docs: `docs/TRANSLATING.md`, `tools/gui/i18n/GLOSSARY.md`, README "Languages". Lab: `harness/i18n_audit.py`,
  `tools/wsl/i18n_lab.sh`, uitest `--lang/--dump/--measure/--compare/--lang-selftest`, `ui_matrix.py --langs` (English full + one case per
  language). **tested-pass** (laptop, no NVIDIA GPU): English unchanged (`i18n.py verify` token by token against 2.0.1 + plumbing; 56/57 English
  renders pixel-identical, the 57th = the noise region of two identical builds); all six languages: 0 new layout findings over 57 pages each
  (cut off, clipped, overlapping, incl. a cross-cell overlap check that caught the Russian tabs over the logo); satellites from `bin\` 30/30;
  the release zip (app half on the 2.0.1 pre-release engine, engine files byte-identical, layout 6/6). **Not tested:** the window really
  started (laptop: no NVIDIA, `alvr_host.exe` refused), `ui_matrix.py` itself (builders offline), other scales per language, a Chinese or
  Russian Windows, native review. To review: 32 (zh) to 114 (ru) short labels a few px wider than their English where they have room.
  English texts corrected after the pixel check (owner's go): FovPanel_BelowBpp (Performance, not Faster), FovCard_CalibrateTip (eight lines),
  Wizard_FovIntro / Wizard_AddToFovProfiles / Streamer_FovNotTaken (Advanced, Field of view; not the launcher / FOV card),
  Wizard_YourCurrentSettings (session.base.json), Wizard_ChromaExplain2, Profiles_NotAProfile; the six translations of each updated.

- **VDXR fork on OpenXR SDK 1.1.65 (2026-12-24, 2.1.0, commit `51fbdbf`; Codex's update):** fork merge `449a118` = our `6364782` + upstream `3678df0`
  (the OpenXR SDK headers 1.1.62 -> 1.1.65, upstream's hand-tracking fixes: Steam Frame finger sensing, hand data source). Pinned in `deps.lock.json`
  with the four updated submodules (OpenXR-SDK, OpenXR-SDK-Source, OpenXR-CTS, OpenXR-MixedReality). The loader built for our probe and desktop
  mirror also continues past an invalid API-layer registry entry; the builder scripts key its cache to the SDK-Source commit
  (`build/oxr-sdk/loader-source.txt`), so on an existing builder build `vdxr` before `probe` and `mirrordesktop`. Frame submission, swapchains, the
  ZenOverlay exclusions and the GPU-time hook (kind 10) are unchanged. Finger sensing also needs `VirtualDesktop.BodyState`, which we do not produce.
  **tested-pass** (Windows x64, MSVC): runtime, release shim, loader, probe, mod simulator and mirror build; probe headers and loader report 1.1.65;
  a test app with `XR_RUNTIME_JSON` scoped to it loaded the pinned DLL for OpenXR 1.0 and 1.1.65 requests, enumerated 36 extensions, created and
  destroyed a D3D11 instance. **Not run:** any graphics session, the NVIDIA A/B of step 3 in docs/UPSTREAM.md (the owner waived it for this update
  only), headset, frame pacing. Details: docs/UPSTREAM.md. Included in v2.1.0-pre.1 (the tag contains `51fbdbf`).
- **VDXR fork updated to upstream (2026-12-10, owner's go):** upstream `5305c43` merged into the fork (`69e7f8e`) and ZenOverlay's hooks
  taken out (`da4a414`, the owner's new rule in docs/UPSTREAM.md); pinned with LibOVR `306729e` and OpenXR-MixedReality `4c67fe0`. Came in:
  the LibOVR header with Virtual Desktop's definitions (same values), Steam Frame controllers (chosen from `HmdModel`, which the shim answers
  with 0: our headsets keep the Touch profile), the Index controller profile removed. **tested-pass** (laptop): clang-cl on the changed files
  (two files fail the same way on the old pin: the check's stubs). **tested-pass** (3080 Ti, 2026-12-14): the lab A/B against
  `46deebb` (the old pin's DLL against the new, the probe and `pace_fg_on`, 3 pairs): no difference. Not run: the other scenarios of step 3 of
  docs/UPSTREAM.md one by one (`e2e_probe_array`, `e2e_probe_msaa`, `e2e_probe_array_resubmit`); 2.0.3 runs `e2e_baseline` and `e2e_layers` on the
  next pin (`6364782`).
- **Logging review fixes (2026-12-10, on `2.0.1`; an outside review of the logging at 0bf75a2):** **the windows could overwrite a host line
  in `AirFrameXR.log`**: their writer opened it with `FileMode.Append` and write access, which writes where the file ended at the open; an
  append-only handle (`FILE_APPEND_DATA`, as the shim's fallback) now. **A run's start or end could be dropped** with a full log queue, and the
  next game's lines went to the previous game's file: `game_start` / `game_end` wait for room, 2 s at most. **The debug CSVs lost up to 89
  rows** at exit and on debug off: flushed there now. **The per-game export took another game's logs** when its name began the same way
  (Foo, FooBar): the run folder is matched exactly, and the newest UI logs are in the zip. **The routing judge** (`log_hygiene_check.py`)
  counts every occurrence. ARCHITECTURE.md's logging section: a table of what each file keeps, two stale "not built" labels removed. Open,
  in PERFORMANCE_FINDINGS.md's lab plan: the cost of debug capture on the timed threads, the telemetry mirrors still written after debug off,
  the shim's debug-folder poll. **tested-pass** (laptop): the append race with the windows' exact open-and-write sequence (old: the host
  line lost; new: both kept), `export_select_check.py` 4/4 (2.0.1's GUI fails 2), `log_hygiene_check.py` self-test (the old judge passes the
  new case), `test_host.sh` 74 + 2 with the new `a_full_queue_does_not_drop_a_run_start_or_end` (it fails with the old send), `check_gui.sh`.
  **Not tested:** the windows and the host on one log in a real session, a real overflow.
- **Threading review fixes (2026-12-10, on `2.0.1`; an outside review of the threads at 0bf75a2, the owner chose the two fixes):** **the host's
  exit could hang**: `Pipeline::stop` set the stop flag and woke the encoder without the mailbox lock the encoder tests it under, so a wake
  falling between that test and its wait was lost, the encoder slept for good and the join hung; the window kills the host after 6 s, before
  ALVR's shutdown (the PC speakers un-muted, the session saved) and the shim's "connected" flag cleared. The flag is now set under the lock.
  **A tracking sample lost its pose**: when the measured tracking cadence is none of the headset's refresh rates (a Quest 3 tracks at 270 Hz),
  the rate check's `continue` skipped the rest of the sample, its head pose to the shim included (one sample in 90); only the rate update is
  skipped now. **A lost encoder:** NVENC's completion wait (20 s, NVIDIA's sample code) went on into a lock that waits without a limit
  when it timed out; a timeout now marks the encoder lost (`NvEncoder::m_lost`): later encodes fail at once and the shutdown skips the flush,
  so the host's 30-error limit ends the session and the window restarts the streamer. Windows can reset one hung GPU engine without the
  rest (TDR per engine since Windows 8), so the encoder can die while the game lives; not seen in the field (the Enshrouded tester's NVENC
  was saturated, 11 ms encodes, not hung). **The statistics:** `frames_sent` and `bytes_sent` counted every frame handed to ALVR, the ones
  its queue refused included; ALVR's `send_video_nal` now says whether it queued the packet, a frame counts as sent only when all its packets
  were, and the others are `frames_not_queued` (host report, the run record's ledger; with a full queue or after it, until the key frame;
  `video_queue_drops` still counts the full-queue events); the send time is taken after the hand-over. The review's lab ideas are a plan in
  docs/PERFORMANCE_FINDINGS.md, "Still open". **tested-pass** (laptop): `test_host.sh` 73 + 2, no warning; `check_cpp.sh`; `check_msvc.sh`
  (17 objects, both links, QP maps 6 of 6). **Not tested:** any of it on a GPU or a headset; the quit race was not reproduced here (the review
  reports forcing it in a separate probe of the same lock protocol, 10 of 10 hangs before, 0 of 10 after; not re-run); the lost encoder
  needs a fault (a completion that never comes) that nothing can inject today.
- **Code review fixes (2026-12-09, branch `code-review` from `2.0.1`; an outside review of 2.0 at 0bf75a2, engine changes allowed for its
  findings by the owner):** **the shim** hands a frame to the host only once the GPU has finished it (`ovrshim/driver.cpp`): until now the
  publisher published after 50 ms whether or not DXGI's event had come (no keyed mutex: the event is the only fence), so a game slower than
  20 fps on the GPU could have every frame encoded while still being drawn; the publisher now waits in 50 ms steps until the event or the
  session's end, the sync wait (`OVRSHIM_SYNC_SUBMIT=1`, or a failed `EnqueueSetEvent`) spins 50 ms then sleeps up to 1 s, and with every ring
  slot held or in flight a frame is not sent (`PickSlot` returned the next slot anyway, one the host could be encoding). Three counters end the
  shim's pacing line: GPU completions over 50 ms, frames not sent (GPU unfinished, no free slot). **The host:** a green frame no longer moves the
  "last frame sent" that frame generation's sample pick compares with (`pipeline.rs` `after_send`; a green frame sent after a reconnect, before
  the first sample, carried the host's clock and hid a restarted headset's samples); green frames are stamped as before. **The neural fields:**
  CUDA's mapped pointers and the unmap are checked, a failed hand-back is a failed run (the edge synthesis draws the output). **The encoder:** the
  synthetic test pattern (74 MiB of VRAM at 3840 x 2368) is made at the first synthetic encode, not by every encoder, game sessions included.
  **The launcher:** with the whole frame (qp-map) the log line and the FOV card give the encoded size without the warp and the bits per pixel
  over it (the trade-off session: 1920 x 2368 and 0.30 at 275 Mbps / 100 Hz, was 1632 x 1824 and 0.46), so the "below 0.15 bits" and the
  encoder-size warnings read the real frame. **The harness:** the network's GPU ms per second from its runs (x3 counted half: one run per pair),
  `fg.neural.runs_per_pair`; `client_no_host` needs the client's report saying never connected (it passed on an empty folder); `build.ps1`
  no longer lists the removed `app.stub.manifest`; `shim_gpu` (the three counters) and `host_memory` (the host's own VRAM, the `memory`
  event) in the analysis, `host_vram_mb` / `fg_neural_ms_s` / `neural_runs_pair` in `ab_report.py`; checks `shim_gpu`, `fg.mask_pts`,
  `fg.neural_runs_per_pair`; scenarios `identity/id_gpu_over_50ms` and `_sync` (xr_modsim, a GPU frame over 50 ms, each picture under its own
  pose) and `e2e_avp_tradeoff_qpmap_fg_x2` / `_x3` (the shipped combination: trade-off mask, qp-map, neural, owner's 1920 x 2368, 275 Mbps,
  100 Hz); `mask_compile_check` checks the log's encoded size. Declined: skipping `harvestTurn`'s sort (a few thousand floats per pair,
  microseconds), one function for the QP builder's and `FFR.cpp`'s geometry (no runtime effect; the oracle fixtures catch a drift).
  **tested-pass** (the laptop, no NVIDIA GPU): `check_cpp.sh`; `check_msvc.sh` (17 objects, both links, the six QP maps equal the port); the
  shim alone with MSVC 14.52 at `/W4` (no warning in the changed code); `test_host.sh` 73 + 2 (the new `after_send` test included);
  `check_gui.sh`; `mask_compile_check` 6 of 6 (2.0.1's GUI fails its two full-frame cases on the new check); `build_manifest_check`; the
  analyser and evaluator fixes on synthetic inputs, kept as `harness/harness_selftest.py` (12 cases with the shim's counters; the
  2.0.1 pre-release's harness fails 9). **Not run:** anything on a GPU. **Owed on
  the builder:** the build and `host_tests.py`; `run.py run id_gpu_over_50ms` and `id_gpu_over_50ms_sync` here and on 2.0.0 (raise
  `MODSIM_GPU_COPIES` if `shim_gpu_min_over_50ms` fails; on 2.0.0 read `identity_stamp_clean_before_change`); `run.py run
  e2e_avp_tradeoff_qpmap_fg_x2 e2e_avp_tradeoff_qpmap_fg_x3`; the VRAM A/B (2.0.0 and this branch interleaved on `_x2`, three runs each,
  `ab_report.py`: `host_vram_mb` about 74 MB lower); the pacing and identity suites (`run.py pacing`, `run.py identity`) for the shim's
  changed waits; a headset session with a heavy game, its shim log's pacing line read. **Run since** (3080 Ti, 2026-12-14): the VRAM A/B (encode,
  latency and fps identical; 2.0.0 does not record the host's VRAM, so the 74 MB is not compared), the identity suite (16 of 18; the two
  `id_gpu_over_50ms` fail with `MODSIM_GPU_COPIES` 400, too heavy for this GPU: 60 is its value), the pacing suite (12 of 12 fail: its thresholds
  are the 5090's, no baseline compared on the 3080 Ti); `e2e_avp_tradeoff_qpmap_fg_x2` / `_x3` belong to the 5090 (neural frame generation).
- **The calibration with the mouse (2026-12-09, branch `2.0.1`; plan and decisions `docs/PLAN_CALIBRATION_UI.md`; GUI, the probe's scene and the
  harness, no engine change):** after a tester's "it just sits there": the scene opens on the left eye with no text, a Vision Pro's lines start at
  75 % of the trade-off profile, the window says which of its three waits it is in (streamer, headset, scene) and, inside `AirFrameXR.exe`, takes
  the headset's connection and views from the streamer page's events (not the log), and says so when the headset drops out during the test.
  The numpad, Tab and the Xbox controller are replaced by the mouse: the line in the ring's direction turns white, a press or a click grabs it
  (green, it follows the ring), a right click puts a lost line back where it is seen, Space or Enter ends an eye; the second eye starts at the
  first one's result (85 %); a corner line keeps its place when an edge moves (until now it moved with it, and a corner set first could end
  behind the lens: the saved mask then hid pixels the wearer sees). While the scene runs a black screen holds the Windows cursor, so nothing on
  the PC is clicked. The light seal is asked on the first page. The restriction tool and the box style (lab only since 2.0) are removed with four
  scenarios. **tested-pass** (the laptop): the interaction model's unit tests (`tools/probe/fit_model_test.cpp`, g++), the scene's drawing rendered
  with D3D11 WARP from a mingw-w64 build and looked at, `check_gui.sh` (now also with a .NET SDK's compiler), `uitest` on the five calibration
  pages at 100-200 % (0 failures), the harness's new tool checks on the model's event lines, `xr_probe.exe` compiled (MSVC 14.52, `/W4`) and
  linked on the laptop. **Not run:** `xr_probe.exe` itself, the
  lab scenarios `e2e_fov_tool_mask` / `e2e_fov_tool_fit`, the capture screen with a real mouse or touchpad, a headset.
- **The Streamer page redesigned (2026-12-05, branch `streamer-polish`, GUI only; the owner's request after 2.0.0: a quarter of the page
  blank on a 1440p screen, his earlier prototype; validated by the owner on the RTX 5090 with `uitest --show streamer-guard`, shipped in the
  2.0.0 release by clobbering its zip):** the headset line "Headset: **name** ● state" (a light: green connected, amber detected, red
  otherwise; `SetLink` takes the state and the name), "Game: **exe**"; the three numbers 26 pt (`Tile.Large`) with "Slowest tenth",
  "Repeated periods", "Encode / Network / Decode ms"; the streamed line with "Live, updated every 10 s" or "Last session: ..." on its right;
  ON / OFF beside the two switches (`ToggleSwitch.StateLabel`; a switch not on screen takes its state at once, so a render shows it right);
  a number box beside Gamma and Sharpening, either moving the other; Recenter outlined in the accent colour; the header's page names 12 pt,
  the logo larger. The VR guard leaves the status line for its own panel at the bottom of the page (the last game's verdict with a light,
  its summary without the "VR guard warning:" prefix, "Open the report..." with the Apply buttons); the status line keeps the streamer's
  messages. The other pages unchanged (owner: they hold more and fit lower resolutions); the Advanced page's brightness / contrast /
  saturation rows keep 2.0.0's look (`AddKnob(..., large: false)`). `uitest --show` starts no streamer (`StreamerPage.NoHost`), case
  `streamer-guard` shows a verdict with findings. **tested-pass:** `check_gui.sh`; `streamer_events.py` (its expectations follow the new
  texts; the VR guard fixture now checks the panel); `performance_check.py`; `ui_matrix.py` after the latency note was shortened (the
  first run: 30 clipped "Encode 6 ms / Network 9 ms / Decode 14 ms" at 125 % and the long-name case everywhere, now "Encode 6 / Network 9 /
  Decode 14 ms"); the README pictures. **Not run:** a session with the headset in this window; a 4K screen in person.

- **2.0 one window (2026-12-05, branch `ui-2.0` from `2.0`, GUI, harness and docs only, no engine change; the owner's design):**
  `AirFrameXR.exe` is the whole GUI: pages Streamer, Statistics (1.x *Game statistics*, renamed by the owner: the streamer plays more than
  games), Settings, Advanced across the top; a notice bar when a saved change needs a streamer restart; the footer with the GPU, the OpenXR
  runtime and the logs; the streamer runs inside the window (`StreamerProc.InProcess`), the wizard and the single tests pause it. The launcher,
  the tray (its sign-in entry removed at the first start) and `streamer.exe` / `configure.exe` / `performance.exe` / `calibrate.exe` are
  gone; OpenComposite and the OpenXR runtime switch are on Advanced. *Statistics* gains two lines for the last session (owner, the same day):
  split encoding engaged (green), not engaged on a GPU with the engines (red, with the reason), or not available (grey, one NVENC engine); and
  the sharpness in pixels per degree of the game, the stream and the headset over the box the headset declared, the smallest named, per
  platform (owner): a Quest on its panel's scale, the owner's formula: width / panel width (`display.panel`) x its `display.ppd` (Quest 3
  21.5, Quest 3S and Quest 2 20.6, Quest Pro 18.8: the owner's figures, the panel's width over its field in degrees; Meta advertises 25 / 20 /
  20 / 22 without saying how it measures), linear in the width, so a stream of the panel's width ties the panel (it read 22.0 against 21.5
  when divided by the 94 degrees the Quest 3 declares); a Vision Pro (a profile with a `ratemap`) at the centre (pixels over tangents, the Settings FoV panel's measure) against
  its map's full-rate density, 40 px/deg. The average had been tried for the Vision Pro first (34.4): over its wide box it reads about 1.5 x
  the centre, so a maxer at NVENC's 4096 px per eye (25.4 at the centre of 40) would have read "set by the display". *Harness fixed where it was stale* (whole suite on the RTX 5090, the first time there): `e2e_probe_array_resubmit`
  ("fails since 1.4") paired the app's frame number with the shim's counter, which runs twice as fast when the app resubmits: paired by
  display time its pose error is 5e-7 rad (was 0.77); `e2e_qpmap_on` still expected the warp's transition 1.0 on the whole frame (0.25 since
  `b89116e`): the map now equals the oracle (0 of 5550 blocks), its detail floor and `e2e_qpmap_off`'s ceiling are 1.3 on the 0.25 regions
  (measured 1.38 / 1.40 with the map, 1.18 without); `e2e_fg_latency` and `e2e_fov_stream_r_fg` kept the neural floor 0.02 ms per Mpx that
  the other scenarios lowered to 0.005 (`9e5f574`). **tested-pass:** the lab suite on the RTX 5090 (debug flavour, mock headset, 111
  scenarios, 2026-12-05): 105 pass with the scenario files as now, and the three fixed above pass on a rerun; `e2e_baseline`'s first run of
  the day read intake p99 19.7 ms (16), its three reruns 14.8 / 14.8 / 14.9 with 0 late frames. The GUI checks on the 5090 against this
  tree: `performance_check` (with the new split and sharpness cases: 10 split states, 5 sharpness records, the two fixture records' green and
  red lines), `advice_check`, `encoding_radios_check`, `export_logs`, `firewall_check`, `json_atomic_check`, `center_check`,
  `log_timeline_check` (the fixture log), `milder_check`, `fov_profile_check`, `fov_store_check`, `opencomposite_check`,
  `pipeline_model_check` (148 cases), `vr_guard_check`, `neural_scale_check`, `ratemap_check`, `render_plan_check`, `streamer_events`,
  `settings_save_check`, `mask_compile_check`, `density_check`. Two were stale and fixed: `firewall_check` made its redundant protocol rules
  for the Public network, which the 5090 is not on (a rule for another network does not apply, so it was rightly not proposed: the rules now
  use the network in use); `streamer_events` still looked for 1.x's Features box and menu button (now the header's page buttons).
  The resolution mismatch open since 1.5.2 was the harness (the owner asked for it fixed): `e2e_session_compiled` pinned 2336 x 1856,
  the 1.3 bitrate sizing; since 1.4 the Balanced sizing gives the golden 3552 x 3200's density over the box it declares, 2112 x 1856, which
  the compile made (the "model's 2176" was the Vision Pro's 3648 golden): pinned now, the saved run passes. `session_compile_check`'s 4
  mismatches (`fit_restriction`, `idempotent`) asked a Vision Pro for the 1.2 stream fit under Balanced, where the presets replace it since
  1.4: the two cases now use the hand-set `bitrate` sizing the fit still applies under, and a new case `fit_preset` pins that Balanced keeps
  the typed size. `timestamps_monotonic` allows one step back (owner: one frame out of place is no fault): one `e2e_baseline` rerun of
  three had one green idle frame sent after the game's first frame when the mock headset's first tracking sample came with it (the idle
  frames stamped on the host's clock, the "never behind the last frame sent" rule kept the one after the game's first frame there; engine,
  `tools/host/src/pipeline.rs`, not touched; a real headset tracks before the game starts, so at most one green frame at a game's start);
  that run passes under the new rule. End to end on the 5090 (quiet, after the owner closed a game that had loaded it for an hour and
  caused one 44 s display-clock stall in `e2e_vrg_decode12`): `wizard_e2e` (the whole wizard unattended in about 2.5 minutes, the network
  test stopping at 160 Mbps for a 140 Mbps proposal, split encoding 3 strips on 3 engines), `audio_chain_check`, `audio_route_check`,
  `vr_guard_e2e` (13 scenarios, 14 verdicts; `e2e_vrg_decode12` expected the smaller stream that 2.0's guard replaced with a lower bitrate
  for a slow decoder, as `vr_guard_check`'s `headset_decoder`: brought up to date), `find_headset_e2e` (three cases; its button and unpaired
  cases ended at the first stream, which with a headset paired at a wrong address came before the dialog paired anything, and killed the
  window mid-dialog: they now wait for the stream after the pairing, and the test stops only its own processes and the mirrors it
  started), the hardening suite `harness/stability` (15 scenarios; the three memory ones needed the ballast built in this builder root).
  `ui_matrix.py` (450 renders over 9 display cases, 0 FAIL, 0 warnings; the Statistics strip's six stages now fit one row at 1920 x 1080 /
  125 %: a stage's minimum 96 design px instead of 104, the games list 260 instead of 300), the README pictures re-rendered with the shipped
  profiles (`uitest --profiles`, as installed; the other checks keep their folder without them).
  **Not run:** a headset with the one window; a real 4K screen.

- **2.0 windows review (2026-12-05, branch `2.0`, GUI and harness only, no engine change; the owner's three choices):** *Advanced settings*
  keeps the switches a user may need (the field of view, the game fps lock, the synthesis, the Maximum OpenXR compatibility mode), their
  texts brought up to 2.0 (the synthesis tip said the optical flow still ran under neural; the compatibility mode's name matches the VR
  guard's again). Out of the window, keys still read: the latency and pacing fold (phase lock, whose text described the lock before 1.5.1,
  running start, intake gate, frame-start gate), the QP map (off with Full frame it was the retired `full-split`) and keep-panel-size (it acts
  only under the `bitrate` stream sharpness no window offers: found while reviewing). A value an older version left in the file, or the
  gate's registry value, is named with a button that puts the default back. *Settings and the wizard's last step:* "Foveated: fewer pixels
  at the edges" / "Full frame: every pixel kept, more bits for the centre", a line under them, the edge ratio greyed with Full frame (the QP
  map reads only the centre's size and shift); the wizard's Split encoding box is gone (always on). *Wizard:* without a profile the network
  test runs three steps up to the most the proposal can use (`HostTests.RampSteps`: 250 Mbps -> 90, 190, 280; about 24 s against 56 s, 96 s
  on a cable), no cable ramp; the encoder test, the bitrate ceiling and the proposal now follow the setup page's Foveated box (unticked, the
  proposal used to come back Foveated). **tested-pass:** `tools/wsl/check_gui.sh` (every exe); `ui_matrix.py` on the RTX 5090, all windows and
  wizard pages, 468 renders, 0 FAIL, 0 warnings; `encoding_radios_check` (5090), `settings_save_check` (laptop), `mask_compile_check` (laptop)
  5 of 6 with the new label and field checks, `quest3_mask` failing as before; on the laptop, Advanced rendered with `qp_map` / `phase_lock`
  set in the file (the line and its button shown) and Settings with Full frame (edge ratio greyed). **Not run:** the wizard against a headset
  (the shorter ramp, its notes and the proposal it gives have run on no link), the button's administrator prompt for the gate, a real 4K
  screen.
- **Late pick (2026-12-04, `main`, on by default; kept by the owner on 2026-12-05 after the headset pairs below):** without frame
  generation, a game frame that arrives up to 3 ms after a display boundary that found nothing is sent at once as that boundary's frame, where
  it used to wait a whole period and start a standing queue (`AIRFRAMEXR_LATE_PICK_MS`, default 3, 0 = off; docs/FOLLOW_THE_FRAME_LAB.md,
  experiment 6). The run record's ledger carries `late_picks`. **tested-pass** in the lab on one scenario only (`e2e_openxr_probe`, RTX 5090,
  mock headset, off against 3 ms: frames standing a whole period 46 and 32 % -> 0 %, drain drops 12 and 10 -> 0 and 1, the mock headset's
  latency 16.4 and 18.3 -> 12.2 ms; the second run of the rule's arm was cut short). **tested-pass** on a headset for one case (2026-12-05,
  RTX 5090, Apple Vision Pro at 100 Hz, release flavour, STAR WARS Galactic Racer at 85 fps without generation, one off / on pair back to
  back): the frame's wait in the host 4.7 -> 1.4 ms, the total latency one display period lower in most windows (76 -> 67 ms median), the
  same frame rate, nothing worse on the headset (ticks without a new frame, queue drops, long gaps); three other games played with the rule,
  no harm in the logs, little for the rule to do (they fill nearly every boundary). The default of 3, the ledger field and the corrected
  empty count are the ones those sessions ran. **tested-pass** on a Quest 3 at 90 Hz the same night (one off / on pair each): Gears of War
  E-Day at 40 fps without generation, the wait in the host 5.8 -> 2.5 ms and visibly better to the owner; Galactic Racer at the display rate,
  no difference seen or measured in the wait, fewer missed ticks (1.6 -> 0.8 %); no frame dropped by the Quest's queue in any run. **Not
  tested:** a second off / on pair per case, 120 Hz, a weaker GPU, the lab's other scenarios.
- **2.0.0 (2026-12-04, branch `2.0`: the `refactor` branch, renamed `1.6`, then `2.0`; the owner's decisions after the headset session of
  2026-12-03 and the lab's batches; on two headsets on 2026-12-04 and 12-05, see the end of this entry). Named 2.0.0 the same day (owner: the baseline release; notes
  `docs/releases/v2.0.0.md`, a draft): the lab runs below were made on the build numbered 1.6.0, and only the version number and the documents
  changed after them (the renamed build has not been built or run):**
  *Encoding:* Settings' second Encoding choice is the whole frame foveated by the encoder's QP map (`qp-map`, with the mask; transition 0.25 on
  the whole frame); the map-less `full-split` is retired and read as `qp-map`; the warp stays the default. The rate fill loop's cap is 2
  (1.30) and it comes down in one step.
  *Removed with their code* (each row in docs/PERFORMANCE_FINDINGS.md, "Tried and removed"): the shim's layer rectangle, packet pacing, intra
  refresh, the generator's direct output, the network's prep reuse at x3, and the way back to the optical flow under neural
  (`AIRFRAMEXR_FG_TURN_SOURCE`); the lab arm `AIRFRAMEXR_RATE_FILL_FIXED`. Kept, their switches removed: the shim's precise release (late
  frames 1.19 against 1.77 %, the headset's transit median 10.2 against 18.4 ms on the probe at 90 Hz; nothing moved under generation) and
  ALVR's 6-frame video queue (`client_freeze_5s`, `reconnect_storm` pass).
  *VR guard* (docs/PLAN_VR_GUARD.md section 10): a game without generation is judged at 70 fps; the encoder's actions in the order foveated
  profile, size (the wizard's rule, one function), a Quest's rate; the decode's action is the bitrate; a high total latency alone stays in
  the log; the game's column is one line with a link to docs/GAME_SETTINGS.md; a HAGS line when the game is short of frames; the frame
  ledger in the run record (`pipeline.ledger`: display periods, empty ones, frames superseded, encoder overruns, generation's drops and
  repeats, key frames, send-queue drops) with the encoder judged before frame generation when it loses pictures; the repeat pattern seen
  with the compatibility mode off (the shim's second VR guard bit) proposes that mode.
  **tested-pass** on the RTX 5090 (debug flavour, the tree before the last removals and the VR guard): `e2e_layers` (every layer check, the
  shim without the rectangle), `e2e_fg_neural_small` (two passes only: 89.99 fps, 0 errors), `optional/e2e_fg_stick_turn_off` and the new
  `optional/e2e_ratefill_full_frame` (247.7 and 248.6 Mbps for 250, the factor at 1.55 and 1.78; with the old cap and the same build 251.7 at
  1.03 when the VBV follows the target: the pin that needed the higher factor was removed), `e2e_fg_neural_13` four times (x3).
  **tested-pass on the final tree** (RTX 5090, debug flavour, built there): `e2e_layers`, `e2e_fg_neural_small`, `e2e_fg_neural_13`, `e2e_fg_edge`,
  `e2e_qpmap_only` (its oracle at the whole frame's transition), `e2e_qpmap_mask_fill`, `optional/e2e_fg_stick_turn_on`, `optional/e2e_ratefill_full_frame`
  (249.4 Mbps for 250, the factor at 1.02), `e2e_daemon_reconnect`, `e2e_app_lifecycle`; the run record of `e2e_fg_neural_small` carries the ledger;
  `vr_guard_check.py` 62 cases, `settings_save_check.py`, `encoding_radios_check.py`, `ui_matrix --only configure-advanced` 9 renders 0 FAIL; host unit
  tests 72 + 2 (laptop). **tested-fail:** `e2e_openxr_probe`, two pacing checks by a hair (client p99 20.2 ms for 20, late frames 1.04 % for 1 %), as on
  this branch before these changes (22.2 ms, 1.1 %) and on 1.5.4's lab note; `mask_compile_check` case `quest3_mask` (open since 1.5.4; its two new
  whole-frame cases pass). **Not run:** the whole suite, `vr_guard_e2e.py`, `host_tests.py` on the builder, the 3080 Ti, a Quest, **a headset**: the
  guard's new findings, the report's link, Apply for a refresh rate, the qp-map radio in a real Settings window and the map's 0.25 transition have
  been seen by nobody yet.
  **tested-pass on headsets (2026-12-04 and 12-05, RTX 5090, release flavour, the personal build of `4dbcf09`: 2.0.0 with the late pick;
  the owner: no visible regression):** Apple Vision Pro at 100 Hz, `qp-map` with the mask at 3840 x 2368 and 275 Mbps, four games without
  generation (Galactic Racer, Mortal Shell 2, Killzone Shadow Fall, Gravity Rush 2), about an hour, no encoder overrun and no send-queue
  drop; Quest 3 at 90 Hz, the wizard from the start (its tests passed, the audio test a warning: silence during the scene test), the
  Full frame radio chosen in it (`qp-map` without a mask, 3264 x 1760, 60 Mbps: the host's log and the stream confirm it), Galactic Racer
  and Gears of War E-Day without generation, no frame dropped by the Quest's queue. The VR guard's findings appeared in these sessions
  (repeat pattern, latency, game under 70 fps; one stutter finding came from a loading screen, a false alarm). **Not on a headset yet:**
  frame generation in a game on this build (the wizard's 30 s scene test at x2 on the Quest only), the 3080 Ti, the guard's Apply.
- **Performance, threading, settings and logging batch (2026-12-02, branch `refactor`; the owner: "go with all the proposals, we aim at best
  performance, we'll debug and verify as a whole"):** built from reading the code, **not run on a GPU, in a game or with a headset**; what to look
  at first and the switch that goes back for each: `docs/PLAN_REFACTOR_LIVE_TESTS.md` section 5.
  *Frame generator:* the camera turn is measured from the network's fields, so the optical-flow engine no longer runs under the neural synthesis
  (`AIRFRAMEXR_FG_TURN_SOURCE=flow` goes back); the network's prep is reused for the second output at x3 (`AIRFRAMEXR_FG_NEURAL_PREP_CACHE=0`); a
  generated output is drawn straight into the foveated encoder input, one pass instead of two (`AIRFRAMEXR_FG_DIRECT=0`).
  *Shim:* a HUD or menu over the world can be composed in linear light only inside a rectangle per eye (lab switch `OVRSHIM_LAYER_RECT=1`, **off by
  default** since the field logs showed the menus of 7 games cover 41 to 100 % of an eye); a pose read that fails
  returns the last good pose, not the identity; the game is released at its computed time by a sleep and a short spin (`OVRSHIM_PRECISE_RELEASE=0`);
  the debug log costs nothing when off; long general-log lines are split, not cut.
  *Host + ALVR:* the host's own sender thread and queue are gone; ALVR's video queue holds 6 frames, not 1024 (`AIRFRAMEXR_VIDEO_QUEUE_FRAMES`); the
  headset's statistics arrive as typed records, not parsed log text; ALVR's shutdown really runs at exit (1 to 2 s longer); one order for every
  setting (flag > environment > `airframexr.json` > profile > default), atomic writes, an `effective configuration` line; fatal paths are logged.
  Lab switches, off: packet pacing (`AIRFRAMEXR_PACKET_PACE_MS`), intra refresh instead of key frames (`AIRFRAMEXR_INTRA_REFRESH`).
  *Windows:* an unreadable settings file is copied aside before a save over it; two windows changing `airframexr.json` both keep their change; the
  host's error output reaches the log and the window; a lab encode profile (`qp-map`) is shown and kept by Settings.
  **Checked (laptop only):** the Rust compile in four flavours; the host's unit tests linked and run (73 + 2); the loopback replay over the real
  protocol; every C++ file with MSVC and the library linked; the generator's run-time shaders with fxc (`tools/wsl/check_fg_shaders.sh`, new); the
  windows' three new self-tests; and, new, **a real Windows build on the laptop** (`AIRFRAMEXR_BUILDER=local`, Visual Studio 2026 tools): setup,
  VDXR, client, host, shim, probe, mirror, windows, `nvenc_test`, both flavours. The release-flavour host and mock headset from that build pass the
  loopback replay over the real protocol (`LOOPBACK_EXE_DIR=... tools/wsl/loopback_test.sh`: 990 frames sent, 913 received). That build found `run.py build nvenc` refused by the builder
  wrapper's guard since the encoder adoption (a comment with the word "format"): fixed. **Not done:** the neural library and the package (no CUDA
  toolkit on the laptop), any GPU scenario, any headset. Open: with packet pacing at 2 ms in the loopback one frame per run lost its exact pose
  match in 2 of 3 runs (the switch is off by default).
  **Live session:** five scenario files, `tools/live_test/*.bat` (the personal zip's `extras\`), and the switches settled from the lab's and the
  field's data without a headset A/B: `docs/PLAN_REFACTOR_LIVE_TESTS.md` section 0.
- **Constant bitrate only (2026-12-02, branch `refactor`):** ALVR's adaptive bitrate is gone from `alvr/server_core` (252 -> about 60 lines: the
  setting and the nominal frame rate to the encoder, once per connection and when the setting changes); the host rewrites a session in the adaptive
  mode to the constant one at start and says so. What NVENC already does is unchanged: CBR, VBV and initial delay of 1.1 frames, endless GOP, an IDR
  only on the headset's request and no bigger than a frame (`lowDelayKeyFrameScale` 1), the rate fill loop on top. **built**; laptop **tested-pass**:
  host unit tests 52/52 (three flavours), the server core's bitrate test, `loopback_test.sh` (connected, every frame with its exact pose). **Not run**
  on a GPU or a headset. Not built (each a measurement): sending a frame's packets spread over 1-2 ms, intra refresh instead of an IDR after a loss,
  a drop policy at the socket (the parked second video queue belongs to it).
- **Foveation by the QP map only, for the lab (2026-12-02, branch `refactor`; the owner: "foveation is all about accepting that the edges get less
  mbps"):** encode profile `qp-map` (`--encode-profile qp-map`, or `video.encode_profile` in `airframexr.json`; no window offers it): the whole frame
  without ALVR's warp, the QP delta map on (-3 in the sharp region, +6 outside) and the mask kept (hidden blocks to +51 across the band, filled black).
  No new encoder code: the map builder already followed the session's centre size and shift without the warp. **built**; on the laptop **tested-pass**:
  the maps of the profile at 3520x1600, 7296x3200 and 2496x1120 with and without the lab mask equal the harness's Python port (0 blocks differ;
  `tools/wsl/check_msvc.sh`, which also links the whole host C++ library with MSVC), host unit tests 51/51. **Not run:** the lab scenario
  `e2e_qpmap_only` (the whole chain: needs the GPU), a headset. Open: what the full frame costs in encode and decode time against the warp (compare with
  `e2e_qpmap_mask_fill`), and whether +6 at the edges is enough without the warp's pixel saving.
- **ALVR's code is ours (2026-12-02, branch `refactor`, on top of the refactor below; no feature, the v20 wire protocol unchanged):** the ALVR crates the
  streamer uses live in `alvr/` (12,326 lines after removing what neither the host nor the lab's mock headset reaches; no clone, no patches at build
  time; `tools/host` and `tools/mock_client` build in place), the NVENC encoder in `nvenc/encoder/` (the 23 build-time text patches are in the sources,
  the two foveation shaders have their HLSL beside the bytecode, the foveation pass no longer makes a texture the streamer never reads). The host's
  Windows build is 99 crates (148). Ignored from now on: `hand_tracking_interaction`, the two video recording settings; no ALVR message box.
  Laptop checks, all **tested-pass**: `tools/wsl/test_host.sh` (the host linked from WSL, unit tests 49/49 in the debug, release and sim-rig flavours),
  `tools/wsl/loopback_test.sh` (host `--file` -> mock headset over the real protocol: connected, HEVC, 991 frames sent / 913 received, the negotiated
  stream equal before and after the removals), `tools/wsl/check_msvc.sh` (every C++ file compiled by MSVC 14.44, `nvenc_test.exe` linked), the wire
  proof (default session, settings schema and 36 serialized packets identical to the state before the removals). **Not built or run on the builder,
  on a GPU or on a headset**: the renamed and rewritten build scripts, the encoder at run time, the microphone path. Open (a decision or a measurement
  each): the bitrate manager's adaptive modes, the second video queue behind the host's sender, the statistics manager, a QP-map-only foveation.
- **Refactor after 1.5.4 (2026-12-02, branch `refactor` from `release-1.5.4` df3cb7f, local, 11 commits; no feature, no setting):** dead code left by the
  1.5 simplifications removed in the engine, the windows and the lab; `main.rs`, `nvh.cpp`, `Common.cs` and `harness/lib.py` split by area; one
  `session.json` loader; the build stages named by what they do (`tools/remote/build_host.ps1`, `package.ps1`...); `nvenc/shim` is `nvenc/alvr_stubs`. Fixes
  found on the way: a client-statistics window that grew for the whole session, `ffr_gpu_ms` always 0, the mirror's idle colour default, `run.py identity`
  loading the wrong scenarios, a Game statistics chart that never had data. IPC 41 (shim and host must come from the same build). Removed for good:
  `video.predict_missing_head` / `head_wait_ms` (the keys are ignored), `--logs-dir`, `--gamma`, `--hand-rotation`, `--hand-position`, the hand-offset tuning file.
  **tested-pass** on the RTX 3080 Ti GPU for the two engine commits a561451 + 15e6723 only (host debug of 15e6723, shim release of a561451):
  `e2e_fg_neural_small`, `e2e_fg_edge` PASS, `e2e_openxr_probe` all checks but `pacing_no_stall` (one 36.6 ms gap; the known intermittent check); host
  unit tests 47/47 at that state; the three host flavours and the shim **built** there. Everything after is **built** partly or checked on the laptop only
  (the builder went offline): the `nvh.cpp` split and an intermediate state of the host split compiled and linked on the builder; the final host split,
  the folder and stage renames, the last window fixes: `tools/wsl/check_host.sh` (debug, release, sim-rig, tests), `check_cpp.sh`, `check_hlsl.sh`,
  `check_gui.sh` only. Windows: ui_matrix 477 renders 0 FAIL and 13 uitest checks as on the untouched tree, run on the builder before the last
  changes. **Owed on the builder:** `run.py build vdxr neural host shim probe mirrordesktop gui package` (the renamed scripts and folders have never run),
  both flavours, `host_tests.py` (50 expected), the uitest checks, `bundle.py`, the GPU scenarios on the final tree, a headset. **Open, not caused by the
  refactor** (same on the untouched tree): `session_compile_check` 4 mismatches, `mask_compile_check` case `quest3_mask`. Not built (each needs a GPU
  measurement first): the flow engine under the neural synthesis, one pass for the generator's output and the foveation, the shim's two-pass layer path.
## Known open

- The host's phase lock did not settle until 1.5.0 (measured 2026-11-24): **explained and fixed in 1.5.1** (the fold at half a period made its target unreachable; a standing second frame in the Vision Pro's queue that the grid cannot remove; `docs/PLAN_E2E_FRAME_TIMING.md` 10.3). In the lab the mock client without its display model still reports no wait, so the lock keeps correcting there.
- `pacing_no_stall` fails in about one lab run in eight on the 3080 Ti (8 of 70 `e2e_baseline`, 8 of 53 `e2e_openxr_probe` saved runs), almost always one gap of 2.7-6 display periods.
- Desktop mirror: a second game started later was once not evicted in the field; the lab chain scenario passes, root cause open.
- Hand posture reversed in some games (fix not working yet); autoconfig wizard proposals can be inconsistent.
- Logging framework, found in the first real headset session of 1.3.10 (2026-11-12, 5090) and finished in the lab 2026-11-13 (3080 Ti builder, mock client, debug flavour; plan `docs/PLAN_1_3_10_FINISH.md`):
  1. `[floor]` flood: the client no longer sends the line (build 78, seen on the headset: 0 lines). No host rule: no old clients are supported (the visionOS client is TestFlight only).
  2. Run log completeness: **tested-pass in the lab** at unit level (`logsink` test: WARN/ERROR, `[shim:` and client-frame-gaps lines reach the run log too, `Dest::Both`) and by the new `log_routing` check on `e2e_log_level_info` (passes, but that run had no WARN, so the check had nothing to judge). Not seen in the field.
  3. "Headset shows" (Game statistics, Performance window, trend) is now display rate x share of ticks that showed a new frame; the unique-timestamp count is shown as "reported by timestamp". UI only, no engine change. **Tested:** `performance_check.py` on a Dead Space fixture (97 shown / 86 reported), UI matrix 576 renders 0 FAIL. Not tested on a headset.
  4. Harness: `log_noise` and `log_routing` (`log_hygiene_check.py`, selftest on synthetic logs; on `e2e_log_level_info` the main log had 18 lines, so the noise check was under its 100-line floor and judged nothing); `e2e_modsim_control_ts` (H5, clean 100 fps mock stream: 1 repeated timestamp in 2911 frames = 0.03 %, shim fallback 0: the stamping is not the source on a clean stream; the headset-side repeats are still unexplained).
  5. H6, partly: **tested-pass in the lab:** `log_level` from `airframexr.json` alone (`e2e_log_level_json`), the live stdin line `log_level verbose` (`e2e_log_level_stdin`: announced in the main log, the run log gets the phase-lock lines and none older than the change; needs `gui: true` for the host's stdin thread), the file roll and the 7-day / 20-run pruning only as `logsink` unit tests (shifted file date, `keep_days` 1, `keep_runs` 2), `--log-level` by `e2e_log_level_verbose`. `log_timeline_check.py` passes on the `e2e_log_level_verbose` logs, but that run was 10 s long, so both sides counted 0 samples (it shows the run is found in the per-run log, not the sample counting). `performance_check.py` passes (its Cyberpunk check now reads the streamer latency from the table column). `e2e_game_killed` (taskkill /f 20 s in) **tested-pass in the lab**: the run log holds the shim's `game start` line and the host's `game ended`; this scenario found that the shim's first line was read before the run log opened and so was main-log only: fixed in the log sink (shim lines of the last 5 s are copied into the run log when it opens), unit-tested and passing in the lab on the rebuilt package (note: installed-layout scenarios run `out\dist\AirFrameXR`, so `build package` is needed after a host change, `build host` alone is not enough). Not proven: lines still unread in the ring at the instant of death (they live in host-owned shared memory, so expected to survive). **Not done:** headset checks of plan section 5 (link loss, Dead Space 3 min). `e2e_baseline` flaps on the 3080 Ti laptop with or without this work: 5 runs on this branch 2 pass, 5 runs on the commit before the engine/UI changes 1 pass (the failures are the same pacing checks: latency steady, no stall, vsync p99; one old run failed 8 checks), so not a regression; the baseline needs the 5090 to be a usable gate. Routing with a real WARN: `host_freeze_30s_logs` (5 WARN/ERROR lines, all in the run log) passes.

- HDR input: parked (2026-11-14), not in the engine: the FP16 shim fix, picture probe and lab judge live on the branch `hdr-experimental`; the HDR game tried (STGR via UEVR) sends 8-bit, so nothing real reaches the shim.
