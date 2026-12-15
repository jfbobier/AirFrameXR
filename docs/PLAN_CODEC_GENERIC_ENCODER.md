# Plan: one NVENC encoder for HEVC and AV1, with an "Encoding and foveation" choice

Status: **plan, nothing built** (written 2026-12-14 night, after the 5090 measurements below; owner answers of the same night folded in). Base:
`origin/main` (v2.0.2 + docs); ships in 2.0.3. Owner decisions are marked **[owner]**; everything else is a proposal.
Rules that apply (CLAUDE.md): this plan is the ask for the engine changes it lists (`nvenc/`, `tools/host/`); targeted changes; a manual toggle over an
auto mode; no setting without a measurement (section 1 is it); say what was tested.

**Owner decisions (2026-12-14):**
- The streamer side only. **Nothing changes in the clients**: they carry ALVR's AV1 decode paths; the Steam Frame stays on HEVC until Valve ships
  proper AV1 decode (its client never reports AV1). No H.264 (2026-11-27).
- **One encoder per streamer session**: the encoder is built once, at start, from the compiled session: codec, foveation (Warp or QP map, one
  "Encoding and foveation" choice), resolution and refresh rate; any change needs a streamer restart (4.2). More elegant, and the performance is settled
  once the encoder is built: nothing on the frame path ever waits for a rebuild (owner, 2026-12-15).
- **A short "Encoding and foveation" choice**, proposed from the GPU and the headset, not ALVR's long list; foveation is folded into it, with the QP
  map as the more elegant alternative to ALVR's warp for the GPUs that can carry it (section 5).
- The AV1 QP map is calibrated now (done, 4.3); the two wrapper bugs found on the way are fixed by the generalised encoder (4.3); the AV1 decoder
  config is decided by the documentation (4.4).
- **Agreed 2026-12-15**: "Encoding and foveation" where today's Encoding radio is, the wizard's two rules (section 5), Warp + HEVC without the wizard;
  AV1 at the same Mbps as HEVC, a cap only after one AV1 run at 250 Mbps on the Quest 3; P4 by default in 2.0.3 (both headsets decoded P4 with
  unidirectional B on 2026-12-14); `openvr_config` leaves the host, the GUI and the harness (4.6); `session.json` itself is a later, separate plan
  (section 10).

## 1. Why: what was measured (RTX 5090, 2026-12-14)

Probes outside the engine (raw NVENC API, and the unchanged encoder wrapper as `nvenc_test` links it), then the quality bench once its bug was fixed
(`perf-p3p4`, commits `1a69e2b`, `ffe2445`). Input: the bench's own frames (Littlest Tokyo), P4, split 3, 10-bit, CBR.

| | AV1 against HEVC |
|---|---|
| Quality at equal produced bitrate, Quest 3 size (2432x1152 encoded) | +1.06 dB Y-PSNR at 81 Mbps (16 % fewer bits), +1.54 dB at 153 Mbps (20 % fewer) |
| Same, fast head turns (1920x2368 eye) | +1.28 dB at 82 Mbps (18 %), +1.60 dB at 154 Mbps (19 %) |
| Same, at 250 Mbps | about +2 dB (HEVC extrapolated: without a QP map it undershoots its CBR target, 199-232 Mbps for 250) |
| Whole frame with each codec's own QP map (qp-map profile, 1920x2368 eye, at the same bits) | centre 49.85 against 47.73 dB, periphery 42.68 against 41.78 dB |
| Encode time p50, whole frame 3840x2368 | 2.9-3.0 against 3.4-3.5 ms |
| Encode time p50, AVP size warped (4224x1664), real frames | P3 2.50 / P4 2.71 against P3 3.26 / P4 3.30 ms |
| Encode time p50, 2304x1248 warped | 1.37 against 1.55 ms; split 3 stays the right mode (AV1 split 2: 1.65, off: 2.6) |

- **The whole chain carries AV1** (5090, 2026-12-15, `e2e_live_nvenc_av1` on `perf-p3p4` 7cae995: the host's AV1 lab switch and a mock client that
  declares AV1): server_core negotiated AV1, 990 frames sent and 907 received, the received stream decodes as AV1 Main 10-bit 3552x1600 full range,
  899 of 899 frames from the requested key frame. AV1 fixtures for the file replay (7104x3200, 10-bit, 120 frames, 250 / 60 / 30 Mbps, IVF) made the
  same morning for the 3080 Ti.
