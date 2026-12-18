# Assembles the portable AirFrameXR folder out\dist\AirFrameXR (what a user unzips anywhere) and out\dist\AirFrameXR-<version>.zip.
# Layout: the root holds AirFrameXR.exe (2.0: the one window) and its .config; everything else is in a subfolder:
#   bin\   what the window starts or loads: alvr_host.exe, mirrordesktop.exe,
#          register_openxr_runtime.ps1 and the OpenXR runtime (LibOVRRT64_1.dll, virtualdesktop-openxr.dll + .json: VDXR loads the shim from its own folder)
#   bench\, profiles\, config\, docs\, logs\ (created on use)
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
. "$PSScriptRoot\version.ps1"
$version = $afx.Version   # VERSION in tools/host/src/vision.rs (version.ps1); _tmp\install\version.txt, read below, carries the same value from run.py / build.ps1
$pkg = "$root\out\dist\AirFrameXR"   # a folder no earlier layout used (out\airframexr = the old installer package)
# an earlier layout (loose files in the root, or libs\ / licenses\ folders) would hide a broken new one: the old folder is moved aside once, never deleted
$stale = (Test-Path $pkg) -and ((@(Get-ChildItem $pkg -File | Where-Object { $_.Name -ne 'AirFrameXR.exe' }).Count -gt 0) -or (Test-Path "$pkg\libs") -or (Test-Path "$pkg\licenses") -or (Test-Path "$pkg\bin\logs"))
if ($stale) { Move-Item $pkg "$pkg.old-$((Get-Date).ToString('yyyyMMdd-HHmmss'))" }
New-Item -ItemType Directory -Force $pkg, "$pkg\config", "$pkg\bin", "$pkg\docs" | Out-Null
if ($env:AIRFRAMEXR_ENGINE_SNAPSHOT -eq '1') {   # build.ps1 app: the engine is the snapshot in engine\ (engine_snapshot.ps1 checked it against the sources)
    foreach ($f in 'LibOVRRT64_1.dll', 'virtualdesktop-openxr.dll', 'virtualdesktop-openxr.json', 'alvr_host.exe') { Copy-Item "$root\engine\bin\$f" "$pkg\bin" -Force }
} else {
Copy-Item "$root\out\vdxr-shim\*.dll", "$root\out\vdxr-shim\*.json" "$pkg\bin" -Force                 # virtualdesktop-openxr.dll / .json, LibOVRRT64_1.dll
Copy-Item "$root\alvr\target\release\alvr_host.exe" "$pkg\bin" -Force
}
# the neural frame generation network (run.py build neural, nvenc\rife\build.ps1): the streamer loads it from bin\neural
New-Item -ItemType Directory -Force "$pkg\bin\neural" | Out-Null
. "$root\nvenc\rife\runtime.ps1"
$neuralDir = Resolve-RifeRuntime -Root $root -Snapshot:($env:AIRFRAMEXR_ENGINE_SNAPSHOT -eq '1')
Write-Host "RIFE FP8 files from $neuralDir"
foreach ($f in 'airframexr_rife.dll', 'rife44.afxw') {
    Copy-Item -LiteralPath "$neuralDir\$f" -Destination "$pkg\bin\neural" -Force -ErrorAction Stop
}
# 2.0: one window, AirFrameXR.exe, in the root with its .config (WinForms' per-monitor DPI mode, tools/gui/app.exe.config); the separate exes of 1.x are gone
if (Test-Path "$root\out\gui\AirFrameXR.exe") { Copy-Item "$root\out\gui\AirFrameXR.exe" $pkg -Force }
Copy-Item "$root\_tmp\gui\app.exe.config" "$pkg\AirFrameXR.exe.config" -Force
# 2.0.2: the window's translations, .NET satellite assemblies in bin\<culture>\ (AirFrameXR.exe.config's probing path); English is inside the exe
$cultures = @(Get-ChildItem "$root\out\gui" -Directory | Where-Object { Test-Path "$($_.FullName)\AirFrameXR.resources.dll" } | ForEach-Object { $_.Name })
foreach ($cul in $cultures) { New-Item -ItemType Directory -Force "$pkg\bin\$cul" | Out-Null; Copy-Item "$root\out\gui\$cul\AirFrameXR.resources.dll" "$pkg\bin\$cul" -Force }
if (Test-Path "$root\out\mirrordesktop\mirrordesktop.exe") { Copy-Item "$root\out\mirrordesktop\mirrordesktop.exe" "$pkg\bin" -Force }   # the desktop mirror (an OpenXR app the streamer starts)
Copy-Item "$root\_tmp\install\register_openxr_runtime.ps1" "$pkg\bin" -Force
Copy-Item "$root\_tmp\install\README.txt" "$pkg\docs" -Force
Copy-Item "$root\_tmp\install\session.default.json" "$pkg\config\session.default.json" -Force
# licences: notices, the project licence (if present) and the upstream texts
New-Item -ItemType Directory -Force "$pkg\docs\licenses" | Out-Null
Copy-Item "$root\_tmp\install\THIRD_PARTY_NOTICES.md" "$pkg\docs" -Force
if (Test-Path "$root\_tmp\install\LICENSE.txt") { Copy-Item "$root\_tmp\install\LICENSE.txt" "$pkg\docs" -Force }
# only the licence texts the repo lists (_tmp\install\licenses.txt, written by run.py): the staging folder and the package folder keep files
# the repo has dropped since, which must not ship
$licenses = @(Get-Content "$root\_tmp\install\licenses.txt" | ForEach-Object { $_.Trim() } | Where-Object { $_ })
foreach ($l in $licenses) { Copy-Item "$root\_tmp\install\licenses\$l" "$pkg\docs\licenses" -Force }
# OpenComposite (GPLv3; AirFrameXR's fork since 1.5.3, github.com/jfbobier/airframexr-opencomposite): the two DLLs the Advanced page's OpenVR switch points the system at, with SOURCE.txt and the source archive they were built from
New-Item -ItemType Directory -Force "$pkg\opencomposite\bin" | Out-Null
foreach ($d in 'vrclient.dll', 'vrclient_x64.dll') { Copy-Item "$root\_tmp\install\opencomposite\$d" "$pkg\opencomposite\bin" -Force }
Copy-Item "$root\_tmp\install\opencomposite\SOURCE.txt" "$pkg\opencomposite" -Force
# only the archive SOURCE.txt names: the builder keeps the files of earlier runs (1.5.3's first bundle also carried 1.3.8's upstream a27e7e6 archive)
$ocText = Get-Content -Raw "$root\_tmp\install\opencomposite\SOURCE.txt"
$ocSource = @(Get-ChildItem "$root\_tmp\install\opencomposite" -Filter 'OpenOVR-*.tar.gz' | Where-Object { $ocText.Contains($_.Name) } | ForEach-Object { $_.Name })
# an archive an earlier package left in the folder (the bundle zips the whole folder): moved out of the package, never deleted
foreach ($o in @(Get-ChildItem "$pkg\opencomposite" -Filter 'OpenOVR-*.tar.gz' | Where-Object { $ocSource -notcontains $_.Name })) { New-Item -ItemType Directory -Force "$root\out\dist\stale-opencomposite" | Out-Null; Move-Item $o.FullName "$root\out\dist\stale-opencomposite\$($o.Name)" -Force }
foreach ($t in $ocSource) { Copy-Item "$root\_tmp\install\opencomposite\$t" "$pkg\opencomposite" -Force }
# the benchmark scene (tools/bench_scene/build.sh, uploaded by `run.py build host`)
New-Item -ItemType Directory -Force "$pkg\bench" | Out-Null
if (Test-Path "$root\bench\littlest_tokyo.vab") { Copy-Item "$root\bench\littlest_tokyo.vab" "$pkg\bench\littlest_tokyo.vab" -Force }
if (Test-Path "$root\bench\sakura_breeze.mp3") { Copy-Item "$root\bench\sakura_breeze.mp3" "$pkg\bench\sakura_breeze.mp3" -Force }   # the scene's music (credits in THIRD_PARTY_NOTICES.md)
# the OpenXR scene app of the wizard's scene test (renders that scene through the real shim path with the headset's head pose)
if (Test-Path "$root\build\probe\xr_probe.exe") { Copy-Item "$root\build\probe\xr_probe.exe" "$pkg\bench\xr_probe.exe" -Force }
# the FoV grid (docs/FOV_GRID.md): the same probe under the name that starts it in the grid scene, and its launcher (points it at this package's runtime)
if (Test-Path "$root\build\probe\xr_probe.exe") { Copy-Item "$root\build\probe\xr_probe.exe" "$pkg\bench\fovgrid.exe" -Force }
if (Test-Path "$root\_tmp\install\fovgrid.bat") { Copy-Item "$root\_tmp\install\fovgrid.bat" "$pkg\bench\fovgrid.bat" -Force }
# the wizard's community headset profiles
New-Item -ItemType Directory -Force "$pkg\profiles" | Out-Null
if (Test-Path "$root\_tmp\install\profiles") { Copy-Item "$root\_tmp\install\profiles\*.json" "$pkg\profiles" -Force }
# personal build (harness/run.py package with AIRFRAMEXR_PERSONAL=1): a ready config\airframexr.json and a zip suffix; a generic build leaves both empty
$versionFile = "$root\_tmp\install\version.txt"
if ((Test-Path $versionFile) -and ((Get-Content $versionFile -Raw).Trim().Length -gt 0)) { $version = (Get-Content $versionFile -Raw).Trim() }
$suffixFile = "$root\_tmp\install\version_suffix.txt"
if (Test-Path $suffixFile) { $version += (Get-Content $suffixFile -Raw).Trim() }
# the flavour of this build (harness/run.py writes _tmp\flavour.txt: debug = per-frame telemetry, release = none): bin\flavour.txt tells the windows, and a debug zip says so in its name
$flavour = if (Test-Path "$root\_tmp\flavour.txt") { (Get-Content "$root\_tmp\flavour.txt" -Raw).Trim() } else { 'debug' }
Set-Content -Path "$pkg\bin\flavour.txt" -Value $flavour -NoNewline
if ($flavour -ne 'release') { $version += '-debug' }
# the Black Box (a recorder and an analyzer in the debug package, 1.3 to 1.5.3) is retired in 1.5.4: a package folder an older build left them in has them moved out, in both
# flavours (the bundle copies the folder whole)
foreach ($f in 'blackbox_recorder.exe', 'blackbox_recorder.exe.config', 'blackbox_analyzer.exe', 'blackbox_analyzer.exe.config', 'perfcore.dll', 'perfreport.exe', 'bench.exe', 'bench.exe.config', 'perfanalyze.exe', 'perfanalyze.exe.config') {
    if (Test-Path "$pkg\bin\$f") { Move-Item "$pkg\bin\$f" "$root\_tmp\stale_$f" -Force }
}
$persFile = "$root\_tmp\install\airframexr.personal.json"
$persShip = @()
# a generic build ships no config\airframexr.json: one left in the folder by an earlier personal build is moved out of the package, not shipped
if (-not ((Test-Path $persFile) -and ((Get-Content $persFile -Raw).Trim().Length -gt 2)) -and (Test-Path "$pkg\config\airframexr.json")) { Move-Item "$pkg\config\airframexr.json" "$root\_tmp\stale_airframexr.json" -Force }
if ((Test-Path $persFile) -and ((Get-Content $persFile -Raw).Trim().Length -gt 2)) { Copy-Item $persFile "$pkg\config\airframexr.json" -Force; $persShip = @('config\airframexr.json') }
# the personal bundle's field of view profiles (harness/run.py: private/personal_files/user_fov_profiles.json): shipped as config\user_fov_profiles.json in a personal build only; a generic build moves a stale one out
$fovFile = "$root\_tmp\install\user_fov_profiles.personal.json"
if ((Test-Path $fovFile) -and ((Get-Content $fovFile -Raw).Trim().Length -gt 2)) { Copy-Item $fovFile "$pkg\config\user_fov_profiles.json" -Force; $persShip += 'config\user_fov_profiles.json' }
elseif (Test-Path "$pkg\config\user_fov_profiles.json") { Move-Item "$pkg\config\user_fov_profiles.json" "$root\_tmp\stale_user_fov_profiles.json" -Force }
# personal build: extra files from the build PC (tools of the owner's own session, e.g. an audio switcher) in extras\ (never in the root)
$persFiles = @()
$pfList = "$root\_tmp\install\personal_files.txt"
if (Test-Path $pfList) { foreach ($line in (Get-Content $pfList)) { $f = $line.Trim(); if (-not $f) { continue }; if (-not (Test-Path $f)) { Write-Host "FAILED: personal extra file missing: $f (listed in extra_files)"; exit 1 }; New-Item -ItemType Directory -Force "$pkg\extras" | Out-Null; Copy-Item $f "$pkg\extras" -Force; $persFiles += ("extras\" + (Split-Path $f -Leaf)) } }
$zip = "$root\out\dist\AirFrameXR-$version.zip"
# the zip holds only what ships (never logs\, config\session.json or results a test run may have left in the folder);
# everything sits under AirFrameXR\ so it unzips to one folder. logs\ and the user's config files are created on first use.
$ship = @('AirFrameXR.exe', 'AirFrameXR.exe.config', 'bin\alvr_host.exe', 'bin\mirrordesktop.exe', 'bin\register_openxr_runtime.ps1', 'bin\flavour.txt',
          'bin\LibOVRRT64_1.dll', 'bin\virtualdesktop-openxr.dll', 'bin\virtualdesktop-openxr.json', 'bin\neural\airframexr_rife.dll', 'bin\neural\rife44.afxw',
          'opencomposite\bin\vrclient.dll', 'opencomposite\bin\vrclient_x64.dll', 'opencomposite\SOURCE.txt',
          'config\session.default.json', 'bench\littlest_tokyo.vab', 'bench\sakura_breeze.mp3', 'bench\xr_probe.exe', 'bench\fovgrid.exe', 'bench\fovgrid.bat', 'docs\README.txt', 'docs\THIRD_PARTY_NOTICES.md', 'docs\LICENSE.txt')
$ship += $persShip
$ship += $cultures | ForEach-Object { "bin\$_\AirFrameXR.resources.dll" }
$ship += $persFiles
$ship += Get-ChildItem "$pkg\profiles" -File -Filter *.json | ForEach-Object { "profiles\$($_.Name)" }
$ship += $licenses | ForEach-Object { "docs\licenses\$_" }
$ship += $ocSource | ForEach-Object { "opencomposite\$_" }
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$fs = [IO.File]::Open($zip, [IO.FileMode]::Create)
$za = New-Object IO.Compression.ZipArchive($fs, [IO.Compression.ZipArchiveMode]::Create)
foreach ($f in $ship) {
  if (Test-Path "$pkg\$f") { [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($za, "$pkg\$f", ('AirFrameXR/' + $f.Replace('\', '/')), [IO.Compression.CompressionLevel]::Optimal) | Out-Null }
}
$za.Dispose(); $fs.Dispose()
Get-ChildItem $pkg -Recurse -File | Select-Object @{n='file';e={$_.FullName.Substring($pkg.Length + 1)}}, Length | Format-Table -AutoSize | Out-String -Width 200
$missing = @('AirFrameXR.exe', 'AirFrameXR.exe.config', 'bin\alvr_host.exe', 'bin\register_openxr_runtime.ps1', 'bin\LibOVRRT64_1.dll', 'bin\virtualdesktop-openxr.dll', 'bin\virtualdesktop-openxr.json', 'bin\neural\airframexr_rife.dll', 'bin\neural\rife44.afxw', 'bench\littlest_tokyo.vab', 'bench\xr_probe.exe', 'bench\fovgrid.exe', 'bench\fovgrid.bat', 'docs\THIRD_PARTY_NOTICES.md', 'docs\licenses\ALVR-LICENSE.txt', 'opencomposite\bin\vrclient.dll', 'opencomposite\bin\vrclient_x64.dll', 'opencomposite\SOURCE.txt', 'docs\licenses\OpenComposite-LICENSE.txt') | Where-Object { -not (Test-Path "$pkg\$_") }
$missing += @('zh-Hans', 'fr', 'es', 'it', 'ru', 'pt') | ForEach-Object { "bin\$_\AirFrameXR.resources.dll" } | Where-Object { -not (Test-Path "$pkg\$_") }   # 2.0.2: the six translations
$rootFiles = @(Get-ChildItem $pkg -File | ForEach-Object { $_.Name })
if (($rootFiles | Sort-Object) -join ',' -ne 'AirFrameXR.exe,AirFrameXR.exe.config') { Write-Host "RESULT: FAILED the root must hold only AirFrameXR.exe and AirFrameXR.exe.config, found: $($rootFiles -join ', ')"; exit 1 }   # 2.0: the window and its DPI mode
$ocShipped = @(Get-ChildItem "$pkg\opencomposite" -Filter 'OpenOVR-*.tar.gz' | ForEach-Object { $_.Name })
if ($ocShipped.Count -ne 1) { Write-Host "RESULT: FAILED opencomposite\ must hold the one source archive SOURCE.txt names, found: $($ocShipped -join ', ')"; exit 1 }
if ($missing) { Write-Host "RESULT: FAILED missing $($missing -join ', ')" } else { Write-Host "RESULT: OK $pkg ($zip)" }
