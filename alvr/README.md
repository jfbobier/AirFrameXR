# alvr/: the ALVR crates AirFrameXR carries

This directory holds the Rust crates of [ALVR](https://github.com/alvr-org/ALVR) that AirFrameXR uses, as ordinary code of this
repository. They came from ALVR **v20.14.1** (upstream commit `a9f6542fa507a841f40ab4f3fcb531427cd02550`, "Bump to 20.14.1"; MIT,
`LICENSE` in this directory).

**It is no longer synced with upstream.** ALVR moved on to v21 and v20 is frozen; since 2026-12-02 (owner's decision) AirFrameXR does
not track ALVR v20 as an upstream any more. Until then the build cloned ALVR at that commit on the build PC, applied 11 patches at
every build and copied our host crate into the clone. The clone, the patches (`tools/patches/`) and the patch step are gone: what
the patches did is in the code here. The streaming protocol stays ALVR v20's: our headset clients (visionOS, Quest) are built from
ALVR v20 client code and must keep connecting.

## What is here

A Cargo workspace (`Cargo.toml`, `Cargo.lock`) with the crates the streamer and the lab's mock headset need, each in the directory
it had in ALVR's `alvr/`:

| Crate | Directory | Used by |
|---|---|---|
| `alvr_server_core` | `server_core/` | the streamer: connection, handshake, tracking, statistics, bitrate, audio, sockets |
| `alvr_server_io` | `server_io/` | server_core: the session file (and ALVR's firewall and SteamVR driver registration helpers) |
| `alvr_events` | `events/` | the streamer: ALVR's events (statistics, tracking, logs) |
| `alvr_session` | `session/` | both: the session and settings schema |
| `alvr_packets` | `packets/` | both: what goes over the wire |
| `alvr_sockets` | `sockets/` | both: control and stream sockets |
| `alvr_audio` | `audio/` | both: game audio capture and playback, the microphone |
| `alvr_common` | `common/` | both |
| `alvr_filesystem` | `filesystem/` | both (paths; the session crate's build script) |
| `alvr_system_info` | `system_info/` | the session crate and client_core (the headset platform) |
| `alvr_client_core` | `client_core/` | the mock headset only |
| `alvr_graphics` | `graphics/` | client_core's C API only (the mock headset does not call it) |

and two members that live outside this directory and are built in place:

- `../tools/host` (package `alvr_host`): the streamer;
- `../tools/mock_client` (package `alvr_client_headless`): the lab's mock headset.

`openvr/headers/openvr_driver.h` is the one file of Valve's OpenVR SDK (1.16.8, commit `4c85abcb7f7f1f02adaf3812018c99fc593bc341`,
the submodule ALVR v20.14.1 pins; BSD-3-Clause, `openvr/LICENSE`) that a build needs: `session/build.rs` reads the device property
names from it to generate a part of the settings schema. It must stay this version: a newer header adds properties, which changes
the schema.

Not carried (ALVR's dashboard, launcher, SteamVR driver `server_openvr`, OpenXR client, `client_mock`, `xtask`, the Vulkan layer,
the compositor wrapper, `adb`, `gui_common`): nothing here depends on them.

## Build

`cargo build --release -p alvr_host` (or `-p alvr_client_headless`) in this directory; the programs are written to
`alvr/target/release/`. The build stages are `tools/remote/build_host.ps1` and `build_client.ps1` (flavours: `docs/DEVELOPMENT.md`);
the compile check from WSL is `tools/wsl/check_host.sh`.

## How this differs from upstream a9f6542f

The 11 former patches, applied in this order:

| Former patch | What it did |
|---|---|
| `loopback-client.patch` | sockets, client_core: the mock client / harness loopback (with `ALVR_BIND_IP` set, the UDP sockets bind that address with SO_REUSEADDR, so a mock client can share a PC with the streamer) |
| `client-stats-log.patch` | server_core logs the headset's raw per-frame statistics (the host writes them to `client_frames.csv`) |
| `client-caps-log.patch` | server_core logs the capabilities the headset advertised at the handshake (the host's `client_capabilities` event) |
| `audio-trace.patch` | alvr_audio: a trace hook in the capture callback (the host's telemetry, debug flavour) |
| `audio-process-loopback.patch` | alvr_audio: Windows process loopback capture at 48 kHz behind `AIRFRAMEXR_AUDIO_CAPTURE=process` |
| `client-audio-device.patch` | client_core: the lab's mock client plays the game audio to the output named in `AIRFRAMEXR_CLIENT_AUDIO_DEVICE` |
| `headset-view-message.patch` | server_core sends the host's one JSON line to our client as `ServerControlPacket::Reserved` (1.4: the box, the sharpening) |
| `client-reserved-message.patch` | client_core queues the host's Reserved text as an event (the lab's mock headset only) |
| `client-reserved-message-capi.patch` | client_core's C API maps that event to an existing variant (the lab's client reads the text from the event queue) |
| `no-steamvr-restart.patch` | server_core no longer sends Restarting / tries to restart SteamVR when the negotiated stream differs from the cached `openvr_config` |
| `trim-unused.patch` | server_core without what only ALVR's dashboard and SteamVR driver used: the web server (0.0.0.0:8082), the built-in adb (wired) mode, the C API, the face/body/VMC OSC exporters, the SteamVR restart call, and their crates |

Comments in the code that name `tools/patches/<name>.patch` refer to these.

Then, when the crates were brought in (2026-12-02), with no change of behaviour:

- the workspace manifest lists only the crates above and our two members; `Cargo.lock` was pruned by cargo to what remains (every
  version is the one upstream's lock file had);
- `filesystem/src/lib.rs`: `workspace_dir()` is this directory (one level above the crate; upstream: two), which is where
  `session/build.rs` finds `openvr/headers/openvr_driver.h`;
- files the trim patch had left on disk, no longer compiled, were deleted: `server_core/src/c_api.rs`, `server_core/src/web_server.rs`,
  `server_core/src/tracking/body.rs`, `face.rs`, `vmc.rs`, `server_core/cbindgen.toml`.

Later changes are in this repository's history.
