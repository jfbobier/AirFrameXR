<p align="center">
  <img src="docs/images/airframexr-banner.png" alt="AirFrameXR: Wireless XR. Higher Frames." width="100%">
</p>

# AirFrameXR

**Free wireless PC VR for Apple Vision Pro and Meta Quest 3. Stream OpenXR games from your NVIDIA RTX PC. No SteamVR required.**

> [!WARNING]
> **TEST AT YOUR OWN RISK.**
> On real headsets it has been tested by a small group (the maintainer's RTX 5090 with a Vision Pro and a Quest 3, plus automated tests on a laptop GPU). Games may crash, fail to start or show a broken image; the stream may stutter. It changes your PC's OpenXR runtime registration and adds a firewall rule (both undone by the launcher's OpenXR runtime button). A frozen or juddering image in a headset can cause discomfort: take the headset off if anything looks wrong. Provided "as is", without warranty of any kind (see [LICENSE](LICENSE)).

**[Download the Windows streamer](https://github.com/jfbobier/AirFrameXR/releases/latest)** · [Get the headset app](#headset-apps) · [Install](#install) · [Join the AirFrameXR Discord](https://discord.gg/T2jQep5h6)

- **Test your setup.** The wizard checks your PC and network before you play.
- **Smooth out motion.** Turn on ×2 or ×3 frame generation when your game can't keep up with your headset.
- **Track down stutter.** Compare game FPS, headset FPS and latency. VR Guard suggests what to change.
- **Switch games in VR.** Use your controller to launch the next game from your Windows desktop.

<p align="center">
  <a href="https://youtu.be/ZkSkTI4YSvU"><img src="https://i.ytimg.com/vi/ZkSkTI4YSvU/maxresdefault.jpg" alt="Watch the AirFrameXR overview for Apple Vision Pro and Meta Quest 3 on YouTube" width="640"></a><br>
  <sub><a href="https://youtu.be/ZkSkTI4YSvU">Watch the 48-second AirFrameXR overview on YouTube</a> · Synthetic narration · Charts based on the maintainer's measurements</sub>
</p>

AirFrameXR combines an OpenXR runtime, frame pacing, optional frame generation, NVENC encoding and wireless delivery in one pipeline. It speaks the ALVR v20 protocol, so you can use the AirFrameXR headset apps or a compatible ALVR client.

<p align="center">
  <img src="docs/images/airframexr-pipeline-comparison.png" alt="Architecture comparison: traditional OpenXR game to SteamVR to ALVR streamer to ALVR client, versus an OpenXR game to an integrated NVIDIA-optimized AirFrameXR runtime and streamer to the same ALVR headset client" width="100%">
</p>

| | Traditional PC-side ALVR setup | AirFrameXR |
|---|---|---|
| Runtime | SteamVR runtime and compositor | A dedicated OpenXR runtime ([VirtualDesktop-OpenXR](https://github.com/mbucchia/VirtualDesktop-OpenXR), our fork) with our own driver |
| Streaming | Separate ALVR PC streamer | Integrated pipeline on ALVR's server code, protocol v20 |
| Encoding | General-purpose configuration | NVIDIA only: NVENC HEVC 10-bit, or AV1 10-bit when the GPU and the headset both handle it in hardware, at a constant bitrate, split encoding, foveated by a warp or by the encoder's own QP map |
| Frame generation | A separate tool, if wanted | Optional, built in: a neural interpolator (RIFE) on our own lightweight CUDA FP8 engine (RTX 40 and 50 series only), with an optical-flow synthesis as the fallback |
| Headset | ALVR client | ALVR v20 clients work; the AirFrameXR apps are optimized for it |
| Compatibility | The whole SteamVR ecosystem | OpenXR first; OpenVR-only games through the bundled [OpenComposite](#games-that-work-and-games-that-do-not) translation; the rest need SteamVR |

## Headset apps

<table align="center">
  <tr>
    <td align="center"><img src="docs/images/airframexr-app-visionos.png" alt="The AirFrameXR app on Apple Vision Pro: auto-connect, height offset, proximity chaperone, hand tracking for gamepad, audio when the headset is removed, auto-recenter, Flat2VR mode for PSVR2 buttons" height="430"></td>
    <td align="center"><a href="docs/images/airframexr-app-quest.png"><img src="docs/images/airframexr-app-quest.png" alt="AirFrameXR Quest lobby with Wi-Fi signal, Seated and Standing height presets, and per-eye resolution for the last stream" height="430"></a></td>
  </tr>
  <tr>
    <td align="center"><b>Apple Vision Pro</b><br><a href="https://apps.apple.com/app/airframexr/id6827774795">on the App Store</a> · <a href="https://github.com/jfbobier/airframexr-visionos">source</a></td>
    <td align="center"><b>Meta Quest 3</b><br><a href="https://github.com/jfbobier/airframexr-android/releases/latest/download/airframexr-quest.apk">Download the latest signed APK</a></td>
  </tr>
</table>

- **Apple Vision Pro**: the AirFrameXR app is on the **[App Store](https://apps.apple.com/app/airframexr/id6827774795)**. **Keep alive:** take the headset off and the app stays connected in the background for up to 30 minutes, the game audio still playing; put it back on and the picture returns, with no reconnect and no restart of the game. Confirmed on a Vision Pro by the maintainer and by users.
- **Meta Quest 3** connects automatically. Use either controller to save separate **Seated** and **Standing** height offsets. Select **Wi-Fi** for signal strength and link speed, or **Last stream** for resolution per eye, refresh rate, codec, bitrate and decoder timings. The preview shows the native lobby with sample data.
- **The stock ALVR apps** (20.14.x: the ALVR app on the Vision Pro, the Meta-store ALVR app on the Quest) work too, frame generation included, with fewer end-to-end optimizations (the field of view limit, the chroma-key passthrough, the timing reports).
- **PICO Space Pro (experimental).** [Download the signed PICO 2.2.0 APK](https://github.com/jfbobier/airframexr-android/releases/download/android-v2.2.0/airframexr-pico-2.2.0.apk) and follow the [PICO OS 6 testing guide](https://github.com/jfbobier/airframexr-android/blob/android-v2.2.0/docs/ANDROID.md#pico-space-pro-first-run). Use PICO motion controllers or pair an Xbox controller with the PC for games that support a gamepad. Please include headset logs when [reporting results](https://github.com/jfbobier/airframexr-android/issues).
- **Steam Frame (experimental).** [Download the alpha](https://github.com/jfbobier/airframexr-steamframe/releases) and follow the [testing guide](https://github.com/jfbobier/airframexr-steamframe/blob/main/steam_frame/TESTING.md). Please include the log file when [reporting results](https://github.com/jfbobier/airframexr-steamframe/issues).

## Why build it this way?

For people with a wireless headset and an NVIDIA GPU who want their games to run fast, without a pile of settings to learn.

- **A leaner engine.** Games talk to a small, fast OpenXR runtime instead of the SteamVR runtime and compositor; composition, pacing and encoding pass frames in shared GPU memory, with no copies between programs.
- **A proven network layer.** [ALVR](https://github.com/alvr-org/ALVR)'s protocol and server code, stabilised by a large community.
- **Made for NVIDIA.** NVENC HEVC 10-bit, or **AV1 10-bit** when both ends support it natively in hardware: an RTX 40 series or newer to encode, a Quest 3 / 3S or a Vision Pro with the M5 chip to decode ([what it gains](docs/releases/v2.0.3.md#av1)). Split encoding across all of the GPU's NVENC units (the RTX 5090 has three). On a GPU with encoder time to spare, the whole frame can be sent without the foveation warp: the encoder itself gives the centre more bits than the edges, and the periphery arrives as real pixels ([measurements](docs/QP_MAP_TUNING.md)).
- **The game renders only what you see.** The game can be told a smaller field of view than the headset declares (a window measured on a Vision Pro ships; your own takes a minute in the headset). A game that renders less is a faster game. [How it works](docs/FOV_RESTRICTION.md).
- **Frame generation in the pipeline.** Optional, off by default, experimental: a [RIFE](https://github.com/hzwer/Practical-RIFE) network finds how the picture moved between two game frames and the streamer draws the frames in between at full resolution. The network runs on our own lightweight CUDA engine in FP8, with no Python or TensorRT; it is **limited to RTX 40 and 50 series GPUs** (earlier cards use the optical-flow fallback). It helps a game that cannot hold the headset's rate, and it **adds latency**: it is not a free fps boost. [Details](docs/FRAME_GENERATION.md).
- **Measured per game.** Fps, latency, network and GPU are recorded for each game, and after every game the streamer says what went wrong, if anything, and what to change.
- **Simple.** One portable folder, one window, a setup wizard that reads what your headset supports and tests the result. No attempt to be a general-purpose SteamVR replacement.

<p align="center">
  <img src="docs/images/airframexr-neural-fg.png" alt="Neural frame generation, built for NVIDIA: RIFE computes, for each pair of game frames, the motion to each frame and a blend mask, and the output pass draws the generated frame at full resolution; our own CUDA engine replaced TensorRT: 210 MB to 11 MB with the same pictures, nothing extra to install" width="100%">
</p>

### Performance: measurements, not promises

In the maintainer's tests, **up to 10-20 % more fps and up to about 20 ms less latency** were observed in some games against the SteamVR + ALVR path, and users report similar numbers. These are observations from tested configurations, **not guaranteed gains**: they vary with the game, the headset and the network, and in some setups the two paths are at parity. Frame generation is a separate trade (smoother display in GPU-bound games, more latency). What was measured, and what did not work: [docs/PERFORMANCE_FINDINGS.md](docs/PERFORMANCE_FINDINGS.md).

This is a **personal project**. It targets NVIDIA because that is what I run, and the Vision Pro and the Quest 3 because I own them. It does not aim to compete with commercial applications: it gives the VR community one more option, on open-source foundations. **AMD / Intel GPUs** are not supported and not planned (the encode path is NVENC only; [ALVR](https://github.com/alvr-org/ALVR) supports them).

**Relationship to ALVR.** AirFrameXR implements the ALVR v20 streaming protocol and is built on ALVR's open-source server code (MIT). It is a separate project: **not ALVR**, not affiliated with or endorsed by the ALVR project, and ALVR's own streamer remains the place for SteamVR-based streaming.

### Games that work, and games that do not

**Game compatibility is not the goal.** AirFrameXR is a lean, low-latency path for the games that work with it. In testing, the vast majority of **UEVR games**, the **Luke Ross mods** and **native OpenXR games** worked; some games still have controller problems, crashes or both. **For a game that does not work, use SteamVR + ALVR**, which is excellent at compatibility.

**OpenVR-only games.** AirFrameXR speaks OpenXR only. For older OpenVR games it ships [OpenComposite](https://gitlab.com/znixian/OpenOVR) (GPL-3.0-or-later; [our fork](https://github.com/jfbobier/airframexr-opencomposite)), which translates OpenVR to OpenXR: turn on **OpenVR games: OpenComposite** on the Advanced page. It worked on about 60 % of the old OpenVR games we tried; the rest need SteamVR. It is a separate program (its DLLs ship with their source and licence in `opencomposite\`); the switch only changes the system's OpenVR runtime path, and puts it back when turned off.

## What it looks like

The windows at 1080p and 125 % scale, rendered by the project's UI harness with made-up demo data (`python3 harness/readme_screens.py`).

**One window.** `AirFrameXR.exe`, four pages across the top. **Streamer**: the headset's state, the game's fps, what the headset shows and the latency, live; frame generation (x2 or x3) and the desktop mirror as switches; gamma, sharpening, eye height and Recenter; and the VR guard's verdict on the last game, with what to change. The footer keeps the GPU, the OpenXR runtime and the logs in view.

<p align="center"><img src="docs/images/ui_streamer.png" width="760" alt="The Streamer page: the headset and the game, three live numbers (game fps, headset fps, latency), frame generation x2 / x3 and the desktop mirror, picture and position, the VR guard's verdict on the last game"></p>

**Settings** holds the stream's settings and the setup wizard; **Advanced** the few switches beyond them (the field of view the games are told, the game fps lock, how generated frames are drawn, the compatibility mode) and the runtimes your games use: AirFrameXR as the OpenXR runtime, and OpenComposite for OpenVR games. A change that needs a streamer restart says so in a bar at the top, with the button.

<p align="center"><img src="docs/images/ui_settings.png" width="420" alt="The Settings page: the setup wizard, the headset, resolution, refresh rate, bitrate and the two Encoding choices"> <img src="docs/images/ui_advanced.png" width="420" alt="The Advanced page: the field of view, the game fps lock, the generated-frame synthesis"></p>

**Statistics: what happened in each session.** One record per game or app: the last session drawn from the game to the headset with the latency split into its parts, whether split encoding engaged on your GPU (green or red), the sharpness in pixels per degree (the game, the stream and your headset, each headset measured the way its limit works: a Vision Pro at the centre of the view, a Quest on average), and trends over the last sessions.

<p align="center"><img src="docs/images/ui_performance.png" width="860" alt="Statistics: a session drawn from the game to the headset as six stages with the latency split, trend charts over the sessions"></p>

**Setup, once.** The wizard reads what the headset supports, offers a community profile or a manual setup, then tests the result on your PC and network. **Diagnose** runs the same checks later and lists suggestions with what it measured; nothing changes unless you press a button.

<p align="center"><img src="docs/images/ui_wizard.png" width="520" alt="The setup wizard: choose a setup"> <img src="docs/images/ui_suggestions.png" width="380" alt="Suggestions: encoder headroom, bursty tracking, GPU power state, with the measured numbers"></p>

**Your field of view.** Calibrate each eye in the headset and save the result as a profile. The game can then skip rendering pixels you can't see.

**Desktop mirror (optional).** Between games the Windows desktop floats in front of you and a controller is the mouse (trigger clicks, the thumbstick scrolls, a grip puts the screen back in front of you; either hand). Start the next game without taking the headset off. The alternative idle view is chroma-key passthrough (your room). [docs/DESKTOP_MIRROR.md](docs/DESKTOP_MIRROR.md).

<p align="center"><img src="docs/images/airframexr-desktop-mirror-3d.png" width="860" alt="Illustration of a Windows desktop mirror in VR, with a controller projecting an orange pointing beam onto the desktop"></p>

*Illustration (generated artwork based on a real desktop capture, not a headset screenshot).*

**A plain colour when the headset connects, before a game starts, is normal**: it is the streamer's idle frame. With the desktop mirror off and passthrough off it is black; plain green means passthrough was chosen but the chroma key is not set in the headset app. Details: [docs/INSTALL.md](docs/INSTALL.md).

## Features

- **Setup wizard and Find headset**: pairing, profiles, and tests of the encoder, the network at your bitrate, a real scene through the pipeline, frame generation and audio. If the neural synthesis cannot hold the headset's rate on your PC, the wizard picks the fallback for you.
- **Frame pacing** against the headset's display clock, with the game throttled at frame start.
- **Frame generation** (off by default): **x2** (the game runs at half the display rate) or **x3** (a third). On RTX 40 and 50 series GPUs, [FP8 RIFE 4.4](docs/RIFE_FP8.md) generates the intermediate frames using the built-in CUDA engine. It needs no Python or TensorRT. Earlier cards and systems where neural initialization fails use optical flow with edge-aware synthesis (ideas from [VectorXR](https://github.com/DienerTech/vectorxr), re-implemented). Head turns and stick turns are removed before the motion is searched, and every output is rotated to the newest tracking sample. It costs one game period of latency by construction; a game that holds a steady 70-75 fps is often better left alone. Earlier versions were verified on a Vision Pro at 100 Hz with an RTX 5090 (missed display periods 38 % -> 1 % at half rate); also run on a Quest 3. [docs/FRAME_GENERATION.md](docs/FRAME_GENERATION.md), [docs/NEURAL_RIFE_CUDA.md](docs/NEURAL_RIFE_CUDA.md).
- **Field of view restriction**, with the savings shown, a percentage to spend them on render quality, and on a Vision Pro a foveation computed from Apple's rate map. [docs/FOV_RESTRICTION.md](docs/FOV_RESTRICTION.md).
- **Each eye at its own pose**: mods that render the eyes one after the other (Luke Ross's mods, NoMoreFlat) show each eye where it was rendered. The *Maximum OpenXR compatibility mode* (Advanced, off by default) is for games that submit each picture two or three times. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#frames-repeats-and-the-pose-each-eye-is-shown-at-150).
- **The VR guard**: after every game, a line at the bottom of the streamer window says what went wrong with that session's own numbers (the game's rate, frame generation, the encoder, the network, the headset's decoder, latency, tracking) and what to change, with an Apply button for what the streamer can do. It counts the display periods that got no new picture and where the picture was lost (the game, the encoder, frame generation, the send queue), and it warns when NVIDIA Smooth Motion was left on for a VR game. The thresholds are provisional. [docs/PLAN_VR_GUARD.md](docs/PLAN_VR_GUARD.md); in-game settings that suit VR: [docs/GAME_SETTINGS.md](docs/GAME_SETTINGS.md).
- **Game audio without installing anything** (Windows' process loopback; your default output is left alone). The headset's microphone into a game needs a virtual cable. [docs/INSTALL.md](docs/INSTALL.md#game-audio-and-headset-microphone).
- **Advanced settings**, grouped by what you want to change; each says when it takes effect and what was measured. [docs/EXPERIMENTAL_SWITCHES.md](docs/EXPERIMENTAL_SWITCHES.md), [docs/PERFORMANCE_KNOBS.md](docs/PERFORMANCE_KNOBS.md).
- **The window in seven languages** (2.0.2): English, Simplified Chinese, French, Spanish, Italian, Russian and Portuguese. At the first start it offers the language Windows uses; Settings, System, Language changes it at the next start. The logs and settings files stay in English. [docs/TRANSLATING.md](docs/TRANSLATING.md).
- **Firewall and OpenXR-layer reviews**, a log export, and the lab tools below.

What changed in each version: [docs/releases/](docs/releases/). What is built, what is tested and how, what is not: [docs/progress.md](docs/progress.md).

## Languages

The window is in **English** (the reference), **Simplified Chinese**, **French**, **Spanish**, **Italian**, **Russian** and **Portuguese**
(Brazilian wording) since 2.0.2. Status: every text is translated in all seven; the translations are first versions written with an AI
assistant and checked by our tools (every page rendered in every language: nothing cut off or overlapping; placeholders and names kept), **not
yet reviewed by native speakers**.
The logs and settings files stay in English.

**Help welcome:** better wording in your language, or a new language. Edit `tools/gui/i18n/Strings.<language>.resx` (an XML file; the English
is `Strings.resx`) and open a pull request, or, without git, attach the edited `.resx`/XML file to an issue. A new language starts as a copy of
`Strings.resx` named `Strings.<culture>.resx` (for example `Strings.de.resx`); we then add it to the Settings list. [docs/TRANSLATING.md](docs/TRANSLATING.md) explains the files,
the length rule and the checks.

## Status

- **Works on real headsets** (RTX 5090 with a Vision Pro, and a Quest 3): the vast majority of UEVR games, Luke Ross mods, native VR games, controllers, haptics, game audio, discovery and pairing.
- **Known limits**: some OpenXR games need SteamVR + ALVR; OpenVR games only through OpenComposite; no USB streaming except through USB tethering or ALVR's ADBForwarder; no H.264; AV1 only where the GPU and the headset both do it in hardware (tested on a Quest 3; not on an M5 Vision Pro yet; the M2 Vision Pro uses HEVC and the Steam Frame alpha defaults to HEVC); the diagnostics' network bandwidth test is not reliable yet.
- **Perceived quality varies from one setup to another, especially with frame generation on.** Each time the same build felt different on the same PC and headset, the cause was the setup: the Wi-Fi channel, the panel's refresh rate, the generation rate per game. Most are measured and handled; a new PC, router or headset will find the next one. The logs usually say why: [docs/PERFORMANCE_KNOBS.md](docs/PERFORMANCE_KNOBS.md).

## Requirements

- Windows 10/11 and an **NVIDIA** GPU with a current driver (NVENC API 12.2+). RTX 40 series or newer recommended (and needed for AV1 and for neural frame generation; older GPUs use edge synthesis).
- Connect your headset to the same local network as your PC.
  - **Tested headsets.** Apple Vision Pro and Meta Quest 3 with the [AirFrameXR app](#headset-apps) or the stock ALVR app (20.14.x).
  - **Experimental.** PICO Space Pro support is available in the [Android 2.2.0 prerelease](https://github.com/jfbobier/airframexr-android/releases/tag/android-v2.2.0) on PICO OS 6. The signed Android build has passed software checks and awaits testing on the headset.
  - **Experimental.** [AirFrameXR for Steam Frame](https://github.com/jfbobier/airframexr-steamframe) brings the Meta Quest client's Vulkan renderer to SteamOS. Startup was checked under emulation, but the client has **not been tested on a Steam Frame**.
- Close SteamVR and the ALVR launcher on the PC before streaming. They use the same ports as AirFrameXR.
- **Wired**: a Quest on USB works through USB tethering or [ADBForwarder](https://github.com/alvr-org/ADBForwarder) (then `127.0.0.1` as the headset address). The Vision Pro Developer Strap works as a network link.

### Recommended network

The stream is 100+ Mbit/s of low-latency video: the network matters more than the PC.

- **A Wi-Fi 6 (or newer) access point dedicated to the headset**, in the same room, in plain access point mode (no second NAT or DHCP), wired to your router. The first Vision Pro (M2) has Wi-Fi 6 on 5 GHz only: use a 160 MHz channel. 6 GHz is for newer Vision Pro models and the Quest 3.
- **The PC on Ethernet.**
- **A fixed IP for the headset** (a DHCP reservation on its MAC address; in visionOS set *Private Wi-Fi Address* to Off or Fixed for this network).
- Nothing else heavy on that access point while you play.

## Install

Download the release zip, unzip it anywhere and double-click `AirFrameXR.exe`: answer Yes to make AirFrameXR the OpenXR runtime (one administrator prompt; Advanced, OpenXR and OpenVR, switches back), let the **setup wizard** pair your headset, then keep the window open while you play. Details, settings and logs: [docs/INSTALL.md](docs/INSTALL.md).

## Build from source

Windows only (MSVC, the Windows SDK, NVENC). With the prerequisites of [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) (Git, Rust, CMake, LLVM, NuGet, Visual Studio 2026 with C++, all through `winget`):

```powershell
git clone https://github.com/jfbobier/AirFrameXR.git
cd AirFrameXR
powershell -ExecutionPolicy Bypass -File build.ps1
```

The first run fetches VirtualDesktop-OpenXR at its pinned commit and builds everything; the result is the release's portable folder and zip, in `out\dist\`.

The host is Rust (`tools/host/`) on a C++ library (`nvenc/`); the OpenXR side is `ovrshim/`; ALVR's streaming code (v20.14.1, MIT) is part of this repository (`alvr/`) and keeps v20's wire protocol; the windows are C# (`tools/gui/`); the lab is Python (`harness/`). How it fits together: [the picture below](#how-it-fits-together) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md); what comes from where: [docs/UPSTREAM.md](docs/UPSTREAM.md).

## For developers

**Performance first. Complexity last.** AirFrameXR is deliberately narrow: no feature bloat, one tool one job, measured improvements only. AI-assisted contributions are welcome with accountability. Read [the development philosophy](docs/DEVELOPMENT_PHILOSOPHY.md) and [CONTRIBUTING.md](CONTRIBUTING.md) before proposing changes.

### How it fits together

<p align="center">
  <img src="docs/images/airframexr-architecture.png" alt="AirFrameXR architecture for developers. In the game process, an OpenXR game calls the VDXR runtime (our fork), whose driver OVRShim composes the layers into shared GPU textures and releases the game on the display clock. Through a versioned shared-memory contract (ipc.h), the streamer alvr_host.exe (Rust calling C++ through nvh.h) takes each frame: intake, a clock that sends one frame per display period, then on the encoder thread optional x2 or x3 frame generation, foveation (a warp or a QP map) and NVENC (HEVC or AV1, 10-bit, split); the frame stays on the GPU until NVENC. ALVR's server code sends it over Wi-Fi with the frozen v20 protocol to the headset app, and tracking and timing come back the same way. The C# window compiles the settings, starts the streamer and reads its events, never on the frame path; the Python lab runs the real shim, streamer and encoder against a fake game, headset and network. Key concepts: one encoder per session, the display is the clock, one GPU and no copies, frame generation inside the encoder thread, constant bitrate by construction, an engine that never knows the headset, a golden master and a compiled session, a contract at every seam, two builds of one code." width="100%">
</p>

Each part of the picture is a section of [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the [processes](docs/ARCHITECTURE.md#processes) and the [modules, file by file](docs/ARCHITECTURE.md#source-layout); the [threads](docs/ARCHITECTURE.md#threads-v02) and [buffers](docs/ARCHITECTURE.md#buffers) behind "the display is the clock"; the [encoder built once per session](docs/ARCHITECTURE.md#settings-golden-master-and-compiled-session) and its [constant bitrate](docs/ARCHITECTURE.md#encoding-and-rate-control); [frame generation](docs/ARCHITECTURE.md#frame-generation-150-x2--x3-neural-or-edge); [how the field of view reaches the engine](docs/ARCHITECTURE.md#field-of-view-in-14) without the engine knowing the headset; and the [two builds](docs/ARCHITECTURE.md#telemetry). The picture's source is [an SVG](docs/images/airframexr-architecture.svg) beside it.

### The lab and pull requests

**The lab.** Everything here was tuned in one loop: change, build, run the lab, read the verdicts, then one headset session with the logs on. Nothing in the lab is a mock of the pipeline: the real host, shim, generator and encoder run; what is replaced is the game, the headset and the network, each by something whose behaviour is known exactly (a fake game with controllable cost and exact motion, a fake headset replaying recorded tracking imperfections, a judge that scores the picture, not the counters). [harness/README.md](harness/README.md).

**Pull requests.** A change on the frame path is accepted only with the lab's proof: the relevant scenarios, their verdicts before and after. "It looks fine in my headset" is where this project started, and the harness exists because it was not enough. Nothing in the harness is specific to AirFrameXR except the IPC it hooks: take it for your own streamer, compositor or frame-generation layer.

## Credits

AirFrameXR stands on the shoulders of giants: the projects below made it possible.

- **[ALVR](https://github.com/alvr-org/ALVR)** (MIT) by polygraphene and the alvr-org contributors: the foundation this is built on, its streaming protocol, server core, networking, audio, foveated encoding and NVENC encoder code, and the [ALVR visionOS client](https://github.com/alvr-org/alvr-visionos). AirFrameXR exists because ALVR made wireless PC VR open.
- **[VirtualDesktop-OpenXR (VDXR)](https://github.com/mbucchia/VirtualDesktop-OpenXR)** (MIT) by Matthieu Bucchianeri and its contributors: the excellent, highly optimized OpenXR runtime every game here runs on; our driver started as its OVRNull sample. Thanks also for the many other OpenXR tools from the same author.
- **[OFXR-Bridge](https://github.com/tig3rmast3r/OFXR-Bridge)** (LGPL-3.0) by tig3rmast3r: its ideas shaped the frame generator's early design (its synthesis recipe was studied and re-implemented as the first synthesis, removed in 1.5.0); its never-block safety rules still guard the generator.
- **[VectorXR](https://github.com/DienerTech/vectorxr)** (MPL-2.0) by DienerTech: the edge-aware synthesis was studied from its code and re-implemented here.
- **[RIFE](https://github.com/hzwer/Practical-RIFE)** (MIT) by hzwer (Zhewei Huang) and co-authors ("Real-Time Intermediate Flow Estimation for Video Frame Interpolation", ECCV 2022): the network behind neural frame generation. Its 4.4 weights ship, converted; our CUDA engine follows the model code of **[vs-rife](https://github.com/HolyWu/vs-rife)** (MIT) by HolyWu, whose release hosts the weights file.
- **[OpenComposite](https://gitlab.com/znixian/OpenOVR)** (GPL-3.0-or-later) by znixian and its contributors: the OpenVR-to-OpenXR translation, shipped as separate files with their source.
- **[AirFrameXR Chinese Launcher](https://github.com/hallychou/AirFrameXR-Chinese-Launcher)** (MIT) by Hally Chou: their Chinese table of the 1.5 window was the starting point of the Simplified Chinese texts.
- NVIDIA Video Codec SDK and Optical Flow SDK headers (MIT); NVIDIA [CUTLASS](https://github.com/NVIDIA/cutlass) (BSD-3-Clause). cgltf (MIT), stb_image (public domain / MIT), Draco (Apache-2.0, offline converter only).
- Benchmark scene: "Littlest Tokyo" by Glen Fox ([glenatron](https://sketchfab.com/glenatron)), CC-BY-4.0. Its music: "Sakura Breeze" by [Roa Music](https://soundcloud.com/roa_music1031), from [free-stock-music.com](https://www.free-stock-music.com), CC BY 3.0 ([licence](https://creativecommons.org/licenses/by/3.0/deed.en_US)), shortened and re-encoded.

Details: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). AirFrameXR is not affiliated with or endorsed by the ALVR project, Apple, Meta, Valve, NVIDIA, Virtual Desktop, OFXR-Bridge, VectorXR, the RIFE authors or OpenComposite. Apple Vision Pro and visionOS are trademarks of Apple Inc.

## License

MIT, see [LICENSE](LICENSE). Third-party components keep their own licences ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)); OpenComposite, shipped as separate files, is GPL-3.0-or-later.

## Documentation

- **Start here:** [INSTALL](docs/INSTALL.md), [GAME_SETTINGS](docs/GAME_SETTINGS.md) (in-game settings for VR), [PERFORMANCE_KNOBS](docs/PERFORMANCE_KNOBS.md), [EXPERIMENTAL_SWITCHES](docs/EXPERIMENTAL_SWITCHES.md) (the Advanced window), [HMD_PROFILES](docs/HMD_PROFILES.md) (community profiles).
- **How it works:** [ARCHITECTURE](docs/ARCHITECTURE.md), [FRAME_GENERATION](docs/FRAME_GENERATION.md), [NEURAL_RIFE_CUDA](docs/NEURAL_RIFE_CUDA.md), [FOV_RESTRICTION](docs/FOV_RESTRICTION.md), [AVP_FOV](docs/AVP_FOV.md), [FOV_GRID](docs/FOV_GRID.md), [DESKTOP_MIRROR](docs/DESKTOP_MIRROR.md), [CHROMA_KEY_PROTOCOL](docs/CHROMA_KEY_PROTOCOL.md), [QP_MAP_TUNING](docs/QP_MAP_TUNING.md) (the whole-frame encoding).
- **What we learned:** [PERFORMANCE_FINDINGS](docs/PERFORMANCE_FINDINGS.md) (what was tried, so nobody repeats the dead ends).
- **Contributing:** [CONTRIBUTING](CONTRIBUTING.md), [DEVELOPMENT](docs/DEVELOPMENT.md), [DEVELOPMENT_PHILOSOPHY](docs/DEVELOPMENT_PHILOSOPHY.md), [UPSTREAM](docs/UPSTREAM.md), [harness/README](harness/README.md).
- **Status and history:** [progress](docs/progress.md), [releases](docs/releases/); older plans and logs are archived in [PERMANENT_RECORD](docs/PERMANENT_RECORD.md).
