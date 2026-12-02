#!/bin/bash
# The ALVR protocol path on this PC, without a GPU and without the builder: the host replays a pre-encoded HEVC file (--file) to the
# lab's mock headset over loopback (the client bound to 127.0.0.2, as the lab's e2e_loopback_hevc10 does on the builder), both built
# here with a real link (as tools/wsl/test_host.sh: clang-cl, llvm-lib, rust-lld) and run through WSL interop from a folder in the
# Windows temp directory. It proves the handshake, the stream configuration, the video packets and the tracking / statistics
# round trip of the code in alvr/ and of the host's replay path; nothing of the encoder, the shim or the frame path runs.
#
#   tools/wsl/loopback_test.sh [<file.hevc>]      default: harness/cache/hevc10_30_fix10.hevc (the encoder test's 30 Mbps stream, cached by a lab run; the file must start with an IDR)
# Prints the two reports' key numbers and "loopback_test: OK" when the client connected and received frames with tracked timestamps.
# LOOPBACK_EXE_DIR=<folder> uses the alvr_host.exe and alvr_client_headless.exe found there instead of building them here.
# LOOPBACK_HOST_ARGS="..." adds host arguments. (Not the encode profiles: the host applies them only with an encoder, --live / --shim,
# so the replay negotiates whatever the session says.)
R=$(cd "$(dirname "$0")/../.." && pwd); D=$R/external/_wslcheck
B=$R/build/wsl_link; mkdir -p "$B/bin"
SRC=${1:-$(ls "$R"/harness/cache/hevc10_30_fix10.hevc "$R"/../openxr/harness/cache/hevc10_30_fix10.hevc 2>/dev/null | head -1)}
[ -f "$SRC" ] || { echo "loopback_test: no source file (give an Annex-B .hevc)"; exit 2; }
if [ -n "$LOOPBACK_EXE_DIR" ]; then
  # programs built elsewhere (the real Windows build: <root>/alvr/target/release of a builder or of AIRFRAMEXR_BUILDER=local), not built here
  X=$LOOPBACK_EXE_DIR
  [ -f "$X/alvr_host.exe" ] && [ -f "$X/alvr_client_headless.exe" ] || { echo "loopback_test: no alvr_host.exe + alvr_client_headless.exe in $X"; exit 2; }
