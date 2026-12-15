# Plan: AirFrameXR 2.0.3

Status: **built, being tested** (2026-12-15), the release after 2.0.2. Branch `2.0.3` from `origin/main` (v2.0.2 + docs), with the lab commits of `perf-p3p4` carried
over (owner, 2026-12-14: next builds from 2.0.2, the NVENC lab work ships in 2.0.3). This page is the list and the order; each item's detail lives in
the document it names (a fact lives in one place). Owner decisions are marked **[owner]**.

## 1. What 2.0.3 carries

| # | Item | Detail | State |
|---|---|---|---|
| 1 | **One generic NVENC encoder, HEVC and AV1**, built once per streamer session; `openvr_config` out of the host, the GUI and the harness | `docs/PLAN_CODEC_GENERIC_ENCODER.md` (steps 1-4) | **built** (steps 1-2): HEVC byte-identical, the 3080 Ti's lab passes, AV1 BLOCKED there by design; owed: AV1 on the 5090, headsets (docs/progress.md) |
| 2 | **Encoding and foveation** in Settings: codec HEVC / AV1; foveation Warp / QP map / **Full frame**; the line saying that Warp and QP map are computed from the headset's mask profile | `PLAN_CODEC_GENERIC_ENCODER.md` section 5 | **built** (owner's labels; seven languages, widths checked); the wizard proposes the codec; **not built**: the wizard's QP-map proposal (needs its encoder test on the whole frame) |
| 3 | **NVENC preset P4 by default** (env `AIRFRAMEXR_NVENC_PRESET=3` for the old one) | `perf-p3p4` 9b2c8b3, carried; `docs/PERFORMANCE_FINDINGS.md` gets the 5090 numbers | carried; P4 + unidirectional B decoded by the Vision Pro and the Quest 3 (2026-12-14, ~35 min) |
| 4 | **HEVC unidirectional B-frames** (`video.hevc_unidir_b`, off; env `AIRFRAMEXR_NVENC_UNIDIR_B` kept) | `perf-p3p4` 47c4a61 / 5508594 / 9b2c8b3 | **built** as a box in Encoding and foveation (owner 2026-12-15: an option, not a default); live: +3.5 ms encode on the 3080 Ti (+38 %), +0.4 to 0.5 ms on the 5090 (2026-12-14 runs) |
| 5 | **Steam Frame d-pad, View and bumpers**, the VDXR way and generic | `docs/PLAN_CONTROLLER_DPAD.md`, amended in section 2 below | **built** (`eaf6a28`: IPC 42, `controllers.rs`, the shim's HmdModel, the lab's `e2e_dpad_frame` / `e2e_dpad_other_client`); owed: a Frame tester |
| 6 | **The game's GPU time from VDXR** (`AppGpuTime`) to the host, for the VR guard's GPU-bound selector | `docs/IDEAS_FROM_OTHER_STREAMERS.md` section 7 (branch `docs-vd-ideas`) | **built** (VDXR fork `6364782`, pushed with the owner's go and pinned; the host's windows and run record); the guard's selector rule waits for the records |
| 7 | **Desktop mirror logging**: the per-event input lines (button, click, double click, arrow, scroll, hand switch, controller confirmed) at DEBUG; who holds the pointer and the recentre stay INFO; `--input-log` unchanged | branch `mirror-log-levels` 4b3adf1 (from v2.0.2) | carried on `2.0.3` (0bad559) |
| 8 | **The GUI builds on a remote builder again** (broken since 2.0.2) | section 3 below | **done**: a fresh root on the 3080 Ti set up and built the GUI (2026-12-15) |
| 9 | **The harness follows**: the codec axis, the per-session stream, no `openvr_config`, Full frame, the i18n build and pages | `PLAN_CODEC_GENERIC_ENCODER.md` section 6 + section 4 below | **done** for the generic encoder, `openvr_config`, Full frame, the codec, the d-pad; `ui_matrix --langs` run on the 3080 Ti (no new finding) |
| 10 | **Docs**: the Virtual Desktop survey and the lab plan step 5; `docs/progress.md` brought up to date with the lab of 2026-12-11 to 12-15 | branch `docs-vd-ideas` (3c79f0c, 54fb634); section 5 below | VD docs carried on `2.0.3` (fd4ed51, 7def715); progress.md to write |
| 11 | **Lab tools carried** (off by default or harness only): the per-output trace, the quality bench's `nvenc` / `av1` / `qpcal` plans and motions, the follow-the-frame tools | `perf-p3p4`, `perf-lab-201` 712ebbc | carried on `2.0.3`; the early hand-over switch (`AIRFRAMEXR_FG_EARLY_INGEST`) **removed** 2026-12-15 (owner: the code must stay elegant and maintainable; it gained only on the streamer side, `docs/PERFORMANCE_FINDINGS.md`) |

