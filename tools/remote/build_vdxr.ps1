# Builds VDXR, the OpenXR runtime, from the AirFrameXR fork at the commit pinned in deps.lock.json (builder_sources.VDXR:
# remote jfbobier/VirtualDesktop-OpenXR, branch airframexr, full_hash; harness/run.py build vdxr puts the lock in _tmp).
# The fork is upstream VirtualDesktop-OpenXR (mbucchia, MIT) plus our commits (`git log <upstream_hash>..<full_hash>` in the fork):
#  - eyeVisibility honored on quad/cylinder/cube layers in "Oculus runtime" mode (VDXR computes the per-eye flags but only sets them
#    when Virtual Desktop's own server is running; OVRShim implements the flags);
#  - all 6 faces (and mips) of a cube swapchain copied (upstream copies subresource 0 only);
#  - display name "AirFrameXR (VDXR)" instead of "VirtualDesktopXR (Standalone)", which confused users;
#  - VDXR's own running start off by default: xrWaitFrame waits for the shim's release (rig 2026-10-23: frame start -> GPU done
#    55 -> 42 ms); registry DWORD ovrshim_vdxr_running_start = 1 (HKLM\SOFTWARE\VirtualDesktop-OpenXR) restores it for an A/B;
#  - XR_KHR_composition_layer_cube advertised (HAS_CUBE_LAYERS in RuntimeConfiguration.h);
#  - no slice copy or commit when the app released nothing since the previous frame (texture arrays, MSAA): an OVR commit
#    then always means a newly released picture;
#  - per-frame facts to OVRShim through its ovrshim_Trace export (virtualdesktop-openxr/airframexr_trace.h).
#  - upstream's ZenOverlay desktop quad not used: its layer is not appended and its cleanup not called (the owner's rule for cosmetic
#    upstream features, docs/UPSTREAM.md; 2026-12-10, with the merge of upstream 5305c43).
#  - GPU time reported to OVRShim (6364782). Merge 449a118 brings upstream 3678df0 and OpenXR SDK 1.1.65.
# Until 1.3.11 the first five were regex text patches applied here to an upstream checkout; the fork's first five commits
# reproduce their text exactly.
# -Unpatched builds stock upstream at upstream_hash instead (A/B against stock VDXR). -Commit <full hash> builds another commit of
# the fork (lab A/B: 50eda31 = what 1.3.10 shipped, airframexr-slices = the in-place slice experiment); harness/run.py passes
# them from AIRFRAMEXR_VDXR_UNPATCHED=1 / AIRFRAMEXR_VDXR_COMMIT=<hash>. Rebuild without them to return to the pin.
# The builder's src\VDXR checkout is moved to the requested commit (checkout -f: edits in that folder are overwritten; the
# build-time patches of earlier versions were the only ones).
param([switch]$Unpatched, [string]$Commit = '')
$ErrorActionPreference = 'Continue'
$start = Get-Date
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
$v = "$root\src\VDXR"
. "$PSScriptRoot\vs.ps1"
. "$PSScriptRoot\version.ps1"

$lockFile = "$root\_tmp\deps.lock.json"
if (-not (Test-Path $lockFile)) { Write-Host "RESULT: FAILED (no _tmp\deps.lock.json; harness/run.py build vdxr puts it there)"; exit 1 }
if (-not (Test-Path "$v\.git")) { Write-Host "RESULT: FAILED (no VDXR checkout in $v; run harness/run.py setup)"; exit 1 }
$pin = (Get-Content $lockFile -Raw | ConvertFrom-Json).builder_sources.VDXR
$hash = if ($Unpatched) { $pin.upstream_hash } elseif ($Commit) { $Commit } else { $pin.full_hash }
$remote = if ($Unpatched) { $pin.upstream_remote } else { $pin.remote }
if (-not $hash -or -not $remote) { Write-Host "RESULT: FAILED (deps.lock.json has no VDXR remote/hash for this build)"; exit 1 }

