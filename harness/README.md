# Automated harness

Everything is driven from WSL: `python3 harness/run.py <command>`. Stdlib Python only.

| Command | What it does |
|---|---|
| `list` | the suite: the scenarios in `harness/scenarios/*.json` (what `all` runs) |
| `build [host\|client\|shim\|probe\|gui\|package\|nvenc\|vdxr\|neural\|mirrordesktop\|ballast]` | (re)build on the builder (cargo / MSVC); default `client host`. What each target uploads: `harness/build_manifest.json` (below) |
| `run <name>...` / `all` | run scenarios (a name from any folder below; `all` = the top level only); exit 0 all PASS, 1 any FAIL, 2 any BLOCKED, 3 usage |
| `report [dir]` | re-evaluate saved artifacts with the current checks (no builder needed) |
| `bench-quality [quick\|full\|nvenc] [--dump N]` | benchmark phase 2 headless on the builder (`run_bench_quality.ps1`) + checks: recon used and matching the input's colour conversion, plausible PSNR, quality ordering (preset, foveation, resolution), proposals, duration (the last four for `full` only). `nvenc` (lab): the encoder options, read by `harness/nvenc_sweep.py`; `--dump N`: each configuration's bitstream (warmup + N frames) under `dump\`; `--ref-frames N`: the encoder's input of those frames, once (`dump\reference.raw` + `.json`); `--motion look\|turn\|pan\|walk`: the camera on top of the scripted head |
| `test-zip` | the shipped zip unzipped into a fresh folder on the builder and run from it (`test_zip.ps1`): single top folder, no logs/user config shipped, logs created on first run, general log appended per run, one debug folder per debug run |
| `test-install` | runs the installer's registry/files logic against a throwaway `HKCU` key (never HKLM), see `docs/INSTALL.md` |

**Scenario folders.** A scenario is found by its name in one of these folders; the name exists once (`run.py` refuses a name found in two):

| Folder | What | Run by |
|---|---|---|
| `scenarios/` | the suite | `all`, or by name |
| `scenarios/optional/` | scenarios that need another network, an AV1 encoder, a GPU with several NVENC engines or the RTX 5090's speed, or a long run; and the docs' screenshots (`e2e_mirror_screenshot*`, `harness/mirror_screenshot.py`) | by name |
| `scenarios/measure/` | measurement runs of a concluded study, kept runnable (`e2e_m1_*`: the log-level cost, `docs/PLAN_VR_GUARD.md` section 6; `e2e_live_nvenc_fullres`; their checks are not the point). The neural size sweep's runs (`e2e_nsize*`) and the perf-lab-201 traces were removed on 2026-12-17 with their summary scripts: their conclusions are in `docs/PLAN_DYNAMIC_NEURAL_SIZE.md` and `docs/PERFORMANCE_FINDINGS.md`, the files in git history | by name |
| `scenarios/pacing/`, `scenarios/pacing/exp/` | the pacing lab and its experiments (follow-the-frames, replays, the 1:1 comparison with stock, and since 2026-12-17 the client-pacing study's `pace_*` runs, out of the suite) | `pacing`, or by name |
| `scenarios/identity/` | the frame-identity matrix; its three `e2e_ofxr_tokyo_*` rows need the external OFXR build in `C:\_ofxr\lab` | `identity`, or by name |

**Build manifest.** `harness/build_manifest.json` lists, per build target, the repository files the build reads and where the stage scripts
(`tools/remote/build_*.ps1`, `package.ps1`) expect them under the builder's root. `run.py build` uploads from it (a large file whose name pins its content, the
scene, its music, the OpenComposite source archive, is not sent again when the builder holds one of the same size) and `live.py build` overlays the
PC's checkout from it. `build.ps1` runs on Windows without Python and keeps its own `Put` lines:
`python3 harness/build_manifest_check.py` (local, no builder) expands both lists on the checkout and fails when they differ, when `build.ps1` does
not write a generated file the package stage reads, or when the Cargo workspace (`alvr/Cargo.toml`: the ALVR crates, `tools/host`, `tools/mock_client`)
and the manifest's `workspace` target disagree (a member that does not exist or is not uploaded). Run it after changing
either list. A new file a stage reads goes into the manifest and into `build.ps1`.

**RIFE weights.** Since 2.0.7 the neural build copies the checked-in `nvenc/rife/runtime/rife44.afxw` instead of exporting it.
`python3 harness/rife_weights_check.py` (local, no builder, about 20 s) fetches the pinned public checkpoint into `harness/cache`, runs our exporter
(`nvenc/rife/export_weights.py`) and fails unless the output is byte for byte the checked-in file and `runtime.ps1` pins its hash (exit 2: the
checkpoint could not be fetched). Run it after changing the exporter, the weights or the pins. 2026-12-18: byte-identical.

**Library modules.** `harness/lib.py` is the name every script imports; its parts are `lib_builder.py` (the builder: `b_run`, `b_put`, `b_get`,
`start_limited`, the constants), `lib_run.py` (one scenario run: `run_scenario`, the app launch, the artifact fetch), `lib_artifacts.py`
(readers of the artifacts and the oracles the checks compare with), `lib_analyse.py` (`analyse` and the `analyse_*` functions) and
`lib_evaluate.py` (`evaluate`: analysis and scenario `checks` to PASS / FAIL lines). `python3 harness/harness_selftest.py` (local, no builder) checks the
checks: the analyser and the evaluator on made-up inputs, one case per harness bug found (run it after changing either; add a case for a new bug).
**A requested check gets a verdict** (2.0.4, the audit of 2026-12-16): a name under `checks` that neither the evaluator nor the analyser reads
fails the scenario (`checks_known`; the names are found in their source, so a new check is known as soon as it is read), and a check whose
measurement is missing from a report that should carry it fails as `evidence missing` (the encoder's p95 with no encode timed, the delivery
ratio with no count of frames sent, the encoder overruns, a frame count). Until then both passed in silence. `mathutil.py` holds the two pure helpers several analyses
share (`pct`, the nearest-rank percentile, and `qang`); `uicheck.py` the steps the `*_check.py` wrappers around `uitest.exe` share.

## GUI and desktop-configuration harnesses (0.5)

The GUI has to work on every desktop people have: 1080p laptops at 125-150 %, 1440p at 100-150 %, 4K at 150-200 %, ultrawide and portrait monitors,
HDR on or off. A headset session cannot tell you that, and one PC has one display, so these four harnesses cover the desktop side. All run from WSL
on the builder, stdlib Python only; each prints `CHECK PASS/FAIL` lines and exits 0 / 1 (2 = could not run).

| Harness | What it checks | Run | Needs |
|---|---|---|---|
| `ui_matrix.py` | every window, dialog and wizard page of the GUI, in English at 3 resolutions x the Windows scales people use, then in each translation at 1080p 100 % (`--langs`; a translated text is no wider than its English, or only where its control has room, so one case per language is enough: a finding the English page does not have, or controls overlapping that do not in English, fails that language) (1080p and 1440p at 100/125/150 %, 4K at 100/150/200 %; the field of view panel in its states: off, on, savings shown, spent, supersampled): the window fits the work area (screen minus taskbar), no control is clipped or overlapped, no button / label / list header is cut off, lists do not need sideways scrolling. A PNG per case. Warnings (a sideways scroll bar, a list wider than its page) are listed with the control that reaches furthest; every scrolling container is re-measured before its audit because the scale is emulated by resizing. 2026-11-03: 0 FAIL, 0 warnings, and a warning now fails the run (exit 1), so it stays there. The two that remained since 2026-10-27, both at 4K / 200 % where the refitted window is narrower than their 780 px boxes, are fixed: the wizard's result page caps its lines and suggestion boxes at 650 / 680 px, and the settings benchmark tab leaves room for its vertical scroll bar. | `python3 harness/ui_matrix.py` (`--matrix 1920x1080@150`, `--only streamer`) | the builder (it compiles `tools/gui/UiTest.cs` into `uitest.exe` and runs it in the interactive session) |
| `i18n_audit.py` | (2.0.2, for translators; run by `tools/wsl/i18n_lab.sh` on a PC's own Windows side) every window and page in English and in each language, control by control: a control or window larger than in English, a new layout finding, and every text's width against its English (`ui` wider, `wrap` with more lines), including the texts no render shows. See `docs/TRANSLATING.md` |
| `mirror_check.py` | the desktop mirror: the input maths (14 Rust unit tests incl. every desktop shape) and the picture on the builder's GPU for 7 desktop shapes (1080p, 1440p, 4K, 16:10, 21:9, 32:9, portrait) x 4 display modes (SDR; HDR with Windows' SDR white at 80 / 200 / 480 nits): patch colours, where the screen quad lands and that it stays in view, the cursor dot's size at every resolution, the clear colour elsewhere; then the real desktop captured (BLOCKED, not FAIL, where the OS denies desktop duplication). Ends with the by-hand checklist for the headset. | `python3 harness/mirror_check.py` | the builder's GPU (`tools/probe/desktop_probe.cpp`) |
| `advice_check.py` | the Diagnose suggestions (`tools/gui/Advice.cs`, from `docs/PERFORMANCE_KNOBS.md`): every rule against synthetic wizard metrics and fixture debug logs / game records, a healthy setup that must stay quiet, the debug-logging button | `python3 harness/advice_check.py` | the builder (builds `uitest.exe` first) |
| `vr_guard_check.py` | the VR guard's rules (`tools/gui/VrGuard.cs`, docs/PLAN_VR_GUARD.md) on run records: two lab records, one-stage variants and the owner's 7 field sessions; the findings, their order (cause, consequences), the action each would apply and the level; `--shots` renders the report window | `python3 harness/vr_guard_check.py [--shots]` | builder (uitest.exe) |
| `vr_guard_e2e.py` | the VR guard end to end: the `e2e_vrg_*` lab runs provoke one problem each, or none (the game below its rate, frame generation, the encoder, a slow decode, network bursts, a saturated link, tracking drop-outs, Smooth Motion; clean runs, a short run, a Quest's normal decode), and each run's `game_run` record must give the scenario's `vr_guard_expect` (findings present and absent, actions, level; per GPU where it differs) | `python3 harness/vr_guard_e2e.py [scenario ...] [--from-results]` | builder (lab, about 2 min a scenario) |
| `readme_screens.py` | regenerates the README's screenshots (`docs/images/ui_*.png`) from the UI harness at 1080p / 125 % with demo data; look at them before committing | `python3 harness/readme_screens.py` | the builder |
| `ipc_reader_check.py` | (2.0.4) the host as the reader of the shim's two rings, in private memory. The frame ring (`nvh_ipc_take_frame`, taken from the source as it is, and the ring's owner functions of `ipc_win.h`, against a model of the shim's publisher and a second process for another app): a frame read has its slot claimed when the read returns, a new ring leaves no claim, a publication is never read half-way, a starting app waits for a previous one that still runs and then takes the ring, a previous app killed in the middle of a publication is seen gone at once and every frame of the next app is read (2.0.3: none until the host restarted). The log ring (IPC 43, the protocol functions of `ipc.h`): order, a full ring refuses a message whole, a line whose producer died is given up after 0.5 s and the next ones go on, four producer threads against one consumer (every message's lines together, lines taken + counted lost = lines sent) | `python harness\ipc_reader_check.py [checkout]` on Windows | the Visual Studio C++ tools (no GPU, no game) |
| `fg_judge.py` | frame generation against a rendered ground truth on the benchmark scene: edge (and neural with `--env AIRFRAMEXR_FG_JUDGE_NEURAL=1`) generate a frame between two rendered frames (the midpoint, or `--t` 1/3 / 2/3 for x3; classic and edge-blend were removed in 1.5.0), scored against the frame the scene really has there (PSNR, SSIM, boundary band, blur and double-image energy), holding and blending as references, scene / head / both motion, stick turns (`--pans`), walking (`--walks` m/s), a head-locked HUD (`--env AIRFRAMEXR_FG_JUDGE_HUD=1`), every case's frames dumped for offline study (`--env AIRFRAMEXR_FG_JUDGE_DUMP=<dir>`), paired statistics, picture montages (docs/FRAME_GENERATION_JUDGE.md) | `python3 harness/fg_judge.py [--eye WxH] [--starts N] [--gaps ..] [--speeds ..] [--walks ..] [--t ..] [--env ..]` | `run.py build host`; the benchmark scene on the builder; neural: `bin\neural` beside the host (`run.py build neural`, copied into `target\release\neural`) |
| `rife/check_rife_cuda.py` | the neural engine against RIFE 4.4 in PyTorch (vs-rife's model code, the same weights) on dumped judge frame pairs: flow and mask differences against the fp32 and fp16 models, PSNR of the pictures each composes, then the GPU time of a run at the judge's size and at the Vision Pro's (docs/NEURAL_RIFE_CUDA.md "Checks"). `rife/rife_eval*.py`, `rife_compose.py`, `rife_time.py`: the offline studies that chose the design (docs/FRAME_GENERATION_JUDGE.md) | `python check_rife_cuda.py <lab dir> <dir with airframexr_rife.dll + rife44.afxw> [cases] [t]` (on the builder, in the lab venv) | the lab venv (`rife/setup_rife_5090.ps1`: PyTorch + vs-rife + the .pkl), a judge dump |
| `fov_profile_check.py` | the Advanced window's profile button: the shipped Vision Pro profile's `fov` reproduces the row of `docs/AVP_FOV.md` (0.94 / 0.93 / 0.90 / 0.76, quality 0.5), and a click fills the four fields and the render quality slider, ticks the override and saves | `python3 harness/fov_profile_check.py` | the builder (builds `uitest.exe` first) |
| `fov_store_check.py` | the user's field-of-view profile store (`config\user_fov_profiles.json`: add with a duplicate name, rename, remove, a corrupt file reads as empty) and the check of four typed numbers: red (not a number, 0, an edge of 90 degrees, above the headset's own), yellow (degrees typed as tangents, lopsided edges, a tiny or huge window, under half the headset's area), valid (the Vision Pro fit, the Quest 3 starting point 51 / 40 / 43 / 54 degrees = 90 % of the declared area); the profile card: Add is greyed for red and partial entries, allowed for valid and yellow ones, and an add stores the tangents and greys it again; the manager window in the UI matrix (`fov-manager`, `-red`, `-yellow`, `-valid`, `-empty`) | `python3 harness/fov_store_check.py` | the builder (builds `uitest.exe` first) |
| `encoding_radios_check.py` | the Encoding radio buttons of the settings panel exclude each other (1.0 put them in different containers: both could be checked and the save stored full frame) | `python3 harness/encoding_radios_check.py` | the builder (builds `uitest.exe` first) |
| `firewall_check.py` | the firewall review (`Firewall.Analyze`) against real rules: throwaway rules `VT-<time>-*` for a dummy `alvr_host.exe` (no rule, one good rule, redundant protocol rules, stale rule, another copy, a blocking rule, a rule for a network that is not in use, a switched-off rule), then `tools/check_firewall_rules.bat` with scripted answers; the rules are removed afterwards | `python3 harness/firewall_check.py` | the builder (builds `uitest.exe` first); an elevated session on the builder |
| `settings_save_check.py` | a save never destroys what it does not own: an unreadable `airframexr.json` / `session.base.json` / `user_fov_profiles.json` is copied aside as `<name>.bad-<date>-<time>` before the first save over it (said once, five copies kept), two windows that each change a key both keep theirs (`AppSettings.Change`), and a lab encode profile (`qp-map`) survives a save | `python3 harness/settings_save_check.py` | this PC (WSL interop) |
| `settings_change_check.py` | 2.0.5 (audit 2026-12-17 Q1): settings that change between streamer starts, through the real compiler, with the views file written between steps as the host writes it: a restriction then Vendor gives the golden size at once (2.0.4: the restriction's box for one start), an older views file, the headset's own box at sliders 0.8 kept through a restriction, a box left by hand-set foveation removed; and the Settings page's unsaved values in the window's notice bar (Save / Discard on every page) | `python3 harness/settings_change_check.py` | this PC (WSL interop) |
| `export_select_check.py` | the per-game log export (`LogExport.Write`) takes that game's run logs and no other's: a fixture with `Foo.exe` and `FooBar.exe` run logs, the export of Foo must hold only Foo's (until 2.0.1 the folder was matched by prefix), plus the windows' newest UI logs | `python3 harness/export_select_check.py` | this PC (WSL interop) |
| `host_errors_check.py` | what `alvr_host.exe` writes to its error output reaches `logs\AirFrameXR.log` as `[host] ERROR` and the window that started it (a stand-in host; the real host's lines and the streamer's footer are not checked) | `python3 harness/host_errors_check.py` | this PC (WSL interop) |
| `settings_parity_check.py` | the windows and the host read `config\airframexr.json` with the same key names and defaults: `harness/fixtures/settings_parity.json` (the host's side, also read by the host's unit tests) against the windows' typed properties | `python3 harness/settings_parity_check.py` | this PC (WSL interop) |
| `live_test_report.py` | a headset session's logs per streamer start (a start labelled by `AIRFRAMEXR_LIVE_TEST`, as the 2026-12-03 scenario files did, is named of the streamer with `AIRFRAMEXR_LIVE_TEST`): per start the switches in force, per game run the encoder's and the generator's 10-second lines, which of the generator's paths ran, the camera turn's totals, the headset's gaps, and from `config\games\*.json` the latency and its parts; then one row per run. Judges nothing (docs/REFACTOR_TESTING_PLAN.md section 2) | `python3 harness/live_test_report.py <folder with logs\ and config\games\>` | this PC, on pulled logs |

Every wrapper around `uitest.exe` builds it from this checkout before it runs (`harness/uicheck.py`, through `uibuild.py`; exit 2 when it does not
build), so a check never runs the GUI code of an older tree. `density_check.py` and `mask_compile_check.py`, which run on this PC through WSL interop,
build the GUIs with `tools/wsl/check_gui.sh` first for the same reason.

**How `ui_matrix.py` emulates a display.** The laptop's own display scale is not changed. `UiTest.cs` builds each window, shows it off screen, and then scales
it by `target dpi / real dpi` (sizes, margins, fonts) and re-runs the window's own fitting code (`Ui.FitToWorkArea`, `Ui.AutoFitWindow`) against the pretend
work area, so the code under test is the shipped code. List columns follow `Ui.DpiOverride`. This finds layout defects reliably; it is not a substitute for
one look at a real 4K display, and moving a window between monitors of different scale is not covered.

**What these harnesses made the GUI do** (the rules for new GUI code): every window derives `DpiForm` (the designer pattern, so WinForms' own per-monitor
scaling applies: `bin\*.exe.config` + the `TargetFramework` attribute); controls created after the window loaded use `Ui.LateScale`; pixel constants use
`Ui.Px`; list columns are sized from their content (`Ui.FitColumns`); content-sized windows use `Ui.AutoFitWindow` (capped at the work area, the body
scrolls) and fixed-size ones `Ui.FitToWorkArea`; a long text line wraps at 760 design px.

**Builder wrapper limits.** `tools/builder.sh` refuses delete commands (`del`, `rd`, `Remove-Item`, `rmdir`...), and `&` chains only work inside `cmd /c`. The
harnesses therefore write each run to a fresh `runs\<id>` folder and never delete; old ones can be cleared by hand.

**Headset address not fixed** (`python3 harness/find_headset_e2e.py [auto] [button] [unpaired]`): AirFrameXR.exe against the mock headset on the PC, started from a fresh copy of `out\dist\AirFrameXR`. `auto`: the session pairs the headset at a wrong, unroutable address and the streamer must still connect (ALVR re-finds a trusted headset by name from its announcements). `button`: same start, `AirFrameXR.exe --test --find-auto` opens the *Find headset* dialog, which must list the headset at its new address, pair it and restart the streamer. `unpaired`: nothing paired, the dialog finds and pairs it. The headset's announcement is sent by `announce.ps1` (a unicast datagram from 127.0.0.2 to the streamer): a broadcast from the same machine is not delivered, and a datagram to the PC's own LAN address is dropped by the Windows Firewall until `alvr_host.exe` is allowed in that folder (what the wizard's firewall line checks).

Results: `harness/results/<UTC>_<scenario>/` (`result.json`, `analysis.json`, host/client reports, `client.hevc`,
`frames.csv`, logs); `harness/results/latest` points at the newest. A scenario is BLOCKED (not FAIL) when the
infrastructure is missing (builder unreachable, binary or source absent, impossible topology).

## Audio harnesses (2026-10-21)

The game audio has three layers that fail in different ways (Windows' device state, ALVR's capture, the network to the headset), so it is tested from the
system's side with WASAPI, not from the host's counters. All run from WSL on the builder (stdlib Python plus small C# probes compiled on the builder, `harness/probes/`);
each prints `CHECK PASS/FAIL` lines. The Core Audio calls only work in the interactive desktop session, so the helpers run as limited scheduled tasks like the OpenXR app.

| Harness | What it checks | Run | Needs |
|---|---|---|---|
| `audio_chain_check.py` | the whole chain driven by the streamer: `streamer.exe --test` starts the host in a fresh portable copy, the mock headset connects (it plays the received audio into the PC speakers; the host excludes its process, a real headset is another machine) and `xr_probe` renders Littlest Tokyo with its music. Default mode = process loopback: the default output is left alone, the cable carries nothing, the host log says process loopback, the headset's own process loopback hears the music. `--device` = the cable path: the cable is the default for all three roles, carries the music, the speakers are muted at the endpoint. Both: the streamer exits when its window closes, defaults and mute are restored. With a microphone in a quiet room: the client's output is silent while muted and about 10 times louder unmuted (skipped when the muted reading is above rms 0.0015) | `python3 harness/audio_chain_check.py [--device]` | `run.py build client probe gui package`; VB-CABLE on the builder |
| `audio_route_check.py` | the cable path in detail: defaults / mute / 100 % / 2 ch 48 kHz, audio.mute_pc off, a default stolen and the cable muted while running (healed in 7 s), a named device, no cable (`AIRFRAMEXR_FAKE_NO_CABLE=1`), the format fixed from 44.1 kHz, crash recovery | `python3 harness/audio_route_check.py` | `run.py build gui package` |
| `process_loopback_probe.py` | Windows process loopback from plain .NET (`probes/proc_loopback.cs`): include a process, include another (silent), exclude; at the output muted / 10 % / 100 % and at 44.1 / 96 kHz device formats | `python3 harness/process_loopback_probe.py` | builder only |
| `elevated_audio_check.py` | an elevated (high integrity) tone player is heard in include and exclude mode by a normal-token process (UEVR and mods run elevated) | `python3 harness/elevated_audio_check.py` | someone accepts the UAC prompt on the builder |

What the lab taught: a muted output's own loopback is not silent (use the microphone or the endpoint state to prove mute); processes started from the SSH session
live in another logon session and process loopback does not hear them (start the mock headset with `lib.start_limited`); the builder wrapper silently ignores `rmdir` / `del`
(use `robocopy /MIR` for a clean copy); the VB 16ch cable refuses a second loopback client. The scene music: `tools/bench_scene/sakura_breeze.mp3`
(credits in `THIRD_PARTY_NOTICES.md`), played by `xr_probe` when it renders a scene (`XR_PROBE_SOUND=0` silences it, `XR_PROBE_SOUND=<file>` picks another).

## Stability harness (2026-10-22, docs/permanent_record/STABILITY_PLAN.md)

`python3 harness/stability/run_stability.py list | run <name>[,<name>|all] [--seconds N] [--host-env K=V ...] | judge <results dir> <scenario>`: fault injection and soak
scenarios on the real chain (host + shim + probe + mock client on the builder), judged by `harness/stability/judge.py` (`--selftest`). Scenarios are `stability/scenarios.json`
(a base derived from `e2e_fg_latency`, an override, criteria); results go to `harness/results/stability/<UTC>_<name>/` (frames.csv, client_stdout.txt with the injected
faults, host_stdout.txt, mem.csv, ballast.log, soak_plan.json, result.json). Run the **debug** flavour (`run.py build nvenc vdxr host shim probe ballast`).

| Scenario | Fault | Pass means |
|---|---|---|
| `tracking_blackout_frame` / `_fgoff` | the pose uplink silent for 5 s, resumed only after 30 frames arrive (visionOS-like) | frames keep flowing, recovery under 2 s (the `_fgoff` control passes without the fix too) |
| `tracking_blackout_timed` | 0.5 / 5 / 30 s silences that end by themselves | no stall beyond the silence |
| `host_freeze_30s` / `_fgoff` | the whole host process suspended for 30 s (NtSuspendProcess) | back within the freeze + 15 s, the watchdog reports it |
| `client_freeze_5s` / `_30s` | the mock headset frozen (the host drops the connection at 30 s) | back within a few seconds of resuming |
| `reconnect_storm` | 15 client sessions of 8-25 s against one daemon host | every session streams, first frame within 6 s |
| `gui_pipe_stall_30s` | the streamer window stops reading the host's stdout for 30 s (the host's stdout goes through a frozen `findstr`) | no stall over 2 s (a host thread blocked in `println!` froze the stream for 27 s before the event queue) |
| `memory_baseline_fullres` | none: what the chain holds at the Vision Pro's size | no growth, memory events present |
| `vram_cap_loose`, `vram_squeeze`, `ram_squeeze` | the ballast leaves the chain 4 GB / 1.8 GB of VRAM, 2.3 GB of RAM (squeezes released at +95 s) | alive at the end |
| `soak_tokyo` | `--seconds N` (default 900) of seeded plausible events: re-centre, eye height, gamma, generation off/on and rate, debug logging, blackouts, host and client freezes, audio events (default output muted / volume / switched to the cable and back, restored afterwards; `--no-audio` leaves them out) | every stall inside an injected freeze, the host sees the audio changes, host and probe memory flat |

**When to run it:** it is optional on a new build. The suite takes about 90 minutes and a soak hours, so run it after a major change (frame generation, the tracking / timestamp path, audio capture, the host's threading) and before a release that carries one, not on every commit.

Machinery: `memory_limit` in a scenario (`vram_cap_mb`, `ram_cap_mb`, `at_s`, `release_s`) starts `tools/stability/vram_ballast.cpp` (built by `run.py build ballast`) so the machine
behaves as if the chain had only that much (the dev PCs have far more than many users); `faults` (`suspend` of a process for N s), `stdin_feed` (host commands at given times),
`reconnect_storm`, `sample_memory` (`memsample.ps1`: RAM, handles, dedicated VRAM per process once a second, `mem.csv`). Mock client flags: `--track-blackout start:dur[:frame]`,
`--track-after-frame`, `--track-frames-needed N`. `--host-env AIRFRAMEXR_FG_DARK_MS=0` turns the dark-tracking fix off (the freeze scenarios then fail: that is how the harness is
known to see the bug).

## visionOS client simulation (protocol harness, 2026-11-02)

The rest of the lab simulates the **headset as the protocol sees it**: `tools/mock_client` (Rust, on the builder) speaks ALVR like a headset
and emulates the Vision Pro's display rule (`--display-sim`). That tests the streamer, not the app on the headset. The protocol harness
simulates the **visionOS app itself**: it compiles the client's own `ALVRClient/EventHandler.swift`, unchanged, on Linux, and runs it against a
scripted streamer and a model of its render loop. No Mac, no Xcode, no headset, no builder: it runs in WSL in a few minutes.

```
python3 harness/stability/run_stability.py client list
python3 harness/stability/run_stability.py client [--tsan] [<scenario> ...]     # every scenario by default
```

Results: `harness/results/stability/<UTC>_client[_tsan]/`, per scenario `<name>.log` (the client's own `print` lines and the harness events,
timestamped), `<name>.json` (verdict and metrics), `<name>.tsan.*` (ThreadSanitizer reports with both stacks, `--tsan` only). The table printed
at the end has one line per scenario: result, share of new frames after the last transition, IDR requests, reconnects, decode errors, races.

**What runs, what is modelled** (details: `tools/protocol-harness/README.md` in the client fork, checkout `external/alvr-visionos-pr` or
`AIRFRAMEXR_VISIONOS_CLIENT=<path>`):

| Part | In the harness |
|---|---|
| Event thread, NAL callback, decoder lifecycle, reconnect and IDR timers, `exit` paths, tracking workers, the render thread's frame pick | the client's code, compiled unchanged |
| client_core (ALVR v20.14.1) | a stand-in exporting the real C API names. Its video thread follows `connection.rs`: IDR / loss / decoder-saturation handling, the 10-packet unread cap. A fatal decoder error leads to a reconnect. |
| The streamer | a script: green idle frames at 30 fps, game cadence / pose age / jitter, stalls that send nothing, IDR on request with DecoderConfig re-sent, an encoder rebuild on the same connection, stream restarts |
| VideoToolbox | a synchronous stand-in: a P frame fails without its reference, with another stream's parameter sets, or on an invalidated session |
| Render loop | 90 Hz ticks through the client's `pollFrameForDisplay` / `publishShownFrame` / `markSubmitted`; the rest mirrors `Renderer.renderFrame`'s protocol calls without Metal |
| Apple frameworks | inert stand-ins; the app state can be put in the background |

**Scenarios and what pass means.** Unless noted, a scenario passes when at least 80 % of display ticks show a new frame from one second after
its last transition, the client never tears the connection down by itself, and it never calls `exit()`.

| Scenario | Transition |
|---|---|
| `cold_idle_to_game` | the headset waits, the stream starts on the idle frame, a game starts |
| `enter_after_stream` | the stream runs before the immersive space opens |
| `fps_drop` | 90 -> 45 -> 30 -> 90 fps |
| `stall_1s`, `stall_6s`, `stall_35s` | the game stops presenting (the host sends nothing) for 1, 6, 35 s |
| `choke` | 6 fps with 700 ms old poses for 5 s, then back to 90 |
| `irregular` | gaps of 8-90 ms for 15 s |
| `reconfigure` | the encoder rebuilt with a new size on the same connection (the host does this when a deferred stream change runs after a game exits) |
| `restart`, `restart_storm` | the streamer ends the stream and starts a new one; five times, one second apart |
| `decoder_dies` | the decoder session becomes invalid mid-stream (as after a pause) |
| `decoder_broken` | control: frames arrive and never decode, so the client **must** reconnect exactly once (no new-frame check) |
| `background_blip` | visionOS reports background for 0.3 s: the client must stay |
| `background_real` | background for 3 s (the wearer left): the client **must** exit (`pass(exit)`) |

**What it found.** On client 1.2.2 it found the following, all fixed in client 1.3.1 (fork branch `airframexr-client`):
- A 35 s stall made the client drop the connection.
- The encoder rebuild froze the picture for good, because the old decoder was kept.
- A 0.3 s background report closed the app.
- ThreadSanitizer found races at every stream stop: on the last shown frame, on the decoder session and its format, and on the
  start of the tracking workers.

On 1.3.1, all 15 scenarios pass. ThreadSanitizer still reports races on plain counters and timers. Those can be stale for a moment but cannot
crash, and they are left on purpose.

**When to run it:** after any change to the client's event loop, `handleNals`, decoder lifecycle or the render thread's frame pick, and before a
client TestFlight build that carries one. Add `--tsan` for threading changes. It also simulates the client for streamer work that changes what
the client receives: cadence, IDRs, DecoderConfig, stream restarts.

**Adding a scenario:** a `Scenario` in `Harness/main.swift` is a list of phases (`idle`, `game`, `stall`, `irregular`, `reconfigure`, `restart`,
`background`, `invalidateDecoder`, `breakDecoder`, `enterImmersive`) and its criteria (`settleWindow`, `minNewFraction`, `maxReconnects`,
`minReconnects`, `expectExit`). A new kind of streamer behaviour is a new phase in `Host.run`. When `Renderer.renderFrame` changes, update
`Harness/DisplaySim.swift`: it names the line ranges it mirrors.

**Toolchain:** Swift 6.x for Linux from swift.org. The Ubuntu 24.04 tarball works on Arch once `libncurses.so.6` points at `libncursesw.so.6`.
This machine has a `swiftc-linux` wrapper in `~/.local/bin`; elsewhere set `SWIFTC`. The C header is cbindgen output for the fork's
`client_core` (`CAlvr/alvr_client_core.h`); regenerate it when the ALVR submodule moves.

**Limits:**
- Swift on Linux is not Swift on visionOS: the same file runs on other threads, another scheduler and another memory model. A clean
  ThreadSanitizer run means none found, not none.
- Metal, CompositorServices, ARKit, the real VideoToolbox and the visionOS watchdog are not in it.
- The scripted IDR is instant and nothing is lost on the way, so recovery times are best cases.
- A field symptom still needs the client's `[stream]` lines from the host log (`Client : [Error] [ALVR NATIVE] [stream] ...`).

## The session the host runs (golden master, 2026-11-09)

Since 1.3.7 `config\session.json` is compiled by AirFrameXR.exe at every streamer start from the golden master `config\session.base.json`. The scenarios start the host directly, so by default they run the fixture `fixtures/session.user.json` as it is (the golden baseline, unchanged). A scenario with a `"compile": {"settings": {...airframexr.json...}, "views": [outer, inner, upper, lower]}` block runs what the real `SessionCompiler` makes of that fixture instead (`harness/sessioncompile.py`: it builds `uitest.exe` on the builder and runs `--session-compile-selftest`, the same code the launcher calls; the Vision Pro foveation and bitrate sizing only run when `headset.name` is an Apple one). `e2e_session_compiled` is `e2e_baseline` with that block. `find_headset_e2e.py` and `wizard_e2e.py` write and read `session.base.json` (the windows' file); `session_compile_check.py` tests the compiler itself.

## Topology
Note: a client on a loopback address makes `server_core` treat it as *wired* and force the **TCP** stream protocol, so loopback
scenarios do not exercise ALVR's UDP stream (the real AVP uses UDP).


**Default (loopback):** host and client both run on the builder, so the full 250 Mbps stream and a real GPU host can be used.
The client is given its own loopback address with `ALVR_BIND_IP=127.0.0.2` (bind + `SO_REUSEADDR`) and the host reaches it by
manual IP. The env-gated code for this is in `alvr/sockets` and `alvr/client_core` (the former loopback-client patch, `alvr/README.md`);
without the variable the client behaves exactly like upstream.
Packet loss and latency across a real network are **out of scope** (the headset's Wi-Fi handles that); the thresholds
only guard against loopback regressions.

## Cross-network topology (optional scenarios in `scenarios/optional/`, not part of `all`)
- Host and client **cannot share a machine**: both bind UDP 9943 (`os error 10048`). Discovery broadcasts do not
  cross subnets, so the host is given the client by **pinned hostname + manual IP** (session `client_connections`).
- In the original setup the dev PC's firewall blocked inbound connections from the builder, so these scenarios run
  **host = `alvr_host.exe` from WSL via interop (dev PC), client = builder**. The host needs no GPU while it replays a
  pre-encoded file. Live NVENC on the builder with a client elsewhere needs inbound UDP to the builder.
- Some Windows policies (e.g. Windows Information Protection) block Windows processes from writing to `\\wsl.localhost\...`, so the host works in a
  Windows-local scratch dir (`%LOCALAPPDATA%\Temp\openxr_harness\<run>`, deleted after) and the harness copies the
  report back. Everything else (results, cache, ffmpeg inputs) stays on the WSL filesystem.

## Checks (per scenario, `checks` block)
Protocol: host/client connected, negotiated config (resolution, full range, foveation), codec, timestamp
monotonic (one step back allowed: one frame out of place, owner 2026-12-05) / duplicates, pose-match (client timestamp echo), arrival-minus-timestamp p95, fps, delivery ratio (UDP loss).
Stream: ffprobe profile/pix_fmt/size/range. Decode: Windows `ffmpeg.exe -hwaccel d3d11va` on the AMD iGPU (software
ffmpeg fallback), frame count vs received, and **content integrity** (per-frame md5 of every received frame against the
source stream decoded the same way; tolerance = `max_unknown_frame_ratio`, to allow loss-damaged frames).

## Scenarios
- `client_no_host`: negative control (client alone must report "never connected").
- `e2e_loopback_hevc10`: the main regression scenario (250 Mbps, 10-bit HEVC, 7104x3200, 90 fps, loopback on the builder).
- `e2e_live_nvenc` (3552x1600) / `e2e_live_nvenc_fullres` (7104x3200): `alvr_host --live` encodes a stamped pattern with NVENC; the
  harness reads the frame counter back from the decoded client stream and checks it against the host's per-frame log.
- `e2e_openxr_probe`: **the real chain.** An OpenXR app (`tools/probe/xr_probe.cpp`, D3D11) runs against VDXR with our OVRShim as its
- `e2e_fov_declared_r` / `e2e_fov_declared_r_tighter`: the mock headset declares the calibrated window itself (`--views-tan 0.96,0.71,0.69,0.61`, client key `views_tan`), like the AirFrameXR client with its visible limit. With the override asking the same rectangle the host restricts nothing (scale 1.0, the app gets R and the stream's eye size, no margin); with the override at 80 % of it the restriction is computed against the declared box. (`e2e_fov_stream_r_quality_full`, the panel-reference ceiling, was retired with that ceiling by 1.4-foundation E4.) `e2e_fov_stream_r_fg`: frame generation at half rate on the fitted stream; its `game_run` record must carry the `pipeline` block (`checks.game_run.pipeline`: sizes, foveation, strips expected and seen, encode p50 / p95) the Game statistics app draws. `e2e_fov_declared_ceiling`: the field configuration after the client's ceiling (docs/FOV_CLIENT_CEILING.md): the mock declares 1.05 / 0.80 / 0.76 / 0.87 and the override asks the 1.1.1 rectangle. `optional/e2e_split_rules_*` (a GPU with 3 NVENC engines, BLOCKED otherwise, `min_nvenc_engines`): the split rules against the driver, foveated 1664 rows in auto mode -> 1 slice per frame, forced 3 -> 3, full frame 3200 rows auto -> 3 (`min_slices_per_frame` / `max_slices_per_frame`).
- `e2e_fov_stream_r` (foveation on; its full-frame twin `e2e_fov_stream_r_full`, of the retired full-split era, was removed on 2026-12-17: `e2e_full_frame` covers the frame as rendered): the stream frame shrunk to the calibrated Vision Pro window at today's pixel density (3168x2496 per eye instead of 3552x3200; docs/FOV_PIPELINE_OPTIM.md): the checks of `e2e_openxr_foveated` at that size (negotiated size, encoded frame = ALVR's layout for it, counter and gray patch through the decoded stream, pose round trip, pacing, encode p95); its `encoder_stats` give the compose / foveation-pass / encode timings against the 3552x3200 run on the same build (the laptop's compose reading is clock-bound: P8). `python3 harness/fov_stream_geometry.py` (no builder) prints the sizes, the encoded frames and where ALVR's foveation puts its full-density band in degrees for the declared box and the rectangle, and the foveation parameters that keep the band when the frame shrinks; it takes the whole parameter space (`--restrict 50`, `--quality 1 --panel WxH`, `--no-foveation`, `--split-mode`, `--preset`, `--tuning`, `--engines`) and prints the stage sizes with the warnings the UI must show (NVENC's split rules: auto mode needs 2112 rows and P1-P4 low latency, forced modes always split); `--selftest` checks the band formula against the compress shader's own equations and the strip rules.
- Since 1.4-foundation E4 a scenario gives the host its restriction as settings: `host.host_settings` (an `airframexr.json` object) becomes `--settings <file>`, read as an installed host reads `config\airframexr.json`; the lab flags `--fov-override` / `--fov-scale` / `--fov-ceiling` are gone. `e2e_fov_override_live` checks that a live `fov_override` line is ignored (event `command_ignored`, check `host_events`). `e2e_fov_restrict`, `e2e_fov_override`, `e2e_fov_from_settings` (the whole chain of a user's choice: the GUI's own `UserFovStore.Apply` writes the portable folder's `config\airframexr.json` through `uitest.exe --fov-apply-to`, the host reads it at its start, the game gets exactly the tangents; needs the package and `uitest.exe`; PASS 2026-11-03 on the mock headset, never with a real one), `e2e_fov_restrict_quality_half` / `_full` (render quality 0.5 / 1, `checks.fov_restrict.quality`), `e2e_fov_restrict_none`: the field of view the game is told (Advanced picture and FOV settings, shim `fovScale`). The probe app logs what UEVR reads (the four tangents per eye from `xrLocateViews`, the recommended size) and `checks.fov_restrict` compares them with the headset's views (`views_config` event) and the restriction (`scale` in percent for the lab flag `--fov-scale`, `override` in tangents for `--fov-override`), then samples the decoded stream: the trimmed margins black, the picture just inside them. `_live` sends the override as the streamer does (`fov_override on o i u l` on the host's stdin, `host.gui`; the host must log one `fov_restrict` event), `_none` is the 100 % control with all the probe's checks.
  OVR runtime; the shim composes the app's layers into a side-by-side texture shared with `alvr_host --shim`, which encodes it with
  NVENC and streams it to the mock client. Checks: the app's per-frame counter and an sRGB gray patch come out of the decoded
  stream, the head pose the app received equals the yaw the client sent for that frame's timestamp, plus all stream checks.
- `e2e_openxr_input`: controllers: scripted Touch input and poses from the client must equal what the app reads; the app's haptics must reach the client.
- `e2e_green_idle` / `e2e_app_lifecycle`: pure green when no app runs; green -> app -> green when an app starts and exits.
- `e2e_openxr_foveated`: the user's real settings (3552x3200 per eye, foveation on): encoded size must equal ALVR's layout (independent Python
  port of `FFR.cpp`) and the stamp is read back at the positions that port derives from the compress shader.
- `e2e_daemon_reconnect`: one `--daemon` host process serves a headset session, a disconnect, and a second session.
- `e2e_input_released_on_disconnect` (2.0.4): the mock headset leaves holding a trigger, a grip, a button and a stick while the OpenXR app
  goes on; the app's last 90 frames must read the six inputs at rest (`checks.input_released`; 2.0.3 fails it).
- `e2e_slots_returned_at_stop` (2.0.4): the host stops while the app goes on for another 25 s; the shim's periodic lines written with the
  host gone (no host clock event in their 900 frames) must say `host busy mask 0x0` (`checks.slots_returned`): the slots the host held at
  its stop were given back.
- `e2e_views_own_box`, `e2e_views_box_keeps_own` (2.0.5): the host's views file (`host_cfg/airframexr_views.json`, seeded with
  `host.host_views`, fetched as `host_views_final.json`) keeps the headset's own box (`own_fov_tan`) apart from the box a restriction sent
  (`sent_box`); a game that starts before the headset's views (mock `--views-delay-ms 4000`) is given the own box, not the restriction's
  (`checks.views_file`; 2.0.4 fails both). `e2e_full_frame_legacy_qp_map` (2.0.5): Full frame with a leftover `video.qp_map: true` in
  `airframexr.json` must encode without a QP map.
- `trace_complete` (2.0.5, in `e2e_baseline`, `e2e_fg_neural_small`, `e2e_installed_layout`): no measurement row dropped or lost by the
  host's trace writer (`encoder_stats.trace_gaps` absent).
- `optional/e2e_baseline_p3`, `optional/e2e_benchmark_network_p3` (2026-12-18): the same with `AIRFRAMEXR_NVENC_PRESET=3`, run paired with
  the P4 originals to read what the preset costs on a GPU (the 3080 Ti Laptop's encode moved at 2.0.3, when P4 became the default).
- `e2e_avp_late_views`: the user's session with the mock behaving like the stock visionOS client in its immersive space
  (`--views-after-first-frame`: ViewsConfig only after the first decoded frame). Also checks game-audio capture started, pose-matched
  frame timestamps and the async submit mode.
- `e2e_installed_layout`: the portable folder `out\dist\AirFrameXR` copied as a user unzips it; host with `--install-dir --debug`, app against
  only its manifest; checks the general log's key lines and the debug session files.
- `e2e_benchmark_network`: `--benchmark-network 100,200` to the mock client: steps must reach their target bitrate at >= 80 fps.
- `e2e_heavy_app_async` (and `optional/e2e_heavy_app_sync`, `OVRSHIM_SYNC_SUBMIT=1`): xr_probe with a synthetic CPU + GPU load per
  frame (`XR_PROBE_CPU_MS`, `XR_PROBE_GPU_COPIES`) that only fits 90 Hz when the app's CPU and GPU work overlap; laptop: 93.5 vs 65.4 fps.
- `e2e_modsim_fix_off`, `e2e_modsim_fix_on`, `e2e_modsim_nodup_fix_on` (2026-10-28): `xr_modsim` (tools/probe/xr_modsim.cpp) mimics the frame loop of a VR mod measured in the field
  (acbfvr, alternate-eye rendering): the render thread waits and begins on every second engine frame, a worker thread (one of a pool of 9, a single thread after `MODSIM_SWITCH_S`)
  draws and ends the frame and then runs a second wait / begin / end that resubmits the same layers, so every real frame is submitted twice. Frame generation at half rate.
  Knob off: nothing is dropped, the second wait is paced like any other (22.5 real fps on the laptop, the behavior of before); knob on (`drop_duplicate_frames`): every duplicate
  dropped, the second wait returns at once, real frames paced alone (45 real fps, spacing stdev 0.7 ms); knob on with a game that does not resubmit (`MODSIM_DUP=0`): the fix does not act.
  The app's own event CSV (`modsim.csv`) and the shim's pacing line (`duplicate frames seen N dropped M (pacing fix on|off, free waits K)`) are what the checks read.
- Frame-identity matrix (`scenarios/identity/`, `python3 harness/run.py identity [names]`, not part of `all`; plan: `docs/PLAN_UNIVERSAL_OPENXR.md`): `xr_modsim` call
  shapes (`MODSIM_ARRAY`, `MODSIM_MSAA`, `MODSIM_DUP_RELEASE`, `MODSIM_QUAD`, `MODSIM_PAUSE_S`, `MODSIM_OFXR`) with the app's truth per submit in `modsim.csv`
  (`rel` images released since the previous submit, `new_pic`, `same_pose`). Check `identity` (`lib.analyse_identity`, in `lib_analyse.py`): `identity_signal_matches_app` (VDXR's
  "resubmitted with no new picture" count equals the app's no-release submits over the same frames: the fork's signal is exact), `identity_shape.*` (the run
  produced its shape), `identity_no_new_picture_dropped`, `identity_true_dups_freed` (since 2026-11-24; was `identity_true_dups_dropped`), `identity_waits_paced` (no spin). Some rows fail on 1.3.11 by design
  (pose-only duplicate test): that is the baseline the arms are compared with. The real OFXR layer rows (`e2e_ofxr_tokyo_*`, in `scenarios/identity/` only since the 1.5.4 cleanup, need the OFXR build in
  `C:\_ofxr\lab`, made by `tools/remote/ofxr_lab_build.ps1`; the scene `bench\littlest_tokyo.vab` must be in the root) have no app truth: VDXR's and the shim's counts only, `harness/ofxr_report.py` for the display side. Tested on synthetic runs only.
- optional: `e2e_openxr_foveated_split` (needs a GPU with >= 2 NVENC engines, e.g. the 5090) and `e2e_wslhost_hevc10_30mbps` (host in WSL, client on the builder over the real network) and
  `net_capacity_250mbps` (records what that network can carry).

## Adding a scenario
Copy a JSON file; set `source` (a `.hevc` on the builder, e.g. from `run.py build nvenc`, tools/remote/build_nvenc_test.ps1), `host`/`client` args, `checks`.
Sources are fetched into `harness/cache/` once. Regenerate streams with `python3 harness/run.py build nvenc`.

## Cross-network note
Only inbound UDP 5000 is known to be open on the WSL machine. ALVR's stream port is configurable (session `connection.stream_port`), but the
server also opens a TCP control connection to the client on the hardcoded port 9943, which the laptop firewall blocked. A real
WSL-client chain needs one open inbound TCP port plus a small patch making the control port configurable (like `loopback-client.patch`).

## An A/B between two builds: one test app, one picture (2026-11-30)
Two builds compared in the lab must run the **same** test app (`xr_probe`, built from one source for both) and show the **same** picture. The
v1.4.1 against v1.5.3 comparison (2026-11-30, the 3080 Ti, an interleaving runner kept outside the repo) first read as "1.5.3 is 8 % slower with frame generation off": the v1.4.1 worktree's
probe was older, it placed the Tokyo scene before the streamer's height calibration moved the head by 1.5 m, and the camera looked at flat sky: a
cheap picture to render and to encode (70 against 220 Mbps). With one probe source in both worktrees the two builds were equal. Before trusting an
fps, bitrate or latency gap between builds: check that the encoded bitrate is of the same order, and decode a frame of each run
(`ffmpeg -i client.hevc -vf select=eq(n\,2000) -frames:v 1 f.png`, the scenario without `no_stream_dump`) and look at it. A laptop GPU that power-caps
(`gpu.csv`, event reason `0x4`) turns the cost of the picture into fps: compare runs by their SM clock, power and the share of capped samples too (from `gpu.csv`).
`xr_probe` knobs for such comparisons: `XR_PROBE_SCENE_PASSES=n` draws the scene n times (GPU work that follows the render size, as a game's does:
the FOV profile cells), `XR_PROBE_REPLACE_EVERY_S=s` places the scene again every s seconds (a height calibration after the first placement cannot
leave it 1.5 m off).

## GPU power state matters for timing
With a light synthetic load the laptop GPU drops to P8 (NVENC clock 555 MHz vs 1560 MHz), making encodes ~3x slower. Live scenarios therefore
pass `host.gpu_keepalive: 90` (a background GPU load standing in for the compositor/game). `gpu_sample: true` records `nvidia-smi`
(p-state, clocks, encoder/decoder utilization, power) to `gpu.csv` for every run. Concurrent NVDEC decode does not slow NVENC.

## OpenXR chain details (`e2e_openxr_probe`)
- **Components:** `ovrshim/` (fork of VDXR OVRNull: `driver.cpp` = `HostDriver`, `ipc.h`/`ipc_win.h` = shared-memory contract,
  modified `ReprojectPS.hlsl`/`constantsbuffer.h`), built by `build shim` into `out\vdxr-shim` together with the VDXR dll of our fork.
  The host side is `alvr_host --shim` (`nvh_ipc_*` in `nvenc/hostlib`).
- **Swapchain shapes (2026-11-18):** `xr_probe` env `XR_PROBE_ARRAY=1` (one texture-array swapchain, view i = slice i: single-pass stereo),
  `XR_PROBE_MSAA=<n>` (n samples, VDXR resolves), `XR_PROBE_RESUBMIT=<k>` (k extra wait / begin / end cycles per frame with the same layers,
  nothing released). Scenarios `e2e_probe_array`, `e2e_probe_array_resubmit`, `e2e_probe_msaa`, optional `e2e_probe_array_inplace`. Checks:
  `eye_colors` (the right eye's background bluer than the left's at a point low in each eye: each eye shows its own image) and `vdxr_trace`
  (the shim's `app frames (VDXR)` line: `[lo, hi]` per frame for `copied_per_frame`, `unchanged_per_frame`, `released_per_frame`,
  `slices_per_frame`, `resubmit_frac`). A/B without editing scenarios: `AIRFRAMEXR_APP_RUNTIME=<folder under the root>` (another
  VDXR + shim), `AIRFRAMEXR_VDXR_COMMIT=<hash>` / `AIRFRAMEXR_VDXR_UNPATCHED=1` for `build vdxr`. Run order: `docs/PLAN_VDXR_FORK_LAB.md`.
- **Process model:** host, client and app are separate processes. The host and the app are both started as non-elevated scheduled
  tasks in the interactive session (`topology.host_launch: "interactive"`): the OpenXR loader ignores `XR_RUNTIME_JSON` for elevated
  processes, and D3D shared textures do not cross Windows sessions. The IPC objects use the `Global\` namespace (fallback: local).
- **Frame timestamp contract:** the shim remembers the client tracking timestamp of the head pose the app last read and attaches it to the
  frame it composes; the host sends the frame with that timestamp (what the client echoes back).

## Pacing checks
`checks.pacing` (scenarios `e2e_baseline`, `e2e_openxr_probe`): client arrival spacing of the app's frames after `warmup_frames` (`client_p99_ms`, `max_late_frac` = share of gaps over 1.5 periods), and the host's own `pacing` report (`vsync_p99_ms`, `vsync_max_ms`, `intake_p99_ms`). The counter check pairs received frames with host rows in order (the host may skip frame numbers) and needs a constant counter offset. On a laptop GPU (the run records the GPU name in `rig.txt`) `harness/rigs.json` replaces the scenario's `client_p99_ms`, `max_late_frac` and `intake_p99_ms` with that rig's ceilings: the same laptop measured p99 about 14 ms and 0 % late on 2026-10-08/09 and about 22 ms and 2-3 % late on 2026-10-27, so they are a ceiling for the present state, not a target. Rewritten 2026-10-27: `e2e_openxr_probe` runs 1800 frames (about 20 s, warm-up 150: the GPU's wake-up ramp) so a rate means something (one late frame was 0.3 % of the old 370). Hard guards, the same on every rig: `max_gap_periods` (2.6: at most one skipped slot, never a stall), `p50_tolerance` (the typical gap is the display period within 3 %), `max_late_run` (2: three late frames in a row is a hitch), `max_drift_ms` (the pipeline latency of the last third within 4 ms of the first third's: a queue only grows; measured since 2026-11-24 on the host-to-client transit, the host's boundary pick to the client's arrival paired by timestamp: the latency against the pose timestamp flips by about a display period for seconds at a time, with the host's phase lock on or off, and failed the check in about one lab run in four while the transit stayed flat; that figure stays in the report as `latency_drift_pose_ms`). The one machine-dependent number is `max_late_frac`, with a per-rig ceiling in `rigs.json`. `rigs.json` also holds a slower GPU's own frame generation baseline per scenario (`fg`: `min_stream_fps_frac`, and `max_neural_ms`, the neural run's GPU time, check `fg_neural_ms`): the RTX 3080 Ti Laptop does not hold x2 / x3 with the neural synthesis at the lab's 1760x1600 eye (2026-11-24: 65 and 55.9 fps, 7.7 and 10.0 ms a run, against 1.2-1.8 ms on the 5090), so on that rig those scenarios check the observed values with a margin (90 % of the stream fps, 115 % of the run time) instead of 0.95 of the display rate. `pacing_late_attribution` prints the skipped slots at the client and at the host's send: equal = made before the encoder (the app or the boundary pick had nothing ready), more at the client = the network or the client added them.


## Follow-the-frames / follow-the-pose / SteamVR baseline (2026-10-11)
- `python3 harness/run.py pacing <scenario>` then `python3 harness/frames.py <results dir>`: per-frame join of the whole chain (needs a debug build, see docs/DEVELOPMENT.md); scenarios in `scenarios/pacing/exp/` (`ftf_*`, `replay_*`).
- Replay of recorded real head traces (`harness/fixtures/headtraces/*.csv`, cut with `tools/make_headtrace.py`) with `client.replay` + `client.real_views` in a scenario; the hop table in frames.py shows every pose hop.
- `python3 harness/steamvr_baseline.py <trace> --seconds 60`: stock ALVR + SteamVR + the probe + the mock client replaying the trace (needs stock ALVR and SteamVR installed; paths at the top of the script);
  `python3 harness/pose_compare.py <dir>` and `python3 harness/stamp_check.py <dir>` analyse it (and our own replay runs) the same way.
- `python3 harness/steamvr_hmd.py`: the same on a real headset. `python3 harness/live.py run harness/live_variants.json --only probe_light_pred100` runs the probe through our chain on the real headset.

## Frame generation pacing

The [2.0.8 pacing lab](../docs/PLAN_2_0_8.md) covers Edge on both GPUs, the optional FP8 comparison, per-frame work replay, GPU throttle timing and content age at the mock display.

## simrig

`harness/simrig/`: make_profile.py (timing profiles from a real session), judge.py (dots.csv -> verdict, `--selftest`), run_sim.py (scenarios on the PC). See docs/DEVELOPMENT.md.

## Lab overview: what each piece is

Moved here from the top-level README (2026-10-28). The story of why the lab exists is in the README; this is the lookup table.

| piece | what it is | where |
|---|---|---|
| **Fake game** | `xr_probe`, a real OpenXR app with knobs: frame time as a range (`XR_PROBE_LOAD=fps:40:50`, `jitter:30`, `ramp`, `burst`), CPU and GPU cost separately (`XR_PROBE_CPU_MS`, `XR_PROBE_GPU_COPIES`), a world-fixed ring of markers for the head-rotation judge, a marker moving at a known speed for the motion judge, on the game clock or the wall clock | `tools/probe/xr_probe.cpp` |
| **Fake headset** | the simrig (`cargo feature simrig`): a synthetic head, still or turning, that sends tracking with the timing imperfections of a *recorded* real session (tick jitter, bunching, prediction noise), and a viewer (`simviewer`) that displays what the headset would, reprojection included, at a chosen panel rate, waking up late the way a client does | `tools/host/src/simrig.rs`, `nvenc/hostlib/simviewer.cpp` |
| **Real-life conditions** | profiles made from recorded headset sessions: `real_games_pred0.json` (the timing of real game sessions), `real_probe_pred100.json` (the client's 100 ms prediction noise); the ideal profile is the null case that must be clean or the rig itself is wrong | `harness/simrig/profiles`, `make_profile.py` |
| **Judge** | from what the viewer displayed, not from host counters: the head-rotation residual against the analytic view of the ring (rms, p99, high-frequency part, stereo disparity) gives **CLEAN / TREMBLE** (0.04 deg hf, about 0.7 px on a Vision Pro); the moving marker's world angle per display tick (frozen periods, gaps the host did not fill, step regularity) gives **SMOOTH / JUDDER**. A self-test injects wrong poses and must say TREMBLE | `harness/simrig/judge.py` |
| **Scenarios** | Named conditions, each a sentence long: the null cases (`ideal`, `steady`, `steady_fg`), stuttering apps with and without generation (`stutter`, `stutter_fg`, `stutter_turn_fg`), each rate (`third`, `stutter_third`, `third_slow`), GPU-bound apps (`gpu`, `gpu_fg`, `gpu_fg_spikes`), the judge's own trap (`inject`). `run_sim.py list` prints them with what each expects | `harness/simrig/run_sim.py` |
| **Live harness** | the same loop on the real headset, unattended: build on the PC from the working tree, deploy, start the host and a game or the synthetic source, stream N seconds, fetch the debug session, score it; A/B variant files; a baseline run against stock SteamVR + ALVR on the same rig | `harness/live.py`, `live_variants.json`, `baseline.py`, `stock.py` |
| **Session logs** | with the launcher's debug tick: every host event (`host_events.jsonl`, 2-second encoder windows with the pipeline's counters), the headset's per-frame statistics (`client_frames.csv`), the shim's per-frame trace, the GPU's clocks and power state (`gpu.csv`); the analyses in `docs/PERFORMANCE_FINDINGS.md` are joins over these | `logs\debug\<session>` |
| **Benchmarks and probes** | the headless encoder quality sweep and the network bench behind the setup wizard, the wizard's own end-to-end test (the NVENC split-frame probe and the D3D11/D3D12 interop test of 2026-10 were removed in the 1.5.4 cleanup: the split rules are checked by `optional/e2e_split_rules_*`) | `harness/run.py`, `wizard_e2e.py` |
| **Stability harness** | fault injection and soaks on the real chain (host, shim, fake game, mock headset): the headset's tracking silent for 5 or 30 s, the host or the headset frozen, 15 reconnects, the streamer window not reading the host's output, VRAM and RAM squeezed to what a smaller PC has, and a seeded soak of plausible events (settings, generation toggles, blackouts, audio device changes); a judge reads stalls and memory growth per process. Slow (about 90 minutes for the suite, hours for a soak), so it is **optional**: run it on major changes, not on every build | `harness/stability/` (`python3 harness/stability/run_stability.py list`), harness/README.md |
| **Fake visionOS client** | the visionOS app's own protocol layer (`EventHandler.swift`, compiled on Linux) against a scripted streamer and a model of its render loop: idle to game, stalls, a choking game, fps drops, encoder rebuild, restarts, a dying decoder, background reports, with ThreadSanitizer on demand. Minutes, local, no Mac or headset | `python3 harness/stability/run_stability.py client [--tsan]`, `tools/protocol-harness/` in the client fork, [visionOS client simulation](#visionos-client-simulation-protocol-harness-2026-11-02) |
| **GUI matrix** | every window and wizard page at 1080p / 1440p / 4K x 100-200 % Windows scale (and each translation at 1080p), audited for fit, clipping, overlap and cut-off text, with a screenshot per case | `harness/ui_matrix.py`, `tools/gui/UiTest.cs` |
| **Desktop mirror** | 7 desktop shapes x SDR / HDR (3 SDR-white levels) rendered on the GPU: colours, placement, cursor size; the input maths (including the left / right hand-over of the beam) as unit tests; the app through the whole chain with scripted controllers (right-handed: `e2e_mirror`; the left trigger takes the beam: `e2e_mirror_left`); real-desktop screenshots of both hands | `harness/mirror_check.py`, `tools/probe/desktop_probe.cpp`, `tools/mirrordesktop/`; `e2e_mirror`, `e2e_mirror_left`; `harness/mirror_screenshot.py --real` |
| **Pipeline model** | the launcher's port of the geometry oracle (`tools/gui/PipelineModel.cs`: stage sizes, foveal band, strips, warnings) against the Python oracle over a grid of restriction, render quality, foveation, resolution, split mode, preset and engine count | `pipeline_model_check.py` |
| **Stream sized to the visible window** | the chain with the stream frame shrunk to the calibrated rectangle at constant pixels per degree (the plan of docs/FOV_PIPELINE_OPTIM.md): negotiation, ALVR's foveated layout at the new size, the picture through the decoded stream, pacing, stage timings; the geometry oracle for sizes, encoded frames and the foveation's full-density band in degrees, with the re-anchored foveation parameters; the encode-cost curve by size (`bench-quality --eye`) and the generation cost by size (`fg_judge.py --eye`) | `e2e_fov_stream_r`, `fov_stream_geometry.py`, `run.py bench-quality full --eye WxH`, `fg_judge.py --eye WxH` |
| **Field of view the game is told** | what an OpenXR app receives at startup against what the headset declared and what was asked: the probe app logs what UEVR reads (the four tangents per eye from `xrLocateViews`, the recommended image size); the checks compare them with the headset's views, then sample the decoded stream (the trimmed margin black, the picture just inside it). Unrestricted control (nothing differs from 1.0), a restriction in percent (lab flag), an override in tangents (lab flag and as the streamer sends it on the host's stdin); the streamer forwards a change once and never repeats it (render quality included, as the fifth value); the render quality slider at 0.5 and 1 (the recommended size lands halfway and at the stream's eye size, the tangents, margin and picture unchanged), and its Advanced-window row in the GUI matrix at every resolution and scale; the headset profile's measured-window button (the shipped Vision Pro profile reproduces the documented row, the click fills the fields and the slider and saves) | `e2e_fov_restrict_none`, `e2e_fov_restrict`, `e2e_fov_override`, `e2e_fov_override_live`, `e2e_fov_restrict_quality_half` / `_full`, `ui_matrix.py` (`advanced-switches-fov-quality`, `advanced-switches-fov-profile`), `fov_profile_check.py`, `streamer_events.py` (`fov_forward`), host unit tests (`vision::fov_scale_from`) |
| **Frame generation judge** | the generated frame against the frame the scene really has there: the animated benchmark scene is rendered at two times (the pair a half-rate game delivers) and at the midpoint (the ground truth); each synthesis (edge; neural with `AIRFRAMEXR_FG_JUDGE_NEURAL=1`) generates the midpoint (or x3's 1/3 and 2/3 with `--t`) with the streamer's own generator; PSNR / SSIM over the frame, in the moving region and on its boundary band, edge energy in excess (double images) or in deficit (blur), holding and blending as references, scene / head / both motion at several speeds and rates, paired statistics with standard errors, picture montages. First run (2026-10-26): edge +2.0 dB over classic (sharper in 63 of 63 cases), edge against edge-blend a tie: the reason both were removed in 1.5.0 | `harness/fg_judge.py`, `tools/host/src/fg_judge.rs`, [docs/FRAME_GENERATION_JUDGE.md](../docs/FRAME_GENERATION_JUDGE.md) |
| **Encoder A/B** | the quality benchmark as the judge of an encoder setting: the same sweep with the foveal QP map off and on, at several bitrates and a Quest-class eye size (centre / periphery / weighted PSNR, encode time, produced bitrate); the Encoding radio buttons of the settings window exclude each other | `harness/qpmap_ab.py`, `run.py bench-quality --qp on\|off --eye WxH --mbps N`, `harness/encoding_radios_check.py`; the encoder's own options (tuning, multi-pass, AQ mode, reference frames, weighted prediction, a faster preset with two passes) read at equal encode time under four camera motions, judged offline on the decoded streams against the encoder's input (XPSNR, VMAF, SSIM, PSNR and its worst 5 %, temporal PSNR, detail kept), each metric first checked against the owner's eye (spatial AQ clearer than temporal, AQ on better than off), stills and side-by-side clips for the eye: `harness/nvenc_sweep.py [WxH] [mbps]` (lab, perf-lab-201; ffmpeg with libvmaf and numpy in WSL) |
| **Calibration scene** (the mouse, 2.0.1; docs/PLAN_CALIBRATION_UI.md) | the interaction (`tools/probe/fit_model.h`: the lit line from the pointer's direction, drag, click-click, the right click's reset, corner lines that keep their place when an edge moves, the eyes, the Enter guards) as unit tests on Linux; the scene through the whole chain with a scripted mouse (`XR_PROBE_KEYS`: `move <dx> <dy>` in tangents, `ldown`, `lup`, `click`, `rclick`, `space`, `esc`): `e2e_fov_tool_mask` (both eyes' edges and corner lines end where the script put them, every gesture's event), `e2e_fov_tool_fit` (the same, and the stream: the pointer at the view axis, the other eye black, a held line green, "Saved" inside 12 degrees); the expectations are `fit_model_test --script`'s for the same keys. The window's capture screen and the real mouse are not covered | `g++ -std=c++17 tools/probe/fit_model_test.cpp && ./a.out`, `e2e_fov_tool_mask`, `e2e_fov_tool_fit` |
| **Frame generation cost** (2026-11-20: users saw generation slow down with 1.4's presets) | the host's `fg_perf` windows (`analyse_fg`): the generator ran clean (`fg_clean`), generated its share (`fg_synth_share`, half rate: 0.4-0.6), held the display rate (`fg_holds_display_rate`, `min_stream_fps_frac`), what one output pass costs per Mpx (`fg_synth_ms_per_mpx`: it follows the pixels, 0.043-0.05 ms on the 3080 Ti laptop) and the information record `fg_cost` (motion search per game frame, output pass, GPU ms per second). `optional/e2e_fg_size_{13,performance,balanced,sharp}`: the same run at 1.3's sizing and at each 1.4 preset with its compiled foveation (1888x1696, 1952x1760, 2624x2368, 3648x3200 per eye); `harness/fg_size_report.py` puts the game, the encoder (with generation on it encodes every display slot) and the generator side by side | `e2e_fg_latency`, `e2e_fov_stream_r_fg`, `optional/e2e_fg_size_*`, `harness/fg_size_report.py` |
| **Neural frame generation** (1.4.2) | the network alone against PyTorch (`rife/check_rife_cuda.py`), the judge's neural generator (reference results: docs/FRAME_GENERATION_JUDGE.md), and the streamer path: `e2e_fg_neural` (x2) and `e2e_fg_neural_13` (x3, outputs at 1/3 and 2/3) pin the synthesis to `neural` and check `fg_neural` (on, 0 failures, at least 90 % of the generated outputs composed from the fields); `e2e_fg_edge` (x2) pins the fallback, `edge`, with the same stream checks and no neural one. `rife/t_linearity.py`: where the network puts the content for each asked time (the measurement behind 1.5.0's fixed fractions). Built by `run.py build neural` (`tools/remote/build_neural.ps1` -> `nvenc/rife/build.ps1`: the CUDA toolkit 13.5, Visual Studio and Python 3 on the builder); the package fails without `bin\neural` | `check_rife_cuda.py`, `t_linearity.py`, `fg_judge.py --env AIRFRAMEXR_FG_JUDGE_NEURAL=1 [--t ..]`, `e2e_fg_neural`, `e2e_fg_neural_13`, `e2e_fg_edge` |
| **Stick turns** (2026-11-20, lab switch `AIRFRAMEXR_FG_CAM_TURN`) | the probe turns the scene like a game's right stick (`XR_PROBE_STICK_TURN=<deg/s>:<turn s>:<still s>`: +rate, still, -rate, +rate, still), the head pose does not carry it; off / on at 41 fps, x3 (2/3 until 1.5.0), 100 Hz; read the host log's `frame generation camera turn:` lines. Picture quality: `harness/fg_judge.py --pans 60,120,180,270 --pan-warm 3 --env AIRFRAMEXR_FG_CAM_TURN=1` | `optional/e2e_fg_stick_turn_{off,on}`, `optional/e2e_fg_cam_turn_on` |
| **Encoder mask** (1.4-foundation F1/F2) | the mask of the profile in force reaches the encoder: `e2e_qpmap_mask` (host `encode_mask`, the probe's fovgrid scene) checks the C++ QP map against the Python port with the mask (`qp_map_expected(mask=...)`), the engine's hidden block count against the oracle's (`checks.qpmap.mask_min_hidden_share`) and that the hidden blocks still carry the picture with the fill off; `e2e_qpmap_mask_fill` (`mask_fill`) that they decode black; `harness/mask_compile_check.py` (no builder: the real SessionCompiler through `uitest.exe`) that the compile writes the mask the Python port of `FovMask.Polygon` + `MaskEncoding.ToUv` gives, and none without foveation, without a mask or with the restriction changed by hand | `e2e_qpmap_mask`, `e2e_qpmap_mask_fill`, `harness/mask_compile_check.py` |
| **Audio chain** | the streamer, the mock headset and the Littlest Tokyo scene (it plays music): in process-loopback mode the default output stays untouched and the headset's process plays what the host captured; in cable mode the cable is the default and carries the music; the PC speakers are muted (checked on the endpoint and, in a quiet room, with the builder's microphone against an unmuted control); the streamer exits when its window closes and everything is restored | `harness/audio_chain_check.py [--device]` |
| **Audio routing (cable path)** | defaults, mute, 100 % and the 2 ch / 48 kHz format, a default stolen while running, a named device, no cable, crash recovery | `harness/audio_route_check.py` |
| **Audio probes** | process loopback independent of mute, volume and the device's own format; an elevated player heard by a normal process | `harness/process_loopback_probe.py`, `harness/elevated_audio_check.py` (accept the UAC prompt) |
| **Firewall review** | the rule analysis against real throwaway rules, and the `.bat` | `harness/firewall_check.py` |
| **Compile checks from WSL** | host, shim and C++ checked without the Windows builder | `tools/wsl/check_host.sh`, `check_cpp.sh`, `check_gui.sh` |

How it is used: `python3 harness/simrig/run_sim.py build` once, then `run <scenario> --seconds 40`; results land in `harness/results/<UTC>_simrig_<name>/`
with the verdict JSON, the viewer's CSVs and the host's debug session. `docs/DEVELOPMENT.md` has the full recipe, the builder setup and the
profiles (`AIRFRAMEXR_PROFILE`) that point the harness at your PC.

**Debug and release builds (the telemetry flavour).** The per-frame traces the lab needs cost CPU on every frame, so they are a compile-time
flag. A **debug build** (the default of `python3 harness/run.py build ...`) keeps them: the shim's per-frame trace (`shim_frames.csv`: pose
read, head-sample arrival, release, submit, publish), the host's frame fates and sent-frame CSVs, the audio-capture trace and a scheduler
probe, written into a debug session folder when debug logging is on. The frame-by-frame analysis (`harness/frames.py`), the pacing and
judder scenarios and the simrig need them. A **release build** (`--release`: cargo `--no-default-features`, the shim compiled with
`AIRFRAMEXR_RELEASE`) compiles them out; the periodic statistics behind Game history, Diagnose and its suggestions stay in both. Build one
with `python3 harness/run.py build host shim gui package` (debug) or `... package --release` (release; what a public release uses);
`build.ps1` is the other way round (release by default, `debug` as a target). A debug package says so: its zip name ends in `-debug` and
the windows show "(debug build)" after the version. New per-frame telemetry must sit behind the flag (`docs/DEVELOPMENT.md`).