- XPSNR agrees with PSNR within 0.15 dB at the measured points. The worst single frame at ~80 Mbps is not better (33.3 against 34.0 dB).
- Not measured: any headset decode (time, latency, 10-bit). 30-frame clips, one scene; PSNR is not the eye.
- Who gains: an RTX 40/50 PC (NVENC AV1 starts with Ada) with a Quest 3 / 3S or an M5 Vision Pro. HEVC for everyone else: the owner's M2 Vision
  Pro, Quest 2 / Pro (no AV1 decoder: Meta's documentation), the Steam Frame, and every RTX 30 (the 3080 Ti has no AV1 encoder).

## 2. Principles

1. **One path; the codec is data**, fixed when the encoder is built (once per streamer session). Per frame, nothing branches on the codec except
   the packet function chosen at build time (the same cost as today's HEVC call).
2. **HEVC does not move.** Gate for every step: byte-identical HEVC bitstreams for a fixed input before and after, encode p50 / p95 and the
   host's CPU per packet within noise.
3. **The codec is the user's choice, checked, never guessed**: AV1 only when the GPU encodes it; the headset's own `encoder_av1` is checked when
   it connects (ALVR's server_core negotiates and persists the result in `openvr_config.codec`).
4. **Codec facts live in one table per language** (C++ and Rust), not in scattered `if`s.
5. **The contract with the clients is ALVR's** (4.4): the clients are not touched.
6. **Few choices**: two (codec; foveation with three values), section 5; everything else is a profile constant set by measurement.
7. **NVENC only** (owner, 2026-12-15): the construction is generic over codecs (HEVC, AV1), not over GPU vendors: no AMF, QSV or software encoder, no
   encoder abstraction above NVENC. One NVENC encoder per streamer session (4.2).

## 3. Today (v2.0.2): where HEVC is fixed

Streamer and engine:
- `tools/host/src/nvidia_profile.rs:22` forces `preferred_codec` = Hevc in the session, `:79` sets the encoder's `codec` to 1; the unit test at `:278`
  asserts it.
- `tools/host/src/annexb.rs` (96 lines, HEVC only): `split_config` (VPS/SPS/PPS prefix = the decoder config), `count_vcl` (the live
  `slices_per_frame`), `split_access_units` (the `--file` replay).
- `set_video_config_nals(.., CodecType::Hevc)` at `main.rs:1057` (file replay), `encoder.rs:165` and `pipeline.rs:1180` (live).
- `main.rs:764-830`: the encoder is built at start from `openvr_config` (the last negotiation, stale after a settings change) and rebuilt at a connect
  whose negotiated stream (resolution, refresh rate, foveation) differs (after the game exits if one runs). This goes (4.2).
- `main.rs:397`: the 8192-pixel message names HEVC.
- `nvenc/encoder/platform/win32/VideoEncoderNVENC.cpp`: `FillEncodeConfig` already has ALVR's AV1 branch (`:344`); `Transmit` strips the IVF headers
  the wrapper writes for AV1 (`:151-160`); `DescribeConfig` (`:440`) and `GetEncoderEngineCount` (`:477`) query the HEVC GUID and HEVC fields.
- `NvEncoderD3D11` does not pass the base class's `bUseIVFContainer` (default true): AV1 packets get IVF headers that are then stripped.
- `nvenc/hostlib/nvh.cpp:201-283`: the QP map and the mask fill on a 32-pixel grid, values clamped to HEVC's 51.

GUI: the Encoding radio (`foveated` / `qp-map`, Settings); `Profiles.cs:23/305` (`codec = "hevc"`); `PipelineModel.cs:184` (split strips with "hevc";
the AV1 rule exists at `:19`); `VrGuard.cs:170` (2112 rows); `Settings.cs:311` (text). The wizard reads the headset's `encoder_av1` at the handshake
(`WizardModel.cs:34`, host event `client_capabilities`) and has AV1 advice strings.

Harness (inventory of 2026-12-14): 73 scenarios assert `codec == "Hevc"`, 69 `codec_name == "hevc"`, 67 `profile == "Main 10"`; every chain writes
`client.hevc`; the mock client declares `encoder_av1: false` (`tools/mock_client/src/main.rs:311`) and does not decode (ffmpeg on the dev side does);
the QP-map oracle assumes 32-pixel blocks and HEVC's QP range (`harness/lib_artifacts.py:303-367`); fixtures are HEVC files from `nvenc_test`
(`tools/remote/build_nvenc_test.ps1`); `bench-quality` reads `session.user.json` (HEVC).

## 4. Design

### 4.1 Codec traits

C++ (`nvenc/encoder/platform/win32/CodecTraits.h`, one table) and Rust (`tools/host/src/codec.rs`, `enum Codec { Hevc, Av1 }`):

| | HEVC | AV1 |
|---|---|---|
| ALVR value (`openvr_config.codec`, `CodecType`) | 1, `Hevc` | 2, `AV1` |
| NVENC GUID (caps, init, description) | HEVC | AV1 |
| QP-map / mask block | 32 px (CTB) | 64 px (superblock) |
| QP-map constants (centre / edge), whole frame T 0.25, warped T 1.0 | -3 / +6 | **-12 / +24** (measured, 4.3) |
| Highest map value (the mask's hidden blocks) | 51 | 127 (the map's int8; untested with a mask) |
| Rate fill needed with the map | yes (the map drops the bits ~20 %) | no (rate control keeps the target) |
| Unidirectional B (lab) | yes (cap) | no (cap 0 on the 5090) |
| Split, auto mode minimum height | 2112 rows | 2048 rows |
| Bitstream out | Annex B | low-overhead OBUs, size fields on |
| Decoder config sent to the client | VPS + SPS + PPS of the key frame | empty (4.4) |
| Parts per frame (the split check) | VCL NAL units | tile rows, from the frame header's tile info. Split 3 on the 5090 (2026-12-15): 2432x1152 = 1 x 3 tiles, 4224x1664 = 2 x 3, 7104x3200 = 2 x 6 (NVENC puts all tiles in ONE tile-group OBU: counting OBUs cannot see the split; the columns come from AV1's 4096 px tile width). Without split: not measured |
| File extension (dumps, fixtures) | `.hevc` | `.ivf` |

### 4.2 One encoder per streamer session

The encoder is built **once, at the streamer's start, from the compiled session** (what the user chose), never from `openvr_config` (the last
negotiation, stale after any settings change: the reason the rebuild at connect exists today). Nothing about it changes until the streamer restarts
(owner, 2026-12-15).

What it is built with, derived from the session the way server_core will derive it at connect (`alvr/server_core/src/connection.rs:540-590`):
- **Eye size**: `transcoding_view_resolution` Absolute, aligned to 32 like ALVR's `align32`. The GUI always writes Absolute (the compiled golden
  session); a session with a Scale resolution cannot be resolved before a headset connects, and the host refuses it at start ("run the wizard").
