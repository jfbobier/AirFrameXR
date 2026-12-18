# Pinned, matched RIFE 4.4 FP8 files. A CUDA source build may have a different DLL
# hash (path or Windows version resource) but must use the exact same model.
$RifeModelSha = 'b38fe9bcbc4620c77b8ae235d5c6877fad26fa6a5ff6de746780ac2ab38ec48f'
$RifeDllSha = '57186780e95ff20348bfcfdcaa07d4c4e2567b93d54e1b951ea675f7542c1bf3'

function Resolve-RifeRuntime([string]$Root, [switch]$Snapshot) {
    $bundled = Join-Path $Root 'nvenc\rife\runtime'
    $built = if ($Snapshot) { Join-Path $Root 'engine\bin\neural' } else { Join-Path $Root 'out\neural' }
    foreach ($dir in $built, $bundled) {
        $model = Join-Path $dir 'rife44.afxw'
        $dll = Join-Path $dir 'airframexr_rife.dll'
        if (!(Test-Path -LiteralPath $model -PathType Leaf) -or !(Test-Path -LiteralPath $dll -PathType Leaf)) { continue }
        if ((Get-FileHash -LiteralPath $model -Algorithm SHA256).Hash -ne $RifeModelSha) { continue }
        # Engine snapshots have already been checked against the engine tree.
        if ($Snapshot -and $dir -eq $built) { return $dir }
        $hash = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash
        if ($hash -eq $RifeDllSha) { return $dir }
        if ($dir -eq $built) {
            $manifest = Join-Path $dir 'build_manifest.txt'
            if ((Test-Path -LiteralPath $manifest) -and
                (Select-String -Quiet -LiteralPath $manifest -Pattern "^rife44\.afxw \d+ bytes sha256 $RifeModelSha$") -and
                (Select-String -Quiet -LiteralPath $manifest -Pattern "^airframexr_rife\.dll \d+ bytes sha256 $hash$")) { return $dir }
        }
    }
    throw "No complete, verified RIFE 4.4 FP8 runtime. Check nvenc\rife\runtime or rebuild neural."
}
