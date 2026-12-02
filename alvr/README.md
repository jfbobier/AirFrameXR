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
| `alvr_server_io` | `server_io/` | server_core: the session file |
| `alvr_events` | `events/` | the streamer: ALVR's events (statistics, tracking, logs) |
| `alvr_session` | `session/` | both: the session and settings schema |
| `alvr_packets` | `packets/` | both: what goes over the wire |
| `alvr_sockets` | `sockets/` | both: control and stream sockets |
| `alvr_audio` | `audio/` | both: game audio capture and playback, the microphone |
| `alvr_common` | `common/` | both |
| `alvr_filesystem` | `filesystem/` | server_core: where the session file, the session log and the connect / disconnect scripts are |
| `alvr_system_info` | `system_info/` | the session crate and client_core (the headset platform) |
| `alvr_client_core` | `client_core/` | the mock headset only |

and two members that live outside this directory and are built in place:

- `../tools/host` (package `alvr_host`): the streamer;
- `../tools/mock_client` (package `alvr_client_headless`): the lab's mock headset.

`session/src/openvr_property_keys.rs` is generated code, checked in: the device property names and numbers (`OpenvrPropKey`, a part
of the settings schema) that ALVR's build script made from the header `openvr_driver.h` of Valve's OpenVR SDK (1.16.8, commit
`4c85abcb7f7f1f02adaf3812018c99fc593bc341`, the submodule ALVR v20.14.1 pins; BSD-3-Clause, `session/OPENVR_LICENSE`). It is byte for
byte what the script wrote; do not regenerate it from a newer header: more properties would change the schema.

Not carried (ALVR's dashboard, launcher, SteamVR driver `server_openvr`, OpenXR client, `client_mock`, `xtask`, the Vulkan layer,
the compositor wrapper, `adb`, `gui_common`, `graphics`): nothing here depends on them.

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
- `filesystem/src/lib.rs`: `workspace_dir()` was this directory (one level above the crate; upstream: two), which is where
  `session/build.rs` found `openvr/headers/openvr_driver.h` (both are gone since the second step, below);
- files the trim patch had left on disk, no longer compiled, were deleted: `server_core/src/c_api.rs`, `server_core/src/web_server.rs`,
  `server_core/src/tracking/body.rs`, `face.rs`, `vmc.rs`, `server_core/cbindgen.toml`.

## What was removed, and why a v20 headset sees no difference

Second step (2026-12-02, the owner: "we keep only the ALVR code that serves our streamer"). Removed: code that neither the streamer
(`tools/host`) nor the mock headset (`tools/mock_client`) can reach, and code for other operating systems. Nothing that is serialized
was touched: `packets/`, `sockets/` and `session/src/settings.rs` are as they were (one line of `settings.rs` changed: where the
property keys are included from), so are `SessionConfig` with its `openvr_config`, the handshake and keepalive order, and the
workspace version `20.14.1` (the protocol id and the server version in the session come from it: do not change it).

| Where | Removed | Why nothing changes on the wire |
|---|---|---|
| `client_core` | the C API (`c_api.rs`, `cbindgen.toml`), the Android decoder, audio and battery code, `build.rs`, the `staticlib` / `cdylib` outputs; with it the whole `graphics` crate (only the C API used it) | lab code: the mock headset calls the Rust API, which is unchanged |
| `server_core` | `logging_backend.rs` (the host installs its own logger), the video mirror of the removed web server, recording the stream to a file (`create_recording_file`, rolling files), `hand_gestures.rs` and the hand-skeleton history, the API nothing calls (`get_hand_skeleton`, `get_motion_to_photon_latency`, `registered_button_set`, `settings()`, `restart()`, `init_logging`, `HandType`), the events `CaptureFrame`, `ShutdownPending`, `RestartPending`, `GameRenderLatencyFeedback`, the `cdylib` output, the Linux audio branches; dependencies tokio, tokio-util, futures, fern, chrono, bincode, bytes, serde, profiling, ash | all of it is on the PC side of the connection; what is sent and received is built by the same code as before |
| `server_io` | `firewall.rs`, `openvr_drivers.rs`, `openvrpaths.rs`, `set_values`; dependencies runas, encoding_rs_io, dirs, cpal | ALVR's dashboard called them; the session manager that reads and writes `session.json` is unchanged |
| `filesystem` | everything but `Layout` (the session file, the session log, the connect / disconnect scripts); `build.rs`; dependencies dirs, once_cell | paths on the PC only |
| `events` | the variants nothing produces (`Log`, `DebugGroup`, `DriversList`, `ServerRequestsSelfRestart`, `Adb`, `NewVersionFound`) and the dashboard's `Event` wrapper | events are log lines on the PC, never sent to the headset |
| `common` | the message boxes (dependency rfd) and the `show_*` helpers nothing calls | PC side |
| `session` | `build.rs`, the OpenVR header, the regex and filesystem build-dependencies: the generated file is checked in (above) | the generated code is identical, so are the default session and the schema |
| `audio`, `system_info` | `linux.rs` (PipeWire), `android.rs` (and the jni dependency) | other operating systems |