- **Refresh rate**: `preferred_fps`.
- **Foveation**: the "Encoding and foveation" choice (Warp or QP map, section 5), written into the session at start (`apply_encode_profile` already
  does it); the warp's geometry from the session's settings.
- **Codec**: the same choice. AV1 only if the GPU encodes it (`nvh_codec_supported`, `nvEncGetEncodeGUIDs`, recorded in `airframexr_gpu.json` as
  `av1_encode`); otherwise HEVC and one log line ("AV1 asked; this GPU has no AV1 encoder (RTX 40 or newer)"). Written into the session as
  `preferred_codec` (replaces the forced Hevc of `nvidia_profile.rs:22`).
- **10-bit and full range**: forced for both codecs, as today (`server_overrides_use_10bit`).

At connect server_core negotiates against the headset (unchanged): the refresh rate becomes the nearest one the headset supports, the warp needs
`supports_foveated_encoding` (or the setting's `force_enable`, `connection.rs:583`), AV1 needs `encoder_av1`. The host compares the negotiated stream
(`StreamCfg`, which gains the codec) with the encoder's. **Any difference: the host sends nothing and says which one**, in the streamer window and the
log: "this headset runs 72 / 80 / 90 / 120 Hz, the streamer was built for 100 Hz: choose one of them and restart the streamer", "this headset cannot
decode AV1: choose HEVC in Encoding and foveation and restart the streamer", "this headset cannot use the warp: choose QP map ...". The wizard and the
settings only offer what the paired headset reported, so this is a guard, not a path.

**The rebuild at connect goes** (`main.rs:764-830`: `deferred_reconfig`, the rebuild branch, the `reconfigured` / `reconfigure_deferred` events). Our
ALVR fork already stopped dropping the first connection when the negotiation changes (`connection.rs:752-756`: no SteamVR driver to restart), so the
first connect after a settings change streams at once. The NVENC reconfigure of the bitrate and the rate control's frame rate (the rate fill loop,
`GetDynamicEncoderParams`) stays: it changes no size and no buffer.

