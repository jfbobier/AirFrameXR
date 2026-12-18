# The neural frame generation network: RIFE 4.4 in our own CUDA (the recipe)

Since 1.4.2 (2026-11-22, on by default). The streamer's neural fields (docs/FRAME_GENERATION.md "Neural fields") come from one small DLL we build
ourselves: RIFE 4.4's network, hard-coded, as a chain of our CUDA kernels and CUTLASS convolutions. This page is the recipe: what the code
reproduces from the model, the weight layout, the build, the checks, and what to change for a new CUDA, CUTLASS or RIFE.

## What ships in 2.0.7

See [FP8 RIFE findings](RIFE_FP8.md) for measurements and trade-offs. The matched pair in
[`nvenc/rife/runtime`](../nvenc/rife/runtime) goes in `bin/neural` beside the host, or in the folder selected by
`AIRFRAMEXR_FG_NEURAL_DIR`. The streamer uses ABI 1. This model requires weight layout 208.

| File | Checked-in size | Contents |
|---|---:|---|
| `airframexr_rife.dll` | 985,600 bytes | CUDA kernels, CUTLASS and the static CUDA runtime, sm_89 and sm_120 |
| `rife44.afxw` | 9,502,628 bytes | RIFE 4.4 weights with E4M3 in the repeated fine layers |

The native targets are RTX 40 and RTX 50. On unsupported hardware, including RTX 30, the streamer keeps edge synthesis.
The driver provides `nvcuda.dll`. The application needs no Python, TensorRT, ONNX or CUDA toolkit installation.
See [third-party notices](../THIRD_PARTY_NOTICES.md) for the RIFE, vs-rife and CUTLASS licenses.

## Build and verification

An ordinary package can use the tested files directly. To build a new versioned DLL from source, run the following at the
repository root in Windows PowerShell before packaging.

```powershell
.\build.ps1 neural
```

The neural stage runs `nvenc/rife/build.ps1 -Out out\neural` with a Windows version resource. It checks the bundled
model SHA-256, compiles `airframexr_rife.cu` and `quant.cuh`, and records input and output hashes in `build_manifest.txt`.
The version resource and source path can change DLL bytes. Compare output fields when checking a rebuild.

`runtime.ps1` selects a complete matching pair. A verified local build in `out/neural` takes precedence over the bundled
files. The app-only build reads its checked engine snapshot. Older layout-2 outputs cannot supply the model.

