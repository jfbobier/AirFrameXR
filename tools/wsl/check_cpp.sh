#!/bin/bash
# clang-cl syntax/semantic check (no codegen, no shaders, no link) of the OVRShim driver and the host's C++ library against
# the MSVC + Windows SDK headers (run tools/wsl/setup.sh once). Catches type and API errors before the builder does.
R=$(cd "$(dirname "$0")/../.." && pwd); D=$R/external/_wslcheck
B=$D/shim; mkdir -p "$B"
W="/imsvc $D/win/msvc /imsvc $D/win/ucrt /imsvc $D/win/um /imsvc $D/win/shared /imsvc $D/win/winrt /imsvc $D/win/cppwinrt"
NOWARN="-Wno-microsoft-include -Wno-unknown-pragmas -Wno-pragma-pack -Wno-ignored-attributes -Wno-ignored-pragma-intrinsic -Wno-nonportable-include-path -Wno-deprecated-enum-enum-conversion -Wno-deprecated-anon-enum-enum-conversion -Wno-switch"
rc=0
# --- shim: OVRNull sources + our overrides (as tools/remote/build_shim.ps1 assembles them), stub shader headers
rsync -a --exclude 'OVRNull.vcxproj*' --exclude bin --exclude obj "$R/external/VDXR/OVRNull/" "$B/"
cp -r "$R/ovrshim/"* "$B/"
for n in ReprojectVS ReprojectPS LayerVS LayerPS LayerCubePS; do printf '#pragma once\nconst unsigned char k_%s[] = {0, 1, 2, 3};\n' "$n" > "$B/$n.h"; done
echo "== ovrshim/driver.cpp"
clang-cl /std:c++20 /EHsc -fsyntax-only /W3 /D OVR_DLL_BUILD /D NDEBUG /D _WINDOWS /D _USRDLL $EXTRA_DEFS /D _SILENCE_CXX17_CODECVT_HEADER_DEPRECATION_WARNING $NOWARN \
  /I"$B" /I"$R/external/VDXR/external/LibOVR/Include" /I"$R/external/VDXR/external/LibOVR/Include/Extras" /I"$D/wil/include" $W "$B/driver.cpp" || rc=1
# --- host library and the encoder (nvenc/encoder: our own sources since the refactor after 1.5.4), with tools/host/build.rs's include paths
E=$R/nvenc/encoder
for f in hostlib/nvh.cpp hostlib/nvh_ipc.cpp hostlib/nvh_fg.cpp hostlib/nvh_gpu.cpp hostlib/framegen.cpp hostlib/neural.cpp hostlib/bench.cpp hostlib/simviewer.cpp \
         encoder/alvr_stubs.cpp encoder/platform/win32/VideoEncoderNVENC.cpp encoder/platform/win32/NvEncoder.cpp encoder/platform/win32/NvEncoderD3D11.cpp \
         encoder/platform/win32/FFR.cpp encoder/platform/win32/shared/d3drender.cpp encoder/platform/win32/d3d-render-utils/RenderPipeline.cpp \
         encoder/platform/win32/d3d-render-utils/RenderUtils.cpp encoder/ALVR-common/exception.cpp; do   # (STBI_NO_SIMD below: stb_image.h's cpuid probe trips clang-cl; MSVC builds it as is)
  echo "== nvenc/$f"
  clang-cl /std:c++17 /EHsc -fsyntax-only /DNOMINMAX /DSTBI_NO_SIMD /DAIRFRAMEXR_SIMRIG -Wno-everything /I"$E" \
    /I"$E/platform/win32/d3d-render-utils" /I"$E/platform/win32" /I"$R/nvenc" /I"$R/nvenc/hostlib" /I"$R/ovrshim" \
    /I"$R/third_party/stb" /I"$R/third_party/nvof" /I"$R/nvenc/rife" $W "$R/nvenc/$f" || rc=1
done
echo "== tools/probe/xr_probe.cpp"
clang-cl /std:c++17 /EHsc -fsyntax-only /DNOMINMAX /DSTBI_NO_SIMD -Wno-everything /I"$R/external/VDXR/external/OpenXR-SDK/include" /I"$R/nvenc/hostlib" /I"$R/third_party/stb" $W "$R/tools/probe/xr_probe.cpp" || rc=1
echo "== tools/probe/xr_modsim.cpp"
clang-cl /std:c++17 /EHsc -fsyntax-only /DNOMINMAX /DSTBI_NO_SIMD -Wno-everything /I"$R/external/VDXR/external/OpenXR-SDK/include" /I"$R/nvenc/hostlib" /I"$R/third_party/stb" $W "$R/tools/probe/xr_modsim.cpp" || rc=1
echo "check_cpp: $([ $rc = 0 ] && echo OK || echo FAILED)"; exit $rc