### 4.3 Encoder core (C++)

- `NvEncoderD3D11` passes `bUseIVFContainer = false`; the strip in `Transmit` goes. AV1 packets are NVENC's OBUs as they are (one less insert per
  frame; HEVC untouched).
- AV1 sequence header made explicit for the clients' parsers: `outputAnnexBFormat 0`, `repeatSeqHdr 1`, `disableSeqHdr 0`, `enableTimingInfo 0`,
  `enableDecoderModelInfo 0` (the visionOS parser misreads decoder model info), BT.709 matrix (never identity: it takes a 4:4:4 path there), full range
  as negotiated. A lab check parses the first key frame's sequence header and asserts these.
- Capabilities and the description by the active codec's GUID: engine count, size limits, split conditions, recon support. `DescribeConfig` reports
  `"codec": "hevc"|"av1"`, the map's block and range, and the fields of the active codec's config; the keys the harness and GUI read today stay.
- **The QP map on the codec's block, with the codec's constants** (lab code on `perf-p3p4` `ffe2445`, to be redone cleanly from the traits).
  **Calibration (5090, 2026-12-14, 1920x2368 eye, P4 split 3, 250 Mbps; each map read at the bits of its codec's map-off run, two targets per arm,
  the method of `docs/QP_MAP_TUNING.md`):**

  | Whole frame (qp-map profile, T 0.25) | centre | periphery |
  |---|---|---|
  | HEVC -3 / +6 (shipped) | +4.20 dB | -1.12 dB |
  | AV1 -3 / +6 | +1.11 | -0.16 |
  | AV1 -6 / +12 | +2.22 | -0.38 |
  | AV1 -9 / +18 | +3.27 | -0.62 |
  | AV1 -12 / +24 | **+4.24** | **-0.93** |

  Warped (foveated profile, T 1.0): centre HEVC +2.14 dB, AV1 -12/+24 +2.07 dB; the whole encoded frame HEVC -1.56, AV1 -0.78. So **AV1 takes four
  times HEVC's constants** (its q index is about four times HEVC's QP), the same transitions per layout, and gives the same centre gain for less
  periphery loss. AV1's rate control keeps the target with the map (256-260 Mbps against 255 without), where HEVC's drops to 199: the rate fill loop
  stays (it measures) and simply does nothing for AV1. Not measured: other sizes and bitrates, the mask with AV1, the eye.
- `nvh_codec_supported(int codec)` in the nvh C ABI, for the host and (through `airframexr_gpu.json`) the GUI.
- **The two wrapper bugs, fixed in the generalised encoder** (owner, 2026-12-14):
  - Any configuration that holds a frame back (B-frames, lookahead, a wrong output delay) deadlocks the wrapper: `EncodePicture` answers
    `NV_ENC_ERR_NEED_MORE_INPUT` and the wrapper waits for that frame anyway (the "AV1 stall" of 2026-12-14 was this, through a struct bug). The
    wrapper treats `NEED_MORE_INPUT` as "nothing to collect yet" and collects everything pending at the next success (the programming guide's
    rule); its output delay is only the caller's own pipelining (0 for the streamer). Done 2026-12-15 (`NvEncoder::EncodeFrame`), the lab's
    keep-delay diagnostic (`g_afxUniKeepDelay`, values 12 / 13) removed; the bench's unidirectional-B arm 2 is the check (owed on the 5090).
  - `nvEncDestroyEncoder` hung forever twice after a lost frame (`Shutdown` -> `DestroyHWEncoder`). Teardown after a lost frame gets a bounded wait
    (a worker with a timeout; past it the host reports and exits rather than hangs). Done 2026-12-15 (`NvEncoder::DestroyEncoderWithin`, 5 s,
    only after a lost frame: the normal teardown is unchanged; past the limit the encoder object is kept, never freed, and the host logs an
    ERROR). Not reproduced in the lab yet: that needs a lost frame injected on a GPU.

### 4.4 Packets and the client contract (Rust)

