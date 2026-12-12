# Builds AirFrameXR.exe (2.0: the one window, in the package root; the streamer, the settings, the statistics, the setup wizard and the calibration are its pages and dialogs) and fov_profile.exe (C# WinForms, .NET Framework 4.8 = part of Windows) with Visual Studio's Roslyn compiler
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
$common = @('/nologo', '/noconfig', '/target:winexe', '/platform:x64', '/optimize+', '/langversion:latest', '/nowarn:1701,1702', "/win32icon:$src\res\airframexr.ico", "/win32manifest:$src\app.manifest") + $refs
$logo = "/resource:$src\res\logo_640.png,logo_640.png"   # the window header's picture
$ok = $true
# version information (product, company, version from vision.rs): one generated assembly-info file per program
$guiText = @{ 'AirFrameXR.exe' = 'AirFrameXR'; 'fov_profile.exe' = 'AirFrameXR field of view profile tool' }
function AsmInfo($exe) { $f = "$out\assemblyinfo_$exe.cs"; New-AssemblyInfo $f $guiText[$exe] $guiText[$exe]; $f }
# The sources of each program (tools/wsl/check_gui.sh and harness/uibuild.py carry the same lists for their compile checks: keep the three equal).
$targets = @(
    @{ exe = 'AirFrameXR.exe';  files = 'Common.cs Ui.cs Settings.cs Host.cs OpenXr.cs Firewall.cs GameRecords.cs PipelineModel.cs SessionCompiler.cs FovFit.cs UserFovProfiles.cs FovCard.cs FovPanel.cs AirFrameXR.cs FindHeadset.cs AudioRoute.cs VrGuard.cs Thresholds.cs Advanced.cs Configure.cs SettingsPanel.cs SettingsValues.cs WizardModel.cs TestRunner.cs Wizard.cs Profiles.cs Verdict.cs Advice.cs StatsCharts.cs GameStats.cs Calibrate.cs OpenComposite.cs MainForm.cs Lang.cs L.cs' })
# the window's texts (tools/gui/i18n, docs/TRANSLATING.md): the English embedded in the exe, each translation a satellite assembly
# out\gui\<culture>\AirFrameXR.resources.dll (package.ps1 puts it in bin\<culture>\, AirFrameXR.exe.config's probing path)
& "$PSScriptRoot\i18n_resources.ps1" -Src "$src\i18n" -Out "$out\i18n" 2>&1 | ForEach-Object { Write-Host $_ }
if (-not (Test-Path "$out\i18n\Strings.resources")) { $ok = $false; Write-Host 'FAILED: the window texts (i18n\Strings.resx) did not compile' }
$i18n = "/resource:$out\i18n\Strings.resources,AirFrameXR.i18n.Strings.resources"
foreach ($r in Get-ChildItem "$out\i18n\Strings.*.resources") {
    $cul = $r.BaseName.Substring(8)   # Strings.<culture>
    New-Item -ItemType Directory -Force "$out\$cul" | Out-Null
    $info = "$out\i18n\satellite_$cul.cs"
    Set-Content -Path $info -Encoding ASCII -Value "[assembly: System.Reflection.AssemblyCulture(""$cul"")]`r`n[assembly: System.Reflection.AssemblyVersion(""1.0.0.0"")]"   # Lang.cs: SatelliteContractVersion 1.0.0.0
    $o = & $csc /nologo /noconfig /target:library /optimize+ "/out:$out\$cul\AirFrameXR.resources.dll" "/resource:$($r.FullName),AirFrameXR.i18n.Strings.$cul.resources" $info 2>&1
    ($o | Out-String) | Add-Content -Path "$out\build.log" -Encoding UTF8
    if ($LASTEXITCODE -ne 0) { $ok = $false; Write-Host "FAILED: $cul\AirFrameXR.resources.dll"; $o | ForEach-Object { Write-Host ("$_" -replace "[^\x20-\x7E]", '?') } } else { Write-Host "built $out\$cul\AirFrameXR.resources.dll" }
}
foreach ($t in $targets) {
    $c = if ($t.manifest) { $common | ForEach-Object { if ($_ -like '/win32manifest:*') { "/win32manifest:$src\$($t.manifest)" } else { $_ } } } else { $common + $logo }
    $files = $t.files.Split(' ') | ForEach-Object { "$src\$_" }
    $o = & $csc @c $i18n "/out:$out\$($t.exe)" @($files) (AsmInfo $t.exe) 2>&1
    ($o | Out-String) | Add-Content -Path "$out\build.log" -Encoding UTF8
    $o | ForEach-Object { Write-Host ("$_" -replace "[^\x20-\x7E]", '?') }
    if ($LASTEXITCODE -ne 0) { $ok = $false; Write-Host "FAILED: $($t.exe)" } else { Write-Host "built $out\$($t.exe)" }
}
# fov_profile.exe: the calibration bundle's console tool (sweep CSVs -> importable profile); no WinForms, no manifest
$o = & $csc /nologo /noconfig /target:exe /platform:x64 /optimize+ /langversion:latest "/r:$fw\System.dll" "/r:$fw\System.Core.dll" "/r:$fw\System.Web.Extensions.dll" "/out:$out\fov_profile.exe" "$src\FovFit.cs" "$src\FovProfileTool.cs" (AsmInfo 'fov_profile.exe') 2>&1
($o | Out-String) | Add-Content -Path "$out\build.log" -Encoding UTF8
$o | ForEach-Object { Write-Host ("$_" -replace "[^\x20-\x7E]", '?') }
if ($LASTEXITCODE -ne 0) { $ok = $false; Write-Host 'FAILED: fov_profile.exe' } else { Write-Host "built $out\fov_profile.exe" }
if ($ok) { Write-Host 'RESULT: OK' } else { Write-Host 'RESULT: FAILED' }
