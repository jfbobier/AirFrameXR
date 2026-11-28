#!/usr/bin/env bash
# Scoped helper for the Windows builder (the PC that builds and runs everything; see docs/DEVELOPMENT.md).
# Host from $AIRFRAMEXR_BUILDER or tools/builder.local (AIRFRAMEXR_BUILDER=user@host, not committed), key-based auth only
# (BatchMode), working dir %USERPROFILE%\openxr on the builder.
#
#   tools/builder.sh run  'cmd /c command'            run a cmd.exe command on the builder
#   tools/builder.sh ps   script.ps1 [args...]        copy a local PowerShell script to ~/openxr/_tmp and run it
#   tools/builder.sh put  local_path remote_rel_path  copy file/dir to ~/openxr/<remote_rel_path>
#   tools/builder.sh get  remote_rel_path local_path  copy file/dir from ~/openxr/<remote_rel_path>
#
# Commands that look destructive are refused unless --allow-destructive is the first argument.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
LOCAL="$HERE/builder${AIRFRAMEXR_PROFILE:+.$AIRFRAMEXR_PROFILE}.local"   # AIRFRAMEXR_PROFILE=5090 -> tools/builder.5090.local (a second machine)
if [[ -z "${AIRFRAMEXR_BUILDER:-}" && -f "$LOCAL" ]]; then
  AIRFRAMEXR_BUILDER="$(sed -n 's/^AIRFRAMEXR_BUILDER=//p' "$LOCAL" | head -1)"
fi
if [[ -z "${AIRFRAMEXR_BUILDER_ROOT:-}" && -f "$LOCAL" ]]; then
  AIRFRAMEXR_BUILDER_ROOT="$(sed -n 's/^AIRFRAMEXR_BUILDER_ROOT=//p' "$LOCAL" | head -1)"
fi
ROOTNAME="${AIRFRAMEXR_BUILDER_ROOT:-openxr}"    # the working folder under %USERPROFILE% (default openxr; e.g. AirFrameXR to work in a git clone)
HOST="${AIRFRAMEXR_BUILDER:?set AIRFRAMEXR_BUILDER=user@host (or write it to tools/builder.local), see docs/DEVELOPMENT.md}"
SSH_OPTS=(-o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 -o LogLevel=ERROR -o ControlMaster=auto -o "ControlPath=/tmp/airframexr-ssh-%C" -o ControlPersist=10m)   # one multiplexed connection: some sshd setups drop fresh ones
NOISE='post-quantum|store now, decrypt later|openssh.com/pq|server may need to be upgraded|^\*\* *$|^#< CLIXML|^<Objs Version'

allow_destructive=0
if [[ "${1:-}" == "--allow-destructive" ]]; then allow_destructive=1; shift; fi
mode="${1:-}"; shift || true

guard() {
  local text="$1"
  if [[ $allow_destructive -eq 0 ]] && echo "$text" | grep -qiE '(^|[^a-z])(rmdir|rd |del |erase |format |shutdown|restart-computer|remove-item|winget +(uninstall|remove)|reg +delete|diskpart|bcdedit|net +user|icacls|takeown)'; then
    echo "builder.sh: refused (looks destructive). Re-run with --allow-destructive after the user confirms." >&2
    exit 3
  fi
}

filter() { grep -vE "$NOISE" || true; }

# One cmd.exe command line on the builder, whatever its sshd's default shell is (cmd.exe, or PowerShell, which the 5090 was switched to on
# 2026-11-26): the line travels as a literal here-string inside a -EncodedCommand script, which both shells start the same way, and runs
# under cmd /d /s /c (PowerShell quotes it as one argument for cmd.exe, /s takes it back verbatim); a failure comes back as non-zero (1
# through a PowerShell default shell, which reports success or failure, not the code).
rcmd() {
  local script="\$ProgressPreference='SilentlyContinue'
\$c = @'
$1
'@
& \$env:ComSpec /d /s /c \$c
exit \$LASTEXITCODE"
  ssh "${SSH_OPTS[@]}" "$HOST" "powershell -NoProfile -NonInteractive -EncodedCommand $(printf '%s' "$script" | iconv -t UTF-16LE | base64 -w0)"
}

