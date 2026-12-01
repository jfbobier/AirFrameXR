# Builds streamer.exe, configure.exe, performance.exe, launcher.exe (all go to the package's bin\) and AirFrameXR.exe (the stub that starts bin\launcher.exe: the only file in the package root) (C# WinForms, .NET Framework 4.8 = part of Windows) with Visual Studio's Roslyn compiler
# against the framework's own assemblies (no SDK needed). Sources: _tmp\gui (uploaded by `run.py build gui`). Output: out\gui.
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
$src = "$root\_tmp\gui"
$out = "$root\out\gui"
. "$PSScriptRoot\vs.ps1"
. "$PSScriptRoot\version.ps1"
$fw = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319'
New-Item -ItemType Directory -Force $out | Out-Null
Set-Content -Path "$out\build.log" -Value '' -Encoding UTF8
$refs = 'System.dll', 'System.Core.dll', 'System.Drawing.dll', 'System.Windows.Forms.dll', 'System.Web.Extensions.dll', 'System.IO.Compression.dll', 'System.IO.Compression.FileSystem.dll' | ForEach-Object { "/r:$fw\$_" }
$common = @('/nologo', '/noconfig', '/target:winexe', '/platform:x64', '/optimize+', '/langversion:latest', '/nowarn:1701,1702',
            "/win32icon:$src\res\airframexr.ico", "/win32manifest:$src\app.manifest", "/resource:$src\res\logo_640.png,logo_640.png", "/resource:$src\res\chroma_passthrough.png,chroma_passthrough.png") + $refs
$ok = $true
# version information (product, company, version from vision.rs): one generated assembly-info file per program
$guiText = @{ 'streamer.exe' = 'AirFrameXR streamer'; 'configure.exe' = 'AirFrameXR setup wizard'; 'performance.exe' = 'AirFrameXR performance window'; 'launcher.exe' = 'AirFrameXR launcher'
              'AirFrameXR.exe' = 'AirFrameXR'; 'calibrate.exe' = 'AirFrameXR calibration'; 'tray.exe' = 'AirFrameXR tray icon'; 'fov_profile.exe' = 'AirFrameXR field of view profile tool' }
function AsmInfo($exe) { $f = "$out\assemblyinfo_$exe.cs"; New-AssemblyInfo $f $guiText[$exe] $guiText[$exe]; $f }
foreach ($t in @(@{ exe = 'streamer.exe'; files = @("$src\Common.cs", "$src\PipelineModel.cs", "$src\FovFit.cs", "$src\UserFovProfiles.cs", "$src\AirFrameXR.cs", "$src\FindHeadset.cs", "$src\AudioRoute.cs", "$src\VrGuard.cs") }, @{ exe = 'configure.exe'; files = @("$src\Common.cs", "$src\PipelineModel.cs", "$src\AudioRoute.cs", "$src\FovFit.cs", "$src\UserFovProfiles.cs", "$src\FovCard.cs", "$src\FovManager.cs", "$src\FovPanel.cs", "$src\Advanced.cs", "$src\Configure.cs", "$src\SettingsPanel.cs", "$src\Reference.cs", "$src\TestRunner.cs", "$src\Wizard.cs", "$src\Profiles.cs", "$src\Verdict.cs", "$src\Advice.cs") }, @{ exe = 'launcher.exe'; files = @("$src\Common.cs", "$src\PipelineModel.cs", "$src\FovFit.cs", "$src\UserFovProfiles.cs", "$src\FovPanel.cs", "$src\OpenComposite.cs", "$src\Launcher.cs") }, @{ exe = 'AirFrameXR.exe'; files = @("$src\Stub.cs"); manifest = 'app.stub.manifest'; plain = $true }, @{ exe = 'calibrate.exe'; files = @("$src\Common.cs", "$src\PipelineModel.cs", "$src\Reference.cs", "$src\FovFit.cs", "$src\UserFovProfiles.cs", "$src\FovCard.cs", "$src\Calibrate.cs", "$src\Profiles.cs") }, @{ exe = 'performance.exe'; files = @("$src\Common.cs", "$src\PipelineModel.cs", "$src\FovFit.cs", "$src\UserFovProfiles.cs", "$src\StatsCharts.cs", "$src\Performance.cs") }, @{ exe = 'tray.exe'; files = @("$src\Common.cs", "$src\PipelineModel.cs", "$src\FovFit.cs", "$src\UserFovProfiles.cs", "$src\Tray.cs") })) {
    $c = if ($t.manifest) { $common | ForEach-Object { if ($_ -like '/win32manifest:*') { "/win32manifest:$src\$($t.manifest)" } else { $_ } } } else { $common }   # the stub keeps its own manifest (DPI awareness for its message box)
    $o = & $csc @c "/out:$out\$($t.exe)" @($t.files) (AsmInfo $t.exe) 2>&1
    ($o | Out-String) | Add-Content -Path "$out\build.log" -Encoding UTF8
    $o | ForEach-Object { Write-Host ("$_" -replace "[^\x20-\x7E]", '?') }
    if ($LASTEXITCODE -ne 0) { $ok = $false; Write-Host "FAILED: $($t.exe)" } else { Write-Host "built $out\$($t.exe)" }
}
# fov_profile.exe: the calibration bundle's console tool (sweep CSVs -> importable profile); no WinForms, no manifest
$o = & $csc /nologo /noconfig /target:exe /platform:x64 /optimize+ /langversion:latest "/r:$fw\System.dll" "/r:$fw\System.Core.dll" "/r:$fw\System.Web.Extensions.dll" "/out:$out\fov_profile.exe" "$src\FovFit.cs" "$src\FovProfile.cs" (AsmInfo 'fov_profile.exe') 2>&1
($o | Out-String) | Add-Content -Path "$out\build.log" -Encoding UTF8
$o | ForEach-Object { Write-Host ("$_" -replace "[^\x20-\x7E]", '?') }
if ($LASTEXITCODE -ne 0) { $ok = $false; Write-Host 'FAILED: fov_profile.exe' } else { Write-Host "built $out\fov_profile.exe" }
if ($ok) { Write-Host 'RESULT: OK' } else { Write-Host 'RESULT: FAILED' }