git -C $v cat-file -e "$($hash)^{commit}" 2>$null
if ($LASTEXITCODE -ne 0) {
  git -C $v fetch -q --depth 1 $remote $hash 2>&1 | Select-Object -Last 2
}
git -C $v checkout -q -f $hash 2>&1 | Select-Object -Last 2
git -C $v submodule update --init --recursive --depth 1 2>&1 | Select-Object -Last 3
$head = (git -C $v rev-parse HEAD 2>$null)
$changed = (git -C $v status --porcelain --untracked-files=no 2>$null) -join ' '
if ($head -ne $hash -or $changed) { Write-Host "RESULT: FAILED (src\VDXR at $head, wanted $hash; changed: $changed)"; exit 1 }
Write-Host "vdxr: $head ($(if ($Unpatched) { 'stock upstream' } else { 'AirFrameXR fork' }))"

Initialize-OpenXrLoader $root $v

# version information (metadata only): the DLL's resource file gets our product, company and version (vision.rs), upstream's copyright line stays (MIT).
# The project's own pre-build step would rewrite the version numbers from version.info and (through version.h) change the runtime version
# apps are told: the file is removed here, for this build; the next run's checkout restores it.
$rcFile = "$v\virtualdesktop-openxr\resource.rc"
$latin1 = [Text.Encoding]::GetEncoding(28591)
$rc = [IO.File]::ReadAllText($rcFile, $latin1)
$rc = $rc -creplace 'FILEVERSION [\d, ]+', "FILEVERSION $($afx.Commas)" -creplace 'PRODUCTVERSION [\d, ]+', "PRODUCTVERSION $($afx.Commas)"
$rc = $rc -creplace 'VALUE "FileVersion", "[^"]*"', "VALUE ""CompanyName"", ""$($afx.Company)""`r`n            VALUE ""FileDescription"", ""AirFrameXR OpenXR runtime (fork of VirtualDesktop-OpenXR)""`r`n            VALUE ""FileVersion"", ""$($afx.Numeric)"""
$rc = $rc -creplace 'VALUE "ProductVersion", "[^"]*"', "VALUE ""ProductVersion"", ""$($afx.Version)"""
$rc = $rc -creplace 'VALUE "ProductName", "[^"]*"', "VALUE ""ProductName"", ""$($afx.Product)"""
$rc = $rc -creplace 'VALUE "LegalCopyright", "([^"]*)"', "VALUE ""LegalCopyright"", ""`$1; $($afx.Copyright)"""
[IO.File]::WriteAllText($rcFile, $rc, $latin1)
if (Test-Path "$v\version.info") { [IO.File]::Delete("$v\version.info") }

Set-VdxrCompilerWorkaround "$v\virtualdesktop-openxr\virtualdesktop-openxr.vcxproj"
$env:_CL_ = $vsExtraCl   # /Ob3 /Gw after the project's own options (vs.ps1)
$env:CL = ''   # earlier versions passed /DHAS_CUBE_LAYERS this way; the fork defines it in RuntimeConfiguration.h
Set-Location $v
& $msbuild virtualdesktop-openxr\virtualdesktop-openxr.vcxproj /t:Rebuild /p:Configuration=Release /p:Platform=x64 "/p:PlatformToolset=$vsToolset" "/p:SolutionDir=$v\\" /m /v:minimal /nologo 2>&1 |
  Out-File -Encoding utf8 "$root\logs\vdxr_patched_build.log"
$dll = "$v\bin\x64\Release\virtualdesktop-openxr.dll"
if ((Test-Path $dll) -and ((Get-Item $dll).LastWriteTime -ge $start)) {
  Get-Item $dll | Select-Object FullName, Length, LastWriteTime
  # the app runtime folder (build_shim.ps1 assembles it with the shim): refreshed here too, else a VDXR-only build (a lab A/B with
  # -Commit) leaves the apps on the previous VDXR (2026-11-20: R8 ran both arms on the pin)
  $rt = "$root\out\vdxr-shim"
  if (Test-Path "$rt\LibOVRRT64_1.dll") { Copy-Item $dll $rt -Force; Write-Host "deployed: $rt" }
  Write-Host "RESULT: OK"
} else {
  Get-Content "$root\logs\vdxr_patched_build.log" | Select-String -Pattern 'error' | Select-Object -First 8
  Write-Host "RESULT: FAILED (see logs\vdxr_patched_build.log)"
}
