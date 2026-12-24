# Finds the installed Visual Studio (any edition, 2022 or newer) with the C++ tools, via vswhere; dot-source it: . "$PSScriptRoot\vs.ps1"
# Sets $vs (install folder), $msbuild, $vcvars, $csc and $vsCmakeGenerator. Falls back to the 2022 Community default path.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = $null
if (Test-Path $vswhere) {
    $vs = (& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1)
    $vsMajor = [int]((& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationVersion | Select-Object -First 1).Split('.')[0])
}
if (-not $vs) { $vs = 'C:\Program Files\Microsoft Visual Studio\2022\Community'; $vsMajor = 17 }
$msbuild = "$vs\MSBuild\Current\Bin\MSBuild.exe"
$vcvars = "$vs\VC\Auxiliary\Build\vcvars64.bat"
$csc = "$vs\MSBuild\Current\Bin\Roslyn\csc.exe"
$vsCmakeGenerator = if ($vsMajor -ge 18) { 'Visual Studio 18 2026' } else { 'Visual Studio 17 2022' }

# Visual Studio 2026's CMake generator ("Visual Studio 18 2026") needs CMake 4.2 or newer. A builder can have an older cmake first on its PATH (the 3080 Ti:
# Strawberry Perl's 3.29.2 ahead of the winget CMake 4.4), so put a new enough one in front when there is one.
if ($vsMajor -ge 18) {
    $cmv = try { [version](((cmake --version 2>$null | Select-Object -First 1) -replace '[^\d.]', '').Trim('.')) } catch { [version]'0.0' }
    if ($cmv -lt [version]'4.2') {
        $cm = @("$env:LOCALAPPDATA\Microsoft\WinGet\Links\cmake.exe", "$env:ProgramFiles\CMake\bin\cmake.exe", "$vs\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($cm) { $env:Path = (Split-Path $cm) + ';' + $env:Path }
    }
}
# The C++ projects name the v143 toolset (VS 2022); they are built with Visual Studio 2026's own (v145) so one toolchain builds everything.
$vsToolset = if ($vsMajor -ge 18) { 'v145' } else { 'v143' }
# Optimization beyond the projects' /O2 /GL (+ /LTCG at link): /Ob3 (most aggressive inlining) and /Gw (whole-program global data). Passed through _CL_, which cl
# applies AFTER the command line (the project's /O2 would reset /Ob to 2 if these came first, via CL). /Og is deprecated and not used.
$vsExtraCl = '/Ob3 /Gw'
# MSVC 14.52 (v145) stops with an internal compiler error (C1001) when it optimizes LibOVR's OVR_CAPIShim.c for speed (/Ot, so /O2): found 2026-11-29. The file is
# startup code: it is built for size (/Os) in the VDXR project; everything else keeps /O2. Call it on the VDXR project file after the checkout is verified clean.
function Set-VdxrCompilerWorkaround([string]$VcxprojPath) {
    if ($vsToolset -eq 'v143') { return }
    $t = [IO.File]::ReadAllText($VcxprojPath)
    $n = [regex]::Replace($t, '(<ClCompile Include="OVR_CAPIShim.c"[^>]*>)', '$1<FavorSizeOrSpeed>Size</FavorSizeOrSpeed>')
    if ($n -eq $t) { Write-Host 'WARNING: OVR_CAPIShim.c entry not found in the VDXR project (the v145 compiler workaround was not applied)' }
    [IO.File]::WriteAllText($VcxprojPath, $n)
}

# The probe and desktop mirror link the loader built from VDXR's OpenXR-SDK-Source.
# Rebuild it on a source revision change even when build.ps1 skips initial setup.
function Initialize-OpenXrLoader([string]$RootDir, [string]$VdxrDir) {
    $src = "$VdxrDir\external\OpenXR-SDK-Source"
    $bld = "$RootDir\build\oxr-sdk"
    $lib = "$bld\src\loader\Release\openxr_loader.lib"
    $stamp = "$bld\loader-source.txt"
    $log = "$RootDir\logs\setup_oxr_sdk.log"
    $rev = git -C $VdxrDir rev-parse --verify HEAD:external/OpenXR-SDK-Source 2>$null
    if (-not $rev -or (git -C $src rev-parse HEAD 2>$null) -ne $rev) {
        throw 'OpenXR-SDK-Source does not match the VDXR checkout. Check the submodule update.'
    }
    if ((Test-Path $lib) -and (Test-Path $stamp) -and (Get-Content $stamp -Raw) -eq $rev) {
        Write-Host "OpenXR loader current ($rev)"
        return
    }

    Write-Host "Building OpenXR loader ($rev)"
    cmake -S $src -B $bld -G "$vsCmakeGenerator" -A x64 -DBUILD_TESTS=ON -DBUILD_CONFORMANCE_TESTS=OFF 2>&1 | Out-File -Encoding utf8 $log
    if ($LASTEXITCODE -ne 0) { throw "OpenXR loader configuration failed. See $log" }
    # Invalidate the marker before touching the library so an interrupted build cannot be reused.
    Set-Content $stamp -Value 'building' -NoNewline -Encoding ascii -ErrorAction Stop
    cmake --build $bld --config Release --target openxr_loader -j 2>&1 | Out-File -Encoding utf8 -Append $log
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $lib)) { throw "OpenXR loader build failed. See $log" }
    Set-Content $stamp -Value $rev -NoNewline -Encoding ascii -ErrorAction Stop
}
