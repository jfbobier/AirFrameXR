#!/bin/bash
# `cargo check` of THIS checkout's host crate for the Windows target, from WSL (run tools/wsl/setup.sh once). clang-cl compiles the
# dependencies' C code against the Windows SDK headers; our own C++ (nvenc/) is skipped (NVH_SKIP_CC) and checked by check_cpp.sh.
#
# The check runs in its own copy of the ALVR workspace, build/alvr_check (not committed): a clone of external/ALVR-v20.14.1 with the
# patches of tools/patches applied in the order tools/remote/stage9_patch.ps1 applies them on the builder, and this checkout's
# tools/host linked in as the workspace member alvr/host_harness. (Until the refactor after 1.5.4 the check ran inside
# external/ALVR-v20.14.1, whose host_harness link points at one fixed checkout and which carried only the patches that checkout had
# applied: a git worktree checked the other checkout's host without saying so.)
#
#   tools/wsl/check_host.sh                          the debug (telemetry) flavour
#   tools/wsl/check_host.sh --no-default-features    the release flavour (no telemetry)
#   tools/wsl/check_host.sh --features simrig        the sim rig
#   tools/wsl/check_host.sh --fresh [...]            rebuild the workspace copy first (after a change in tools/patches)
R=$(cd "$(dirname "$0")/../.." && pwd); D=$R/external/_wslcheck
SRC=$R/external/ALVR-v20.14.1; W=$R/build/alvr_check
[ "$1" = "--fresh" ] && { shift; rm -rf "$W"; }
if [ ! -d "$W/alvr" ]; then
  [ -e "$SRC/.git" ] || { echo "check_host: $SRC is not there (tools/wsl/setup.sh)"; exit 2; }
  mkdir -p "$R/build" && git clone -q --no-hardlinks "$SRC" "$W" 2>/dev/null || { echo "check_host: cannot clone $SRC"; exit 2; }
  cp -r "$SRC/openvr/." "$W/openvr/" 2>/dev/null   # the OpenVR header the session crate parses (a submodule: not in the clone)
  order=$(python3 -I - "$R/tools/remote/stage9_patch.ps1" <<'PY'
import re, sys
m = re.search(r"foreach \(\$name in ([^)]*)\)", open(sys.argv[1]).read())
print(" ".join(re.findall(r"'([^']+\.patch)'", m.group(1))))
PY
)
  for p in $order; do
    (cd "$W" && git apply --check "$R/tools/patches/$p" 2>/dev/null && git apply "$R/tools/patches/$p") || { echo "check_host: $p DOES NOT APPLY"; exit 2; }
  done
  ln -s "$R/tools/host" "$W/alvr/host_harness"
  echo "check_host: workspace copy made in build/alvr_check ($(echo $order | wc -w) patches applied)"
fi
cd "$W" || exit 1
I="/imsvc$D/win/msvc /imsvc$D/win/ucrt /imsvc$D/win/um /imsvc$D/win/shared /imsvc$D/win/winrt -Wno-everything"
PATH=$D/fakebin:$PATH NVENC_DIR=$R/nvenc NVH_SKIP_CC=1 \
CC_x86_64_pc_windows_msvc=clang-cl CXX_x86_64_pc_windows_msvc=clang-cl AR_x86_64_pc_windows_msvc=$D/fakebin/lib.exe \
CFLAGS_x86_64_pc_windows_msvc="$I" CXXFLAGS_x86_64_pc_windows_msvc="$I" \
cargo check --offline -p alvr_host --target x86_64-pc-windows-msvc "$@" 2>&1
