# AI-assisted work summary for desktop mirror readability

- **Change** Improve text and pointer visibility on high-resolution Windows desktops
- **AI tool** OpenAI Codex
- **Contributor** @bitsly
- **Date** 2026-12-27

## What the AI contributed

Codex traced the desktop capture, shader sampling and pointer mapping. It implemented adjustable screen placement, filtered minification, display bounds refresh and Windows cursor rendering in tools/mirrordesktop. It retained signed corner depths through projection to prevent a partially visible screen from disappearing during head turns. It added tests for projection and checkerboard filtering and updated the mirror documentation.

## Human review and decisions

The contributor tried the original mirror at 6K, 4K and 720p, requested a larger, filtered screen and tested a 4K prototype on Vision Pro. They reported a substantial improvement and asked for Windows resize cursors. They also reproduced the head-turn blackout and confirmed the updated build looked good in the headset. Human source review remains open.

## Validation actually performed

| Check | Result | Evidence |
|---|---|---|
| Windows x64 mirror and desktop probe | PASS | LLVM-MinGW, C++17, D3D11 and Khronos OpenXR headers |
| Geometry and input | PASS | math_test.cpp including 55, 85 and 105 degree projection checks |
| Synthetic desktop probes | PASS | Local Windows adaptation of mirror_check.py, 28 SDR/HDR cases across seven desktop shapes, laser, perspective, 4K checkerboard and both directions of partial visibility |
| Real headset | PASS (visual check) | RTX 5090 and Apple Vision Pro, 3840 x 2160 Windows desktop. The enlarged filtered mirror ran at 90 fps in a short sample. The user reported improved readability and confirmed the final 90-degree build after the head-turn fix. |
| Performance comparison | NOT MEASURED | No controlled before/after timing |
| Full build and harness | NOT RUN | No MSVC build.ps1, remote builder, end-to-end headset handover or game tests |

## Limitations and risk

Mipmaps add about one third to desktop texture memory and GPU work on desktop updates. Cursor textures refresh on handle changes, so animated cursors may appear static. The keyboard shortcut may overlap a graphics driver shortcut. VR controllers, tall screens and live resolution changes still need headset testing. No new library dependencies.

## Scope fit

The changes stay in the desktop client, its tests and documentation. Windows supplies the cursor shape and Direct3D generates the mip chain. The mirror writes one width preference on keyboard adjustment.
