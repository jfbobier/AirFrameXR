#!/bin/bash
# The host's unit tests (and the server core's, alvr/server_core), built and run on this PC from WSL (no builder): `cargo test` for the Windows target with a real link, then the
# test program run through WSL interop from the Windows temp folder. (run tools/wsl/setup.sh once; needs the MSVC and Windows SDK
# libraries on the Windows side, the ones check_cpp.sh takes its headers from.)
#
# How it differs from the builder's build (harness/host_tests.py): the C++ library (nvenc/) is compiled by clang-cl, not MSVC, the
# archive is made by llvm-lib and the link by rust-lld (the linker rustup ships), against the same MSVC and SDK libraries. It proves
# that the crate and the C++ library compile, link (no unresolved or duplicate symbol) and that the tests pass; it does not replace the
# builder's MSVC build, and nothing here touches a GPU (the tests need none).
#
#   tools/wsl/test_host.sh [--no-default-features | --features simrig] [-- <test name filter>]
R=$(cd "$(dirname "$0")/../.." && pwd); D=$R/external/_wslcheck
B=$R/build/wsl_link; mkdir -p "$B/bin"
LLD=$(ls "$(rustc --print sysroot 2>/dev/null)"/lib/rustlib/*/bin/rust-lld 2>/dev/null | head -1)
LIBEXE=$(command -v llvm-lib)
[ -x "$LLD" ] && [ -n "$LIBEXE" ] || { echo "test_host: needs rust-lld (rustup) and llvm-lib (the llvm package)"; exit 2; }
ln -sf "$LLD" "$B/bin/rust-lld"; ln -sf "$LIBEXE" "$B/bin/lib.exe"
MSVC=$(dirname "$(readlink -f "$D/win/msvc")"); SDKINC=$(readlink -f "$D/win/um"); SDKLIB=$(dirname "$(dirname "$(dirname "$SDKINC")")")/Lib/$(basename "$(dirname "$SDKINC")")
[ -d "$MSVC/lib/x64" ] && [ -d "$SDKLIB/um/x64" ] || { echo "test_host: MSVC or Windows SDK libraries not found ($MSVC/lib/x64, $SDKLIB/um/x64)"; exit 2; }
args=(); filter=()
while [ $# -gt 0 ]; do if [ "$1" = "--" ]; then shift; filter=("$@"); break; fi; args+=("$1"); shift; done
cd "$R/alvr" || exit 1
I="/imsvc$D/win/msvc /imsvc$D/win/ucrt /imsvc$D/win/um /imsvc$D/win/shared /imsvc$D/win/winrt -Wno-everything"
out=$(LIB="$MSVC/lib/x64;$SDKLIB/ucrt/x64;$SDKLIB/um/x64" PATH=$B/bin:$PATH NVENC_DIR=$R/nvenc \
  CC_x86_64_pc_windows_msvc=clang-cl CXX_x86_64_pc_windows_msvc=clang-cl AR_x86_64_pc_windows_msvc=$B/bin/lib.exe \
  CFLAGS_x86_64_pc_windows_msvc="$I" CXXFLAGS_x86_64_pc_windows_msvc="$I /DSTBI_NO_SIMD" \
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=$B/bin/rust-lld CARGO_TARGET_DIR=$B/target \
  cargo test --no-run --offline -p alvr_host --target x86_64-pc-windows-msvc "${args[@]}" 2>&1
  # the server core's own tests (alvr/server_core: the constant bitrate), in the same build
  LIB="$MSVC/lib/x64;$SDKLIB/ucrt/x64;$SDKLIB/um/x64" PATH=$B/bin:$PATH NVENC_DIR=$R/nvenc \
  CC_x86_64_pc_windows_msvc=clang-cl CXX_x86_64_pc_windows_msvc=clang-cl AR_x86_64_pc_windows_msvc=$B/bin/lib.exe \
  CFLAGS_x86_64_pc_windows_msvc="$I" CXXFLAGS_x86_64_pc_windows_msvc="$I /DSTBI_NO_SIMD" \
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=$B/bin/rust-lld CARGO_TARGET_DIR=$B/target \
  cargo test --no-run --offline -p alvr_server_core --lib --target x86_64-pc-windows-msvc 2>&1)
exe=$(echo "$out" | sed -n 's/.*Executable unittests src\/main.rs (\(.*\))$/\1/p' | tail -1)
core=$(echo "$out" | sed -n 's/.*Executable unittests src\/lib.rs (\(.*\))$/\1/p' | tail -1)
if [ -z "$exe" ] || [ ! -f "$exe" ] || [ -z "$core" ] || [ ! -f "$core" ]; then echo "$out" | grep -a "^error\|-->\|error:\|undefined\|unresolved\|duplicate" | head -40; echo "test_host: BUILD FAILED"; exit 1; fi
echo "$out" | grep -a "^warning: unused\|generated [0-9]* warning" | grep -v "alvr_audio\|alvr_server_io"
WT=$(wslpath "$(cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')")/airframexr_hosttest; mkdir -p "$WT"
cp "$exe" "$WT/host_tests.exe"; cp "$core" "$WT/server_core_tests.exe"
rc=0
for t in host_tests server_core_tests; do
  res=$(cd "$WT" && timeout 600 ./$t.exe "${filter[@]}" 2>&1 | tr -d '\r')
  echo "$res" | grep -a "FAILED\|panicked\|^failures:\|^    [a-z_:]*$" | head -40
  line=$(echo "$res" | grep -a "^test result:" | tail -1)
  echo "test_host: $t: ${line:-no result (the test program did not run)}"
  echo "$line" | grep -q "^test result: ok" || rc=1
done
exit $rc
