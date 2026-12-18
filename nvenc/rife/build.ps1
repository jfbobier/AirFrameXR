<#
Rebuild the FP8 RIFE 4.4 DLL from source and stage its pinned layout-208 model.
    powershell -ExecutionPolicy Bypass -File nvenc\rife\build.ps1 -Out <dir>
Requires CUDA 13.5 and Visual Studio C++ x64. CUTLASS 4.8.1 headers are fetched
and checked below. The normal build uses the checked-in model directly.
See docs/NEURAL_RIFE_CUDA.md for the optional offline weight exporter.
#>
param(
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Cache = "",
    [string]$Cuda = "C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5",
    [string]$Vcvars = "",
    [string]$VersionRc = "",   # a .rc with the version information (tools/remote/version.ps1 writes it): compiled and linked into the DLL
    [switch]$AnyVersion
)
$ErrorActionPreference = "Stop"
$src = $PSScriptRoot
if (-not $Cache) { $Cache = Join-Path $src "..\..\external\rife-build" }
New-Item -ItemType Directory -Force -Path $Out, $Cache | Out-Null
$Out = (Resolve-Path $Out).Path; $Cache = (Resolve-Path $Cache).Path

# ---- pins (update together with docs/NEURAL_RIFE_CUDA.md) ----
$CudaVersion = "13.5"
$CutlassVersion = "4.8.1"
$CutlassUrl = "https://github.com/NVIDIA/cutlass/archive/refs/tags/v4.8.1.zip"
$CutlassSha = "3bae692ac08657dd025ac89c88d86558d433776558339f8feef9aedd02a296e5"
. (Join-Path $src 'runtime.ps1')
$Gencode = @("-gencode=arch=compute_89,code=sm_89", "-gencode=arch=compute_120,code=sm_120")
$NvccFlags = @("-O3", "-std=c++17", "--shared", "-cudart", "static", "-DNDEBUG", "--expt-relaxed-constexpr", "-Xcompiler", "/MT,/O2,/EHsc,/Zc:__cplusplus,/Zc:preprocessor,/utf-8",
               "-Xlinker", "/Brepro")

function Sha($p) { (Get-FileHash -Algorithm SHA256 $p).Hash.ToLower() }
function Fetch($url, $file, $sha) {
    if (-not (Test-Path $file)) {
        Write-Host "download $url"
        $ProgressPreference = "SilentlyContinue"
        Invoke-WebRequest -Uri $url -OutFile "$file.part" -UseBasicParsing
        Move-Item -Force "$file.part" $file
    }
    $h = Sha $file
    if ($h -ne $sha) { throw "$file has SHA-256 $h, pinned $sha (delete it to download again, or update the pin and the recipe)" }
}

# ---- inputs ----
$cutZip = Join-Path $Cache "cutlass-$CutlassVersion.zip"
Fetch $CutlassUrl $cutZip $CutlassSha
$cutDir = Join-Path $Cache "cutlass-$CutlassVersion"
if (-not (Test-Path (Join-Path $cutDir "include\cutlass\version.h"))) {
    Write-Host "extract $cutZip"
    Expand-Archive -Force $cutZip $Cache
}
$ver = Get-Content (Join-Path $cutDir "include\cutlass\version.h") -Raw
$parts = foreach ($k in "MAJOR", "MINOR", "PATCH") { if ($ver -match "#define CUTLASS_$k (\d+)") { $Matches[1] } }
if (($parts -join ".") -ne $CutlassVersion) { throw "CUTLASS headers say $($parts -join '.'), pinned $CutlassVersion" }
$model = Join-Path $src "runtime\rife44.afxw"
if ((Sha $model) -ne $RifeModelSha) { throw "Expected the pinned RIFE 4.4 FP8 model (layout 208)" }

