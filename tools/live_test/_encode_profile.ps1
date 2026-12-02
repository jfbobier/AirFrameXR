# Sets or restores video.encode_profile in config\airframexr.json for the live-test scenarios (called by _start.bat).
#   _encode_profile.ps1 <config folder> qp-map   the lab profile; the profile it replaces is remembered in encode_profile.before-live-test.txt
#   _encode_profile.ps1 <config folder> keep     puts the remembered profile back if a scenario left qp-map; otherwise changes nothing
# Only the value of the one key is rewritten: the rest of the file stays byte for byte, and the result must still parse or nothing is written.
param([string]$Config, [string]$Mode)
$ErrorActionPreference = 'Stop'
$file = Join-Path $Config 'airframexr.json'
$memo = Join-Path $Config 'encode_profile.before-live-test.txt'
$enc = New-Object Text.UTF8Encoding $false
if (-not (Test-Path $file)) {
  if ($Mode -eq 'keep') { exit 0 }
  Write-Host "config\airframexr.json does not exist yet: start AirFrameXR once normally, then this scenario."; exit 1
}
$bytes = [IO.File]::ReadAllBytes($file)
$bom = $bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF
$text = if ($bom) { $enc.GetString($bytes, 3, $bytes.Length - 3) } else { $enc.GetString($bytes) }
$re = '("encode_profile"\s*:\s*")([^"]*)(")'
$m = [regex]::Match($text, $re)
$now = if ($m.Success) { $m.Groups[2].Value } else { '' }
if ($Mode -eq 'keep') {
  if ($now -ne 'qp-map') { exit 0 }
  $want = if (Test-Path $memo) { ([IO.File]::ReadAllText($memo)).Trim() } else { 'foveated' }
  if (-not $want -or $want -eq 'qp-map') { $want = 'foveated' }
} else {
  $want = $Mode
  if ($now -eq $want) { exit 0 }
  [IO.File]::WriteAllText($memo, $(if ($now) { $now } else { 'foveated' }), $enc)
}
if ($m.Success) {
  $new = $text.Substring(0, $m.Groups[2].Index) + $want + $text.Substring($m.Groups[2].Index + $m.Groups[2].Length)
} else {
  # no such key yet: into the "video" object, or a new "video" object at the top
  $v = [regex]::Match($text, '"video"\s*:\s*\{')
  $at = if ($v.Success) { $v.Index + $v.Length } else { $text.IndexOf('{') + 1 }
  if ($at -le 0) { Write-Host "config\airframexr.json is not a JSON object: nothing changed."; exit 1 }
  $rest = $text.Substring($at)
  $comma = if ($rest.TrimStart().StartsWith('}')) { '' } else { ',' }
  $ins = if ($v.Success) { " `"encode_profile`": `"$want`"$comma" } else { " `"video`": { `"encode_profile`": `"$want`" }$comma" }
  $new = $text.Substring(0, $at) + $ins + $rest
}
try { $check = $new | ConvertFrom-Json; if ($check.video.encode_profile -ne $want) { throw 'the key did not take the value' } }
catch { Write-Host "config\airframexr.json could not be changed safely ($($_.Exception.Message)): nothing written. Set the encode profile by hand."; exit 1 }
$out = $enc.GetBytes($new)
if ($bom) { $out = [byte[]](0xEF, 0xBB, 0xBF) + $out }
[IO.File]::WriteAllBytes($file, $out)
Write-Host "encode profile: $(if ($now) { $now } else { '(not set)' }) -> $want"
exit 0
