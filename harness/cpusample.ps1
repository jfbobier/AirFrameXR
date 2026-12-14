# lab (docs/FOLLOW_THE_FRAME_LAB.md experiment 5): the host process's cumulative CPU seconds once a second -> cpu.csv (t,name,cpu_s,threads,handles)
param([string]$Out, [string]$StopFile, [string]$Names = "alvr_host")
"t,name,cpu_s,threads,handles" | Out-File -Encoding ascii $Out
$n = $Names.Split(",")
while (-not (Test-Path $StopFile)) {
    foreach ($p in (Get-Process -Name $n -ErrorAction SilentlyContinue)) {
        ([string]::Format([Globalization.CultureInfo]::InvariantCulture, "{0:F3},{1},{2:F3},{3},{4}", ([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() / 1000.0), $p.ProcessName, $p.TotalProcessorTime.TotalSeconds, $p.Threads.Count, $p.HandleCount)) | Out-File -Append -Encoding ascii $Out
    }
    Start-Sleep -Milliseconds 1000
}