# ---- tools ----
$nvcc = Join-Path $Cuda "bin\nvcc.exe"
if (-not (Test-Path $nvcc)) { throw "no nvcc at $nvcc (-Cuda <toolkit dir>)" }
$nvccVer = (& $nvcc --version | Select-String "release").ToString().Trim()
if ($nvccVer -notmatch "release $([regex]::Escape($CudaVersion)),") {
    if (-not $AnyVersion) { throw "nvcc is '$nvccVer', pinned $CudaVersion (-AnyVersion to build anyway, then re-run the recipe's checks)" }
    Write-Warning "nvcc is '$nvccVer', pinned $CudaVersion"
}
if (-not $Vcvars) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $Vcvars = Join-Path $vs "VC\Auxiliary\Build\vcvars64.bat"
}
if (-not (Test-Path $Vcvars)) { throw "no vcvars64.bat ($Vcvars)" }

# ---- version resource (metadata only) ----
$verRes = $null
if ($VersionRc) {
    $verRes = Join-Path $Cache "obj\version.res"
    New-Item -ItemType Directory -Force -Path (Split-Path $verRes) | Out-Null
    cmd /c "call `"$Vcvars`" >nul && rc /nologo /fo `"$verRes`" `"$VersionRc`""
    if ($LASTEXITCODE -or -not (Test-Path $verRes)) { throw "rc failed on $VersionRc" }
}

# ---- DLL ----
$dll = Join-Path $Out "airframexr_rife.dll"
$obj = Join-Path $Cache "obj"
New-Item -ItemType Directory -Force -Path $obj | Out-Null
$nvArgs = @("`"$(Join-Path $src 'airframexr_rife.cu')`"", "-o", "`"$dll`"", "-I", "`"$(Join-Path $cutDir 'include')`"", "-I", "`"$src`"") + $NvccFlags + $Gencode +
        @("-Xlinker", "/IMPLIB:`"$(Join-Path $obj 'airframexr_rife.lib')`"")
if ($verRes) { $nvArgs += @("-Xlinker", "`"$verRes`"") }
$cmd = "call `"$Vcvars`" >nul && `"$nvcc`" $($nvArgs -join ' ')"
Write-Host "nvcc $($nvArgs -join ' ')"
$sw = [Diagnostics.Stopwatch]::StartNew()
cmd /c $cmd
if ($LASTEXITCODE) { throw "nvcc failed ($LASTEXITCODE)" }
$afxw = Join-Path $Out "rife44.afxw"
Copy-Item -LiteralPath $model -Destination $afxw -Force
Write-Host ("built in {0:N0} s" -f $sw.Elapsed.TotalSeconds)
$clVer = (cmd /c "call `"$Vcvars`" >nul && cl 2>&1" | Select-Object -First 1).ToString().Trim()

# ---- toolchain, inputs and outputs ----
$m = @(
    "airframexr_rife build manifest (nvenc/rife/build.ps1, docs/NEURAL_RIFE_CUDA.md)",
    "nvcc: $nvccVer",
    "cl: $clVer",
    "CUTLASS: $CutlassVersion $CutlassUrl sha256 $CutlassSha",
    "RIFE 4.4 layout 208 (FP8) sha256 $RifeModelSha",
    "nvcc flags: $($NvccFlags -join ' ') $($Gencode -join ' ')",
    "airframexr_rife.cu sha256 $(Sha (Join-Path $src 'airframexr_rife.cu'))",
    "airframexr_rife.h sha256 $(Sha (Join-Path $src 'airframexr_rife.h'))",
    "version resource: $(if ($VersionRc) { Sha $VersionRc } else { 'none' })",
    "quant.cuh sha256 $(Sha (Join-Path $src 'quant.cuh'))",
    "airframexr_rife.dll $((Get-Item $dll).Length) bytes sha256 $(Sha $dll)",
    "rife44.afxw $((Get-Item $afxw).Length) bytes sha256 $(Sha $afxw)"
)
$m | Set-Content -Encoding ascii (Join-Path $Out "build_manifest.txt")
$m | ForEach-Object { Write-Host $_ }