Not in 2.0.3: the x3 early hand-over variant (`AIRFRAMEXR_FG_X3_EARLY`): **removed** by the owner 2026-12-15 after the 3080 Ti A/B at 1K / 60 Hz
(-1.9 ms on the encode median only together with the early ingest, nothing at the headset; `docs/PERFORMANCE_FINDINGS.md`), reverted on
`perf-lab-201`; the wrapper's NVENC call
trace of 2026-12-14 (a patch in `openxr-sweep/harness/results/temp_trace_switches_2026-12-14.patch`; the generalised encoder logs its own setup at
DEBUG instead); Steam Frame AV1 (parked); no `session.json` (after 2.0.3).

Known open, not planned for 2.0.3: the wizard's audio test on a first Quest pairing ("silence during the scene test" while the scene played on the
PC speakers, 2026-12-14 21:12, not diagnosed); hand posture reversed; the wizard's proposals and tests inconsistent with the encode profile.

## 2. Steam Frame d-pad: the VDXR way, and generic (amends `docs/PLAN_CONTROLLER_DPAD.md`)

The design of `PLAN_CONTROLLER_DPAD.md` stands (owner 2026-12-13; 2026-12-15: "in a VDXR compliant way and with genericity, d-pads will become
mainstream"):
- **VDXR compliant**: games see the d-pad through VDXR's own Steam Frame controller profile (`/interaction_profiles/valve/frame_controller_valve`,
  switched on by `HmdModel` 12) and LibOVR's standard Xbox d-pad bits (`ovrButton_Up` / `Down` / `Left` / `Right`, View = `ovrButton_Back`, bumpers =
  `ovrButton_LShoulder` / `RShoulder`). No VDXR change; a game that suggested only Touch bindings keeps Touch.
- **Generic inputs**: the seven paths (`/user/hand/*/input/dpad_*/click`, `view/click`, `bumper/click`) are carried for **every** client that sends
  them, not only the Frame: the ALVR pass-through mappings, the host's click bits and the shim's LibOVR bits do not look at the headset.