The contract all three clients accept (read from their code, 2026-12-14; upstream ALVR's `NalParsing.cpp` does the same):
- **Frames**: low-overhead OBUs with the size field on every OBU, one temporal unit per `send_video_nal`, `is_idr` = the key frame flag. No Annex B, no IVF.
- **Key frames carry the sequence header** (`repeatSeqHdr 1`): visionOS builds its real decoder from it (its placeholder is 8-bit), the Frame learns
  the picture size from it.
- **Decoder config: empty**, sent with `CodecType::AV1` when the encoder is built (before its first frame), the same bytes on every resend.
  Decided from the documentation: Android's MediaCodec takes AV1's csd-0 as an `AV1CodecConfigurationRecord` (av1C) and marks it **optional**; a raw
  sequence header is not the documented form, and an av1C record would break the visionOS and Frame parsers (they read OBUs). Apple documents little
  for AV1 in VideoToolbox (hardware decode from M3 on); our visionOS client builds its own av1C from the key frame's sequence header, so an M5 needs
  nothing else (untested: nobody here has one).

Host side:
- `annexb.rs` becomes `bitstream/{hevc,av1}.rs` behind `Codec`: HEVC's functions move unchanged; AV1 gets a small OBU walker (header byte, optional
  extension byte, leb128 size).
- `split_config`: HEVC as today; AV1 never splits (the config is set once at build). The three `set_video_config_nals` calls take the encoder's codec.
- `count_vcl` becomes `count_parts`; the stat keeps its name `slices_per_frame` (documented as "independently coded parts"). For AV1 that is the
  tile count of the frame header (`tile_info`: uniform or explicit tile columns / rows), not the number of OBUs: the 5090 chain of 2026-12-15 sent
  one temporal delimiter, one frame header and one tile group per frame with split 3 on.
- `--file` replay: the format from the content (IVF `DKIF`/`AV01`, else Annex B); AV1 units from the IVF frame headers, the key unit = the one with a
  sequence header; `CodecType` from the file.
- The 8192-pixel message from the active codec's caps.

### 4.6 No more `openvr_config` on our side (agreed 2026-12-15)

`openvr_config` is ALVR's cache of the last negotiation for its SteamVR driver, which this project does not have. With the encoder built from the
session's settings at start (4.2) its last real reader goes, so it leaves everything we own:
- **Host** (6 files): the stream from `session_settings` at start (4.2); at connect the negotiated stream comes from server_core itself, not from the
  file: our fork adds ALVR's `NegotiatedStreamingConfig` and the codec to the `ClientConnected` event (a few lines in `alvr/server_core`). Also the
  encoding gamma (`session.rs:150`), the foveation geometry (`encoder.rs:81`, `fov.rs:151`) and the stream line of the log (`session.rs:108`).
- **GUI** (5 files): it stops writing `openvr_config` (`Settings.cs:251`, `SettingsValues.cs:163`, `PipelineModel.cs:450 / 873`) and reads the stream
  size from `session_settings` (`PipelineModel.cs:917`).
- **Harness**: about 180 scenarios set `openvr_config.eye_resolution_*`, `target_eye_resolution_*`, `enable_foveated_encoding` and the foveation
  numbers in their session overrides; a script rewrites them to `session_settings.video.transcoding_view_resolution` /
  `emulated_headset_view_resolution` / `foveated_encoding` / `preferred_fps` (reviewed, then the suite run); `e2e_stale_cache` has nothing left to test
  and goes (or becomes "a stale `openvr_config` is ignored").
- **ALVR's own struct stays**: the whole `SessionConfig` is sent to the headset (`alvr/packets/src/lib.rs:146`) and the clients merge it leniently;
  server_core keeps computing `openvr_config` (no cost), nobody reads it. No fork change beyond the event.

## 5. Encoding and foveation (Settings, wizard)

