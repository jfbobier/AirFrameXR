#!/bin/bash
# `cargo check` of THIS checkout's host crate for the Windows target, from WSL (run tools/wsl/setup.sh once). clang-cl compiles the
# dependencies' C code against the Windows SDK headers; our own C++ (nvenc/) is skipped (NVH_SKIP_CC) and checked by check_cpp.sh.
# The host is a member of the workspace in alvr/ (the ALVR crates this repository carries) and is checked in place.
#
#   tools/wsl/check_host.sh                          the debug (telemetry) flavour
#   tools/wsl/check_host.sh --no-default-features    the release flavour (no telemetry)
#   tools/wsl/check_host.sh --features simrig        the sim rig
#   tools/wsl/check_host.sh --tests                  the unit tests' code as well
R=$(cd "$(dirname "$0")/../.." && pwd); D=$R/external/_wslcheck
cd "$R/alvr" || exit 1
I="/imsvc$D/win/msvc /imsvc$D/win/ucrt /imsvc$D/win/um /imsvc$D/win/shared /imsvc$D/win/winrt -Wno-everything"
PATH=$D/fakebin:$PATH NVENC_DIR=$R/nvenc NVH_SKIP_CC=1 \
CC_x86_64_pc_windows_msvc=clang-cl CXX_x86_64_pc_windows_msvc=clang-cl AR_x86_64_pc_windows_msvc=$D/fakebin/lib.exe \
CFLAGS_x86_64_pc_windows_msvc="$I" CXXFLAGS_x86_64_pc_windows_msvc="$I" \
cargo check --offline -p alvr_host --target x86_64-pc-windows-msvc "$@" 2>&1
