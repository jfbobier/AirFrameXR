# FP8 RIFE findings for 2.0.7

Ship the matched [FP8 runtime](../nvenc/rife/runtime) and keep the original RGB input path.
For AVP at 3648×3200 per eye and 100 Hz, start with RIFE at 50% per axis and HEVC P4.
The RTX 5090 tests used a local simulated display. Physical headset comfort and native RTX 40 performance remain unverified.

## What to quantize

RIFE 4.4 estimates motion at four scales. We kept both coarse blocks, the stride-2 feature extraction and the final projections at their previous precision. Only the eight repeated convolutions in each fine block use E4M3 weights and activations. FP16 accumulators and per-output-channel weight scales keep the error small. Flow and mask stay FP32.

The FP8 file is 9,502,628 bytes, down from 10,455,968 bytes. Only 16 of 44 convolutions changed. The [build and layout notes](NEURAL_RIFE_CUDA.md) describe how to reproduce it. The DLL expects layout 208 and rejects the previous layout 2.

The rendered judge compared 66 Littlest Tokyo cases with ground truth before encoding at AVP half scale. It covered head and object motion, walking and pans, with 22 cases each at ½, ⅓ and ⅔ of a frame pair. Higher PSNR on moving boundaries is better.

| Precision | Mean PSNR | Worst change from 2.0.6 | Cases losing over 1 dB |
|---|---:|---:|---:|
| Revised 2.0.6 FP16 | 33.507 dB | — | — |
| FP8 | 33.506 dB | −0.173 dB | 0 |
| FP8 with NVFP4 in the final block | 32.806 dB | −3.444 dB | 16 |

In the same precision comparison the median stereo network times were 4.448, 3.668 and 3.456 ms. The modest FP4 gain cost too much detail during fast motion. Increasing the FP4 input to 51% matched FP8's time but still lost 0.739 dB on average in a separate 33-case sweep.

## Where the time went

1. D3D11 keeps the original stereo frames for synthesis. One shader rotates the older view, fills uncovered areas from the newer frame, downsizes and pads both inputs. CUDA maps the buffers directly.
2. Within each fine block, FP8 conversion occurs **after** the two stride-2 convolutions. Both explicit feature conversions together took 0.039 ms. Converting RGB to FP8 would still leave those conversions in place.
3. At 1824×1600 per eye the five FP32 field planes occupy 116.7 MB for the pair. The old implementation expanded and updated them at every scale. The new implementation retains the four compact projections and reconstructs motion at each warp sample. It preserves the interpolation and accumulation order, then writes the full fields once. This adds 10.96 MiB of scratch memory and removes three launches.
4. Packing and field updates dropped from 1.224 to 0.553 ms summed across kernel medians in instrumented graphs. Read total time from the separate uninstrumented A/B below.

| Network size per eye | Previous FP8 | FP8 with deferred reconstruction | Reduction |
|---|---:|---:|---:|
| 672×576 | 0.621 ms | 0.599 ms | 3.6% |
| 960×1184 | 1.413 ms | 1.267 ms | 10.3% |
| 1824×1600 | 3.696 ms | 3.069 ms | 17.0% |
| 3648×3200 | 14.247 ms | 11.874 ms | 16.7% |

Medians are for one warmed stereo call on a Windows RTX 5090, driver 621.47. We interleaved the two builds in randomized order for 301 rounds at the midpoint, 155 rounds at full resolution. These measurements used the same FP8 weights. The earlier precision comparison used a separate run.

Standalone checks matched the previous FP8 fields bit for bit, including swapped images, changing output pointers, different per-eye times and caller capture. D3D11 readback also matched on two synthetic fixtures. Two further 22-case rendered comparisons changed mean band PSNR by −0.0046 and +0.0017 dB, within observed run-to-run variation.

## What to keep

In a 301-round D3D11 test with a 1° rotation and synthetic 10-bit stereo textures, the interval from history copy to fields returned fell from 4.209 to 3.589 ms. Changing shader group sizes or resource map hints brought little benefit. Packed 10-bit RGB inputs saved another 0.25 ms in a separate test, but changed individual flow components by up to 8.06 network pixels. Keep the existing planar float inputs.