Proof, made with a throwaway program linked against the crates before and after: the default session as JSON, the default settings,
the settings schema and the serialized bytes of one instance of every packet of the handshake and of the stream are byte-identical;
and the host replaying a stream to the mock headset over the real protocol negotiates the same configuration as before.

Behaviour that did change, on the PC only:

- **No message boxes.** A panic in ALVR's code is logged ("ALVR panicked: ..." with the backtrace) and no longer also opens an
  "ALVR panicked" dialog; `show_err` (the microphone playback's error path) logs the error and no longer opens an "ALVR error" dialog.
- **Settings that are now ignored.** They stay in the schema and in `session.json` (frozen), nothing reads them any more:
  `headset.controllers.hand_tracking_interaction` (hand gestures as controller buttons), `extra.capture.startup_video_recording`
  and `extra.capture.rolling_video_files` (recording the stream to a file). They were off in every session AirFrameXR writes and
  no window offers them.
- **The adaptive bitrate (third step, 2026-12-02).** `server_core/src/bitrate.rs` was ALVR's bitrate manager: a throughput estimate from
  the headset's network latency with encoder and decoder latency limiters, and a frame-rate follower. AirFrameXR streams at a constant
  bitrate (NVENC's CBR with a VBV of 1.1 frames, the host's rate fill loop on top), no window ever wrote the adaptive mode, and the host
  rewrites a session that asks for it to the constant mode at start (`tools/host/src/nvidia_profile.rs`: its maximum throughput when set,
  else its constant value; the change is logged). The file now hands the encoder the setting and the stream's nominal frame rate, once per
  connection and when the setting changes. `video.bitrate.mode.Adaptive`, `adapt_to_framerate`, `history_size` and
  `image_corruption_fix` stay in the schema; nothing reads them. The headset is not told the bitrate mode's result in any packet: it
  sees the stream.

- **Fourth step (2026-12-02, the engine review): what the streamer needed from the core, on the PC only.** Nothing serialized was
  touched (`packets/`, the wire format of `sockets/`, `session/src/settings.rs`, the handshake and keepalive order).
  - *Typed records instead of log text* (`events/src/lib.rs`: `Record`, `set_record_hook`, `send_record`). The headset's capabilities,
    its raw per-frame report and ALVR's events (`send_event`) are handed to the hook the streamer installs; they were JSON text in
    `info!` lines that the streamer's logger parsed back, so the statistics and the phase lock they feed depended on the log level.
    Without a hook `send_event` logs the JSON as before. `StatisticsManager::report_statistics` returns the events of a report
    (`StatisticsReport`) and the statistics thread delivers them after it has released the statistics lock.
  - *The headset's log messages* (`ClientControlPacket::Log`) are logged at the level the headset gave them (they were all `info`);
    the text is the same.
  - *Threads*: every thread of the core has a name (`alvr-handshake`, `alvr-connection`, `alvr-video-send`, `alvr-game-audio`,
    `alvr-microphone`, `alvr-tracking-recv`, `alvr-statistics`, `alvr-realtime-config`, `alvr-keepalive`, `alvr-control-recv`,
    `alvr-stream-recv`, `alvr-lifecycle`), and the stream receive, tracking receive and video send threads run at
    THREAD_PRIORITY_HIGHEST (`server_core/src/lib.rs` `raise_thread_priority`: two kernel32 declarations, no crate).
  - *`is_streaming`* took the session lock and looked the client up by name for every packet of every loop: the loops now read one
    atomic per connection with the same meaning (`connection.rs` `Streaming`); a thread's first question still goes through the
    session lock, which is what makes it wait for the end of the handshake.
  - *The session file is written atomically* (`common/src/lib.rs` `write_atomic`: a temporary file in the same folder, flushed,
    renamed over `session.json`): the streamer's windows read it while a connection rewrites it.
  - *The warning for a dropped video packet* is one line a second at most, with the count (it was one per packet).
  - *`ServerCoreEvent::VideoQueueOverflow`*: a full video queue reported itself as `RequestIDR`, like the headset's own request; it has
    its own event so that the streamer's intra refresh switch can leave the headset's requests unanswered and still answer this one.
  - *Shard pacing* (lab switch, off unless the streamer calls `set_video_packet_pacing`): `sockets/src/stream_socket.rs`
    `StreamSender::set_shard_pacing` sends the shards of a packet in groups spread over a window. The bytes on the wire are the same.

Later changes are in this repository's history.
