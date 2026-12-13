# Runs the quality benchmark (benchmark phase 2, headless) on the builder: alvr_host --benchmark-quality, events to a log file.
param([string]$Label = 'bq', [string]$Plan = 'full', [int]$Frames = 90, [int]$Warmup = 20, [int]$Every = 10, [int]$Stride = 1, [int]$Mbps = 0, [int]$Debug = 0, [int]$RefScale = 1, [string]$QpMap = '', [string]$EnvVars = '', [int]$DumpFrames = 0, [string]$Motion = 'look', [int]$RefFrames = 0)
$ErrorActionPreference = 'Continue'
$root = if ($env:AIRFRAMEXR_ROOT) { $env:AIRFRAMEXR_ROOT } else { "$env:USERPROFILE\openxr" }
$run = "$root\runs\$Label"
New-Item -ItemType Directory -Force "$run\cfg" | Out-Null
$exe = "$root\alvr\target\release\alvr_host.exe"
foreach ($kv in ($EnvVars -split ';')) { if ($kv -match '^([A-Za-z0-9_]+)=(.*)$') { Set-Item -Path "env:$($Matches[1])" -Value $Matches[2] } }   # lab: AIRFRAMEXR_BQ_ENV from run.py
if ($Debug -gt 0) { $env:AIRFRAMEXR_BENCH_DEBUG = "$Debug" }
$args = "--config-dir $run\cfg --session $run\session.json --force-session --benchmark-quality --bench-scene $root\bench\littlest_tokyo.vab --bq-out $run\bq.json --bq-preview $run\preview.png --bq-plan $Plan --bq-frames $Frames --bq-warmup $Warmup --bq-metric-every $Every --bq-stride $Stride --bq-ref-scale $RefScale"
if ($Mbps -gt 0) { $args += " --bench-mbps $Mbps" }
if ($QpMap -eq 'on' -or $QpMap -eq 'off') { $args += " --qp-map $QpMap" }
if ($Motion -ne 'look') { $args += " --bq-motion $Motion" }   # lab: the camera on top of the scripted head (turn | pan | walk)
if ($DumpFrames -gt 0) { $args += " --bq-dump $run\dump --bq-dump-frames $DumpFrames --bq-ref-frames $RefFrames" }   # lab: bitstreams to view by eye (a rerun overwrites them; run.py fetches only this run's)
$t = Get-Date
& cmd /c "`"$exe`" $args > `"$run\stdout.jsonl`" 2> `"$run\stderr.txt`""
Write-Host "exit $LASTEXITCODE after $([int]((Get-Date) - $t).TotalSeconds) s"
Write-Host "RESULT: DONE"