Six local loopback runs held the game and stream views at 3648×3200 per eye, RIFE at 1824×1600, frame generation at 2× and HEVC at P4. Foveated encoding reduced the transmitted frame to 4288×1664. In four alternating runs (old, new, new, old), mean neural time fell from 3.82 to 3.13 ms while both streamed near 100 fps. One full-width 7296×3200 pair rose from 77.53 to 80.65 fps and still had encoder overruns. All six reported zero neural failures and zero encode errors. These measurements exclude real network and headset latency.

## The owner's settings on the RTX 5090 (2026-12-18)

Same 2.0.7 lab host (telemetry flavour), only the DLL and weights folder swapped (`AIRFRAMEXR_FG_NEURAL_DIR`): the revised 2.0.6 FP16 pair against this FP8 pair.
The owner's installed configuration: Vision Pro trade-off stream eye 1920 x 2368, 100 Hz, 240 Mbps, qp-map with the calibrated per-eye mask, network at 960 x 1184
(scale 0.5). Loopback with a simulated display, no headset. Scenarios `optional/e2e_owner_fg_x3` / `_x2` and their `_fp16` copies; judge `harness/fg_judge.py`.

| x3, 3 alternated pairs (x2: 1 pair) | 2.0.6 FP16 | 2.0.7 FP8 |
|---|---:|---:|
| Network GPU time per run | 1.64 ms (x2 1.63) | 1.21 ms (x2 1.21), every pair |
| Network GPU time per second | 97 ms (x2 68) | 72 ms (x2 50) |
| Network CPU time per run | 0.28 ms | 0.14 ms |
| Encode p50 / p95 | 5.52 / 8.39 ms | 5.10 / 7.54 ms, every pair |
| Stream | 100.0 fps | 100.0 fps |
| Total pipeline latency (client) | 62.7 ms | 62.5 ms (within noise) |
| Network failures | 0 | 0 |

The 5090 held the rate with either pair, so the saving shows as GPU time given back (about 2.5 % of the GPU at x3) and a slightly shorter encode, not as frame rate or
latency; a game that keeps the GPU busy is where it can turn into frames. Host VRAM +4 MB.

Judge at the owner's eye and views (1920 x 2368, the trade-off box), x3's two output times (1/3, 2/3), scene, head, both, stick turns 60 and 180 deg/s, walks 1 and 2 m/s:
378 paired cases, FP8 minus FP16 on the moving boundaries **-0.012 dB** (standard error 0.010; worst case -0.41 dB, none below -0.5 dB), whole frame -0.017 dB;
neural minus edge +0.79 dB with FP8, +0.80 dB with FP16.

## Field result: Gears of War: E-Day on the RTX 5090 and the Apple Vision Pro (2026-12-19)

The owner played Gears at x3 (neural, scale 0.5, 1920 x 2368 per eye, 100 Hz) on the old network (1.80 ms per run in the host log, 12-16 to 12-18 early) and on the
FP8 network (1.23 ms, 12-18 evening on) and reported it is clearly smoother. The installed release logs, windows of 10 s while playing:

| | old network | FP8 network |
|---|---|---|
| game fps, median / worst 5 % / worst 1 % | 32.5-33.3 / 28.8-32.4 / 28.1-30.3 | 33.3 / 32.9 / 30.7 |
| whole-run rendered fps, long runs | 30.0, 30.4, 32.1, 32.5 | 33.2 (100 min), 33.1 (35 min) |
| slowest tenth of a long run | 27.6-31.1 | 33.2-33.3 |
| headset "no new frame", median / 95th percentile | 0.4-0.7 % / 1.9-2.6 % | 0.3 % / 1.1 % |
| headset queue drops per 10 s, median / 95th percentile | 2-6 / 9-23 | 2 / 9 |
| skipped display periods per minute, median | 0.6-1.1 % | 0.4 % |

Reading: the old network let the game dip under the 33 fps that x3 needs at 100 Hz; the FP8 network holds it for 100 minutes. This matches the loopback result
above (less GPU time per run) and what the owner feels. The owner's conclusion: FP8 was the right path.

Not isolated: the two sets were not recorded back to back, the scene was not identical, and the build behind each network cost is inferred from the host log's
network time (1.80 vs 1.23 ms), not from a version string. Latency was not measured (the release logs do not carry it). Logs and the script:
`private/logs/2.0.7-fp8-gears-5090-2026-12-19` (not in git).
