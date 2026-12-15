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
#
# AIRFRAMEXR_BUILDER=local: this PC's own Windows side is the builder (WSL interop instead of ssh, cp instead of scp), for a laptop that
# has Visual Studio, rustup, CMake and NuGet. The working folder is then $AIRFRAMEXR_LOCAL_BASE\<root> (default C:\airframexr\<root>), not
# %USERPROFILE%\<root>: a user profile can have a space in its name, which the cmd lines here do not quote. It builds; it does not replace
# the builder for anything that needs an NVIDIA GPU or the interactive session.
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
LOCALMODE=0; BASEW='%USERPROFILE%'
if [[ "$HOST" == "local" ]]; then
  LOCALMODE=1; BASEW="${AIRFRAMEXR_LOCAL_BASE:-C:\\airframexr}"
  command -v powershell.exe >/dev/null || { echo "builder.sh: AIRFRAMEXR_BUILDER=local needs WSL interop (powershell.exe)" >&2; exit 2; }
  WROOT="$(wslpath "$BASEW\\$ROOTNAME")"
fi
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
  if (( LOCALMODE )); then
    # the PATH of a new Windows session (WSL keeps the one it started with: tools installed since are missing from it); run from a Windows folder
    script="\$env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User')
$script"
    (cd /mnt/c && powershell.exe -NoProfile -NonInteractive -EncodedCommand "$(printf '%s' "$script" | iconv -t UTF-16LE | base64 -w0)" | tr -d '\r')
    return
  fi
  ssh "${SSH_OPTS[@]}" "$HOST" "powershell -NoProfile -NonInteractive -EncodedCommand $(printf '%s' "$script" | iconv -t UTF-16LE | base64 -w0)"
}

# copy to / from the builder's working folder (scp's rules: an existing folder as the target receives the source inside it)
xput() { if (( LOCALMODE )); then cp -r "$1" "$WROOT/$2"; else scp -r "${SSH_OPTS[@]}" "$1" "$HOST:$ROOTNAME/$2"; fi; }
xget() { if (( LOCALMODE )); then cp -r "$WROOT/$1" "$2"; else scp -r "${SSH_OPTS[@]}" "$HOST:$ROOTNAME/$1" "$2"; fi; }

case "$mode" in
  run)
    cmd="${1:?usage: builder.sh run '<cmd>'}"
    guard "$cmd"
    # the working folder is created on first use (fresh builder, or after the user removed it)
    rcmd "(if not exist $BASEW\\$ROOTNAME mkdir $BASEW\\$ROOTNAME) & cd /d $BASEW\\$ROOTNAME && set AIRFRAMEXR_ROOT=$BASEW\\$ROOTNAME&& $cmd" 2>&1 | filter
    ;;
  ps)
    script="${1:?usage: builder.sh ps script.ps1 [args]}"; shift
    [[ -f "$script" ]] || { echo "no such script: $script" >&2; exit 2; }
    guard "$(cat "$script")"
    rcmd "if not exist $BASEW\\$ROOTNAME\\_tmp mkdir $BASEW\\$ROOTNAME\\_tmp" 2>&1 | filter   # mkdir creates openxr too
    base="$(basename "$script")"
    xput "$script" "_tmp/$base" 2>&1 | filter
    # vs.ps1 (finds Visual Studio), version.ps1 (version information of the binaries) and i18n_resources.ps1 (the window's texts, build_gui.ps1;
    # missing over ssh from 2.0.2 to 2.0.3: the GUI could only be built on the laptop) are called by the stage scripts from their own folder
    # (harness/build_manifest_check.py checks that every $PSScriptRoot script is in this list)
    for helper in vs.ps1 version.ps1 i18n_resources.ps1; do
      hsrc="$(dirname "$script")/$helper"; [[ -f "$hsrc" ]] || hsrc="$HERE/remote/$helper"   # a script kept elsewhere (harness/cache) uses the repo's copy
      xput "$hsrc" "_tmp/$helper" 2>&1 | filter
    done
    # the version itself (VERSION in tools/host/src/vision.rs), fresh with every stage so a bumped version never reaches a binary late
    sed -n 's/^pub const VERSION: &str = "\(.*\)";.*/\1/p' "$HERE/host/src/vision.rs" | head -1 > "${TMPDIR:-/tmp}/afx_version.$$"
    xput "${TMPDIR:-/tmp}/afx_version.$$" "_tmp/afx_version.txt" 2>&1 | filter
    rm -f "${TMPDIR:-/tmp}/afx_version.$$"
    rcmd "cd /d $BASEW\\$ROOTNAME && set AIRFRAMEXR_ROOT=$BASEW\\$ROOTNAME&& powershell -NoProfile -ExecutionPolicy Bypass -File _tmp\\$base $*" 2>&1 | filter
    ;;
  put)
    src="${1:?usage: put local remote_rel}"; dst="${2:?usage: put local remote_rel}"
    [[ "$dst" != /* && "$dst" != *..* && "$dst" != *:* ]] || { echo "remote path must be relative to ~/openxr" >&2; exit 2; }
    rcmd "if not exist $BASEW\\$ROOTNAME mkdir $BASEW\\$ROOTNAME" 2>&1 | filter
    xput "$src" "$dst" 2>&1 | filter
    ;;
  get)
    src="${1:?usage: get remote_rel local}"; dst="${2:?usage: get remote_rel local}"
    [[ "$src" != /* && "$src" != *..* && "$src" != *:* ]] || { echo "remote path must be relative to ~/openxr" >&2; exit 2; }
    xget "$src" "$dst" 2>&1 | filter
    ;;
  *)
    sed -n '2,12p' "$0"; exit 2 ;;
esac