| Input | Pin |
|---|---|
| CUDA toolkit | 13.5 with nvcc, crt, nvvm, cudart and cccl |
| C++ | Visual Studio C++ x64 with MSVC, detected by vswhere |
| CUTLASS | [4.8.1](https://github.com/NVIDIA/cutlass/archive/refs/tags/v4.8.1.zip), SHA-256 `3bae692ac08657dd025ac89c88d86558d433776558339f8feef9aedd02a296e5` |
| Model | SHA-256 `b38fe9bcbc4620c77b8ae235d5c6877fad26fa6a5ff6de746780ac2ab38ec48f` |

### Optional offline regeneration

The checked-in weights are sufficient to build and run the network. To regenerate them, obtain the
[pinned checkpoint](https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.4.pkl) and use the standard-library exporter.

```powershell
python -I nvenc/rife/export_weights.py flownet_v4.4.pkl regenerated.afxw
Get-FileHash regenerated.afxw
```

The exporter rounds weights to FP16 first, then selects the lowest squared error among 16 scales per output channel for
the repeated fine layers. It packs weights for the two E4M3 tensor core instructions per output group.
The checkpoint SHA-256 is `a051572810b025c35013a35f044a08e6edb516ec1ffa1ac2878a48059f30d5fa`.
`python3 harness/rife_weights_check.py` does all of this and compares: on 2026-12-18 the regenerated file was byte-identical to the
checked-in one (sha256 `b38fe9bc...`), so the shipped weights are what this exporter makes from the published checkpoint.

## The network, hard-coded

RIFE 4.4 = vs-rife's `IFNet(scale 1, ensemble off)`: four blocks at 1/8, 1/4, 1/2 and 1 of the input size, each refining the fields of the one
before. Inputs: both frames, float RGB 0..1 (clamped), and t. Outputs: flow (4 channels: x y from the output time to frame 0, then to frame 1,
in network pixels) and mask (the logit of frame 0's weight). The streamer feeds it the eye at the network's scale (half at most, `video.frame_gen_neural_scale` since 1.5.4, docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8), padded to multiples of 32.

Per block (scale s, channels c; `airframexr_rife.cu`):

| step | model code | ours |
|---|---|---|
| input | `cat(img0, img1, t)` (block 0) or `cat(warp(img0, flow01), warp(img1, flow10), t, mask)`, `F.interpolate(1/s)`, then `+ interpolate(flow, 1/s) / s` | `kPack`: one NHWC fp16 tensor, 8 channels (7 + 0) or 16 (12 + 0) |
| conv0 | 2 x (3x3 conv stride 2 + LeakyReLU 0.2): c/2, then c channels at 1/4s | CUTLASS fprop, bias + LeakyReLU in the epilogue |
| convblock | 8 x (3x3 conv + LeakyReLU), no residual in 4.4 | CUTLASS in blocks 0–1, E4M3 `qConv` in 2–3 |
| lastconv | `ConvTranspose2d(c, 5, 4, 2, 1)` to 1/2s | CUTLASS fprop, a 3x3 conv with 24 outputs (below), fp32 out |
| output | `interpolate(x 2s)`, flow x 2s, added to the fields (block 0: the fields) | `predict` at warp taps, then `kUpAcc` once for the final fields |

Shapes at the owner's stream (eye 1920 x 2368, network 960 x 1184 per eye, both eyes batched):

| block | s | c | input | conv0 out | convs at | last conv | upscale |
|---|---|---|---|---|---|---|---|
| 0 | 8 | 192 | 120 x 148 x 8 | 60 x 74 x 96 | 30 x 37 x 192 | 30 x 37 x 24 (= 60 x 74 x 5) | x 16 |
| 1 | 4 | 128 | 240 x 296 x 16 | 120 x 148 x 64 | 60 x 74 x 128 | 60 x 74 x 24 | x 8 |
| 2 | 2 | 96 | 480 x 592 x 16 | 240 x 296 x 48 | 120 x 148 x 96 | 120 x 148 x 24 | x 4 |
| 3 | 1 | 64 | 960 x 1184 x 16 | 480 x 592 x 32 | 240 x 296 x 64 | 240 x 296 x 24 | x 2 |

Equivalences the code relies on (each checked):

1. `F.interpolate(scale_factor=1/s, bilinear, align_corners False)` with an integer s reads the point s x + (s-1)/2: the pixel itself for s = 1,
   else the midpoint of 2 x 2 pixels, their mean. So the warp is computed only at the pixels the downscale reads (`kPack`), never stored.
2. `grid_sample(bilinear, padding border, align_corners True)` with the grid + flow / ((size - 1) / 2) = sample at pixel + flow, the coordinate
   clamped into the image.
3. `ConvTranspose2d(c, 5, kernel 4, stride 2, padding 1)`: output pixel (2m + py, 2q + px) reads input rows m - 1 + dr for dr in {py, py + 1}
   through kernel row ky = 3 + py - 2 dr (columns alike). So it is a 3x3 conv (padding 1) at the input's size with 4 x 5 outputs, output
   (py * 2 + px) * 5 + co, the unused taps zero; `kUpAcc` reads the parity's 5 values. Checked against `F.conv_transpose2d`: max difference
   3.8e-6 on values up to 20.
4. The bias is CUTLASS's C operand with stride 0 (CUTLASS example 17), `ScaleType::NoBetaScaling`: D = acc + bias, then LeakyReLU.

The coarse blocks accumulate FP16 features in FP32. The fine blocks use FP16 accumulation. Their two stride-2 layers
feed `qPack`, which converts the resulting features to FP8. Seven `qConv` outputs stay in FP8 and the eighth returns FP16
for the projection. Final projections, warp coordinates, flow and mask stay FP32.

## Weight file, layout 208

The 128-byte header records `AFXRIFE1`, uint32 version 208, model 44, blocks 4, convblock 8, c[4], in[4], inPad[4],
scale[4], uint64 payload size and the checkpoint SHA-256. The DLL checks the dimensions, layout and exact file length.
A final little-endian uint32 holds FNV-1a of the preceding payload bytes. Each block contains the following layers.

- conv0a: W fp16 [c/2][3][3][inPad] (PyTorch's [K][C][3][3] as KRSC, input channels 7 -> 8, 12 -> 16 with zeros), b fp16 [c/2]
- conv0b: W fp16 [c][3][3][c/2], b fp16 [c]
- convblock 0..7 in blocks 0 and 1 retain FP16 weights [c][3][3][c] and FP16 biases [c].
- convblock 0..7 in blocks 2 and 3 hold 9 × c × c packed E4M3 bytes, c FP32 scales and c FP16 biases per layer.
- lastconv as the 3x3 conv: W fp16 [24][3][3][c] (outputs 20..23 zero), b fp32 [24] (the 5 biases per parity)

The .pkl is a training checkpoint: `block_tea.*`, `contextnet.*` and `unet.*` are training-only (vs-rife's inference never loads them) and are
skipped by name; any other key left over stops the export (another architecture).

## Interface

`airframexr_rife.h`: `afx_rife_abi()` (1), `afx_rife_create(weights, n, w, h)` on the CUDA context current on the calling thread,
`afx_rife_run(img0, img1, t[n], flow, mask, stream)` (device pointers, enqueue only), `afx_rife_info`, `afx_rife_destroy`. Fixed buffers inside
hold packed input, two activation buffers and four compact projections. Each call reuses these allocations.

The streamer (`neural.cpp`): retains the D3D11 adapter's primary CUDA context, loads the DLL by name and checks the interface number, writes
both frames at the network's size into D3D11 buffers registered with CUDA (a compute pass: the older frame turned into the newer camera),
maps them, runs, unmaps (map and unmap order the D3D11 and CUDA work), and composes the output from the fields in its own pass.

## CUDA Graph replay

Each network captures the chain once on a private nonblocking stream during creation. Capture records placeholder arguments without
executing them. Each call updates the four packing nodes and final field reconstruction node before replay on the caller's stream. The image and
output addresses can change between D3D mappings, and x3 changes the timestep. The 44 convolutions and two FP8 conversions use private buffers.
Serialize calls on a network and finish the stream's work before destroying it, as the streamer does.

If capture or instantiation fails, the DLL submits the chain directly. It also uses direct submission inside a caller's own stream
capture. An unsupported or invalid node update disables internal replay before any work launches. A launch error goes back to the
caller without a second submission. The graph has 51 nodes.

**Regression test.** In an x64 Visual Studio developer prompt, after building the network with the standard cache and output paths,
run the following commands from the repository root. Set `CUDA_PATH` to the toolkit directory. The test executable stays in the build
folder and is excluded from the package.

```bat
cl /nologo /O2 /MT /EHsc /std:c++17 /I nvenc\rife /I "%CUDA_PATH%\include" harness\rife\check_replay.cpp /Fo:out\check_replay.obj /Fe:out\neural\check_replay.exe /link external\rife-build\obj\airframexr_rife.lib "%CUDA_PATH%\lib\x64\cudart_static.lib"
out\neural\check_replay.exe out\neural\rife44.afxw
```

## Historical 2.0.6 results with layout 2

On the RTX 3080 Ti Laptop GPU (driver 621.47, CUDA 13.5, CUTLASS 4.8.1), internal replay matched caller-captured individual
launches bit for bit at batch sizes 1 through 4, including back-to-back calls with different pointers and times.

**Timing.** Original published 2.0.6 DLL against the replacement, identical weights, two eyes together. CUDA events around
one warmed `afx_rife_run` with synthetic inputs, 240 interleaved rounds per size, t = 1/2. Median GPU milliseconds per call
exclude D3D prep, composition, transfer and game load.

| Padded resolution per eye | Original | Updated |
|---|---:|---:|
| 320 × 288 | 1.190 | 1.010 |
| 480 × 416 | 2.007 | 1.713 |
| 672 × 576 | 3.573 | 3.002 |
| 960 × 1184 | 10.098 | 8.359 |

At 672 × 576 the p95 fell from 3.600 to 3.029 ms. Median CPU submission fell from 366 to 18 microseconds and overlaps GPU work.
With alternating input and output buffers and t = 1/3 and 2/3, GPU medians were 3.609 and 3.032 ms. In an earlier test on a synthetic
moving pattern, switching all four blocks to FP16 sums changed the 99th-percentile flow component by 1.065 network pixels from
the original. Switching only the finer two changed it by 0.104 pixels.

**Rendered reference.** Littlest Tokyo judge at 1344 × 1146 per eye, 88 neural outputs per DLL and zero failures. Mean boundary-band
PSNR went from 32.416 to 32.411 dB at 1/2 (44 cases), 31.869 to 31.875 at 1/3 and 31.659 to 31.663 at 2/3 (22 cases each).
The renders vary slightly between runs. This update has not been tested on a headset, under game load, on a 5090 or against PyTorch.

## Original checks (2026-11-22, RTX 5090, driver 621.24)

Against PyTorch (`check_rife_cuda.py`: vs-rife's model code, same weights, judge frame pairs at 544 x 576 per eye, t = 0.5):

| case | flow, ours vs fp32 model (px: mean / p99 / max) | flow, fp16 model vs fp32 | composed picture PSNR, ours / fp16 model vs fp32 |
|---|---|---|---|
| 0 | 0.0004 / 0.004 / 0.031 | 0.0008 / 0.006 / 0.028 | 91.8 / 85.8 dB |
| 9 (walk 2 m/s) | 0.0005 / 0.004 / 0.034 | 0.0011 / 0.007 / 0.052 | 86.8 / 80.1 dB |
| 20 | 0.0004 / 0.003 / 0.024 | 0.0005 / 0.004 / 0.036 | 95.3 / 91.3 dB |
| 45 | 0.0003 / 0.007 / 0.075 | 0.0006 / 0.015 / 0.161 | 78.4 / 72.1 dB |

t = 1/3 alike (cases 9, 45: 81.9 / 77.4 and 79.2 / 78.0 dB). No NaN.

Time, both eyes: 0.72 ms at 544 x 576 per eye, 1.82 ms at 960 x 1184 (back-to-back runs, CUDA events); in the judge 0.73 ms (1032 x 1104 eyes)
and 1.77 ms (1920 x 2368 eyes); in the streamer path (`e2e_fg_neural`, 880 x 800, the probe loading the GPU) 1.24 ms, CPU 0.28 ms per run.

Frame generation judge (docs/FRAME_GENERATION_JUDGE.md), neural minus edge, boundary band PSNR: +0.91 dB (60 cases, 1032 x 1104; t = 1/3:
+0.89), +1.04 dB (36 cases, 1920 x 2368), within 0.002 dB of the earlier runtime. `e2e_fg_neural` (x2) and `e2e_fg_neural_13` (x3) pass (every generated
output composed from the fields, 0 failures, 90 fps held).

Played (the author, 5090 + Vision Pro, 2026-11-22): Hellraiser at x2 with this DLL, "works incredibly well"; at 1.5x the view wobbled (see
"Output time": the 1.5x rate was removed in 1.5.0). Not tested: the sm_86 machine code on an RTX 30 / 40 (built, never run), the PTX path, any PC
but the 5090.
The streamer's neural log lines are debug-level (debug mode only).

## Output time: why only x2 and x3 (2026-11-22, 1.5.0)

Field (the author, Hellraiser at 1.5x on 1.4.2): the view wobbled around its average; 2x and 3x were clean. The 1.5x rate and the uncapped mode
followed the game's real timing (a content clock), so each output asked the network for another time t anywhere in 0..0.98; 2x asks for 0.5,
3x for 1/3 and 2/3. RIFE 4.4 does not put the content at every asked time (`harness/rife/t_linearity.py`, 5 walking scenes; the PyTorch model
gives the same numbers, so it is the model, not this port):

| asked t | where the content lands | judge, neural minus edge (band PSNR, 60 cases) |
|---|---|---|
| 0.02-0.10 | wrong: behind frame 0 (-0.13 at 0.05) | -15.0 dB at 0.05 (0 of 60) |
| 0.15-0.45, 0.6-0.85, 0.5 | within 0.02 (1/3: 0.322, 0.5: 0.499, 2/3: 0.668) | +0.89 at 1/3, +0.91 at 0.5, +0.71 at 2/3 |
| 0.5-0.6 | stuck near 0.5 (0.55: 0.519) | +0.54 at 0.55 |
| 0.9-0.98 | beyond frame 1 | -1.7 dB at 0.95 |

In that 1.5x session 31.8 % of the outputs asked for one of the weak zones. A 1.4.2 hotfix (never released) handed the outputs near a rendered
frame to the edge synthesis and ran 0.5-0.6 with the pair reversed (0.55 -> 0.547): it stopped the wobble, but in the headset 1.5x was then no
better than the optical-flow generation, and x2 looked better. 1.5.0 keeps the fixed rates only (x2: t = 1/2, x3: t = 1/3 and 2/3, all inside
the range where the network is right) and removed the content clock, the hotfix and the 1.5x / uncapped modes. OFXR-Bridge's RIFE backend made
the same choice: whole multipliers, RIFE sampled at fixed fractions whatever the timing jitter (their V741 / V795). `t_linearity.py` stays as
the regression check of the network's output time.

## Tiles and what was measured

Original 5090 measurements at 960 x 1184 x 2 (1.82 ms): the 3x3 convs about 1.35 ms (block 3's at about 190 TFLOPS, near the 5090's fp16 with fp32 sums), `kPack` 0.22 ms,
`kUpAcc` 0.13 ms, gaps between the 52 launches about 0.1 ms.

- One CUTLASS tile for the 3x3 convs: threadblock 64 x 64 x 32, warps 32 x 32 x 32, 4 stages, `kOptimized` iterator.
- Block 3's first conv (16 input channels at the full size): the "few channels" iterator, tile 128 x 32: 150 -> 105 us. On blocks 1 and 2 it
  was slower (block 2: 27 -> 50 us), so block 3 only.
- A 64 x 32 tile for block 2's 96-channel convs: slower (44 -> 50 us each). Not kept.
- fp16 sums: 1.826 -> 1.751 ms (4 %), the error twice as large (the fp16 model's). Not kept.
- The transposed conv as our own kernel (one thread per input pixel): 372 us of 961 at 544 x 576 (block 0 has 612 such pixels). As the
  3x3 conv: 1.06 -> 0.73 ms.

Block 3's packing is still separate from its first convolution. The 16-channel full-size input is written and read once, 72 MB at 960 x 1184.

## Updating

**Another CUDA toolkit.** Install its `nvcc crt nvvm cudart cccl` components, run `build.ps1 -Cuda <dir> -AnyVersion`, then
the replay test and the rendered judge against the current FP8 build. When they pass, change `$CudaVersion` in
`build.ps1` and the pin here. Watch: compiler flags CCCL demands, deprecated GPU targets (13.x dropped everything before sm_75).

**Another CUTLASS.** Change the version, URL and SHA-256 in `build.ps1`, build, check. The 2.x convolution API used here
(`conv::device::ImplicitGemmConvolution`, `conv::kernel::DefaultConv2dFprop`, `LinearCombinationLeakyRelu`) has been stable across 3.x and 4.x.

**A new GPU generation.** Add a native target in `build.ps1` and update the device guard in `airframexr_rife.cu`.
Rebuild, run the replay and image quality checks and time it on that GPU. The FP8 build has no generic PTX fallback.

**Another RIFE.** Diff the new `IFNet_HDv3_v4_X.py` against 4.4's, then change in step: (1) the constants at the top of `airframexr_rife.cu`
(`kC`, `kIn`, `kInPad`, `kScale`, `kConvBlock`, `kLast`); (2) `export_weights.py` (key names, shapes, the training-only prefixes, the pinned
SHA-256), and the layout number in both (the DLL refuses a file of another layout); (3) `kPack`'s channel list if the block inputs change;
(4) new layer kinds need code: a residual in the convblock (an epilogue with a second source), an image encoder ahead of the blocks (later
versions have one: more input channels, another conv chain), a different last layer (e.g. a deconv to more channels + PixelShuffle: the parity
rewrite still applies, with more outputs); (5) the interface number in `airframexr_rife.h` if the inputs or outputs change. Then the same
checks: `check_rife_cuda.py` against that version's PyTorch code (the `fields` function there follows the model's forward), the judge, the
streamer scenarios.

## Why not TensorRT

The first backend (2026-11-22, same branch) ran an ONNX export of the same model under NVIDIA TensorRT for RTX 1.8.1: 198 MB of DLL + a 2.2 MB
parser, a GPU-agnostic engine built at start. The standard TensorRT lean runtime is 36 MB plus an engine per GPU and size. This DLL and its
weights are 11 MB and build in 10 s from pinned sources. Timings of TensorRT for RTX are not given here (its licence forbids publishing
benchmark results); the judge's picture quality was the same to 0.002 dB.
