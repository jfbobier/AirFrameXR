# Relationship to upstream (how much is forked)

ALVR's Rust crates are no longer an upstream we track (the owner, 2026-12-02): ALVR moved on to v21 and v20 is frozen, so the v20.14.1
crates we use are ordinary code of this repository, in `alvr/` (until then they were fetched at a pinned commit and patched at every
build). The protocol stays ALVR v20's: our headset apps speak it. VirtualDesktop-OpenXR is a real fork since 1.3.11: we own both sides
of its libOVR boundary (VDXR above, OVRShim below), upstream plus our commits; upstream changes come in by merge, and
a conflict is the loud failure. Upstream is maintained but slow (two small commits between 2026-09-06 and 2026-10-08).
| Upstream | How it is used | Changes |
|---|---|---|
| **ALVR v20.14.1** (Rust) | the crates `alvr_host` and the lab's mock headset link (`server_core`, protocol, sockets, audio, session; `client_core` in the mock headset), carried in `alvr/` as this repository's code (upstream commit `a9f6542f`; which crates and why: `alvr/README.md`); `tools/host` and `tools/mock_client` are members of that workspace, built in place | no longer synced with upstream. What differs from upstream `a9f6542f` is listed in `alvr/README.md`: the 11 former build-time patches, now plain code: lab and telemetry hooks (the loopback one is compiled into `alvr_host.exe` through the shared `sockets` crate, inactive unless `ALVR_BIND_IP` is set), the host's message to our headset app, no SteamVR restart, and since 1.5.4 `server_core` without what only ALVR's dashboard and SteamVR driver used (the web server, the built-in adb mode for a Quest on USB, the driver's C API, the face/body/VMC OSC exporters) and their crates; only the crates in use were kept, and inside them only what the streamer and the mock headset reach (what was removed, and the proof that a v20 headset sees no difference: `alvr/README.md`). The session schema is unchanged: the windows and the headsets read it (tried and declined 2026-12-01: with the removed features' fields taken out of `settings.rs`, every headset, our Quest fork and visionOS core included, falls from ALVR's strict decode of the streamer's settings to its lenient merge, which resets every dictionary setting to the headset's defaults and silently drops `openvr_config` and the server version; no visible change at the time, a trap for later) |
| **ALVR encoder C++** (`VideoEncoderNVENC`, `NvEncoder*`, foveated encoding `FFR`, ~3,900 lines + NVIDIA's `nvEncodeAPI.h` 12.2) | **our own code** in `nvenc/encoder/` since the refactor after 1.5.4 (taken from ALVR v20.14.1, MIT; no longer compared with upstream) | what `tools/host/build.rs` used to patch into build-time copies is in the sources: 10-bit texture formats, NVENC SDK 12.2 field names, split-frame encoding, the QP delta map, zero-copy input, reconstructed-frame output, the driver's own error text, a config dump. The two foveation shaders have their sources beside the linked bytecode (`tools/wsl/check_hlsl.sh` compares them); the foveation pass makes its intermediate texture only on the copy path |
| **VirtualDesktop-OpenXR** (the OpenXR runtime) | the fork `jfbobier/VirtualDesktop-OpenXR`, branch `airframexr`, built at the commit pinned in `deps.lock.json` (`tools/remote/build_vdxr.ps1`); `upstream_hash` there is the upstream commit last merged | our commits (`git log <upstream_hash>..<full_hash>`): per-eye visibility on quad/cylinder/cube layers in "Oculus runtime" mode, all 6 faces of cube swapchains, the runtime's display name, VDXR's own running start off (the game's `xrWaitFrame` waits for the shim's release), the cube-layer extension advertised (these five were build-time text patches until 1.3.10), no slice copy or commit when the app released nothing (texture arrays, MSAA), per-frame facts to OVRShim (`ovrshim_Trace`, `docs/ARCHITECTURE.md`) |
| **VDXR's OVRNull** (sample "null" LibOVR driver) | `ovrshim/` = OVRShim, the one real fork | `driver.cpp` grew several-fold, plus new files (IPC, layer shaders); the rest of OVRNull is used unchanged |

Everything else is new code: the host (`tools/host`, Rust), the encoder library and benchmark
(`nvenc/hostlib`, C++), the GUIs, the installer scripts, the mock client, the OpenXR probe and the harness.

## Taking upstream changes into the VDXR fork

**Rule (the owner, 2026-11-20): the fork takes only what the maintainer (mbucchia) has merged into upstream `main`.** An open or third-party pull
request is not cherry-picked, however useful: it waits until upstream merges it, then comes in with the next merge.

**Except features we do not want (the owner, 2026-12-10): the fork keeps in sync with upstream, all of it, but not a cosmetic feature that costs
the frame path for little value.** It comes in with the merge (no cherry-picking) and a fork commit right after takes out its hooks, so its code is
never called and a later merge conflicts only if upstream changes those few lines. Taken out so far:
- **ZenOverlay** (upstream `560f4b0`, PR #56, 2026-11-30): an optional desktop quad fed by an external capture app (its own green-key shader,
  `ZenOverlayKeyPS.hlsl`), 712 lines plus a check in every `xrEndFrame`. Its hooks: `appendZenOverlayLayer` in `frame.cpp`, `cleanupZenOverlay` in
  `session.cpp`. (It is not PR #53's alpha cache: that change is still open upstream and still waits.)

Before each release, and whenever upstream moves:

1. **Look**: `tools/vdxr_upstream_check.sh` lists the commits on upstream `main` since the last merge (`upstream_hash` in `deps.lock.json`), and,
   for information only, upstream's open pull requests (the ones to watch for a merge).
2. **Merge in a checkout of the fork** (`jfbobier/VirtualDesktop-OpenXR`): upstream `main` by `git merge upstream/main` on a lab branch made from
   `airframexr`, never a rebase (our commits keep their hashes, the pins of older releases stay valid); a conflict is resolved in the merge commit.
3. **Measure before pinning**: `AIRFRAMEXR_VDXR_COMMIT=<the new head> python3 harness/run.py build vdxr` (it deploys to `out\vdxr-shim`), then the
   VDXR scenarios interleaved against the pin (`run.py build vdxr` without the variable for the other arm): `e2e_openxr_probe`, `e2e_baseline`,
   `e2e_layers` (composition layers: alpha, cube, cylinder), `e2e_probe_array`, `e2e_probe_msaa`, `e2e_probe_array_resubmit`, each run with
   `AIRFRAMEXR_LAB_IDLE_GPU=10`, compared with `harness/ab_report.py` (no metric worse beyond noise, no check newly failing).
4. **Pin**: push the lab branch's merge onto `airframexr` (the owner's go: it is public), then in this repository `deps.lock.json`: `full_hash` = the
   new head, `upstream_hash` = the upstream commit merged, and the note; one commit with the scenarios' result.
   `tools/remote/build_vdxr.ps1`'s header lists our commits: add the new one.

State (2026-12-10): upstream `5305c43` (2026-12-09) merged into the fork (`69e7f8e`), ZenOverlay's hooks taken out (`da4a414`), pinned in
`deps.lock.json` the same day **without step 3** (the builder was offline; the owner's go): the lab A/B against `46deebb` is owed. What came in:
the LibOVR header (`37a9973`: VDXR's private constants of `OVR_Ext.h`, the Quest Pro / Quest 3 headset types and the one-eye layer flags, moved
into mbucchia's LibOVR header with the same values; the Index controller type and profile removed; nothing for the shim, which uses its own
names and reports Touch controllers), the Steam Frame controllers (`2b24979`, `6b8f6b5`, `5c7626e`, `5305c43`: the profile is chosen from
`ovr_GetInt("HmdModel")`, which the shim answers with the default 0, so our headsets keep the Touch profile without finger sensing), the
sample scene (`376fa2c`) and ZenOverlay (`560f4b0`, not used, above). Submodules: LibOVR `306729e`, OpenXR-MixedReality `4c67fe0`. Checked:
clang-cl on the changed files (`tools/wsl/check_vdxr.sh`; `action.cpp` and `hand_tracking.cpp` fail there the same way on `46deebb`: the
check's stubs), then the MSVC build of the release package. Open upstream: PR #53 (jfleezy23, 2026-10-11, "Reuse alpha preprocessing shader
and constant buffer"): VDXR recreates a compute shader and a constant buffer on every alpha correction of a secondary layer (games with HUD
quads: every frame); the PR creates them once. Our fork has the same code. **Not taken** (the rule above): it comes in with the merge after upstream merges it. Our experiment branch
`airframexr-slices` (`dffe237`, texture-array slices) adds a flag to `OVR_Ext.h`, which upstream deleted: it conflicts there if revived.

2026-12-15 (2.0.3, owner's go): one fork commit on top, `6364782`: the app's GPU time to OVRShim as `ovrshim_Trace` kind 10 whatever the
backend (upstream sends it only to Virtual Desktop, `ovr_SetFloat("AppGpuTime")`); pinned in `deps.lock.json`. An upstream merge keeps it.

## OpenXR SDK 1.1.65 in AirFrameXR 2.1.0

On 2026-12-24, AirFrameXR 2.1.0 pinned [VDXR merge `449a118`](https://github.com/jfbobier/VirtualDesktop-OpenXR/commit/449a11864d31340143fa56beb98f13cbd7132a8f).
The merge joins the AirFrameXR fork at `6364782` with [upstream `3678df0`](https://github.com/mbucchia/VirtualDesktop-OpenXR/compare/5305c434097ea527dddce9c5135b0394c0418bfc...3678df0945d5cdff7aa321c27bfbc5cfd5c0e749).
The four updated submodules are OpenXR-SDK, OpenXR-SDK-Source, OpenXR-CTS and OpenXR-MixedReality.
The SDK headers move from 1.1.62 to 1.1.65. The [loader change](https://github.com/KhronosGroup/OpenXR-SDK-Source/blob/040046ba7934bf01265b6e95b8a2bd674a2f20f9/src/loader/manifest_file.cpp#L421-L470)
lets Windows continue enumerating API layers past an invalid registry entry. AirFrameXR builds this loader for its own
probe and desktop mirror. Games supply their own loaders.

The upstream hand-tracking changes affect Steam Frame finger sensing and hand data source selection. Since 2.0.3 the shim can
report model 12 for Steam Frame controllers. Finger sensing also needs the `VirtualDesktop.BodyState` mapping, which AirFrameXR
does not produce. The merge leaves frame submission, swapchains, the ZenOverlay exclusions and the GPU timing hook unchanged.

On an existing builder, build `vdxr` before rebuilding `probe` and `mirrordesktop`. Setup and the VDXR build check
`build/oxr-sdk/loader-source.txt` against the OpenXR-SDK-Source commit. A missing or different stamp triggers a CMake build.
The stamp records the new revision only after the build succeeds. This also applies when switching the lab back to an older VDXR.

On Windows x64 with MSVC, the runtime, release shim, loader, probe, mod simulator and desktop mirror built successfully.
The probe headers and generated loader headers both reported 1.1.65. A test app found a temporary API layer. With
`XR_RUNTIME_JSON` scoped to the test process, OpenXR 1.0 and 1.1.65 requests both loaded the pinned DLL, enumerated 36
extensions and created and destroyed an instance with D3D11, cube and cylinder extensions enabled. No graphics session was started.

The owner waived the NVIDIA A/B in step 3 for this update only. No headset or frame pacing measurements were taken.

## Upstream `e063d15` in AirFrameXR 2.1.1

On 2026-12-31 the fork merged [upstream `e063d15`](https://github.com/mbucchia/VirtualDesktop-OpenXR/commit/e063d154ec6d1673e5537a2ef96985780f3f391b)
(`772d4c6`), the last upstream commit on top of `3678df0`. It moves `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT` from `createInfo.usage`
to `createInfo.flags` in `vulkan_interop.cpp`, so a Vulkan app that asks for a mutable-format swapchain gets it. It only touches Vulkan
interop; AirFrameXR's D3D11 path is unchanged. Not run with a Vulkan game (built, not tested).
