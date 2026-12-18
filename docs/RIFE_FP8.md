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
