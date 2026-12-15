# Builds OVRShim (fork of VDXR's OVRNull with the host-driven driver) and assembles out\vdxr-shim.
$ErrorActionPreference = 'Continue'
$start = Get-Date
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
$vdxr = "$root\src\VDXR"
$dst  = "$vdxr\OVRShim"
. "$PSScriptRoot\vs.ps1"
. "$PSScriptRoot\version.ps1"
New-Item -ItemType Directory -Force $dst | Out-Null
# unchanged OVRNull sources
robocopy "$vdxr\OVRNull" $dst /E /XD bin obj /XF OVRNull.vcxproj OVRNull.vcxproj.user OVRNull.vcxproj.filters /NFL /NDL /NJH /NJS /NP | Out-Null
# our overrides / additions
Copy-Item "$root\_tmp\ovrshim\*" $dst -Force -Recurse
# driver.cpp implements the audio endpoint strings (Unity calls them every frame) and ovr_GetInt (VDXR's "HmdModel": the controller the games are told,
# 2.0.3): drop OVRNull's stubs of those functions (any return type: ovr_GetInt returns int)
$stubs = Get-Content "$dst\stubs.cpp" -Raw
foreach ($fn in 'ovr_GetAudioDeviceOutGuidStr', 'ovr_GetAudioDeviceInGuidStr', 'ovr_GetInt') {
  $re = 'OVR_PUBLIC_FUNCTION\([^)]*\)\s*' + $fn + '\(.*?\r?\n\}\r?\n'
  if (-not [regex]::IsMatch($stubs, $re, 'Singleline')) { Write-Host "RESULT: BLOCKED (cannot find $fn in OVRNull\stubs.cpp)"; exit 1 }
  $stubs = [regex]::Replace($stubs, $re, '', 'Singleline')
}
Set-Content "$dst\stubs.cpp" $stubs -Encoding UTF8 -NoNewline
$proj = Get-Content "$vdxr\OVRNull\OVRNull.vcxproj" -Raw
# the project lists its shaders as FxCompile items: add ours by cloning the ReprojectVS/PS entries
$fxVs = [regex]::Match($proj, '<FxCompile Include="ReprojectVS.hlsl">.*?</FxCompile>', 'Singleline').Value
$fxPs = [regex]::Match($proj, '<FxCompile Include="ReprojectPS.hlsl">.*?</FxCompile>', 'Singleline').Value
if (-not $fxVs -or -not $fxPs) { Write-Host 'RESULT: BLOCKED (cannot find the FxCompile items)'; exit 1 }
$extra = $fxVs.Replace('ReprojectVS.hlsl', 'LayerVS.hlsl') + "`n    " + $fxPs.Replace('ReprojectPS.hlsl', 'LayerPS.hlsl') + "`n    " + $fxPs.Replace('ReprojectPS.hlsl', 'LayerCubePS.hlsl')
$proj = $proj.Replace($fxPs, $fxPs + "`n    " + $extra)
$proj = $proj.Replace('$(SolutionDir)\bin\', '$(SolutionDir)\bin-shim\').Replace('<ClInclude Include="driver.h" />', '<ClInclude Include="driver.h" /><ClInclude Include="ipc.h" /><ClInclude Include="ipc_win.h" />')
# version information (product, company, version from vision.rs): a resource file the project compiles
New-VersionRc "$dst\version.rc" 'LibOVRRT64_1.dll' 'AirFrameXR OVR runtime shim' -Dll
$proj = $proj.Replace('</Project>', '<ItemGroup><ResourceCompile Include="version.rc" /></ItemGroup></Project>')
Set-Content "$dst\OVRShim.vcxproj" $proj -Encoding UTF8
Set-Location $vdxr
# flavour (run.py build --release): the release shim drops the per-frame telemetry (AIRFRAMEXR_RELEASE undefines AIRFRAMEXR_TELEMETRY)
$flavour = if (Test-Path "$root\_tmp\flavour.txt") { (Get-Content "$root\_tmp\flavour.txt" -Raw).Trim() } else { 'debug' }
$env:CL = if ($flavour -eq 'release') { '/DAIRFRAMEXR_RELEASE' } else { '' }
Write-Host "flavour: $flavour"
$env:_CL_ = $vsExtraCl   # /Ob3 /Gw after the project's own options (vs.ps1)
(Get-Item "$dst\driver.cpp").LastWriteTime = Get-Date   # the flavour is a compile definition: always recompile the driver
& $msbuild "OVRShim\OVRShim.vcxproj" /p:Configuration=Release /p:Platform=x64 "/p:PlatformToolset=$vsToolset" "/p:SolutionDir=$vdxr\\" /m /v:minimal /nologo 2>&1 |
  Out-File -Encoding utf8 "$root\logs\ovrshim_build.log"
Get-Content "$root\logs\ovrshim_build.log" | Select-String -Pattern 'error|warning C4|Build succeeded' | Select-Object -First 25
$dll = "$vdxr\bin-shim\x64\Release\LibOVRRT64_1.dll"
if ((Test-Path $dll) -and ((Get-Item $dll).LastWriteTime -ge $start)) {
  $out = "$root\out\vdxr-shim"
  New-Item -ItemType Directory -Force $out | Out-Null
  # the VDXR runtime DLL: the latest build (build_vdxr.ps1: the fork at the pinned commit), else the setup build
  $vd = "$vdxr\bin\x64\Release\virtualdesktop-openxr.dll"
  if (-not (Test-Path $vd)) { $vd = "$root\out\vdxr-null\virtualdesktop-openxr.dll" }
  Copy-Item $vd $out -Force
  Copy-Item "$root\out\vdxr-null\virtualdesktop-openxr.json" $out -Force
  Copy-Item $dll $out -Force
  Get-Item "$out\LibOVRRT64_1.dll" | Select-Object FullName, Length, LastWriteTime
  Write-Host "RESULT: OK"
} else { Write-Host "RESULT: FAILED (the DLL was not rebuilt; see logs\ovrshim_build.log)" }
