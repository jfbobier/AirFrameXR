# Third-party notices

## In this repository
| Component | Where | License | Notes |
|---|---|---|---|
| ALVR encoder sources (v20.14.1) | `nvenc/encoder/` | MIT, Copyright (c) 2018-2019 polygraphene, (c) 2020-2024 alvr-org: `third_party/licenses/ALVR-LICENSE.txt` | modified (part of this project's code since the refactor after 1.5.4) |
| NVIDIA Video Codec SDK header `nvEncodeAPI.h` (12.2) | `nvenc/encoder/alvr_server/` | MIT-style notice in the header, Copyright (c) 2010-2024 NVIDIA Corporation | |
| OVRShim (fork of VDXR's OVRNull) | `ovrshim/` | MIT, Copyright (c) Matthieu Bucchianeri: `third_party/licenses/VirtualDesktop-OpenXR-LICENSE.txt` | files that came from VDXR keep their MIT header; built inside the VDXR checkout (its LibOVR headers are not vendored here) |
| NVIDIA Optical Flow SDK headers (5.0.7) | `third_party/nvof/` | MIT-style notice in the headers, Copyright (c) 2019-2023 NVIDIA Corporation | frame generation: the flow engine is in the display driver (`nvofapi64.dll`, Turing and later), loaded at runtime; no NVIDIA binary is shipped |
| cgltf 1.14 | `third_party/cgltf/` | MIT (in the header) | offline scene converter only |
| stb_image 2.30 | `third_party/stb/` | public domain / MIT (in the header) | host benchmark renderer |
| ALVR Rust crates (v20.14.1: `server_core`, `session`, `sockets`, `packets`, `audio`, `events`, `common`, `filesystem`, `server_io`, `system_info`; `client_core` and `graphics` for the lab's mock headset) | `alvr/` | MIT, Copyright (c) 2018-2019 polygraphene, (c) 2020-2024 alvr-org: `alvr/LICENSE` (the text of `third_party/licenses/ALVR-LICENSE.txt`) | upstream commit `a9f6542f` with our changes, listed in `alvr/README.md`; this repository's code since 2026-12-02, no longer synced with upstream |
| OpenVR SDK header `openvr_driver.h` (1.16.8) | `alvr/openvr/headers/` | BSD-3-Clause, Copyright (c) 2015 Valve Corporation: `alvr/openvr/LICENSE` | read by the build of ALVR's session crate (the device property names of its settings schema); not compiled |

Versions, sources and checksums: `third_party/README.md`, `deps.lock.json`.

## Fetched at build time (not in this repository)
- **VirtualDesktop-OpenXR** (MIT, Copyright (c) Matthieu Bucchianeri, github.com/mbucchia/VirtualDesktop-OpenXR), through our fork
  github.com/jfbobier/VirtualDesktop-OpenXR (branch `airframexr`: upstream plus our commits, `docs/UPSTREAM.md`) at the commit in
  `deps.lock.json`, with its submodules (OpenXR SDK: Apache-2.0; LibOVR; FidelityFX; fmt; cJSON; ...): the OpenXR runtime DLL is
  built from it (`tools/remote/build_vdxr.ps1`).
- **Draco 1.5.7** (Apache-2.0) and the *Littlest Tokyo* GLB: only for the offline scene converter (`tools/bench_scene/build.sh`).
- Neural frame generation (lab branch `fg-neural`, not in the release zip yet; `nvenc/rife/build.ps1`, docs/NEURAL_RIFE_CUDA.md):
  **CUTLASS 4.8.1** (BSD-3-Clause, Copyright (c) 2017-2026 NVIDIA Corporation & affiliates: `third_party/licenses/CUTLASS-LICENSE.txt`), headers
  compiled into `airframexr_rife.dll` together with the CUDA runtime (`cudart_static`, NVIDIA CUDA EULA, redistributable part);
  **RIFE 4.4** weights (MIT, Copyright (c) 2021 hzwer, Practical-RIFE: `third_party/licenses/Practical-RIFE-LICENSE.txt`), downloaded from
  vs-rife's release (MIT, Copyright (c) 2021 HolyWu: `third_party/licenses/vs-rife-LICENSE.txt`; its model code is what the DLL follows) and
  converted to `rife44.afxw`.

## In the release zip
- `alvr_host.exe`: AirFrameXR + ALVR (MIT) + 263 Rust crates, listed with their licenses in
  `third_party/licenses/alvr_host-crates.txt`. All are permissive (MIT / Apache-2.0 / BSD / ISC / Zlib / Unicode-3.0 / BSL-1.0)
  except six under **MPL-2.0** (`symphonia*`, `webpki-roots`, `option-ext`), used unmodified; their source is at crates.io.
- `virtualdesktop-openxr.dll` / `.json`: VirtualDesktop-OpenXR (MIT), our fork as above.
- `LibOVRRT64_1.dll`: OVRShim (MIT).
- `opencomposite\bin\vrclient.dll`, `vrclient_x64.dll`: **OpenComposite** (OpenVR -> OpenXR, https://gitlab.com/znixian/OpenOVR), **GPL-3.0-or-later**, the
  project's own prebuilt DLLs, unmodified, revision `a27e7e6a64bdcd1eff6b7fba1ea2ea34bcf1273d` (1.0.1539). They are separate programs that games load; AirFrameXR does not link to
  them and only points the system-wide OpenVR runtime path at them when the user switches the launcher's OpenVR translation on. Licence texts: `docs\licenses\OpenComposite-*.txt`
  (GPL-3, Valve's OpenVR headers, inih); the corresponding source (`OpenOVR-a27e7e6...tar.gz`), the hashes and the origin are in `opencomposite\` (`SOURCE.txt`).
- `bench\littlest_tokyo.vab`: **"Littlest Tokyo" by Glen Fox** (glenatron, https://sketchfab.com/glenatron), licensed
  **CC-BY-4.0** (https://creativecommons.org/licenses/by/4.0/), from the three.js examples (r169). Changes: converted to
  AirFrameXR's format (meshes decompressed, simplified shading), shown inside a room tiled with the scene's own texture.
- `bench\sakura_breeze.mp3`: the music of that scene. **Sakura Breeze by Roa Music** | https://soundcloud.com/roa_music1031 .
  Royalty Free Music by https://www.free-stock-music.com . Creative Commons / Attribution 3.0 Unported License (CC BY 3.0),
  https://creativecommons.org/licenses/by/3.0/deed.en_US . Changes: the first 75 seconds, re-encoded (128 kb/s, 48 kHz) with a fade in and out.

## Related projects (not in this repository, not in the zip)
- **OFXR-Bridge** (LGPL-3.0, github.com/tig3rmast3r/OFXR-Bridge): the frame-generation synthesis recipe and safety rules were studied from its
  code and re-implemented in `nvenc/hostlib/framegen.cpp` (the "classic" synthesis); no code copied.
- **VectorXR** (MPL-2.0, github.com/DienerTech/vectorxr, by DienerTech LLC): the edge-aware synthesis (vector median, source-solved flow,
  per-pixel candidate choice at motion boundaries, doubtful motion shrinking toward the real frame, its default tuning) was studied from its
  code and re-implemented in `nvenc/hostlib/framegen.cpp`; no code copied.

AirFrameXR is not affiliated with or endorsed by the ALVR project, Apple, NVIDIA, Virtual Desktop or Glen Fox. OFXR-Bridge and VectorXR are independent projects; AirFrameXR is not affiliated with them either.
