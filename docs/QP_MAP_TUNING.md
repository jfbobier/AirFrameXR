# QP map and optional warp in 2.1.1

Full-frame QP-map is the launcher's default and the starting point of the bundled Apple Vision Pro profile. The generic wizard also considers encoder count and maximum width. When a default whole frame misses the encoder test's 90% budget, setup can retry with reduced peripheral resolution if the headset advertises support. It uses the second test's measured dimensions and timing. Checking an existing setup, explicit choices and imported profiles keep their settings.

The Vision Pro solver first finds the existing mild geometry. Only when compiling an automatic warp does it refine the rounded parameters. It keeps the 32-aligned dimensions, never raises either edge ratio, limits inward movement of each boundary to ten pixels, checks the rate-map margin and retains the old geometry if the search finds no improvement. The QP-only path keeps its original ellipse. Manual geometry stays manual.

In source pixels, the translation inside the full-rate interval equals its left endpoint times `1 − 1 / edgeRatio`. A fractional translation blends adjacent texels throughout the centre. The search prefers whole-pixel translations and gives a smaller bonus to even ones for 4:2:0 chroma. The same parameters travel over the existing ALVR protocol. The headset specializes the inverse lookup at pipeline creation and uses the same reconstruction and optional CAS for both bi-planar layouts.

| Trade-off case | Source per eye | Coded per eye | Translation before, x / y | Translation after, x / y |
|---|---|---|---|---|
| Balanced | 1920 × 2368 | 1632 × 1824 | 221.190 / 241.224 | 222.000 / 239.992 |
| Sharp | 3424 × 3200 | 2912 × 2432 | 393.943 / 340.599 | 391.996 / 337.995 |

The short 10-bit x265 replay used 11 predicted pictures from a one-eye video composite, scaled to an equivalent stereo payload of 150 Mbps at 100 Hz. With the narrow 0.25 transition and alignment, the Sharp centre measured 39.49 dB luma PSNR and the outer region 29.95 dB. Unwarped QP-map measured 39.36 and 34.41 dB. The original warp measured 32.92 and 29.68 dB. This source-grid bilinear inverse probe favours integer alignment. Small differences are inconclusive. NVENC, headset filtering and sustained motion need a live A/B.

