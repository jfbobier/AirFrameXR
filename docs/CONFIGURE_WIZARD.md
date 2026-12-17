# configure.exe as an auto-configure wizard: plan

Status: built on branch opt/0.3-dev (2026-10-12); since 2026-10-13 the wizard has seven pages (0-6): the former step 2 is split into 2 "Your headset says" (confirm only) and 3 "Choose a setup", and the steps after it moved up by one (tests 4, results 5, configuration 6). The numbers below in the plan text and the table ("step 3.2" etc.) are the plan's original ones: read tests as 4, results as 5, configuration as 6. Original status: steps 0-5, the handshake patch/event, the test checklist and the proposer exist and ran end to end against the mock headset (`python3 harness/wizard_e2e.py`); the reference values of step 4 are provisional, the quality benchmark's pick now sets the proposal's resolution (its other findings - foveation level, encoder preset - are shown, not applied), Quest-class headsets have no tuned profile. Today `configure.exe` (tools/gui/Configure.cs, 460 lines, WinForms .NET 4.8 compiled by Roslyn) has three
tabs (since 1.5.3 two: Manual settings, Settings assistance; pairing is the wizard's; the first start opens the wizard) - at the time of this plan: 1. Headset (pairing), 2. Benchmark (encoder test, quality benchmark, network test, each a button), 3. Settings (all the controls).
It started as a benchmark that informs a configuration; it should become a wizard that produces one.

## What exists and can be reused
| Piece | Where | Reuse |
|---|---|---|
| GPU check | `alvr_host --system-check` -> `ok`, `reason`, `nvenc_api` (NVIDIA GPU + NVENC API >= 12.2) | step 0 |
| Discovery | `alvr_host --discover <s>` (mDNS for the Vision Pro, UDP 9943 for Quest-style), `Discovery` class in Common.cs | step 1 |
| Pairing | `Session.Pair` writes `client_connections` (+ `manual_ips`) in session.json, `headset.*` in airframexr.json | step 1 |
| Encoder test | `alvr_host --live --bench 300 --encode-profile X` -> `bench` event (p50/p95, fits at 90 % of the frame time) | step 3 |
| Quality benchmark | `alvr_host --benchmark-quality` -> `bq_result` / `bq_summary` (three proposals) | step 3 |
| Scene test | host `--shim --daemon --gui --frame-gen off --frame-gen-rate half` + `bench\xr_probe.exe` (XR_PROBE_SCENE = Littlest Tokyo, runtime from this folder): the real pipeline with the headset's head pose; head samples/s, pose range seen by the app (pose csv), repeated samples, strips per packet, ALVR client stats. Then (since 1.5.0) 30 s more with frame generation x2 switched on live (stdin `frame_gen on`), measured after 6 s: streamed fps, game fps, frames shown, total latency against the first part, the synthesis that ran and the neural run's GPU time (`fg_perf`). The candidate configuration tests the neural synthesis; when the stream keeps 95 % of the refresh rate (OFXR's own benchmark counts "at refresh" the same way, fps at the display rate) neural stays, otherwise the wizard writes `video.frame_gen_synthesis` "edge" at the configuration step. A run with the user's existing settings changes nothing. The Result page shows both | step 3 |
| Network test | `alvr_host --benchmark-network 100,150,...,400` -> `bench_step` (each step judged as it ends, `ok` / `why`) / `bench_result` (clean bitrate); since 1.5.2 the streamer stops at the first step that fails, and the wizard goes past 400 Mbps (450-800) only on a cable: the headset at 127.0.0.1 (the Quest's USB bridge) or 3 ms or less of network latency at 400 Mbps | step 3 |
| Settings controls | `SettingsTab()` (resolution, fps, bitrate, foveation, audio, protocol, ...) | step 5 |
| Process/events | `HostProcess` (JSON events from a host child process) | all tests |

## The flow
0. **Gate.** `configure.exe` runs the system check first. Not NVIDIA, or older than the 40 series: a full-page "not supported" with the reason and the
   detected GPU, and only Exit. Override: `--allow-any-gpu` (configure.exe, AirFrameXR.exe and alvr_host all accept it; same effect as the existing
   environment variable) for our 3080 Ti tests. Also show which adapter will be used (laptops with an iGPU + dGPU).
1. **Headset.** List of what mDNS/UDP finds plus the known ones, merged by hostname: the paired headset from session.json (`client_connections`,
   `manual_ips`) and `headset.ip` from airframexr.json always appear in the list, marked "known" and, when mDNS has not seen it, with a reachability
   check (ping, then the ALVR handshake). The current bug is that the list only holds what discovery reported, so a headset with a fixed IP
   shows as paired but not in the list. Fix: seed the list from the known entries at start, de-duplicate with discovery results, preselect the known
   one, and show it in both places (selected + list).
2. **Your headset says.** Connect (the ALVR app open on the headset), capture the headset's advertised capabilities and show them read-only, with one
   button, "Yes, this is my headset: continue" (nothing else on the page: the stats alone took the whole width when the options sat beside them). Going
   Back from step 3 shows them again without reconnecting.
3. **Choose a setup.** Two options, both leading to the tests (step 4), stacked top to bottom with the profile's notes wrapped below: **Community profile (recommended)** (the matching or an
   imported profile, plus the network it is for) or **Manual configuration** (values pre-filled from the stats: rate, scale, foveation). Until 2.0.6 a third,
   **I have an existing ALVR configuration**, used the files as they are; it went with the ALVR import (owner, 2026-12-18): the same path now serves
   only *Check my setup* (`--diagnose`) and the unattended `--auto-mode existing`. Capabilities come from `VideoStreamingCapabilities` + `display_name` (server_core/src/connection.rs ~575). The
   current host never exposes them (only the negotiated result lands in `openvr_config`), so: a small server_core patch like
   `client-stats-log.patch` (`client-caps-log.patch`: one log line with the JSON), parsed in logs.rs into a `client_capabilities` event, and a new
   `alvr_host --handshake <s>` mode that connects, emits it and disconnects (no game, no SteamVR needed).

   | Field | Shown as | Used for |
   |---|---|---|
   | display_name, hostname, protocol id | headset name / vendor, a per-headset profile | defaults (the Vision Pro profile is the only tuned one) |
   | default_view_resolution | panel resolution per eye | resolution ceiling and the 1:1 point |
   | supported_refresh_rates | list | the display period the pipeline paces on (user picks) |
   | encoder_high_profile / encoder_10_bits / encoder_av1 / prefer_10bit / prefer_full_range / prefer_hdr / preferred_encoding_gamma | codec capabilities | shown; the encode path is fixed to HEVC, 10 bit unless the headset refuses it; gamma and range follow the headset |
   | supports_foveated_encoding | yes/no | whether the foveated layout is on |
   | microphone_sample_rate | Hz | the microphone path |
4. **Run the tests, with a checklist.** A list with an empty square in front of every item; each is ticked when done (X when failed, with the reason),
   current one marked running; Cancel and "Skip" per item; failures do not stop independent tests. All run through `HostProcess`:
   1. system check (GPU, driver, NVENC engines, power state; the existing laptop-on-battery warning)
   2. encoder speed at the handshake's resolution and rate, foveated (the real frame budget)
   3. quality benchmark (~1.5 min, picks preset / foveation geometry)
   4. network test (needs the headset): clean bitrate and loss
   5. pipeline test (needs the headset): the host's synthetic test pattern for ~20 s at the chosen rate; reads the headset's own statistics
      (decode, decoder queue, vsync queue, network, total, repeated frames) and the phase lock's convergence
   6. audio path check (default output device present, a virtual device if the user wants one)
   7. optional full-chain check (the bundled Littlest Tokyo probe through the runtime; needs the runtime registered). The probe places the scene once, from the first
      valid head pose (1.9 m ahead of the horizontal gaze, 0.2 m below the eyes), because a real headset's LOCAL space has an arbitrary origin and yaw
      (a fixed placement showed the scene on the floor, behind a corner; fixed 2026-10-13, confirmed on a Quest 3)

   Results are saved to `config\autoconfig_results.json` so steps 5/6 and support requests can use them.
5. **How your setup performs.** Each measured value next to a reference and a verdict (good / ok / poor):

   | Metric | Source | Reference (TBD, see below) |
   |---|---|---|
   | encode p95 vs frame budget | step 3.2 | < 70 % good, < 90 % ok |
   | clean bitrate, loss/s | step 3.4 | >= 200 Mbps at 0 loss good |
   | pose-to-display latency, repeated frames | step 3.5 | from the lab: stock ALVR + SteamVR on the same kind of link |
   | decode, network, queues | step 3.5 | ALVR's own statistics |

   Plus a one-line summary ("Excellent / Good / Limited") and specific advice when something is poor (6E access point in dumb-AP mode, PC on Ethernet,
   fixed headset IP, lower resolution). **Decision needed:** the reference values. Proposal: derive them from the lab comparisons (harness/compare.py)
   on the 5090 and the 3080 Ti, with stock ALVR + SteamVR as the "baseline" row.
6. **Proposed configuration.** The existing settings page, prefilled from the handshake and the tests, each value with a short reason (tooltip or a
   second column): per-eye resolution (<= panel, <= what the encoder sustains), refresh rate (highest supported that the encoder fits), bitrate (the
   network test's recommendation), foveation (supported + recommended), codec / 10 bit / gamma / range (from the capabilities), and phase
   lock (defaults from the lab), audio, idle colour. For "update existing" show what differs from the user's current values. Save writes session.json and
   airframexr.json (unknown keys preserved) and offers "Save and start AirFrameXR".

## Build order
| Phase | Content | Size |
|---|---|---|
| A | Gate (`--allow-any-gpu`), known-headset merge in the list (the IP bug), test with the screenshot mode | small |
| B | `client-caps-log.patch` + `client_capabilities` event + `--handshake`; the handshake page (now steps 2 and 3) with overrides | medium |
| C | Test sequencer: checklist control, `TestStep` runner over `HostProcess`, results file; wire the existing three tests, add the pipeline and audio checks | medium |
| D | Step 4 page: metrics table, thresholds file (`bench/reference.json`), advice text | medium (needs the references) |
| E | Step 5: proposer (`Proposal.Build(handshake, results)`), prefilled settings with reasons, update-existing diff | medium |
| F | Wizard shell: step list + Back/Next, replacing the tabs (keep "Advanced" with the old tabs for a while) | small |
| G | End-to-end in the harness: the mock client (`alvr_client_headless`, it takes `--refresh`/`--res`) plays the headset on loopback; a scripted wizard run per scenario checks every step's output | medium |

## Risks and open points
- The handshake needs the ALVR app open on the headset and the client trusted; on a first run the user may have to accept it. `--handshake` must not
  leave a connection behind.
- Quest-class headsets are not supported or tuned; the wizard shows what they advertise but only the Vision Pro profile is validated.
- Several tests need the headset; without it the wizard runs the no-headset subset and says what is missing.
- The reference values for step 4 are the one real unknown (see above).
- Laptops: GPU clocks and battery change encoder results; keep the existing clock-stability warning and show it in step 4.
- Keep the old three-tab configure.exe reachable (`--advanced`) until the wizard has been used on real headsets.

## The verdicts (rules of thumb, 2026-10-12)
Step 4 judges the measurements against targets scaled to the stream that is sent; they come from forum guidance and ALVR's documentation, not from
our own lab, and say whether a setup is likely fine:
| Item | Rule | Source |
|---|---|---|
| bitrate | about 0.13 bits per encoded pixel per frame as the minimum, 0.18 comfortable (HEVC). Foveated encoding is measured on the encoded size. Forum guidance of ~200 Mbps for 2 x 4K at 90 Hz and ALVR's 100-150 Mbps HEVC for a Quest-class stream both come to ~0.13 | user's forum notes, [ALVR settings tutorial](https://github.com/alvr-org/ALVR/wiki/Settings-tutorial) |
| codec | HEVC 10-bit; H.264 needs 3-4x the bitrate (400-500 Mbps vs 100-150) and is never recommended; AV1 only on newest GPUs and on Quest 3 (and newer Vision Pro chips); AirFrameXR encodes HEVC today | ALVR docs, Meta developer media guidance |
| encoder | 5-10 ms per frame, and under 90 % of the frame time | forum guidance |
| network / decode | about 10 ms / 5-8 ms at high bitrates | forum guidance, Virtual Desktop developer comments on decode time |
| Wi-Fi | first Vision Pro (M2): Wi-Fi 6 on 5 GHz only (no 6 GHz), 160 MHz channel; Quest 3: 6 GHz; Quest 2: Wi-Fi 6 / 5 GHz; PC on Ethernet | Apple specs / FCC filing, ALVR docs |
Per-headset profiles (HeadsetProfile in tools/gui/Reference.cs): Vision Pro (tuned), Quest 3, Quest 2 / Pro, generic. Not found in forums: an authoritative
Vision Pro bitrate or millisecond targets for the network; those stay rules of thumb until the lab comparisons give measured ones.
Measured on the real Vision Pro (M2) link: about 360 Mbps carried cleanly.
