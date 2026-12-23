# The engine snapshot: what lets the app half of the build (the .NET window, the probe, the desktop mirror, the package) run without building the engine half
# (vdxr, host = Rust/ALVR, shim, neural). Dot-source it after setting $root (the checkout). The snapshot lives in <root>\engine\ (gitignored):
#   engine\bin\alvr_host.exe, LibOVRRT64_1.dll, virtualdesktop-openxr.dll / .json, neural\airframexr_rife.dll, rife44.afxw   (what package.ps1 copies from the build trees)
#   engine\engine.json   { tree: id of the engine sources it was built from, flavour, source, built, files: { name: sha256 } }
# The tree id is a SHA-256 over "path blob-id" lines of every tracked or new file under the engine paths, so it is the same for a commit (git ls-tree) and for
# the working tree (git hash-object): `build.ps1 app` refuses to run when the engine sources differ from the ones the snapshot was made from. Nothing is guessed.
$EnginePaths = @('alvr', 'ovrshim', 'nvenc', 'tools/host', 'deps.lock.json')
$EngineDir = "$root\engine"
$EngineFiles = @('bin\alvr_host.exe', 'bin\LibOVRRT64_1.dll', 'bin\virtualdesktop-openxr.dll', 'bin\virtualdesktop-openxr.json', 'bin\neural\airframexr_rife.dll', 'bin\neural\rife44.afxw')
$EngineRequired = @('bin\alvr_host.exe', 'bin\LibOVRRT64_1.dll', 'bin\virtualdesktop-openxr.dll', 'bin\virtualdesktop-openxr.json')   # the neural network is optional (frame generation falls back to edge)

function Get-FileSha([string]$p) { (Get-FileHash -Algorithm SHA256 -LiteralPath $p).Hash.ToLower() }

function Get-EngineTreeId([string]$Ref = '') {
    Push-Location $root
    try {
        $lines = @()
        if ($Ref) {
            $out = & git -c core.quotepath=false ls-tree -r $Ref -- @EnginePaths
            if ($LASTEXITCODE -ne 0) { throw "git ls-tree $Ref failed (is '$Ref' a tag or commit of this checkout?)" }
            foreach ($l in $out) { $m = "$l" -split "`t", 2; $lines += ($m[1] + ' ' + (($m[0] -split ' ')[2])) }
        } else {
            $files = @(& git -c core.quotepath=false ls-files --cached --others --exclude-standard -- @EnginePaths | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
            # Windows PowerShell can prefix native stdin with a BOM, corrupting
            # the first filename. Keep paths as arguments in bounded batches.
            $ids = @()
            for ($first = 0; $first -lt $files.Count; $first += 32) {
                $last = [Math]::Min($first + 31, $files.Count - 1)
                $batch = @($files[$first..$last])
                $ids += @(& git hash-object -- @batch)
                if ($LASTEXITCODE -ne 0) { throw "git hash-object failed for engine sources" }
            }
            if ($ids.Count -ne $files.Count) { throw "git hash-object returned $($ids.Count) ids for $($files.Count) engine files" }
            for ($i = 0; $i -lt $files.Count; $i++) { $lines += ($files[$i] + ' ' + $ids[$i]) }
        }
        $text = (($lines | Sort-Object { $_ } -CaseSensitive) -join "`n")
        $sha = [Security.Cryptography.SHA256]::Create()
        -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)) | ForEach-Object { $_.ToString('x2') })
    } finally { Pop-Location }
}

