#!/bin/bash
# Compiles the frame generator's shaders with the Windows SDK's fxc.exe through WSL interop (model: check_hlsl.sh). They are HLSL inside C++
# raw string literals (nvenc/hostlib/framegen.cpp kShader, split in several literals for MSVC's 16 KB cap; nvenc/hostlib/neural.cpp
# kPrepHlsl), compiled at run time with D3DCompile: a typo there turns frame generation off in the field and no other check sees it.
#
# Nothing is listed by hand. For each file the script reads the code:
#   - every D3DCompile(<variable>, strlen(<variable>), "<name>", <macros>, nullptr, "<entry>", "<profile>", ...) call (keep that shape: a call
#     the script cannot read fails the check): the source variable, the entry point, the profile and the macro argument;
#   - the macro argument: nullptr = no macro; the name of a D3D_SHADER_MACRO array = its { "NAME", "value" } pairs; a conditional between
#     the two (cfg ? defs : nullptr) = both sets, each compiled;
#   - the source: the variable's adjacent raw string literals R"( ... )", concatenated as the compiler does (comments between them skipped).
# Each (entry, profile, macro set) is then compiled once. The "ok" line carries the bytecode's size and a short hash of it without the
# reflection and debug data (fxc /Qstrip_reflect /Qstrip_debug): an entry point whose hash did not move compiles to the same code as before
# (how a refactor of the shader text is checked against the previous commit: run the script on both and compare the lines).
# Needs the Windows SDK on the Windows side and WSL interop on. Usage: tools/wsl/check_fg_shaders.sh [-v]   (-v: also fxc's warnings)
R=$(cd "$(dirname "$0")/../.." && pwd)
FXC=$(ls "/mnt/c/Program Files (x86)/Windows Kits/10/bin/"*/x64/fxc.exe 2>/dev/null | sort -V | tail -1)
[ -x "$FXC" ] || { echo "fxc.exe not found under C:\\Program Files (x86)\\Windows Kits\\10\\bin (or WSL interop is off)"; exit 2; }
V=0; [ "$1" = "-v" ] && V=1
T=$(mktemp -d)
# the sources and the compile list: one .hlsl per variable, jobs.txt with "<file.hlsl> <entry> <profile> <macros joined by , or ->"
python3 -I - "$R" "$T" <<'PY' || { echo "check_fg_shaders: FAILED (the C++ could not be read as expected)"; rm -rf "$T"; exit 1; }
import re, sys
root, out = sys.argv[1], sys.argv[2]
FILES = ["nvenc/hostlib/framegen.cpp", "nvenc/hostlib/neural.cpp"]

def literals(src, var, path):
    """The text of `const char* var = R"(...)" R"(...)" ... ;` as the compiler concatenates it."""
    m = re.search(r'const\s+char\s*\*\s*' + re.escape(var) + r'\s*=', src)
    if not m: sys.exit("%s: no `const char* %s = ...`" % (path, var))
    i, parts = m.end(), []
    while True:
        while i < len(src) and src[i] in " \t\r\n": i += 1
        if src.startswith("//", i): i = src.index("\n", i); continue
        if src.startswith('R"(', i):
            j = src.index(')"', i + 3)
            parts.append(src[i + 3:j]); i = j + 2; continue
        if src.startswith(";", i) and parts: return "".join(parts)
        sys.exit("%s: %s is not a sequence of R\"( ... )\" literals (at: %r)" % (path, var, src[i:i + 40]))

jobs, n_src = [], 0
for path in FILES:
    src = open(root + "/" + path, encoding="utf-8").read()
    macro_sets = {}   # array name -> ["NAME=value", ...]
    for m in re.finditer(r'D3D_SHADER_MACRO\s+(\w+)\s*\[\s*\]\s*=\s*\{(.*?)\}\s*;', src, re.S):
        macro_sets[m.group(1)] = ["%s=%s" % p for p in re.findall(r'\{\s*"(\w+)"\s*,\s*"([^"]*)"\s*\}', m.group(2))]
    calls = re.findall(r'D3DCompile\(\s*(\w+)\s*,\s*strlen\(\s*(\w+)\s*\)\s*,\s*"[^"]*"\s*,\s*([^,]+?)\s*,\s*nullptr\s*,\s*"(\w+)"\s*,\s*"(\w+)"', src)
    if len(calls) != len(re.findall(r'\bD3DCompile\s*\(', src)):
        sys.exit("%s: %d D3DCompile calls, %d readable (keep the shape D3DCompile(var, strlen(var), \"name\", macros, nullptr, \"entry\", \"profile\", ...))"
                 % (path, len(re.findall(r'\bD3DCompile\s*\(', src)), len(calls)))
    used, seen = set(), {}
    for var, var2, macros, entry, profile in calls:
        if var != var2: sys.exit("%s: D3DCompile(%s, strlen(%s), ...)" % (path, var, var2))
        if var not in seen:
            seen[var] = "%s.hlsl" % var
            open(out + "/" + seen[var], "w", encoding="utf-8", newline="").write(literals(src, var, path)); n_src += 1
        sets = []
        names = [w for w in re.findall(r'[A-Za-z_]\w*', macros) if w in macro_sets]
        if re.search(r'\bnullptr\b', macros): sets.append([])
        for w in names: sets.append(macro_sets[w]); used.add(w)
        if not sets: sys.exit("%s: the macro argument `%s` of entry %s names no D3D_SHADER_MACRO array of this file and is not nullptr" % (path, macros, entry))
        for s in sets:
            job = (seen[var], entry, profile, ",".join(s) if s else "-")
            if job not in jobs: jobs.append(job)
    for w in macro_sets:
        if w not in used: sys.exit("%s: the macro set %s is given to no D3DCompile call" % (path, w))