**Two choices** (today's Encoding radio moves into this section and gains the codec and a third foveation value). Everything else (preset, tuning,
AQ, split mode, the map's constants, unidirectional B) stays a profile constant chosen by measurement in `nvidia_profile.rs`, not a setting.

| Choice | Values | Offered when |
|---|---|---|
| **Codec** | HEVC (default) / AV1 | AV1: this GPU encodes AV1 (`airframexr_gpu.json`). The paired headset's support is shown next to it (from the handshake): "this headset decodes AV1" / "this headset will need HEVC". |
| **Foveation** | **Warp** (ALVR's foveated encoding, the default) / **QP map** (the whole frame, foveated by the encoder's per-block QP) / **Full frame** (the picture as rendered: no warp, no QP map, no mask) | QP map: a GPU with 2 or more NVENC engines (split encode) and a whole frame within NVENC's 8192 pixels and the encoder's period (the existing `PipelineModel` prediction); otherwise only Warp, with the reason. Full frame: the same conditions as QP map (it is the whole frame too). |

- **Full frame** (owner, 2026-12-15): for a user with a high bandwidth, AV1 especially, who wants the picture to pass as it is. It is the `full-split`
  profile retired on 2026-12-04 (`docs/QP_MAP_TUNING.md`: the map costs no encode time, so "the same frame without the map" was dropped), back as a
  choice of its own: split encode stays on (always on, owner 2026-12-03), the rate fill loop keeps the bits at the setting. Never proposed by the
  wizard; a manual choice. A harness scenario covers it (`e2e_full_frame`, section 6).
- **What the section says** (owner, 2026-12-15), one line under the choice, in the seven languages: Warp and QP map are computed from the headset's
  mask profile, the one in use at the streamer start: its picture edges set the foveation (the warp's six numbers, `PictureEdgesFoveation`) and its
  outline the blocks the encoder spends almost nothing on (`video.encode_mask`: the blocks wholly outside climb to the codec's highest QP across a
  band, `PipelineModel.MaskEncoding`); Full frame uses neither. A headset with no mask profile gets the foveation of its plain profile and no mask
  (today's "no mask (no restriction)").

The wizard proposes one combination from what it already knows (NVENC's caps: AV1 and engine count; the headset's handshake: `encoder_av1`, its
size and rate; `PipelineModel`'s encode-time prediction). The user changes it by hand; a change takes effect at the next streamer start.

Two independent rules, both from what NVENC itself reports (no table of GPU models):
- **Codec**: AV1 when the GPU encodes AV1 and the headset decodes it (Quest 3 / 3S, M5 Vision Pro); otherwise HEVC (M2 Vision Pro, Quest 2 / Pro,
  Steam Frame, and every GPU without an AV1 encoder: RTX 30 and older).
- **Foveation**: QP map when the GPU has 2 or more NVENC engines and the whole frame fits (below); otherwise Warp. Full frame is never proposed.

QP map is proposed only when the whole frame fits (size and period); a stream above the headset's size stays on Warp (`docs/QP_MAP_TUNING.md`, the
maxer). **[owner]**: the wizard's proposal moves from "Warp unless chosen" to these two rules for the GPUs that can carry the map; the default without
the wizard stays HEVC + Warp.

GUI changes: the section in Settings (two radio groups, greyed values with their reason, the mask-profile line, seven languages); the host's encode
profile gains the value `full-frame` (no warp, map off, no mask: `video.encode_profile`); the retired `full-split` name keeps reading as `qp-map`, so
no saved configuration changes meaning; the wizard's existing codec advice
(`WizModel_CodecAvpAv1`, `_CodecQuest3`) tied to the proposal; `PipelineModel.SplitStrips` and `VrGuard`'s split rule get the codec; `Profiles.cs`
honours `codec`; the Statistics page shows the codec of the session and, on a refused connect, the reason (4.2).

## 6. Harness

1. **Codec as a scenario axis**: `"codec": "av1"` in a scenario sets the streamer's choice and the mock client's new `--av1` flag (`encoder_av1`), so
   server_core negotiates AV1 in the loop exactly as with a headset. AV1 checks: `codec` "AV1", `codec_name` "av1", `profile` "Main", `pix_fmt`
   yuv420p10le. **The refusals are scenarios too**: a streamer started with AV1 and a client without it, with the warp and a client without
   foveated encoding, and with a refresh rate the client does not list: no stream, and the message (4.2). `e2e_stale_cache` changes its check: no
   rebuild (`host_min_reconfigurations` becomes "0 rebuilds"), the stream flows after ALVR's one dropped connection.
2. **Mock client**: declares AV1 with `--av1` (scenario key `av1`; built on `perf-p3p4` 7cae995 and run on the 5090 on 2026-12-15). It records the
   stream from the first key frame (today it writes every frame it receives, and the frames before the requested IDR stop ffmpeg's OBU reader:
   "No sequence header available"), as `client.ivf` for AV1 (it knows the frame boundaries; IVF is self-describing), `client.hevc` for HEVC (no
   churn); one helper `stream_name(codec)` in `lib_run.py` / `lib_analyse.py` and the other readers (`frames.py`, `stamp_check.py`,
   `mirror_screenshot.py`).
3. **Decoding**: ffprobe / ffmpeg find the demuxer from the file (IVF is self-describing); AV1 decodes in software (dav1d, present in WSL) until
   d3d11va on the AMD iGPU is verified. Preflight checks for an AV1 decoder.
4. **QP-map oracles** (`lib_artifacts.qp_map_expected`, `lib_analyse.analyse_qpmap`, `lib_evaluate`) take the block size, the constants and the
   highest value from the host's `nvenc_config`, not the constants 32 / -3 / +6 / 51.
5. **Fixtures**: `nvenc_test --codec av1` writes IVF (`av1_10_250.ivf`, 30 and 60 Mbps too), built on an AV1 GPU and cached with a hash in
   `harness/cache`; the harness copies them to any rig, so **the 3080 Ti runs AV1 file replay** (no encoder needed). Streams made on 2026-12-14 can seed
   this (`openxr-sweep/harness/results/20261214T2200Z_av1_streams_5090/`).
6. **GPU gating**: `rigs.json` (or `airframexr_gpu.json`) says `av1_encode` and the engine count; AV1 live and chain scenarios are BLOCKED, not FAIL,
   on a rig without AV1; QP-map whole-frame scenarios likewise on one engine.
7. **FFI layout guard**: the nvh C ABI reports `sizeof` (and field offsets) of its shared structs; the host checks them against Rust's `size_of` /
   `offset_of!` at start and in a unit test. On `perf-p3p4` the bench already refuses to run on a size mismatch (`ffe2445`); the generalised version
   covers every struct of `nvh.h`.
8. **Full frame**: `e2e_full_frame` (the encode profile `full-frame`: no warp, `nvenc.qp_map_mode` 0, no mask blocks, split 3, the stream size
   decoded) for HEVC, and its AV1 twin on an AV1 rig.
9. **AV1 variants** (from the inventory): file replay `e2e_loopback_av1` (3080 Ti and 5090); live `e2e_live_nvenc_av1`; chain `e2e_baseline_av1`,
   `e2e_openxr_probe_av1`, one pixel oracle (`e2e_layers_av1`), one frame-class scenario (`e2e_green_idle_av1`); QP map `e2e_qpmap_on/off/mask_av1`
   and one whole-frame map scenario; reconnect `e2e_daemon_reconnect_av1` (config resend); the refusal (6.1); split `e2e_split_rules_*_av1` (5090);
   one identity stamp scenario; `bench-quality --codec av1` and the `qpcal` plan (both on `perf-p3p4`).
10. **The HEVC gate**: `nvenc_test` on a fixed input before and after each step, same md5; `harness/baseline.py` against v2.0.2; the full suite on the
   3080 Ti and the 5090.

## 7. Steps, each with its gate

1. **Foundation, HEVC only, no change in what is encoded**: the encoder built once per session from the compiled session, the refusals at connect and
   the rebuild removed (4.2), `openvr_config` out of the host, the GUI and the harness (4.6); the traits (C++ and Rust), `bitstream/` with HEVC moved, the codec in `StreamCfg`, capabilities by
   the active GUID, the map's block and constants from the traits, the two wrapper fixes, the FFI guard, the harness helpers (stream name, demuxer from
   the file, oracle parameters from `nvenc_config`). Gate: byte-identical HEVC, baseline equal, full suite PASS on both rigs.
   **Status 2026-12-15 (branch `2.0.3-codec`, laptop, no GPU):** built: the encoder once per session from the settings with the refusals and no
   rebuild (`0a7c1a6`), the C++ traits, the two wrapper fixes and the struct guard (`5b05658`), AV1's split count from the tile rows
   (`97c27a8`), `openvr_config` out of the GUI and the harness with the host's `stream_built` event (`d80f533`), the QP oracle per codec
   with AV1 maps in the local check (`1e85152`), the mock client's `client.ivf` (`476aa9b`), the refusal scenarios (`1ec0cdc`), the setup's
   rustc pin (`9d0f2d2`). Tested on the laptop: `check_cpp`, `check_msvc` (9 QP maps equal the port, 3 of them AV1), `check_host` x3,
   `test_host` (86 + 2), `check_gui`, `harness_selftest`. Owed: the gate on the GPUs (byte-identical HEVC, the suite on both rigs), the
   bounded teardown with a lost frame injected, the GUI's `uitest`.
2. **AV1 in the streamer, behind the choice (default HEVC)**: IVF off, the sequence header flags, the config contract, `--file` AV1, the GPU check and
   the preference write, the refusal at connect, the AV1 map (-12 / +24). Gate: the AV1 scenarios on the 5090, AV1 file replay on the 3080 Ti, the
   numbers of section 1 and 4.3 in `docs/PERFORMANCE_FINDINGS.md`.
3. **Encoding and foveation in the GUI** (section 5). Gate: `uitest`, `ui_matrix`, the wizard's proposals checked on the 5090 and the 3080 Ti.
4. **Headsets**: the owner's Quest 3 (AV1 10-bit decode, decode time and total latency at 150 / 250 Mbps, the QP map by eye, HEVC against AV1 by eye);
   an M5 Vision Pro if a tester has one. **[owner]** decides whether the release offers AV1; HEVC stays the default.

Not in this plan: Steam Frame AV1 (parked, section 9); any change of the stream inside a session; the HEVC lab items of `perf-p3p4` (P4 by default:
agreed for 2.0.3; unidirectional B: the owner's call), which come with the 2.0.3 branch.

## 8. Open decisions [owner]

None left in this plan (2026-12-15): the placement and the wizard's rules, AV1's bitrate (same Mbps; a cap only after the 250 Mbps run on the Quest 3)
and the scope of the per-session encoder are agreed (see the top). Measurements still owed: the Quest 3 HEVC run at the AV1 run's size (decode time,
like for like) and one AV1 run at 250 Mbps on the Quest 3.

## 9. Later: AV1 on the Steam Frame (parked, owner 2026-12-15)

**TODO when Valve's video driver on the Frame decodes AV1** (10-bit, as the stream is today). Until then the Frame stays on HEVC and nothing changes in
its client.

- **Why it is parked.** The Frame's client reports `encoder_av1` from a device check copied from the Quest client (Quest 3 / 3S only,
  `alvr/client_openxr/src/lib.rs:265` in `jfbobier/airframexr-steamframe`), so the streamer never offers it AV1. The silicon (Snapdragon 8 Gen 3) very
  likely decodes AV1; what decides is the Linux V4L2 driver Valve ships. The upstream driver's AV1 support (Qualcomm Iris, a patch series at v10 in
  December 2025) was 8-bit 4:2:0 only, its 10-bit test streams failing; one report says Valve's own Steam client on Linux Arm never offers AV1 for
  streaming. Nothing public says which codec Valve's own streaming to the Frame uses. The owner expects AV1 10-bit to work out of the box: unverified.
