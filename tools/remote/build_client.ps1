# Builds the headless mock client in place: tools\mock_client is a member of the workspace in alvr\ (the ALVR crates this repository carries).
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
Set-Location "$root\alvr"
$env:PATH += ";$env:USERPROFILE\.cargo\bin"
cargo build --release -p alvr_client_headless 2>&1 | Out-File -Encoding utf8 "$root\logs\mockclient_build.log"
Get-Content "$root\logs\mockclient_build.log" | Select-String 'error|warning: unused|Finished|could not' | Select-Object -First 30
Get-Item "$root\alvr\target\release\alvr_client_headless.exe" -ErrorAction SilentlyContinue | Select-Object FullName, Length, LastWriteTime
