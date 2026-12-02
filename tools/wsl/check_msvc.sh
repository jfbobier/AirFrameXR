#!/bin/bash
# The host's C++ (nvenc/hostlib, nvenc/encoder) compiled by the real MSVC compiler of this PC through WSL interop (every file, /c, the
# flags tools/host/build.rs gives the cc crate), then two programs linked: nvenc_test.exe (the standalone encoder test) and qpmap_test.exe
# (nvenc/qpmap_test.cpp with the WHOLE library: an unresolved or duplicate symbol anywhere in it fails that link). qpmap_test.exe is then
# run (it needs no GPU: settings, mask, the QP map builder) and its maps compared with the harness's Python port
# (harness/qpmap_local_check.py): the encode profiles' QP maps, `qp-map` included. Stronger than check_cpp.sh (clang-cl, syntax only),
# weaker than the builder (no Rust in the link, no encoder run).
# Needs a Visual Studio or Build Tools installation with the C++ toolset on the Windows side. Objects go to a folder in the Windows
# temp directory. Usage: tools/wsl/check_msvc.sh
R=$(cd "$(dirname "$0")/../.." && pwd)
VCV=$(ls "/mnt/c/Program Files/Microsoft Visual Studio/"*/*/VC/Auxiliary/Build/vcvars64.bat "/mnt/c/Program Files (x86)/Microsoft Visual Studio/"*/*/VC/Auxiliary/Build/vcvars64.bat 2>/dev/null | sort -V | tail -1)
[ -n "$VCV" ] || { echo "check_msvc: no vcvars64.bat under C:\\Program Files*\\Microsoft Visual Studio (install the C++ toolset)"; exit 2; }
WT=$(wslpath "$(cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')")/airframexr_msvc; rm -rf "$WT"; mkdir -p "$WT"
W() { wslpath -w "$1"; }
N=$(W "$R/nvenc"); E=$(W "$R/nvenc/encoder")
INC="/I\"$E\" /I\"$E\\platform\\win32\\d3d-render-utils\" /I\"$E\\platform\\win32\" /I\"$N\" /I\"$N\\hostlib\" /I\"$(W "$R/ovrshim")\" /I\"$(W "$R/third_party/stb")\" /I\"$(W "$R/third_party/nvof")\" /I\"$N\\rife\""
LIBSRC="hostlib\\nvh.cpp hostlib\\nvh_ipc.cpp hostlib\\nvh_fg.cpp hostlib\\nvh_gpu.cpp hostlib\\framegen.cpp hostlib\\neural.cpp hostlib\\bench.cpp hostlib\\simviewer.cpp encoder\\alvr_stubs.cpp encoder\\platform\\win32\\VideoEncoderNVENC.cpp encoder\\platform\\win32\\NvEncoder.cpp encoder\\platform\\win32\\NvEncoderD3D11.cpp encoder\\platform\\win32\\FFR.cpp encoder\\platform\\win32\\shared\\d3drender.cpp encoder\\platform\\win32\\d3d-render-utils\\RenderPipeline.cpp encoder\\platform\\win32\\d3d-render-utils\\RenderUtils.cpp encoder\\ALVR-common\\exception.cpp"
TEST="nvenc_test.cpp encoder\\alvr_stubs.cpp encoder\\platform\\win32\\VideoEncoderNVENC.cpp encoder\\platform\\win32\\NvEncoder.cpp encoder\\platform\\win32\\NvEncoderD3D11.cpp encoder\\platform\\win32\\shared\\d3drender.cpp encoder\\ALVR-common\\exception.cpp"
{
  echo "@echo off"
  echo "call \"$(W "$VCV")\" >nul"
  echo "cd /d \"$(W "$WT")\""
  echo "mkdir lib test"
  for f in $LIBSRC; do echo "cl /nologo /c /EHsc /MD /O2 /std:c++17 /DNOMINMAX /DAIRFRAMEXR_SIMRIG $INC \"$N\\$f\" /Fo\"lib\\\\\" || echo CLFAIL $f"; done
  printf 'cl /nologo /EHsc /MD /O2 /std:c++17 /DNOMINMAX /I"%s" /I"%s\\platform\\win32" /I"%s"' "$E" "$E" "$N"
  for f in $TEST; do printf ' "%s\\%s"' "$N" "$f"; done
  echo ' /Fo"test\\" /Fe:test\nvenc_test.exe /link d3d11.lib dxgi.lib user32.lib advapi32.lib || echo LINKFAIL nvenc_test'
  echo "cl /nologo /EHsc /MD /O2 /std:c++17 /DNOMINMAX /I\"$N\" \"$N\\qpmap_test.cpp\" cso_data.cpp lib\\*.obj /Fo\"test\\\\\" /Fe:test\\qpmap_test.exe /link d3d11.lib dxgi.lib d3dcompiler.lib user32.lib advapi32.lib || echo LINKFAIL qpmap_test"
} > "$WT/build.cmd"
# the two shaders as bytes, as tools/host/build.rs generates them for the host's link
python3 -I - "$R/nvenc/encoder/platform/win32" "$WT/cso_data.cpp" <<'PY'
import sys
out = 'extern "C" {\n'
for name, f in (("QUAD_SHADER", "QuadVertexShader.cso"), ("COMPRESS_AXIS_ALIGNED", "CompressAxisAlignedPixelShader.cso")):
    b = open(sys.argv[1] + "/" + f, "rb").read()
    out += "static const unsigned char %s_DATA[] = {%s};\nconst unsigned char* %s_CSO_PTR = %s_DATA;\nunsigned int %s_CSO_LEN = %d;\n" % (name, ",".join(map(str, b)), name, name, name, len(b))
open(sys.argv[2], "w").write(out + "}\n")
PY
out=$(cd "$WT" && cmd.exe /c build.cmd 2>&1 | tr -d '\r')
echo "$out" | grep -E "error|CLFAIL|LINKFAIL|fatal" | head -40
n=$(ls "$WT/lib"/*.obj 2>/dev/null | wc -l); want=$(echo $LIBSRC | wc -w)
if ! { [ "$n" = "$want" ] && [ -f "$WT/test/nvenc_test.exe" ] && [ -f "$WT/test/qpmap_test.exe" ] && ! echo "$out" | grep -qE "CLFAIL|LINKFAIL"; }; then
  echo "check_msvc: FAILED ($n of $want objects, nvenc_test.exe $([ -f "$WT/test/nvenc_test.exe" ] && echo linked || echo missing), qpmap_test.exe $([ -f "$WT/test/qpmap_test.exe" ] && echo linked || echo missing))"; exit 1
fi
# the QP maps of the encode profiles against the harness's Python port
mkdir -p "$WT/qp" && python3 "$R/harness/qpmap_local_check.py" cases "$WT/qp/cases.txt" && (cd "$WT/test" && ./qpmap_test.exe "$(W "$WT/qp/cases.txt")" "$(W "$WT/qp")" 2>&1 | tr -d '\r' | tail -1)
python3 "$R/harness/qpmap_local_check.py" compare "$WT/qp" || { echo "check_msvc: FAILED (the QP maps differ from the harness's port)"; exit 1; }
echo "check_msvc: OK ($n objects, nvenc_test.exe and qpmap_test.exe linked, the QP maps equal the port; $(basename "$(dirname "$(dirname "$(dirname "$(dirname "$VCV")")")")") toolset)"
