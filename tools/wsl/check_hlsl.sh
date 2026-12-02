#!/bin/bash
# Compiles OVRShim's shaders with the Windows SDK's fxc.exe through WSL interop (shader model 5.0, /D HLSL, as OVRNull.vcxproj does)
# and prints each constant buffer's size and the offset of its last field from fxc's reflection, which driver.cpp's static_asserts
# pin. Needs the Windows SDK on the Windows side and WSL interop on. Usage: tools/wsl/check_hlsl.sh
R=$(cd "$(dirname "$0")/../.." && pwd)
FXC=$(ls "/mnt/c/Program Files (x86)/Windows Kits/10/bin/"*/x64/fxc.exe 2>/dev/null | sort -V | tail -1)
[ -x "$FXC" ] || { echo "fxc.exe not found under C:\\Program Files (x86)\\Windows Kits\\10\\bin (or WSL interop is off)"; exit 2; }
T=$(mktemp -d)
cp "$R"/ovrshim/*.hlsl "$R"/ovrshim/constantsbuffer.h "$R"/ovrshim/layerconstants.h "$R/external/VDXR/OVRNull/utils.hlsli" "$T/"
cd "$T" || exit 2
rc=0
for f in *.hlsl; do
  case "$f" in *VS.hlsl) prof=vs_5_0 ;; *) prof=ps_5_0 ;; esac
  out=$("$FXC" /nologo /T "$prof" /E main /D HLSL /Fh "${f%.hlsl}.h" /Vn "k_${f%.hlsl}" "$f" 2>&1 | tr -d '\r')
  if [ -s "${f%.hlsl}.h" ] && ! grep -qi "error" <<<"$out"; then
    echo "== $f ($prof): ok; $(grep -E '^//   } cb;' "${f%.hlsl}.h" | sed 's#^//   ##; s#  *# #g')"
  else
    echo "== $f ($prof): FAILED"; echo "$out" | grep -i "error" | head -8; rc=1
  fi
done
# --- the encoder's foveation pass (nvenc/encoder): the two shaders are linked as committed bytecode (tools/host/build.rs reads the .cso files);
# their sources must compile to exactly those bytes (fxc /Qstrip_reflect), so a change of a source without its .cso, or the reverse, fails here
E=$R/nvenc/encoder
cp "$E/alvr_server/shader/"*.hlsl* "$E/platform/win32/d3d-render-utils/QuadVertexShader.hlsl" "$T/"
for pair in "CompressAxisAlignedPixelShader ps_5_0" "QuadVertexShader vs_5_0"; do
  set -- $pair
  "$FXC" /nologo /T "$2" /E main /Qstrip_reflect /Fo "$1.new.cso" "$1.hlsl" >/dev/null 2>&1
  if cmp -s "$1.new.cso" "$E/platform/win32/$1.cso"; then echo "== nvenc/encoder $1 ($2): ok; the source compiles to the committed .cso ($(stat -c %s "$1.new.cso") bytes)"
  else echo "== nvenc/encoder $1 ($2): FAILED; the source does not compile to platform/win32/$1.cso (rebuild it: fxc /T $2 /E main /Qstrip_reflect)"; rc=1; fi
done
rm -rf "$T"
exit $rc
