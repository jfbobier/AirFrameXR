# Idempotently applies the AirFrameXR patches to the builder's ALVR v20.14.1 checkout:
#   loopback-client.patch   mock client / harness loopback
#   client-stats-log.patch  server_core logs the headset's raw per-frame statistics (host: client_frames.csv)
#   client-caps-log.patch   server_core logs the capabilities the headset advertised at the handshake (host: client_capabilities event)
#   audio-trace.patch       alvr_audio: a trace hook in the capture callback (host telemetry.rs, debug flavour)
#   audio-process-loopback.patch  alvr_audio: Windows process loopback capture at 48 kHz behind AIRFRAMEXR_AUDIO_CAPTURE=process
#   client-audio-device.patch  client_core: the lab's mock client plays the game audio to the output named in AIRFRAMEXR_CLIENT_AUDIO_DEVICE
#   client-reserved-message.patch  client_core queues the host's Reserved text as an event (the lab's mock headset only)
#   client-reserved-message-capi.patch  client_core's C API maps that event to an existing variant (the lab's client reads the text from the event queue)
#   no-steamvr-restart.patch  server_core no longer sends Restarting / tries to restart SteamVR when the negotiated stream differs from the cached openvr_config (applied after the others)
#   trim-unused.patch       server_core without what only ALVR's dashboard and SteamVR driver used: the web server (0.0.0.0:8082), the built-in adb (wired) mode, the C API,
#                           the face/body/VMC OSC exporters, the SteamVR restart call, and their crates (applied last, after no-steamvr-restart.patch)
#   headset-view-message.patch  server_core sends the host's one JSON line to our client as ServerControlPacket::Reserved (1.4: the box, the sharpening)
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
Set-Location "$root\src\ALVR-v20.14.1"
$ok = $true
foreach ($name in 'loopback-client.patch', 'client-stats-log.patch', 'client-caps-log.patch', 'audio-trace.patch', 'audio-process-loopback.patch', 'client-audio-device.patch', 'headset-view-message.patch', 'client-reserved-message.patch', 'client-reserved-message-capi.patch', 'no-steamvr-restart.patch', 'trim-unused.patch') {
    $patch = "$root\_tmp\$name"
    if (-not (Test-Path $patch)) { Write-Host "patch: $name missing in _tmp"; $ok = $false; continue }
    git apply --reverse --check $patch 2>$null
    if ($LASTEXITCODE -eq 0) { Write-Host "patch: $name already applied"; continue }
    # a checkout patched before the 1.0 rename carries the old names (VISIONALVR_ environment variables...): undo that version, the current one is applied below
    $legacy = "$patch.legacy"
    $text = [IO.File]::ReadAllText($patch).Replace('AIRFRAMEXR', 'VISIONALVR').Replace('AirFrameXR', 'VisionALVR').Replace('airframexr', 'visionalvr')
    [IO.File]::WriteAllText($legacy, $text, (New-Object Text.UTF8Encoding($false)))
    git apply --reverse --check $legacy 2>$null
    if ($LASTEXITCODE -eq 0) { git apply --reverse $legacy; Write-Host "patch: $name pre-rename version removed" }
    [IO.File]::Delete($legacy)
    git apply --check $patch
    if ($LASTEXITCODE -ne 0) { Write-Host "patch: $name DOES NOT APPLY"; $ok = $false; continue }
    git apply $patch
    Write-Host "patch: $name applied"
}
if (-not $ok) { exit 1 }
