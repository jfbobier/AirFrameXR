# Version information of every AirFrameXR binary (product, company, version), taken from the one place that owns it: VERSION in tools/host/src/vision.rs.
# Dot-source it from a build stage:  . "$PSScriptRoot\version.ps1"
# Gives: $afx (Version "1.5.3", Numeric "1.5.3.0", Commas "1,5,3,0", Company, Product, Copyright), New-VersionRc (native binaries: a .rc file with plain numeric
# constants, so rc.exe needs no include path) and New-AssemblyInfo (C# programs: assembly attributes, csc turns them into the same Windows version resource).
# Where the version is read from: _tmp\afx_version.txt (builder.sh and build.ps1 write it from vision.rs before every stage), else vision.rs next to this script.
$afxRoot = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
$afxVer = $null
foreach ($f in @("$afxRoot\_tmp\afx_version.txt", "$PSScriptRoot\..\host\src\vision.rs", "$afxRoot\tools\host\src\vision.rs")) {
    if (-not (Test-Path $f)) { continue }
    $t = Get-Content $f -Raw
    $m = [regex]::Match($t, 'pub const VERSION: &str = "([^"]+)"')
    if ($m.Success) { $afxVer = $m.Groups[1].Value; break }
    if ($f -like '*afx_version.txt' -and $t.Trim()) { $afxVer = $t.Trim(); break }
}
if (-not $afxVer) { throw 'version.ps1: no version found (_tmp\afx_version.txt, tools\host\src\vision.rs)' }
$afxNum = ([regex]::Match($afxVer, '^\d+(\.\d+){0,3}').Value).Split('.')
while ($afxNum.Count -lt 4) { $afxNum += '0' }
$afx = @{
    Version = $afxVer; Numeric = ($afxNum -join '.'); Commas = ($afxNum -join ',')
    Company = 'AirFrameXR'; Product = 'AirFrameXR'; Copyright = 'Copyright (c) 2026 AirFrameXR, MIT License'
}

# A version resource for a native program or DLL (VS_VERSION_INFO), written as ASCII. FileName is also the InternalName and OriginalFilename.
function New-VersionRc([string]$Path, [string]$FileName, [string]$Description, [switch]$Dll) {
    $type = if ($Dll) { 2 } else { 1 }   # VFT_DLL / VFT_APP
    $rc = @"
1 VERSIONINFO
 FILEVERSION $($afx.Commas)
 PRODUCTVERSION $($afx.Commas)
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0x0L
 FILEOS 0x40004L
 FILETYPE $type
 FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "$($afx.Company)"
            VALUE "FileDescription", "$Description"
            VALUE "FileVersion", "$($afx.Numeric)"
            VALUE "InternalName", "$FileName"
            VALUE "LegalCopyright", "$($afx.Copyright)"
            VALUE "OriginalFilename", "$FileName"
            VALUE "ProductName", "$($afx.Product)"
            VALUE "ProductVersion", "$($afx.Version)"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"@
    Set-Content -Path $Path -Value $rc -Encoding ascii
}

# The same for a C# program: a source file with the assembly attributes (compile it with the program).
function New-AssemblyInfo([string]$Path, [string]$Title, [string]$Description) {
    $cs = @"
[assembly: System.Reflection.AssemblyTitle("$Title")]
[assembly: System.Reflection.AssemblyDescription("$Description")]
[assembly: System.Reflection.AssemblyCompany("$($afx.Company)")]
[assembly: System.Reflection.AssemblyProduct("$($afx.Product)")]
[assembly: System.Reflection.AssemblyCopyright("$($afx.Copyright)")]
[assembly: System.Reflection.AssemblyVersion("$($afx.Numeric)")]
[assembly: System.Reflection.AssemblyFileVersion("$($afx.Numeric)")]
[assembly: System.Reflection.AssemblyInformationalVersion("$($afx.Version)")]
"@
    Set-Content -Path $Path -Value $cs -Encoding ascii
}
