# The window's texts (tools/gui/i18n, docs/TRANSLATING.md) as .NET resources, with .NET's own classes (no SDK tool such as resgen): each
# Strings[.<culture>].resx of -Src becomes Strings[.<culture>].resources in -Out. build_gui.ps1, tools/wsl/check_gui.sh and harness/uibuild.py embed
# Strings.resources (English) in the exe and compile each culture's file into <culture>\<exe name>.resources.dll (a satellite assembly).
param([Parameter(Mandatory = $true)][string]$Src, [Parameter(Mandatory = $true)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
New-Item -ItemType Directory -Force $Out | Out-Null
foreach ($f in Get-ChildItem "$Src\Strings*.resx") {
    $dst = Join-Path $Out ($f.BaseName + '.resources')
    $r = New-Object System.Resources.ResXResourceReader($f.FullName)
    $w = New-Object System.Resources.ResourceWriter($dst)
    $n = 0
    foreach ($e in $r) { $w.AddResource([string]$e.Key, [string]$e.Value); $n++ }
    $w.Generate(); $w.Close(); $r.Close()
    Write-Host "i18n: $($f.Name) -> $($f.BaseName).resources ($n texts)"
}
