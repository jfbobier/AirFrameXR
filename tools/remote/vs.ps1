# Finds the installed Visual Studio (any edition, 2022 or newer) with the C++ tools, via vswhere; dot-source it: . "$PSScriptRoot\vs.ps1"
# Sets $vs (install folder), $msbuild, $vcvars, $csc and $vsCmakeGenerator. Falls back to the 2022 Community default path.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = $null
if (Test-Path $vswhere) {
    $vs = (& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1)
    $vsMajor = [int]((& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property catalog_productLineVersion | Select-Object -First 1) -replace '\D', '0')
}
if (-not $vs) { $vs = 'C:\Program Files\Microsoft Visual Studio\2022\Community'; $vsMajor = 2022 }
$msbuild = "$vs\MSBuild\Current\Bin\MSBuild.exe"
$vcvars = "$vs\VC\Auxiliary\Build\vcvars64.bat"
$csc = "$vs\MSBuild\Current\Bin\Roslyn\csc.exe"
$vsCmakeGenerator = if ($vsMajor -ge 2026) { 'Visual Studio 18 2026' } else { 'Visual Studio 17 2022' }
