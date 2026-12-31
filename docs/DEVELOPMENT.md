# Developing AirFrameXR

AirFrameXR is built **on Windows**, with Microsoft's and NVIDIA's toolchains. Cross-compiling from Linux is not supported.
It is a personal project focused on what I run: NVIDIA GPUs (NVENC) and the Apple Vision Pro. AMD/Intel GPUs and other
headsets are out of scope; forks that adapt it are welcome.

## Prerequisites (Windows 10/11, x64)
| What | Why | How to get it |
|---|---|---|
| Git | sources, the pinned clone of VDXR | `winget install --id Git.Git -e` |
| Rust (rustup, MSVC toolchain) | the host (`alvr_host`) and ALVR's crates | `winget install --id Rustlang.Rustup -e`, then `rustup default stable-x86_64-pc-windows-msvc` |
| Visual Studio 2026 (any edition; 2022 also works), "Desktop development with C++" | MSVC, Windows SDK, MSBuild (VDXR, OVRShim, the C++ encoder library), Roslyn `csc` (GUIs) | `winget install --id Microsoft.VisualStudio.Community -e --override "--passive --wait --add Microsoft.VisualStudio.Workload.NativeDesktop --includeRecommended"` |
| CMake | the OpenXR loader (from VDXR's OpenXR SDK submodule) | `winget install --id Kitware.CMake -e` |
| LLVM (clang) | used by ALVR's build | `winget install --id LLVM.LLVM -e` |
| NuGet CLI | VDXR's NuGet packages | `winget install --id Microsoft.NuGet -e` |
| NVIDIA GPU + driver | NVENC (encoding, benchmarks, tests) | from NVIDIA: nvidia.com/drivers or the NVIDIA app (no CUDA toolkit or Video Codec SDK needed: the SDK header is vendored) |
| .NET Framework 4.8 | the two GUIs | part of Windows 10/11 |

Open a new terminal after installing so `PATH` is updated. The build scripts find the newest Visual Studio with `vswhere` (`tools/remote/vs.ps1`), whatever its edition. A builder may have an older `cmake` ahead of the winget one on its PATH (the 3080 Ti: Strawberry Perl's 3.29): Visual Studio 2026's generator needs CMake 4.2 or newer, and `vs.ps1` puts a new enough one in front. Known-good versions (`deps.lock.json`, `toolchain_builder`): Rust 1.99, CMake 4.4, clang 23.1, NuGet 7.9, MSVC 14.44,
Windows SDK 26100, NVIDIA driver 617.14 (NVENC SDK 12.2). Any NVENC GPU can build and run the tests; `AirFrameXR.exe`
only checks for an NVIDIA GPU and NVENC API >= 12.2.

## Build
```powershell
git clone https://github.com/jfbobier/AirFrameXR.git
cd AirFrameXR
powershell -ExecutionPolicy Bypass -File build.ps1              # everything: vdxr host shim mirrordesktop gui package
powershell -ExecutionPolicy Bypass -File build.ps1 host gui     # only some parts afterwards
```
- The first run checks the tools, clones VirtualDesktop-OpenXR (with its submodules) at the commit pinned
  in `deps.lock.json` into `src\` and verifies it, then builds VDXR and the OpenXR loader once
  (`tools/remote/setup_builder.ps1`). The ALVR crates are in the repository (`alvr/`): nothing to clone or patch; the first host
  build fetches the Rust crates they depend on. Measured on an RTX 3080 Ti laptop: 10 minutes with Rust crates already cached, longer
  on a first-ever Rust build or a slow connection; about 6 GB on disk. Later builds take minutes.
- Output: `out\dist\AirFrameXR\` (the portable folder) and `out\dist\AirFrameXR-<version>.zip`. Logs: `logs\build_<step>.txt`.
- `build.ps1` copies into `_tmp\` what the stage scripts read; the harness uploads the same files from `harness/build_manifest.json`. After changing
  either list: `python3 harness/build_manifest_check.py` (in WSL, no builder) fails when they differ (`harness/README.md`, Build manifest).
- Nothing outside the checkout is changed: no registry, no OpenXR runtime registration (that is the window's OpenXR runtime switch, Advanced page (`register_openxr_runtime.ps1`),
  run by hand from the built folder).
- The benchmark scene (`bench\littlest_tokyo.vab`) is generated, not committed. `build.ps1` takes it from the published release
  (SHA-256 checked); to regenerate it, `tools/bench_scene/build.sh <work dir> build/bench/littlest_tokyo.vab` (a Linux shell
  with g++, cmake and curl: downloads the pinned GLB, Draco and cgltf, checks their hashes, converts).

## Two halves: engine and app
The release is one zip, but the build has two halves so that a change to the window or to an OpenXR client does not rebuild the engine.

| Half | Targets | Needs |
|---|---|---|
| **engine** | `vdxr host shim` (+ `neural`): the Rust/ALVR host, the VDXR runtime and the OVR shim | Rust, CMake, LLVM, MSVC; slow; frozen between releases (a bugfix is the exception) |
| **app** | `mirrordesktop probe gui package`: `AirFrameXR.exe` (.NET), `xr_probe.exe` and `mirrordesktop.exe` (small C++ OpenXR clients), the zip | MSVC and the OpenXR loader library for the two C++ tools; no Rust, no VDXR or shim build, no CUDA |

```powershell
build.ps1 engine                      # build the engine; its outputs are kept in engine\ (gitignored) with the id of the sources they came from
build.ps1 app                         # the app half, packaged with that snapshot into the usual out\dist\AirFrameXR-<version>.zip
build.ps1 app --engine-from C:\path\AirFrameXR-2.0.0.zip --engine-ref v2.0.0   # no engine build at all: seed engine\ from an earlier package (or its unzipped folder) declared to be the engine of that tag
```
`build.ps1` with no target, or `host`, `shim`... as before, builds and packages as one (a build of vdxr + host + shim also writes the snapshot).

**The guard.** `engine\engine.json` records a tree id: a SHA-256 over the blob ids of the files under `alvr/`, `ovrshim/`, `nvenc/`, `tools/host/` and `deps.lock.json` (tracked or new; commit and working tree give the same id). `build.ps1 app` stops with a message when that id differs from the working tree (the engine changed: build it), when a snapshot file no longer matches its recorded SHA-256, or when the snapshot's flavour (release or debug traces) is not the one requested. `tools/remote/engine_snapshot.ps1` holds all of it. The loader library and the SDK headers (`build\oxr-sdk`, `src\VDXR\external\OpenXR-SDK`) are still made by the setup step on the first run.
Tested: the id function, seeding from a folder and from a zip, and the guard's four refusals, in a scratch repository on Windows PowerShell 5.1; the id of `v2.0.0` equals the working tree's on `2.0.1`. Not run: `build.ps1 app` end to end (this needs MSVC and the OpenXR loader, not available on the machine where it was written).

## C++ compiler and flags

The C++ binaries (VDXR runtime, shim, desktop mirror, probe) are built with Visual Studio 2026's compiler, MSVC 14.52 (toolset v145; the project files name v143, `tools/remote/vs.ps1`
overrides it). Flags: the projects' `/O2 /GL` with `/LTCG` at link, plus `/Ob3` (most aggressive inlining) and `/Gw` (whole-program global data optimization), added after the project's
options (`_CL_`, which `cl` applies last; `/O2` would reset `/Ob` to 2 otherwise). Deprecated flags (`/Og`) are not used; no `/arch:AVX2` (the zip runs on any x86-64 PC), no `/fp:fast`.
Chosen 2026-11-29 from Microsoft's documented options, **without a before/after measurement**: `harness/baseline.py` on the 5090 against a v143 build is still owed.
One known compiler bug: MSVC 14.52 stops with an internal error (C1001, access violation) when it optimizes LibOVR's `OVR_CAPIShim.c` for speed (`/Ot`, so `/O2`; `/O1`, `/Od` and `/O2 /Os`
compile). That file (shim start-up code) is built with `/Os` (`<FavorSizeOrSpeed>Size</FavorSizeOrSpeed>`, `Set-VdxrCompilerWorkaround` in `vs.ps1`); everything else keeps speed optimization.
The Rust host and ALVR's C++ (cc crate) and the neural DLL's host side (nvcc) are not touched by these flags.

## Version information of the binaries

Every program and DLL we build carries Windows version information: product name and company `AirFrameXR`, file and product version = `VERSION` in
`tools/host/src/vision.rs` (the one place that owns it), a file description, the copyright line. It is metadata only and is written at build time by
`tools/remote/version.ps1` (`builder.sh` and `build.ps1` put the version in `_tmp\afx_version.txt` before each stage): C# programs get generated assembly
attributes, native ones a generated `.rc` (plain numeric constants), `alvr_host.exe` the same from `tools/host/build.rs`, the VDXR fork DLL gets our values in
its own resource file (upstream's copyright line stays). Code signing needs it, and the CI job `collect` fails if a binary lacks it
(`.github/workflows/windows-build.yml`). To look: `(Get-Item AirFrameXR.exe).VersionInfo | Format-List *`.

## Telemetry flag (debug vs release builds)

The advanced per-frame telemetry costs CPU on every frame, so it is a compile-time flag. Release builds (what the stock package ships) drop it; the debug (telemetry) build keeps it: the
lab's and the harness's flavour, and a support tool (from 1.3 to 1.5.3 it also shipped as the Black Box, retired in 1.5.4; see ARCHITECTURE.md, "Telemetry"):

| | debug (default) | release |
|---|---|---|
| Rust host | cargo feature `telemetry` (default on) | `--no-default-features` |
| shim (C++) | `AIRFRAMEXR_TELEMETRY` defined | `AIRFRAMEXR_RELEASE` defined (undefines it) |
| harness | `python3 harness/run.py build host shim` | `python3 harness/run.py build host shim --release` (then `package`) |

What the flag covers today: the shim's per-frame trace `shim_frames.csv` (pose read, head-sample arrival, release, submit, publish) and
the pose-match diagnostics behind the 900-frame log line; the host's frame fates and sent-frame CSVs (`host_pipeline*.csv`,
`host_frames.csv`). New per-frame telemetry must sit behind it (`#ifdef AIRFRAMEXR_TELEMETRY` / `#[cfg(feature = "telemetry")]`);
counters that are a single add per frame and the periodic stats lines stay in both. `tools/wsl/check_cpp.sh` and `check_host.sh
--no-default-features` compile the release flavour (`EXTRA_DEFS="/D AIRFRAMEXR_RELEASE" bash tools/wsl/check_cpp.sh`); `tools/wsl/check_hlsl.sh`
compiles the shim's shaders with the Windows SDK's fxc through WSL interop and `tools/wsl/check_vdxr.sh [checkout]` checks the fork's VDXR
sources (syntax only, NuGet packages stubbed). The follow-the-frames
analysis (`harness/frames.py`) needs a debug build. A debug package carries `bin\flavour.txt`, its zip name ends in `-debug` and the windows show "(debug build)" after the version. The release package must stay free of telemetry, and the package test keeps checking that (the host and shim of a release package contain no telemetry file name). The Black Box programs of 1.3 to 1.5.3 (`blackbox_recorder.exe`, `blackbox_analyzer.exe`, `perfcore.dll`, `perfreport.exe`) are moved out of a package folder an older build left them in, and the bundle refuses a zip that would carry one.

## How the build fits together
- `alvr_host` (`tools/host`) and the lab's mock headset (`tools/mock_client`) are members of the Cargo workspace in `alvr/`, which holds
  the ALVR v20.14.1 crates they link (this repository's code, no longer synced with upstream: `alvr/README.md`). They are built in place
  (`tools/remote/build_host.ps1`, `build_client.ps1`); the programs are `alvr\target\release\alvr_host.exe` and `alvr_client_headless.exe`.
- The encoder C++ (`nvenc/encoder/`) came from ALVR v20.14.1 and is this repository's own code: edit it like any other file (what
  used to be build-time text patches, the 10-bit formats, the SDK 12.2 fields, split encode, the QP map, is in the sources).
  `tools/host/build.rs` compiles it with `nvenc/hostlib/` into a static library and embeds the two foveation shaders.
- A change to ALVR's Rust code is an ordinary edit in `alvr/` (what already differs from upstream: `alvr/README.md`). A crate added to that
  workspace also goes in the `workspace` target of `harness/build_manifest.json` (`harness/build_manifest_check.py` fails otherwise).
- VDXR is built from our fork at the commit pinned in `deps.lock.json` (`tools/remote/build_vdxr.ps1` checks it out in the builder's `src\VDXR` and builds it; `-Unpatched` builds stock upstream at `upstream_hash` for an A/B; what the fork changes: `docs/UPSTREAM.md`). A VDXR change is a commit on the fork's `airframexr` branch, pushed, then its hash in `deps.lock.json`; OVRShim is built from VDXR's OVRNull project
  with the files of `ovrshim/` (`build_shim.ps1`).
- GUIs: compiled with Visual Studio's Roslyn `csc` against the .NET Framework assemblies (`build_gui.ps1`), no .NET SDK.
- Package: `package.ps1` assembles `out\dist\AirFrameXR` and the zip from an explicit list of files.
- The `tools/remote/*.ps1` scripts work in `%AIRFRAMEXR_ROOT%` (set by `build.ps1` to the checkout; the harness uses
  `%USERPROFILE%\openxr`).

## Release package recipe

A release zip is built in the release flavour.

0. **A release is one public zip** (`python3 harness/bundle.py`: the release build and package, the personal package, then a debug build of the host and shim so the builder is left as the lab expects; the zips are fetched to `build/bundle/`): `AirFrameXR-<version>-streamer.zip`, the stock release package. Publish it; never the personal one, `AirFrameXR-<version>-streamer-personal.zip`, which is the owner's own. (1.5.1 to 1.5.3 also published `AirFrameXR-<version>-blackbox.zip`, the Black Box, retired in 1.5.4.) The steps below are what the bundle runs.
1. `python3 harness/run.py build vdxr neural host shim probe mirrordesktop gui package --release` (the list in `harness/bundle.py`; `build` alone is client + host only), then
   `AIRFRAMEXR_PERSONAL=1 python3 harness/run.py build package --release` for the personal zip.
2. Check the zip before publishing: `bin\flavour.txt` says release, no personal settings in the generic zip (no headset address in
   `config\airframexr.json`), the personal zip carrying its extra files and `config\user_fov_profiles.json` (from `private/personal_files/user_fov_profiles.json`; `harness/run.py package` fails a personal build when that file is missing or invalid, a generic zip ships none).
3. The zip is named after the host's `VERSION` (`tools/host/src/vision.rs`) and renamed `AirFrameXR-<tag>.zip` on upload; the release notes
   live in `docs/releases/<tag>.md` and are pushed to GitHub with `gh release edit --notes-file`.

4. **Optional, only after a major change:** the stability harness (`python3 harness/stability/run_stability.py run all`, about 90 minutes on a laptop,
   plus `run soak_tokyo --seconds 14400` for a leak verdict) on the debug flavour (`run.py build nvenc vdxr host shim probe ballast`). It is not part of
   a normal build or a normal release: run it when the frame-generation pipeline, the tracking / timestamp path, the audio capture or
   the host's threading changed, and before a release that carries such a change. A small fix needs the regular scenarios only. See harness/README.md
   (Stability harness) (the original plan is archived).

## Automated tests (optional)
The harness (`harness/`, Python stdlib) runs end-to-end scenarios on the Windows PC with a headless mock ALVR client: real
NVENC encodes, the OpenXR test app through VDXR + OVRShim, then checks on the received stream (frame counters, timestamps,
pacing, layers, gamma, ...). It is how this project is tested, but it is not needed to build. It is driven from a Linux
shell over SSH (WSL on the same PC works: enable Windows' OpenSSH Server with key authentication) and keeps its own working
copy in `%USERPROFILE%\openxr` on the Windows side. Driver side: `bash`, `ssh`/`scp`, `python3`, `ffmpeg`, `ffprobe`.
```bash
echo 'AIRFRAMEXR_BUILDER=you@windows-host' > tools/builder.local    # not committed; or export AIRFRAMEXR_BUILDER
python3 harness/run.py setup                                        # pinned sources, prerequisites, every build
python3 harness/run.py run e2e_baseline                             # one scenario; `all` for the suite, `list` to see them
python3 harness/run.py bench-quality quick | test-install | test-zip
```
Details: `harness/README.md`.

**A PC that is its own builder** (WSL with Visual Studio's C++ tools, rustup, CMake and NuGet on the Windows side): `AIRFRAMEXR_BUILDER=local`
in `tools/builder.local` makes `tools/builder.sh` use WSL interop and `cp` instead of `ssh` and `scp`. The working copy is then
`C:\airframexr\<root>` (`AIRFRAMEXR_LOCAL_BASE` changes the base; a user profile can have a space in its name, which the command lines do
not quote). `harness/run.py setup` and `build` work as on a builder; anything that needs an NVIDIA GPU or the interactive session does not
(the CUDA toolkit is needed for `build neural`, while `package` can use the checked-in FP8 pair). First used 2026-12-02 on the laptop: setup, `vdxr`, `client`,
`host`, `shim`, `probe`, `mirrordesktop`, `gui` and `nvenc` built from the `refactor` branch with Visual Studio 2026's tools.
As a second profile next to another builder: `tools/builder.laptop.local` (`AIRFRAMEXR_BUILDER=local`, not committed) and `AIRFRAMEXR_PROFILE=laptop tools/builder.sh ...`. OpenComposite's two DLLs (`third_party/opencomposite/`) were built there on 2026-12-31 from the fork with Visual Studio Build Tools 2026 (`cmake -G "Visual Studio 18 2026" -A x64|Win32 -DOC_VERSION=airframexr-<short sha> "-DCMAKE_POLICY_VERSION_MINIMUM=3.5"`, target `OCOVR`; in PowerShell the version number must be quoted).

## Rules (keep them)
- Tests never change the machine's OpenXR runtime registration: apps get the runtime through a process-local
  `XR_RUNTIME_JSON`. `test-install` works on a throwaway `HKCU` key.
- `tools/builder.sh` refuses commands that look destructive (deletes, formatting, registry deletes); pass
  `--allow-destructive` only for a command you have checked.
- A result is reported as **tested** only when a scenario or a measurement shows it; otherwise *built* or *source-verified*
  (`docs/progress.md` legend). Say what was not tested.

## The simrig (headset-less rig, debug only)

`cargo build -p alvr_host --features simrig` (C++ define `AIRFRAMEXR_SIMRIG`, `nvenc/hostlib/simviewer.cpp`) builds a host that runs the real pipeline
(shim IPC, intake, clock + boundary pick, encoder and sender threads) against a synthetic client instead of ALVR and a headset: a head with constant
rotation (or still) and the timing of a recorded profile (`harness/simrig/make_profile.py`), encode / network / decode as sampled timers (the encode
optionally the real NVENC, `AIRFRAMEXR_SIM_REAL_ENCODE=1`; bitstream discarded), and a viewer that queues, corrects (rotation reprojection) and
shows the frames like the headset client, measuring the dots of the probe's `XR_PROBE_SCENE=dots` scene. `harness/simrig/judge.py` turns the
measurements into a verdict (TREMBLE / CLEAN). Run it with `python3 harness/simrig/run_sim.py build` then `run ideal,games,probe100,still100,inject`.
The feature is off in normal and release builds; the knobs are the `AIRFRAMEXR_SIM_*` variables documented at the top of `tools/host/src/simrig.rs`.
Scenario `ideal` is the null test (must be CLEAN) and `inject` validates the judge (must be TREMBLE).

`build.ps1` builds the **release** flavour by default (per-frame debug traces compiled out); add the target `debug` (`build.ps1 host shim debug`) to keep them.

## Repository layout
| Path | What |
|---|---|
| `tools/host/` | `alvr_host` (Rust): ALVR server_core embedded, encoder loop, pacing, benchmarks, logging |
| `alvr/` | the ALVR v20.14.1 Rust crates the host and the mock client link (server_core, session, sockets, audio, ...), this repository's code since 2026-12-02; the Cargo workspace both are built in (`alvr/README.md`) |
| `nvenc/hostlib/` | C++ library of the host: NVENC wrapper around ALVR's encoder, IPC, QP map, benchmark renderer + quality metric |
| `nvenc/encoder/` | the NVENC encoder and the foveated-encoding pass (from ALVR v20.14.1, our own code now), NVIDIA's `nvEncodeAPI.h` 12.2, the settings / logger / callback glue the encoder uses (`alvr_stubs`) |
| `ovrshim/` | OVRShim: the LibOVR-side driver loaded by VDXR (fork of VDXR's OVRNull): layer composition, frame ring, IPC |
| `tools/gui/` | the C# WinForms window `AirFrameXR.exe` (2.0): `MainForm.cs` (the window and its entry point), the pages `AirFrameXR.cs` (Streamer), `GameStats.cs`, `Configure.cs` (Settings), `Advanced.cs`, the dialogs `Wizard.cs`, `Calibrate.cs`, shared code by topic (`Settings.cs`, `SessionCompiler.cs`, `Host.cs`, `Ui.cs`, `Common.cs`, ...; the list: docs/ARCHITECTURE.md "Source layout"); `UiTest.cs` (`uitest.exe`, the self-tests the harness runs) |
| `tools/install/` | portable-folder scripts (OpenXR runtime registration), shipped default session |
| `tools/mock_client/` | headless ALVR client (Rust, ALVR's client_core) used by the harness |
| `tools/probe/` | `xr_probe`: OpenXR test app (layers, input, pacing) |
| `tools/bench_scene/` | offline converter of the benchmark scene (glTF + Draco -> `.vab`) |
| `tools/remote/` | PowerShell build/test stages run on the builder |
| `tools/check_firewall_rules.bat` | prompt-driven firewall check and clean-up for `alvr_host.exe` rules (not shipped in the zip) |
| `harness/` | test harness (Python, stdlib only): scenarios, checks, builder orchestration, and the GUI / desktop harnesses |
| `third_party/` | vendored headers (cgltf, stb_image) and licence texts |
| `tools/mirrordesktop/` | the desktop mirror: an OpenXR app that draws the Windows desktop into the stream between games |
| `tools/stability/` | helpers for the stability harness (VRAM/RAM ballast) |
| `docs/` | install guide, design notes and findings; `docs/progress.md` is the current status, `docs/PERMANENT_RECORD.md` the archive (do not read unless revisiting a past decision) |
