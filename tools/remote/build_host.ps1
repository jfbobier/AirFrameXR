# Builds alvr_host in place: tools\host is a member of the workspace in alvr\ (the ALVR crates this repository carries); cargo writes to alvr\target.
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
Set-Location "$root\alvr"
$env:PATH += ";$env:USERPROFILE\.cargo\bin"
# flavour (run.py build --release): the release host drops the per-frame telemetry (cargo feature `telemetry`)
$flavour = if (Test-Path "$root\_tmp\flavour.txt") { (Get-Content "$root\_tmp\flavour.txt" -Raw).Trim() } else { 'debug' }
$cargoArgs = @('build', '--release', '-p', 'alvr_host')
if ($flavour -eq 'release') { $cargoArgs += '--no-default-features' }
# release flavour since 1.5.1: whole-program optimisation, fat LTO across the ALVR crates and ours in one code generation unit (ALVR's profile
# has neither: thin-local LTO, 16 units). The shipped host only; the lab's debug flavour keeps the faster profile. No target-cpu: the zip
# runs on any x86-64 PC.
if ($flavour -eq 'release') { $env:CARGO_PROFILE_RELEASE_LTO = 'fat'; $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1' }
else { $env:CARGO_PROFILE_RELEASE_LTO = $null; $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = $null }
# simrig (harness/simrig, docs/DEVELOPMENT.md): the headset-less rig, a separate build that is never deployed as the installed host
if ($env:AIRFRAMEXR_SIMRIG_BUILD -eq '1') { $cargoArgs += @('--features', 'simrig') }
Write-Host "flavour: $flavour$(if ($env:AIRFRAMEXR_SIMRIG_BUILD -eq '1') { ' + simrig' })"
cargo @cargoArgs 2>&1 | Out-File -Encoding utf8 "$root\logs\host_build.log"
Get-Content "$root\logs\host_build.log" | Select-String -Pattern '^error|^warning: unused|Finished|could not' -Context 0,6 | Select-Object -First 40
Get-Item "$root\alvr\target\release\alvr_host.exe" -ErrorAction SilentlyContinue | Select-Object FullName, Length, LastWriteTime