function Write-EngineManifest([string]$tree, [string]$flavour, [string]$source) {
    $files = [ordered]@{}
    foreach ($f in $EngineFiles) { if (Test-Path "$EngineDir\$f") { $files[$f.Replace('\', '/')] = Get-FileSha "$EngineDir\$f" } }
    $m = [ordered]@{ tree = $tree; flavour = $flavour; source = $source; built = (Get-Date).ToString('s'); files = $files }
    $m | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 "$EngineDir\engine.json"
}

# After an engine build: the build trees' outputs copied into engine\, stamped with the tree id of the sources they came from.
function Save-EngineSnapshot([string]$flavour) {
    . "$root\nvenc\rife\runtime.ps1"
    $neuralDir = Resolve-RifeRuntime -Root $root
    $src = @{
        'bin\alvr_host.exe' = "$root\alvr\target\release\alvr_host.exe"; 'bin\LibOVRRT64_1.dll' = "$root\out\vdxr-shim\LibOVRRT64_1.dll"
        'bin\virtualdesktop-openxr.dll' = "$root\out\vdxr-shim\virtualdesktop-openxr.dll"; 'bin\virtualdesktop-openxr.json' = "$root\out\vdxr-shim\virtualdesktop-openxr.json"
        'bin\neural\airframexr_rife.dll' = "$neuralDir\airframexr_rife.dll"; 'bin\neural\rife44.afxw' = "$neuralDir\rife44.afxw" }
    foreach ($f in $EngineRequired) { if (-not (Test-Path $src[$f])) { Write-Host "engine snapshot: $($src[$f]) is missing, no snapshot written"; return $false } }
    New-Item -ItemType Directory -Force "$EngineDir\bin\neural" | Out-Null
    Get-ChildItem "$EngineDir\bin" -Recurse -File | Remove-Item -Force
    foreach ($f in $EngineFiles) { if (Test-Path $src[$f]) { Copy-Item $src[$f] "$EngineDir\$f" -Force } }
    Write-EngineManifest (Get-EngineTreeId) $flavour 'build'
    Write-Host "engine snapshot written to $EngineDir"
    return $true
}

# Seeds the snapshot from an earlier package (a release zip or an unzipped folder, anything holding bin\alvr_host.exe...), declared to be the engine of git ref $ref
# (a tag, e.g. v2.0.0): the tree id is the one of that ref's engine sources, so the guard below passes exactly when the engine sources have not changed since.
function Import-EngineSnapshot([string]$from, [string]$ref, [string]$flavour) {
    if (-not $ref) { throw 'seeding the engine needs --engine-ref <tag or commit> (the version of the sources that package was built from)' }
    $tree = Get-EngineTreeId $ref
    New-Item -ItemType Directory -Force "$EngineDir\bin\neural" | Out-Null
    Get-ChildItem "$EngineDir\bin" -Recurse -File | Remove-Item -Force
    if (Test-Path -LiteralPath $from -PathType Container) {
        $base = if (Test-Path "$from\bin\alvr_host.exe") { $from } elseif (Test-Path "$from\AirFrameXR\bin\alvr_host.exe") { "$from\AirFrameXR" } else { throw "no bin\alvr_host.exe under $from" }
        foreach ($f in $EngineFiles) { if (Test-Path "$base\$f") { Copy-Item "$base\$f" "$EngineDir\$f" -Force } }
        if (-not $flavour -and (Test-Path "$base\bin\flavour.txt")) { $flavour = (Get-Content "$base\bin\flavour.txt" -Raw).Trim() }
    } else {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $z = [IO.Compression.ZipFile]::OpenRead($from)
        try {
            foreach ($f in $EngineFiles) {
                $e = $z.Entries | Where-Object { $_.FullName.Replace('\', '/') -match ('(^|/)' + [regex]::Escape($f.Replace('\', '/')) + '$') } | Select-Object -First 1
                if ($e) { New-Item -ItemType Directory -Force (Split-Path "$EngineDir\$f") | Out-Null; [IO.Compression.ZipFileExtensions]::ExtractToFile($e, "$EngineDir\$f", $true) }
            }
            $fe = $z.Entries | Where-Object { $_.FullName.Replace('\', '/') -match '(^|/)bin/flavour\.txt$' } | Select-Object -First 1
            if ($fe -and -not $flavour) { $r = New-Object IO.StreamReader($fe.Open()); $flavour = $r.ReadToEnd().Trim(); $r.Dispose() }
        } finally { $z.Dispose() }
    }
    foreach ($f in $EngineRequired) { if (-not (Test-Path "$EngineDir\$f")) { throw "$f is not in $from" } }
    if (-not $flavour) { $flavour = 'release' }
    Write-EngineManifest $tree $flavour "seeded from $from at $ref"
    Write-Host "engine snapshot seeded from $from (engine sources of $ref), flavour $flavour"
}

# The guard of `build.ps1 app`: the snapshot exists, its files are the ones it recorded, and the engine sources are the ones it was made from.
function Assert-EngineCurrent([string]$flavour) {
    $mf = "$EngineDir\engine.json"
    if (-not (Test-Path $mf)) { Write-Host "FAILED: no engine snapshot ($EngineDir). Build the engine once (build.ps1 engine) or seed it from a package: build.ps1 app --engine-from <zip or folder> --engine-ref <tag>"; return $false }
    $m = Get-Content $mf -Raw | ConvertFrom-Json
    foreach ($f in $EngineRequired) {
        if (-not (Test-Path "$EngineDir\$f")) { Write-Host "FAILED: engine snapshot incomplete: $f"; return $false }
    }
    foreach ($p in $m.files.PSObject.Properties) {
        $path = "$EngineDir\$($p.Name.Replace('/', '\'))"
        if (-not (Test-Path $path) -or (Get-FileSha $path) -ne $p.Value) { Write-Host "FAILED: engine snapshot file changed since it was recorded: $($p.Name)"; return $false }
    }
    if ($m.flavour -ne $flavour) { Write-Host "FAILED: the engine snapshot is a '$($m.flavour)' build, this build is '$flavour' (the debug traces are compiled into the engine): rebuild the engine or build the matching flavour"; return $false }
    $now = Get-EngineTreeId
    if ($now -ne $m.tree) {
        Write-Host "FAILED: the engine sources changed since the snapshot ($($m.source)). Changed paths: alvr, ovrshim, nvenc, tools/host or deps.lock.json. Run build.ps1 engine (or a full build.ps1) to make a new snapshot."
        return $false
    }
    Write-Host "engine snapshot ok ($($m.source), $($m.built), $($m.flavour))"
    return $true
}