- **Generic controller model** (instead of the plan's display-name check): one table maps what the connected client reports to VDXR's `HmdModel`
  (`controllerModel` in the IPC): `Steam Frame` -> 12 today, every other client 0 (Touch). A new controller with a d-pad is one row (its VDXR model, or
  0 with the d-pad bits still carried), never a new code path. Its key is the client's display name until ALVR v20's handshake carries the controller
  profile (the plan's section 7); the table is the one place to change then.
- **One IPC version for 2.0.3**: v42 carries the d-pad click bits and `controllerModel` (this item) **and** the game's GPU time (item 6). Host and shim
  of different versions refuse each other, so they ship together, once.
- Tests: the plan's section 6, plus the mock client sending the seven IDs with another display name (the bits must arrive, `controllerModel` stays 0).

## 3. The GUI on a remote builder (broken since 2.0.2)

`tools/remote/build_gui.ps1` compiles the window's texts with `i18n_resources.ps1` from its own folder (`$PSScriptRoot`), but `tools/builder.sh ps`
uploads beside a script only `vs.ps1` and `version.ps1`: on a builder over ssh the helper is missing (`CommandNotFoundException`), no `.resources`
are made and `AirFrameXR.exe` fails (`CS1566 ... out\gui\i18n\Strings.resources`). 2.0.2 was built on the laptop, which runs the scripts from the
checkout, so it never showed; the fresh 5090 root `vision-alvr-203` showed it on 2026-12-15. Fix: `i18n_resources.ps1` in `builder.sh`'s helper list
(or uploaded by `run.py build gui` with the sources), and `build_manifest_check.py` checks that every script a stage script calls from
`$PSScriptRoot` reaches the builder.

## 4. The harness for 2.0.3

- **The generic encoder** (`PLAN_CODEC_GENERIC_ENCODER.md` section 6): the codec axis, the mock client's `--av1` recorded from the key frame, the
  stream helpers, the QP-map oracle from `nvenc_config`, the FFI layout guard, the refusal scenarios, `e2e_full_frame`, AV1 fixtures (made on the 5090
  2026-12-15: `openxr-sweep/harness/results/20261215_av1_fixtures_5090/`), AV1 file replay on the 3080 Ti.
- **No `openvr_config`**: the ~180 scenarios that set it rewritten by a script to `session_settings` (section 4.6 of the codec plan); `e2e_stale_cache`
  goes.
- **i18n (2.0.2)**: `run.py build gui` and `run.py setup` pass on a fresh remote root (section 3); `ui_matrix.py --langs` run on a builder (owed since
  2.0.2: only the laptop's uitest ran); `harness/i18n_audit.py` in the release gate (no overflow); the new Settings texts (section 5 of the codec plan,
  the mask-profile line) translated in the seven languages and checked the same way.
- **The fresh root as a check**: `run.py setup` on an empty root is part of the release gate (it found the GUI bug).

## 5. `docs/progress.md`: what the lab cleared (2026-12-11 to 12-15)

Items it still lists as owed that the lab ran (memory notes, raw data in `harness/results` of the worktrees): the VDXR A/B against the old pin (3080 Ti
2026-12-14: no difference), the VRAM A/B 2.0.0 / 2.0.1 (encode, latency, fps identical), the identity suite (16 / 18; `id_gpu_over_50ms` needs
`MODSIM_GPU_COPIES` 60 on the 3080 Ti), the shipped-combination scenarios on the 5090 (`e2e_avp_tradeoff_qpmap_fg_x2` / `_x3`), the pacing suite
(12 / 12 fail on the 3080 Ti: thresholds tuned on the 5090, no baseline compared), plus the new: P3 / P4, unidirectional B, the NVENC sweep under
motion, frame generation across snap turns, follow-the-frame experiment 1 (window stays 30), AV1 (bench, Quest 3 10-bit, the chain).

## 6. Order of work

1. **Now, laptop** (builds, no NVIDIA GPU): items 7, 8, 10, 11 done 2026-12-15 (cherry-picks, the remote GUI fix); codec plan step 1 written and
   compile-checked (`tools/wsl`, the laptop's MSVC), its unit tests (`test_host.sh`).
2. **3080 Ti** (no AV1 encoder): step 1's gate (byte-identical HEVC against `vision-alvr-203`'s baseline build, the full suite), the `openvr_config`
   rewrite of the scenarios, AV1 file replay with the 5090's fixtures, the d-pad lab (mock client).
3. **5090**: step 2's AV1 scenarios and bench, the GUI's screenshots (`ui_matrix --langs`), the fresh-root setup.
4. **Headsets**: Vision Pro (HEVC, regression), Quest 3 (HEVC and AV1: the like-for-like decode run and AV1 at 250 Mbps), a Steam Frame tester (the
   d-pad, a Frame-profile game and a Touch-only one).
5. **Release**: version 2.0.3 (`tools/host/src/vision.rs`), `docs/releases/2.0.3.md`, `run.py test-zip`, the owner's go to push and publish.
