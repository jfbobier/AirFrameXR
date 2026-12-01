# Assembles one release zip: the stock (release) package alone, public or personal (the owner's own, never published). Until 1.5.3 a second mode made the Black Box zip
# (the telemetry package with a recorder and an analyzer), retired in 1.5.4.
# Input, made by `run.py build ... package --release` and stashed by harness/bundle.py: out\stash\<stockname>, the stock package folder.
# Output: out\bundle\<name>\AirFrameXR (folder) and out\bundle\<name>\<zipname>. Nothing is deleted: a new run writes to a new name.
param($stock, $name, $zipname)
$ErrorActionPreference = 'Continue'
$root = $env:AIRFRAMEXR_ROOT
$st = "$root\out\stash\$stock"
$dst = "$root\out\bundle\$name\AirFrameXR"
if ((Test-Path $dst)) { Write-Host "FAILED: $dst exists (use a new name)"; exit 1 }
New-Item -ItemType Directory -Force $dst | Out-Null
robocopy $st $dst /E /XD logs /XF session.json /NFL /NDL /NJH /NJS /NP | Out-Null
if ((Get-Content "$dst\bin\flavour.txt") -ne 'release') { Write-Host "FAILED: the stock package is not the release build"; exit 1 }
# the folder is copied whole: a program an older build left in a reused package folder would ship (stage13_package.ps1 moves them out; this is the last check)
foreach ($f in 'blackbox_perf.exe', 'blackbox', 'bin\blackbox_recorder.exe', 'bin\blackbox_analyzer.exe', 'bin\perfcore.dll', 'bin\perfreport.exe', 'bin\bench.exe', 'bin\perfanalyze.exe') {
    if (Test-Path "$dst\$f") { Write-Host "FAILED: the zip must not carry $f (the Black Box, retired in 1.5.4)"; exit 1 }
}
$zip = "$root\out\bundle\$name\$zipname"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$fs = [IO.File]::Open($zip, [IO.FileMode]::Create)
$za = New-Object IO.Compression.ZipArchive($fs, [IO.Compression.ZipArchiveMode]::Create)
$base = (Split-Path $dst -Parent) + '\'
foreach ($f in Get-ChildItem $dst -Recurse -File) {
    $rel = $f.FullName.Substring($base.Length).Replace('\', '/')
    $e = $za.CreateEntry($rel, [IO.Compression.CompressionLevel]::Optimal)
    $es = $e.Open(); $in = [IO.File]::OpenRead($f.FullName); $in.CopyTo($es); $in.Dispose(); $es.Dispose()
}
$za.Dispose(); $fs.Dispose()
Write-Host "zip: $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB)"
Write-Host 'RESULT: OK'
