# One-time setup of a builder (the Windows PC that builds and runs AirFrameXR; see docs/DEVELOPMENT.md). Idempotent:
#  1. checks the toolchain (git, rustup/cargo, cmake, clang, nuget, Visual Studio 2022 or newer with C++),
#  2. clones VDXR (the AirFrameXR fork of VirtualDesktop-OpenXR) at the commit pinned in deps.lock.json
#     (<root>\_tmp\deps.lock.json) into <Src> (default <root>\src; root = $env:AIRFRAMEXR_ROOT or %USERPROFILE%\openxr) and verifies
#     it (an existing clone is verified, never changed; one at another commit is only reported: build vdxr,
#     tools/remote/build_vdxr.ps1, moves it to the pin). The ALVR crates are in this repository (alvr\): nothing to clone,
#  3. builds what the later stages expect: VDXR (+ out\vdxr-null), the OpenXR loader (build\oxr-sdk). The Rust crates are
#     fetched by the first host / client build.
# -CloneOnly stops after step 2 (used to test the clone step into another folder).
param([string]$Src = '', [switch]$CloneOnly)
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
if (-not $Src) { $Src = "$root\src" }
$env:Path = [System.Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [System.Environment]::GetEnvironmentVariable('Path','User') + ';C:\Program Files\LLVM\bin'
$fails = 0
function Step($name, $ok, $detail) { if (-not $ok) { $script:fails++ }; Write-Host ("SETUP {0} {1}: {2}" -f $(if ($ok) { 'ok  ' } else { 'FAIL' }), $name, $detail) }
New-Item -ItemType Directory -Force $Src, "$root\logs", "$root\out", "$root\build" | Out-Null

# ---- 1. toolchain
. "$PSScriptRoot\vs.ps1"
foreach ($t in @(@('git', 'git --version'), @('cargo', 'cargo --version'), @('cmake', 'cmake --version'), @('clang', 'clang --version'), @('nuget', 'nuget help'))) {
  $v = (cmd /c "$($t[1]) 2>&1" | Select-Object -First 1)
  Step "tool_$($t[0])" ($LASTEXITCODE -eq 0 -or $v) "$v"
}
Step 'visual_studio' (Test-Path "$vs\MSBuild\Current\Bin\MSBuild.exe") "$vs (Desktop development with C++)"
# the Rust compiler deps.lock.json records (toolchain_builder.rustc; build_host.ps1 refuses any other): when this PC's default differs and that
# version is installed, this root gets a directory override (rustup override set), scoped to the root; otherwise the step fails here, before
# the first build (2026-12-15: a fresh root on the 3080 Ti failed only at the host build, after VDXR and NVENC)
$rustWant = [regex]::Match((Get-Content "$root\_tmp\deps.lock.json" -Raw | ConvertFrom-Json).toolchain_builder.rustc, '^\d+\.\d+\.\d+').Value
Push-Location $root
$rustHave = [regex]::Match("$(rustc --version 2>&1 | Select-Object -First 1)", 'rustc (\d+\.\d+\.\d+)').Groups[1].Value
if ($rustWant -and $rustHave -ne $rustWant -and ((rustup toolchain list 2>$null) -match "^$([regex]::Escape($rustWant))-x86_64-pc-windows-msvc")) {
  rustup override set "$rustWant-x86_64-pc-windows-msvc" 2>&1 | Out-Null
  $rustHave = [regex]::Match("$(rustc --version 2>&1 | Select-Object -First 1)", 'rustc (\d+\.\d+\.\d+)').Groups[1].Value
  $rustNote = " (directory override set for $root)"
}
Pop-Location
Step 'tool_rustc' ($rustWant -and $rustHave -eq $rustWant) "rustc $rustHave, deps.lock.json records $rustWant$rustNote$(if ($rustHave -ne $rustWant) { ": rustup toolchain install $rustWant" })"
Step 'dotnet_framework_48' (Test-Path 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\System.Windows.Forms.dll') 'WinForms assemblies (GUIs)'

# ---- 2. pinned sources
$lock = Get-Content "$root\_tmp\deps.lock.json" -Raw | ConvertFrom-Json
$vdxr = $lock.builder_sources.VDXR
function Head($dir) { (git -C $dir rev-parse HEAD 2>$null) }
$v = "$Src\VDXR"
$vdxrFresh = -not (Test-Path "$v\.git")
if ($vdxrFresh) {
  git init -q $v
  git -C $v remote add origin $vdxr.remote
  git -C $v fetch -q --depth 1 origin $vdxr.full_hash 2>&1 | Select-Object -Last 2
  git -C $v checkout -q FETCH_HEAD 2>&1 | Select-Object -Last 2
}
# builders set up before 1.3.11 hold upstream 1a83fec8 here: reported, and moved by build vdxr (the next step of run.py setup)
$vh = Head $v
Step 'vdxr_commit' ($vh -eq $vdxr.full_hash -or ($vh -and -not $vdxrFresh)) "$vh (pinned $($vdxr.full_hash)$(if ($vh -ne $vdxr.full_hash) { '; build vdxr moves it there' }))"
git -C $v submodule update --init --recursive --depth 1 2>&1 | Select-Object -Last 3
foreach ($p in $vdxr.submodules.PSObject.Properties) {
  $h = (git -C "$v\$($p.Name)" rev-parse HEAD 2>$null)
  Step "vdxr_$($p.Name -replace '^external/', '')" ($h -eq $p.Value) "$h"
}
if ($CloneOnly) { if ($fails -eq 0) { Write-Host 'RESULT: OK (clone only)' } else { Write-Host "RESULT: FAILED ($fails)" }; exit }

# ---- 3. prerequisites of the later stages
$msbuild = "$vs\MSBuild\Current\Bin\MSBuild.exe"
Set-Location $v
Set-VdxrCompilerWorkaround "$v\virtualdesktop-openxr\virtualdesktop-openxr.vcxproj"
nuget restore VirtualDesktop-OpenXR.sln 2>&1 | Out-File -Encoding utf8 "$root\logs\setup_nuget.log"
& $msbuild virtualdesktop-openxr\virtualdesktop-openxr.vcxproj /p:Configuration=Release /p:Platform=x64 "/p:PlatformToolset=$vsToolset" "/p:SolutionDir=$v\\" /m /v:minimal /nologo 2>&1 |
  Out-File -Encoding utf8 "$root\logs\setup_vdxr.log"
$vd = "$v\bin\x64\Release\virtualdesktop-openxr.dll"
Step 'vdxr_build' (Test-Path $vd) 'logs\setup_vdxr.log'
New-Item -ItemType Directory -Force "$root\out\vdxr-null" | Out-Null
foreach ($f in 'virtualdesktop-openxr.dll', 'virtualdesktop-openxr.json') { Copy-Item "$v\bin\x64\Release\$f" "$root\out\vdxr-null" -Force -ErrorAction SilentlyContinue }
Step 'vdxr_runtime_manifest' (Test-Path "$root\out\vdxr-null\virtualdesktop-openxr.json") 'out\vdxr-null'
$bld = "$root\build\oxr-sdk"
cmake -S "$v\external\OpenXR-SDK-Source" -B $bld -G "$vsCmakeGenerator" -A x64 -DBUILD_TESTS=ON -DBUILD_CONFORMANCE_TESTS=OFF 2>&1 | Out-File -Encoding utf8 "$root\logs\setup_oxr_sdk.log"
cmake --build $bld --config Release --target openxr_loader -j 2>&1 | Out-File -Encoding utf8 -Append "$root\logs\setup_oxr_sdk.log"
Step 'openxr_loader' (Test-Path "$bld\src\loader\Release\openxr_loader.lib") 'logs\setup_oxr_sdk.log'
if ($fails -eq 0) { Write-Host 'RESULT: OK' } else { Write-Host "RESULT: FAILED ($fails)" }