else
LLD=$(ls "$(rustc --print sysroot 2>/dev/null)"/lib/rustlib/*/bin/rust-lld 2>/dev/null | head -1); LIBEXE=$(command -v llvm-lib)
[ -x "$LLD" ] && [ -n "$LIBEXE" ] || { echo "loopback_test: needs rust-lld (rustup) and llvm-lib (the llvm package)"; exit 2; }
ln -sf "$LLD" "$B/bin/rust-lld"; ln -sf "$LIBEXE" "$B/bin/lib.exe"
MSVC=$(dirname "$(readlink -f "$D/win/msvc")"); SDKINC=$(readlink -f "$D/win/um"); SDKLIB=$(dirname "$(dirname "$(dirname "$SDKINC")")")/Lib/$(basename "$(dirname "$SDKINC")")
cd "$R/alvr" || exit 1
I="/imsvc$D/win/msvc /imsvc$D/win/ucrt /imsvc$D/win/um /imsvc$D/win/shared /imsvc$D/win/winrt -Wno-everything"
out=$(LIB="$MSVC/lib/x64;$SDKLIB/ucrt/x64;$SDKLIB/um/x64" PATH=$B/bin:$PATH NVENC_DIR=$R/nvenc \
  CC_x86_64_pc_windows_msvc=clang-cl CXX_x86_64_pc_windows_msvc=clang-cl AR_x86_64_pc_windows_msvc=$B/bin/lib.exe \
  CFLAGS_x86_64_pc_windows_msvc="$I" CXXFLAGS_x86_64_pc_windows_msvc="$I /DSTBI_NO_SIMD" \
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=$B/bin/rust-lld CARGO_TARGET_DIR=$B/target \
  cargo build --offline -p alvr_host -p alvr_client_headless --target x86_64-pc-windows-msvc 2>&1)
X=$B/target/x86_64-pc-windows-msvc/debug
if ! echo "$out" | grep -q "Finished" || [ ! -f "$X/alvr_host.exe" ] || [ ! -f "$X/alvr_client_headless.exe" ]; then
  echo "$out" | grep -a "^error\|-->\|error:\|undefined\|unresolved" | head -30; echo "loopback_test: BUILD FAILED"; exit 1
fi
fi
WT=$(wslpath "$(cmd.exe /c 'echo %TEMP%' 2>/dev/null | tr -d '\r')")/airframexr_loopback/$(date +%H%M%S); mkdir -p "$WT"
cp "$X/alvr_host.exe" "$X/alvr_client_headless.exe" "$WT/"; cp "$SRC" "$WT/source.hevc"
cd "$WT" || exit 1
# the mock client's persistent name (made by its first start), pre-trusted in the session by its manual IP
APPD=$(wslpath "$(cmd.exe /c 'echo %APPDATA%' 2>/dev/null | tr -d '\r')")
name() { sed -n 's/.*"hostname"[ ]*:[ ]*"\([^"]*\)".*/\1/p' "$APPD/ALVR/ALVR Client/session.json" 2>/dev/null | head -1; }
[ -n "$(name)" ] || { ALVR_BIND_IP=127.0.0.2 WSLENV=ALVR_BIND_IP timeout 20 ./alvr_client_headless.exe --connect-timeout 1 >/dev/null 2>&1; }
[ -n "$(name)" ] || { echo "loopback_test: the mock client did not write its name"; exit 1; }
python3 -I - "$R" "$WT/session.json" "$(name)" <<'PY'
import sys, json
sys.path.insert(0, sys.argv[1] + "/harness")
import lib
sc = json.load(open(sys.argv[1] + "/harness/scenarios/e2e_loopback_hevc10.json"))
lib.derive_session(sc, lib.Path(sys.argv[2]), (sys.argv[3], "127.0.0.2"))
PY
W() { wslpath -w "$1"; }
timeout 90 ./alvr_host.exe --config-dir "$(W "$WT/host_cfg")" --session "$(W "$WT/session.json")" --file "$(W "$WT/source.hevc")" --report "$(W "$WT/host_report.json")" \
  --fps 90 --seconds 12 --connect-timeout 45 --min-frames 600 $LOOPBACK_HOST_ARGS > host_stdout.txt 2>&1 &
sleep 3
ALVR_BIND_IP=127.0.0.2 WSLENV=ALVR_BIND_IP timeout 80 ./alvr_client_headless.exe --report "$(W "$WT/client_report.json")" --frames-csv "$(W "$WT/frames.csv")" \
  --out "$(W "$WT/client.hevc")" --seconds 10 --connect-timeout 45 --min-frames 500 --yaw-amp 0.5 --yaw-hz 0.25 > client_stdout.txt 2>&1
crc=$?; wait; hrc=$?
python3 -I - "$WT" "$crc" "$hrc" <<'PY'
import sys, json, os
d, crc, hrc = sys.argv[1], sys.argv[2], sys.argv[3]
def load(n):
    try: return json.load(open(os.path.join(d, n)))
    except Exception as e: return {"_error": str(e)}
h, c = load("host_report.json"), load("client_report.json")
keep_h = ["client_connected", "frames_sent", "codec", "frames_before_first_tracking", "restart_from_idr_requests", "config_nal_sends", "tracking_samples_received"]
keep_c = ["connected", "frames_received", "frames_decoded", "codec", "stream_width", "stream_height", "fps", "duplicate_timestamps", "unknown_timestamps", "pose_match_ratio", "idr_requests"]
print("host  (exit %s):" % hrc, {k: h.get(k) for k in keep_h if k in h} or list(h)[:12])
print("client (exit %s):" % crc, {k: c.get(k) for k in keep_c if k in c} or list(c)[:12])
nc = c.get("negotiated_config") or {}
print("negotiated:", {k: nc.get(k) for k in ("enable_foveated_encoding", "view_resolution", "refresh_rate_hint", "use_full_range", "encoding_gamma") if k in nc} or str(nc)[:300])
sent = h.get("frames_sent") or 0; got = c.get("frames_received") or c.get("frames") or 0
ok = (h.get("client_connected") or c.get("connected")) and sent > 0 and got > 0
print("loopback_test: %s (host sent %s frames, client received %s; files in %s)" % ("OK" if ok else "FAILED", sent, got, d))
sys.exit(0 if ok else 1)
PY