**The warp's ramp stays 1.0** (owner, 2026-12-25): the replay above changed the ramp and the alignment together, and the narrow ramp was measured
on NVENC on the whole frame only. On the warp it puts the QP step on the line where the resolution starts to drop, and the warp is now the
fallback for the setups tested least. The whole frame keeps 0.25. To decide with numbers: `harness/run.py bench-quality ramp` on a session with
the warp on (the warped frame at 1.0 and 0.25, HEVC -3 / +6, at the base bitrate and at 60 % of it, each read at the map-off arm's bits).

Run `harness/milder_check.py` for the launcher geometry and `tools/wsl/check_msvc.sh` for block and mask agreement. The client has matching vectors in `tools/qp-sampling/check-warp.sh`. Rebuild the checked-in compression shader with Windows SDK FXC from the `nvenc/encoder` directory after changing its source.

```powershell
fxc.exe /T ps_5_0 /E main /O3 /Fo platform/win32/CompressAxisAlignedPixelShader.cso alvr_server/shader/CompressAxisAlignedPixelShader.hlsl
```

The earlier measurements and decisions below describe the versions tested in December before 2.1.1.

# The `qp-map` profile: what the lab measured (RTX 5090, 2026-12-04)

The question: with the warp gone (`qp-map` profile: the whole frame, foveation by the encoder's per-CTB QP delta map only), which map, and what
happens with the stream's size. Method: the quality benchmark (`harness/run.py bench-quality full`, Littlest Tokyo, HEVC 10-bit P3, split 3, AQ on),
PSNR against the native render in the centre and in the periphery. A map moves bits, so every arm is compared **at the bits the no-map run
produced** (two targets per arm, interpolated; `(extrap)` rows in the raw data are outside the two targets). Lab switches used, all test-only and
off in the build: `AIRFRAMEXR_BQ_QP_FULL=1` (the bench applies the map to the unwarped frame), `AIRFRAMEXR_QP_CENTER`, `AIRFRAMEXR_QP_EDGE`,
`AIRFRAMEXR_QP_TRANS` (the map's constants), `AIRFRAMEXR_BQ_PRESETS`, `AIRFRAMEXR_BQ_ENV` (forwarded to the benchmark by `run.py`).

## Findings

1. **The map costs no encode time.** A flat map (0/0), the real map and no map encode alike (p50 5.0 / 5.0 / 5.0 ms at P1; 7.7 / 7.7 at P3 on the
   Vision Pro frame). The +1 ms of the headset session's scenario 5 is the full frame, not the map. Split encode: the slice count and the time are unchanged
   by the map. AQ on or off: the same numbers with the map.
2. **At the same bits the map moves quality from the edge to the centre.** The delta is applied after rate control, so at one target the map
   produces about 20 % fewer bits (default map: 205 against 269 Mbps); the rate fill loop (cap x1.30) makes that up.
3. **The size does not change the map's effect much** (bits per pixel 0.30 to 0.12): the default map (-3 centre, +6 edge, transition 1.0) gives the
   centre +3.3 dB and the periphery -1.5 dB at the balanced stream (1920 x 2368 per eye, 275 Mbps), +3.4 / -1.6 at 2688 x 3200, +3.1 / -1.6 at the Vision
   Pro's 3552 x 3200 (250 Mbps). Fewer bits (150 Mbps) cost the same shape, a little less centre.
4. **A narrower transition is better at equal bits; a larger edge delta adds more to the centre than it takes from the edge** (centre / periphery, dB,
   balanced stream): default (-3/+6, T 1.0) +3.3 / -1.5; (-3/+6, T 0.25) +4.3 / -1.2; (-3/+9, T 0.25) +5.5 / -1.7; (-3/+9, T 0.1) +6.2 / -1.7. The
   centre delta adds little (-6 against -3: +0.3). PSNR does not see the boundary a narrow transition draws: the pick between these needs the owner's eyes.
5. **Pixels still matter for the encoder, not for the map.** Unwarped, encode p50 / p95 on the 5090 with split 3: 3.5 / 6.9 ms at the balanced size
   (3840 x 2368 encoded), 6.1 / 7.5 at 2688 x 3200, 8.3 / 11.7 at 120 % of that (6464 x 3840: over the 10 ms period of 100 Hz); the same streams warped
   (strong): 1.6 / 3.1, 2.4 / 3.9, 3.2 / 4.7 ms. Without split encode the unwarped frame takes 8 to 15 ms.

## The maxer (a stream above the headset's size)

- A Vision Pro at 120 % of its 3552 x 3200 eye is 8512 pixels wide unwarped: **NVENC rejects it** (width above 8192), at any preset.
- Below that limit the unwarped frame is encoder-bound: 120 % of the 2688 x 3200 stream misses a 10 ms period at p95 where the warped one needs 3.2 ms.
- The centre PSNR of the warped stream equals the unwarped one at the same size (35.7 against 35.55); only the periphery differs (27 against 37 dB).
- **So no new mechanism is needed.** The warp (`foveated` profile) is the way to serve a stream above the headset's size: it cuts the pixels about 3 times
  at the same centre quality. NVENC has no scaler of its own (SDK 13.1 guide, header and application note: none), a downscale pass would be ours and the game
  renders at the stream's density anyway (`PipelineModel`), so scaling after the render saves nothing upstream. **Best effort plus the VR guard's size
  advice** (`docs/PLAN_VR_GUARD.md` 10.4: a stream above the headset's size is brought back to it first) is the elegant answer; the profile for such a
  stream stays `foveated`, a manual choice.

## Decided (owner, 2026-12-04)

- The warp (`foveated`) stays the default: it fits more hardware (one-engine GPUs, the headset's own size inside the period). The whole frame with
  the map (`qp-map`) is the manual choice in Settings, Encoding, where the map-less `full-split` used to be (retired: read as `qp-map`).
- The map on the whole frame: centre -3, edge +6, transition 0.25 (`nvidia_profile::QP_MAP_TRANSITION_FULL_FRAME`): better than the default
  ramp in the centre and in the periphery at equal bits (finding 4). The warp's map keeps the transition 1.0: the narrower one was measured
  on the unwarped frame only. No setting: one constant per layout.
- The bits: the rate fill loop's cap is 2 (it was 1.30, and the session of 2026-12-03 sat at it with 216 of 275 Mbps produced). Lab, 250 Mbps
  at 100 Hz, this map: 248.6 Mbps produced, the factor at 1.78 (`optional/e2e_ratefill_full_frame`).
- The test-only switches of this study (`AIRFRAMEXR_QP_CENTER`, `_EDGE`, `_TRANS`, `AIRFRAMEXR_BQ_QP_FULL`, `AIRFRAMEXR_BQ_PRESETS`) never
  entered the tree; a sweep needs them back as a local patch.

## Not established

- The picture: PSNR is not perceptual. Candidates for the headset A/B on one game: default (-3/+6, T 1.0), (-3/+6, T 0.25), (-3/+9, T 0.25).
- The mask: the ramp follows the session's centre size and shift, not the mask outline; a ramp from the distance to the outline is untested (engine edit).
- Frame size spread (largest against average) under a strong map: not measured, the bench has the data.
- The Quest-eye rows of the first sweep (2064 x 2208) show a base PSNR near 34 dB where the others are near 43 and almost no map effect: treated as a
  bench reference artefact for that eye, not used.
- 3080 Ti, other presets, other content: not run. Raw data: `harness/results/*bench_quality_full*`, summaries in this session's scratchpad only.
