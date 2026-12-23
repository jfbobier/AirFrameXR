# ×2 control timing and ALVR transport

[Governor findings and decisions](GOVERNOR_FINDINGS.md)

Source inspection and offline experiments on Arch WSL. The AirFrameXR tree is branch 2.1 at `3d8aaffb02bcf8b67463467ff06d4737774d7f74` with the preceding lab from `GOVERNOR_RECOVERY.md`. These changes touch the CPU simulator, harness and documentation. The runtime, ALVR and headset projects are unchanged. No live headset, Windows streaming, access point or NVIDIA measurement was made.

## Architecture decision

Delegate bounded recovery to the headset before a miss. The host owns pacing, targets, guardrails and the policy epoch. The client owns selection and recycling inside the existing eight-period interval, including when feedback is unavailable. A client should never stop rendering or hold an eligible picture to request permission. If the retained queue is unknown or the notice arrives too late, use the normal picker until there is evidence for a later intervention.

Treat 1 ms per direction as a favorable sensitivity point. Keep local detection, client report creation, uplink, host dispatch, downlink, client dispatch and the wait for the next useful opportunity visible separately. Frames already encoded, sent or committed cannot be changed retroactively. A permit can arrive before the next poll yet after the first valuable queue admission. Test an independent downstream path only if real measurements justify another socket.

## Source map

Line references here are to the local trees. The vendored code descends from ALVR v20.14.1 (`deps.lock.json` lines 37–44). The host fork has its own modifications.

