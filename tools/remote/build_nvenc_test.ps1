param([string]$Sub = 'all')
# Builds the standalone encoder test (nvenc/nvenc_test.cpp + the encoder in nvenc/encoder, our own sources since the refactor after 1.5.4)
# on the builder and runs it: the encoded files in out\nvenc are the sources of the lab's file-replay scenarios.
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
$n = "$root\nvenc"
$bd = "$root\build\nvenc"
New-Item -ItemType Directory -Force $bd, "$root\logs", "$root\out\nvenc" | Out-Null
. "$PSScriptRoot\vs.ps1"
$u = "$n\encoder"
$srcs = "$n\nvenc_test.cpp $u\alvr_stubs.cpp $u\platform\win32\VideoEncoderNVENC.cpp $u\platform\win32\NvEncoder.cpp $u\platform\win32\NvEncoderD3D11.cpp $u\platform\win32\shared\d3drender.cpp $u\ALVR-common\exception.cpp"
@"
@echo off
call "$vcvars" >nul
cd /d "$bd"
cl /nologo /EHsc /MD /O2 /std:c++17 /DNOMINMAX /I"$u" /I"$u\platform\win32" /I"$n" $srcs /Fe:nvenc_test.exe /link d3d11.lib dxgi.lib user32.lib advapi32.lib
"@ | Set-Content -Encoding ASCII "$bd\build.cmd"
cmd /c "$bd\build.cmd" 2>&1 | Out-File -Encoding utf8 "$root\logs\nvenc_build.log"
Get-Content "$root\logs\nvenc_build.log" | Select-String -Pattern 'error|fatal' | Select-Object -First 25
if (-not (Test-Path "$bd\nvenc_test.exe") -or (Get-Item "$bd\nvenc_test.exe").LastWriteTime -lt (Get-Date).AddMinutes(-3)) { Write-Host "RESULT: BLOCKED (build failed)"; exit 1 }
Write-Host "build ok"
$o = "$root\out\nvenc"
foreach ($cfg in @(
  # (the _fix10 names date from when the 10-bit texture format was a build-time patch; the scenarios name these files)
  @{n='hevc8_250';  a='--bits 8 --mbps 250'},
  @{n='hevc10_250_fix10'; a='--bits 10 --mbps 250'},
  @{n='hevc10_30_fix10'; a='--bits 10 --mbps 30'},
  @{n='hevc10_60_fix10'; a='--bits 10 --mbps 60'}
)) {
  $exe = 'nvenc_test.exe'
  Write-Host "=== $($cfg.n)"
  & "$bd\$exe" --out "$o\$($cfg.n).hevc" --frames 120 $cfg.a.Split(' ') 2>&1
  Write-Host "exit $LASTEXITCODE"
}
