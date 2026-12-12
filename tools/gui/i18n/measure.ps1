# Measures texts the way the window's labels draw them (TextRenderer, the body font: the system message font at 9.5 pt): the width on one line and
# the lines at 520 and 760 px (96 dpi). i18n.py widths runs it for a translator's quick loop; uitest --measure is the same measurement inside the app.
#   measure.ps1 -In rows.json ([{"k": key, "t": text}]) -Out widths.tsv (key, width, lines at 520, lines at 760, the widest line when wrapped at 760)
param([Parameter(Mandatory = $true)][string]$In, [Parameter(Mandatory = $true)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$font = New-Object System.Drawing.Font([System.Drawing.SystemFonts]::MessageBoxFont.FontFamily, 9.5)
$g = [System.Drawing.Graphics]::FromHwnd([IntPtr]::Zero); $dpi = $g.DpiX; $g.Dispose()
$flags = [System.Windows.Forms.TextFormatFlags]::NoPrefix
$wb = $flags -bor [System.Windows.Forms.TextFormatFlags]::WordBreak
$tr = [System.Windows.Forms.TextRenderer]
$lineH = $tr::MeasureText('Ag', $font, [System.Drawing.Size]::Empty, $flags).Height
$w520 = New-Object System.Drawing.Size([int](520 * $dpi / 96), 0)
$w760 = New-Object System.Drawing.Size([int](760 * $dpi / 96), 0)
$rows = [IO.File]::ReadAllText($In, [Text.Encoding]::UTF8) | ConvertFrom-Json
$sb = New-Object System.Text.StringBuilder
foreach ($r in $rows) {
    $t = [string]$r.t
    if ($t.Length -eq 0) { [void]$sb.Append("$($r.k)`t0`t0`t0`t0`n"); continue }
    $w = $tr::MeasureText($t, $font, [System.Drawing.Size]::Empty, $flags).Width
    $a = [math]::Round($tr::MeasureText($t, $font, $w520, $wb).Height / $lineH)
    $m = $tr::MeasureText($t, $font, $w760, $wb)
    $b = [math]::Round($m.Height / $lineH)
    [void]$sb.Append("$($r.k)`t$w`t$a`t$b`t$($m.Width)`n")
}
[IO.File]::WriteAllText($Out, $sb.ToString(), (New-Object Text.UTF8Encoding $false))
Write-Host "measured $($rows.Count) texts at $dpi dpi, line $lineH px"