* `alvr/sockets/src/lib.rs` lines 17–21 and `control_socket.rs` lines 22–37 and 126–184 define framed control on TCP 9943. Discovery also uses UDP 9943. `backend/tcp.rs` lines 48–49, 75–86 set TCP_NODELAY at both ends and write the framed buffer. There is no fixed per-message timer. The receiver timeout in `control_socket.rs` lines 49–94 bounds a blocking receive. A slow peer, retransmission and serialized writes can still hold up subsequent control messages.
* `alvr/server_core/src/connection.rs` lines 50 and 1046–1083 check the headset-view message on the one-second configuration loop, sending changed values via ServerControlPacket::Reserved. A newly changed value can wait almost one cycle before the send under ordinary scheduling. Reserved is an extension payload. Handshake and other sends have their own timing. `alvr/client_core/src/connection.rs` lines 482–517 enqueue these events in the vendored client. Client support must be negotiated.
* `alvr/session/src/settings.rs` lines 2093–2125 select UDP and port 9944 by default. TCP streaming is configurable. `alvr/packets/src/lib.rs` lines 20–24 define tracking 0, video 3 and statistics 4. See `alvr/client_core/src/connection.rs` lines 279–312 and 539–545, and `alvr/server_core/src/connection.rs` lines 801–825 and 1015–1044. Each direction has a shared stream writer. The server's video write lock does not directly block a client write in the opposite direction. They still share the wireless medium.
* `alvr/sockets/src/stream_socket.rs` lines 7–15, 101–138, 237–265 and 419–468 show interleaving per shard, distinct per-stream packet indices, receive buffers and queues. The shared read loop must process incoming shards. The per-stream subscriber capacity of ten is a limit, with no ten-packet batching requirement. A separate stream ID alone has no reserved Wi-Fi airtime. A new ID needs compatible subscriptions on both ends.
* `profiles/apple-vision-pro.profile.json` line 68 requests DSCP. `profiles/meta-quest-3.profile.json` from line 52 has no equivalent override. The ALVR default is disabled with EF selected if enabled unchanged. `alvr/sockets/src/backend/udp.rs` lines 34–36 and `alvr/sockets/src/lib.rs` lines 80–94 apply the marking to the socket and ignore set_tos failure. Verify the actual session, packet tags and access point mapping. The [Wi-Fi Diffserv guidance](https://www.rfc-editor.org/rfc/rfc8325.html) describes contention and differentiated access.
* `alvr/client_core/src/lib.rs` lines 302–314 and 382–396 send tracking and frame summaries directly. The latter can wait on the statistics and sender mutexes. `alvr/server_core/src/statistics.rs` lines 208–247 compute the graph's network field as a residual including tracking and video, before the report travels back. The 500 ms summary interval does not gate raw reports. `tools/host/src/logs.rs` lines 419–438 feed the phase observer and timestamp the raw callback. This is application time after processing, not a kernel receive timestamp.
* Separate Vision Pro checkout `ba7ef26339e6847f7b1a14dc9c30cd26918e6afc`, `ALVRClient/Renderer.swift` lines 943–955 and `EventHandler.swift` lines 557–564 gate reporting on Metal completion and suppress consecutive duplicate timestamps. The event loop at lines 1002–1007 sleeps 1 ms after an empty poll. This sleep concerns event consumption, not the direct stats send. The build has a patch moving stats send outside the statistics lock (`scripts/apply_core_patches.sh`, `patches/client_core-statistics-send-outside-lock.patch`). No packaged binary was inspected.
* Separate Quest checkout `c3ade6c66660c12e3a3348041c0221af51c749bb`, `alvr/client_openxr/src/stream.rs` lines 433–443 reports after swapchain release when there is a buffer and runtime time. `alvr/client_core/src/connection.rs` line 351 and `lib.rs` line 459 route it to the statistics stream. Neither path provides an independent missed-presentation heartbeat or proof of actual scanout.

## Archive method

`harness/governor_arrivals.py` deduplicates whole client_frames.csv files by bytes. For two consecutive rows, the client estimated display interval I includes the change in remaining vsync queue V. Thus the estimated submit spacing is I − V_now + V_previous. Subtract this from the host receive spacing. The result estimates a *change* in application report delay. A constant clock offset cancels. See `alvr/client_core/src/statistics.rs` lines 97–124. Compare only adjacent finite samples with positive intervals and host and inferred submit gaps through 50 ms, vsync queues in [0,100) ms and current composition time in [0,50] ms.

A missing report, timestamp reuse, callback delay, logging time, version differences, client rounding or clock error can affect this diagnostic. Filtering also excludes stalls. The archive mixes workloads and builds. Do not treat the pooled sample as device-specific or independent. The client composition column measures compositor-start to submit work. It is only a scale for exploring detection delay. It is not a measured missed-presentation detection time.

## Delay experiment

`tools/governor/src/sim/display/lanes.rs` lines 13–55 and `managed.rs` lines 78, 131 and 190–233 implement the lane experiment. The local arm receives a signal after the configured detection delay from the simulated failed poll. The remote arm first sends a pulse, waits for acceptance by the host, then receives a separate permission event. Both use the same Select policy and its original deadline. No grant rewinds a dropped picture. Both keep ordinary host feedback. The original timing experiment used 26 ms from the modeled decision to host delivery. There was no 26 ms request followed by a separate 26 ms grant. Normal host intent still travels with video (`src/sim/display.rs` from line 411). The ten-rule phase lock also uses returned reports (`src/floor.rs` line 349).

The `lanes` panel in `src/bin/modes.rs` lines 380, 497 and 568 runs seven policies. The two parent controls, local Select on each and server-authorized Select on each all compare to the ten rules. The test reuses 45 ×2 workloads from IDs 103001–103140 and six paired seeds 701–706. These are sensitivity tests on known workloads. The content, link, two-slot queue, 4 ms poll allowance and scattered retained misses match the earlier recovery study. No OFF policy was tuned or included. The `--delay` argument controls upstream pulse and receipt delivery, not tracking, video service or a measured raw Wi-Fi propagation time. `--reply` includes hypothetical host processing and response delivery. `--notice` applies only to missed-poll recognition, including the missed pulse. The client still retains the queue on an injected miss. No retroactive correction of a successful submission is simulated.

The optional `--spread` adds S × U³ per direction, using independent uniform draws per direction and display-sized wall-time slot. With S = 4 ms and a 1 ms base this gives a 1.5 ms median and about 4.43 ms p95 per leg. This is a sensitivity distribution. The 6 ms notice variant tests a callback-sized delay. The additional faults condition includes feedback loss, an outage, jitter and clock error as in the earlier lab. No independent reply loss or real Wi-Fi traffic model is included. The remote permission is deliberately optimistic.

`harness/governor_lanes.py` checks matched exposures, instantaneous equivalence, no-miss identity and independence of local decisions from the reply path. The before-poll fraction divides signals arriving within one period by all injected missed ticks including warm-up. It includes consecutive misses individually. Age8 and fresh8 use the post-burst windows after warm-up as in `GOVERNOR_RECOVERY.md`. Mean signal delay conditions on delivery. Reusing the same workload across arms and delay variants does not increase the number of independent workloads. Recommendations should follow the per-workload guard failures as well as the mean.

## Measurement plan on the devices

Use a version-negotiated per-tick telemetry stream with bounded queues and nonblocking publication. Include epoch, monotonic display counter, output sequence and both generation endpoints, queue depth, retention or consumption, event cause, time of observation and original target. Keep the same policy valid during short outages. Reject stale responses, cap their age, and fall back on epoch changes. Use the separate reliable channel for changes to the policy envelope and ordinary video headers for intended ticks. Do not require a host reply for the current display opportunity. For a transport A/B, send the same telemetry over an independent UDP socket and over a logical stream on the existing socket. Include a direct TCP control test without the one-second sender.

Stamp the local event, enqueue and write, host receive and reply, client receive and first useful action. Echo sequence numbers and use monotonic clocks. For t1 at client send, t2 at server receive, t3 at server send and t4 at client receive, log full application turnaround t4 − t1 and the residual (t4 − t1) − (t3 − t2). This follows the timing principle of [two-way active measurement](https://www.rfc-editor.org/rfc/rfc5357.html). Keep clock-rate uncertainty. Do not infer one-way tails by dividing by two. Absolute one-way estimates require an independently bounded clock mapping as discussed in [RFC 7679](https://www.rfc-editor.org/rfc/rfc7679.html). Report p50, p95, p99, losses, reordering, consecutive misses, queue-admission deadlines missed and CPU cost separately by device, traffic direction, video phase and bitrate. Test idle, normal and bursty traffic, including keyframes.

## Reproduction

Use fresh output paths. Only the last command requires private logs.

For commands using private data, set `FIELD` to the directory of recordings.

```sh
cargo test --offline --release --manifest-path tools/governor/Cargo.toml
python3 -B -m unittest discover -s harness -p 'test_governor*.py'
python3 -B harness/governor_lanes.py /tmp/afx-controller-public --full --workers 8
python3 -B harness/governor_arrivals.py "$FIELD/logs" /tmp/afx-arrivals.csv
```