- **The check that unparks it (a Frame owner, about 5 minutes).** `v4l2-ctl --list-devices`, then `v4l2-ctl -d /dev/videoN --list-formats-out` on the
  decoder: an AV1 entry (`AV01`, the format the client asks for, `video_decoder/linux.rs:79`). Then decode a 10-bit and an 8-bit AV1 file at the Quest
  size (from the 5090 captures of 2026-12-14) with the Frame's V4L2 decoder.
- **The work once it passes.** The client reports `encoder_av1` when the decoder lists AV1 (from the V4L2 format list, not the device name); the
  streamer side needs nothing beyond this plan (section 5 proposes AV1 to any headset that reports it). If the driver turns out 8-bit only: the Frame
  stays on HEVC, because ALVR v20's capabilities have one 10-bit flag for every codec ("10-bit HEVC, 8-bit AV1" cannot be said) and the stream is 10-bit;
  a per-codec bit depth would be its own decision.

## 10. Later: no `session.json` (a separate plan, after 2.0.3)

The goal is right (one settings file, `airframexr.json`; no cache to go stale; no partial or BOM-damaged file to survive), but not inside this plan:
- ALVR's settings cannot disappear, only the file: the whole session is part of the wire protocol (`encode_stream_config` sends `SessionConfig` as
  JSON, the headsets merge it into their defaults), and server_core negotiates from it and keeps the pairing (`client_connections`) in it.
- So it means: an in-memory session built from a golden default compiled into the host plus `airframexr.json`; the pairing moved to a file of our own
  (with a migration of the users' paired headsets); the GUI's settings windows, the wizard and the profiles writing `airframexr.json` only; the
  harness's session-based configuration (`fixtures/session.user.json`, the `session_overrides` of about 200 scenarios) rebuilt.
- After this plan the host reads the session once, at start, and never `openvr_config`: that is what makes the removal a clean, separate step.