open(out + "/jobs.txt", "w").write("".join(" ".join(j) + "\n" for j in jobs))
print("check_fg_shaders: %d sources, %d compiles" % (n_src, len(jobs)))
PY
cd "$T" || exit 2
rc=0; n=0
while read -r file entry prof macros; do
  defs=(); label=""
  if [ "$macros" != "-" ]; then IFS=, read -ra mm <<<"$macros"; for m in "${mm[@]}"; do defs+=(/D "$m"); done; label=" [$macros]"; fi
  o="$entry.$prof.$n.cso"; n=$((n + 1))
  out=$("$FXC" /nologo /T "$prof" /E "$entry" "${defs[@]}" /Qstrip_reflect /Qstrip_debug /Fo "$o" "$file" </dev/null 2>&1 | tr -d '\r')
  if [ -s "$o" ] && ! grep -q "error" <<<"$out"; then
    w=$(grep -c "warning" <<<"$out")
    echo "== ${file%.hlsl} $entry ($prof)$label: ok; $(stat -c %s "$o") bytes, $(sha1sum "$o" | cut -c1-12)$([ "$w" -gt 0 ] && echo ", $w warnings")"
    [ $V = 1 ] && grep "warning" <<<"$out" | sed 's/^/     /'
  else
    echo "== ${file%.hlsl} $entry ($prof)$label: FAILED"; grep -E "error|warning" <<<"$out" | head -12 | sed 's/^/     /'; rc=1
  fi
done < jobs.txt
# --- the direct output's foveation mapping (framegen.cpp fovSource, the lines between its FOV_BEGIN and FOV_END marks) against the encoder's
# foveation pass: the lines are set in CompressAxisAlignedPixelShader.hlsl's frame (its FoveationVars, its uv conversions, its sample) and must
# compile to the committed bytecode of that pass, byte for byte (check_hlsl.sh holds that file to its own source). A mapping that drifted from
# the encoder's would put every pixel of a generated frame in the wrong place for the headset's decompression, and nothing else here shows it.
E=$R/nvenc/encoder
if grep -q "// FOV_BEGIN" kShader.hlsl 2>/dev/null; then
  cp "$E/alvr_server/shader/FoveatedRendering.hlsli" .
  python3 -I - <<'PY'
import re
m = re.search(r'// FOV_BEGIN\n(.*?)\n[ \t]*// FOV_END', open("kShader.hlsl", encoding="utf-8").read(), re.S)
open("fov_frame.hlsl", "w", encoding="utf-8", newline="").write('''#include "FoveatedRendering.hlsli"
Texture2D<float4> compositionTexture;
SamplerState trilinearSampler { Filter = MIN_MAG_MIP_LINEAR; };
float4 main(float2 uv : TEXCOORD0) : SV_Target {
	bool isRightEye = uv.x > 0.5;
	float2 eyeUV = TextureToEyeUV(uv, isRightEye);
%s
	return compositionTexture.Sample(trilinearSampler, EyeToTextureUV(compressedUV, isRightEye));
}
''' % (m.group(1) if m else "#error no FOV_BEGIN ... FOV_END block"))
PY
  "$FXC" /nologo /T ps_5_0 /E main /Qstrip_reflect /Fo fov_frame.cso fov_frame.hlsl </dev/null >/dev/null 2>&1
  n=$((n + 1))
  if [ -s fov_frame.cso ] && cmp -s fov_frame.cso "$E/platform/win32/CompressAxisAlignedPixelShader.cso"; then
    echo "== kShader fovSource: ok; its lines compile to the encoder's foveation pass (platform/win32/CompressAxisAlignedPixelShader.cso, $(stat -c %s fov_frame.cso) bytes)"
  else
    echo "== kShader fovSource: FAILED; its lines do not compile to platform/win32/CompressAxisAlignedPixelShader.cso (the mapping must be that shader's, line for line)"; rc=1
  fi
fi
cd /; rm -rf "$T"
echo "check_fg_shaders: $([ $rc = 0 ] && echo OK || echo FAILED) ($n compiles)"; exit $rc