case "$mode" in
  run)
    cmd="${1:?usage: builder.sh run '<cmd>'}"
    guard "$cmd"
    # the working folder is created on first use (fresh builder, or after the user removed it)
    rcmd "(if not exist %USERPROFILE%\\$ROOTNAME mkdir %USERPROFILE%\\$ROOTNAME) & cd /d %USERPROFILE%\\$ROOTNAME && set AIRFRAMEXR_ROOT=%USERPROFILE%\\$ROOTNAME&& $cmd" 2>&1 | filter
    ;;
  ps)
    script="${1:?usage: builder.sh ps script.ps1 [args]}"; shift
    [[ -f "$script" ]] || { echo "no such script: $script" >&2; exit 2; }
    guard "$(cat "$script")"
    rcmd "if not exist %USERPROFILE%\\$ROOTNAME\\_tmp mkdir %USERPROFILE%\\$ROOTNAME\\_tmp" 2>&1 | filter   # mkdir creates openxr too
    base="$(basename "$script")"
    scp "${SSH_OPTS[@]}" "$script" "$HOST:$ROOTNAME/_tmp/$base" 2>&1 | filter
    # vs.ps1 (finds Visual Studio) and version.ps1 (version information of the binaries) are dot-sourced by the stage scripts from their own folder
    for helper in vs.ps1 version.ps1; do
      hsrc="$(dirname "$script")/$helper"; [[ -f "$hsrc" ]] || hsrc="$HERE/remote/$helper"   # a script kept elsewhere (harness/cache) uses the repo's copy
      scp "${SSH_OPTS[@]}" "$hsrc" "$HOST:$ROOTNAME/_tmp/$helper" 2>&1 | filter
    done
    # the version itself (VERSION in tools/host/src/vision.rs), fresh with every stage so a bumped version never reaches a binary late
    sed -n 's/^pub const VERSION: &str = "\(.*\)";.*/\1/p' "$HERE/host/src/vision.rs" | head -1 > "${TMPDIR:-/tmp}/afx_version.$$"
    scp "${SSH_OPTS[@]}" "${TMPDIR:-/tmp}/afx_version.$$" "$HOST:$ROOTNAME/_tmp/afx_version.txt" 2>&1 | filter
    rm -f "${TMPDIR:-/tmp}/afx_version.$$"
    rcmd "cd /d %USERPROFILE%\\$ROOTNAME && set AIRFRAMEXR_ROOT=%USERPROFILE%\\$ROOTNAME&& powershell -NoProfile -ExecutionPolicy Bypass -File _tmp\\$base $*" 2>&1 | filter
    ;;
  put)
    src="${1:?usage: put local remote_rel}"; dst="${2:?usage: put local remote_rel}"
    [[ "$dst" != /* && "$dst" != *..* && "$dst" != *:* ]] || { echo "remote path must be relative to ~/openxr" >&2; exit 2; }
    rcmd "if not exist %USERPROFILE%\\$ROOTNAME mkdir %USERPROFILE%\\$ROOTNAME" 2>&1 | filter
    scp -r "${SSH_OPTS[@]}" "$src" "$HOST:$ROOTNAME/$dst" 2>&1 | filter
    ;;
  get)
    src="${1:?usage: get remote_rel local}"; dst="${2:?usage: get remote_rel local}"
    [[ "$src" != /* && "$src" != *..* && "$src" != *:* ]] || { echo "remote path must be relative to ~/openxr" >&2; exit 2; }
    scp -r "${SSH_OPTS[@]}" "$HOST:$ROOTNAME/$src" "$dst" 2>&1 | filter
    ;;
  *)
    sed -n '2,12p' "$0"; exit 2 ;;
esac
