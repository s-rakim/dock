# What the dock sits on: glass that bends what is behind it, frosted glass, or
# nothing. A window full of stripes goes behind it to tell.
# Usage: tests\look.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"
Set-Content "$env:TEMP\stripes.ps1" @'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'Stripes'; $f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'
$s = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $f.SetBounds(($s.Width - 1100) / 2, $s.Height - 420, 1100, 420); $f.BackColor = 'White'
$c = 'Crimson', 'DarkOrange', 'Gold', 'SeaGreen', 'DeepSkyBlue', 'RoyalBlue', 'MediumPurple', 'HotPink'
$f.add_Paint({ param($o, $e) $g = $e.Graphics
  for ($i = 0; $i -lt 28; $i++) { $g.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromName($c[$i % 8]))), $i * 40, 0, 20, 420) }
  for ($y = 5; $y -lt 420; $y += 24) { $g.FillRectangle([Drawing.Brushes]::Black, 0, $y, 1100, 2) }
  $g.DrawString('Everything behind the dock', (New-Object Drawing.Font 'Segoe UI', 40, 'Bold'), [Drawing.Brushes]::Black, 170, 20) })
[Windows.Forms.Application]::Run($f)
'@
Remove-Item "$env:APPDATA\Dock" -Recurse -Force -ErrorAction SilentlyContinue
$stripes = Start-Process powershell -ArgumentList '-File', "$env:TEMP\stripes.ps1" -WindowStyle Hidden -PassThru
Wait { [U]::FindWindow([NullString]::Value, 'Stripes') -ne 0 } 60000 | Out-Null; $win = [U]::FindWindow([NullString]::Value, 'Stripes'); Start-Sleep 1
if ($win -eq 0) { throw 'there is nothing to put behind the dock' }
# The strip of dock above the icons: brightness of every pixel along it.
function Strip($y) {
  $b = New-Object Drawing.Bitmap 360, 1; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(($W / 2 - 180), $y, 0, 0, $b.Size); $g.Dispose()
  0..359 | % { $p = $b.GetPixel($_, 0); [int](0.3 * $p.R + 0.59 * $p.G + 0.11 * $p.B) }
}
function Contrast($s) { ($s | measure -Maximum).Maximum - ($s | measure -Minimum).Minimum }
function Differs($a, $b) { $d = 0; 0..359 | % { $d += [math]::Abs($a[$_] - $b[$_]) }; $d / 360 }
Shot 'behind'
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru
Wait { ((Bar).R - (Bar).L) -gt 200 } 15000 | Out-Null; Away; Start-Sleep 3
# It made room for itself. The point is to have something behind it.
function Behind { [U]::Move($win, [int](($W - 1100) / 2), $H - 420) | Out-Null; Start-Sleep -m 700 }
Behind; $y = (Bar).T + 5; $dockless = $null
"    $((Get-Content "$env:LOCALAPPDATA\Dock\glass" -ErrorAction SilentlyContinue)), blur $([bool](Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\Dwm -ErrorAction SilentlyContinue).ForceEffectMode)"

'Liquid glass'
Check 'it can be done on this Windows' ((Get-Content "$env:LOCALAPPDATA\Dock\glass") -match 'yes$')
$liquid = Strip $y; Shot 'liquid'
Point ([int](($W + (Bar).L) / 2.2)) ((Bar).T + 40); Start-Sleep 1; Shot 'liquid-hover'; Away
Edit 'theme = "auto"' 'theme = "dark"'; Shot 'liquid-dark'; Edit 'theme = "dark"' 'theme = "auto"'
'Frosted'
Edit 'background = "liquid"' 'background = "frosted"'; Behind; $frosted = Strip $y; Shot 'frosted'
'Nothing'
Edit 'background = "frosted"' 'background = "none"'; Behind; $none = Strip $y; Shot 'none'
'Logos only'
# Just inside the upper edge of the tiles, where a logo has nothing.
$rim = $H - 68; $tiles = Strip $rim
Edit 'icon_style = "\w+"' 'icon_style = "logos"'; Behind; Start-Sleep 1; $logos = Strip $rim; Shot 'logos'
Run $Exe '--quit'; Start-Sleep 1; [U]::ShowWindow([U]::FindWindow('Shell_TrayWnd', [NullString]::Value), 0) | Out-Null; Behind; $dockless = Strip $y; $bare = Strip $rim
"    contrast: liquid $(Contrast $liquid), frosted $(Contrast $frosted), none $(Contrast $none), without the dock $(Contrast $dockless)"
"    differs from what is behind by: liquid $(Differs $liquid $dockless), frosted $(Differs $frosted $dockless), none $(Differs $none $dockless)"
Check 'frosted glass lets colours through, but no shapes' ((Contrast $frosted) -in 3..70 -and (Differs $frosted $dockless) -gt 12)
"    at the rim of the tiles: tiles $(Differs $tiles $bare), logos $(Differs $logos $bare)"
Check 'logos only leaves no tiles' ((Differs $tiles $bare) -gt 15 -and (Differs $logos $bare) -lt (Differs $tiles $bare) / 2)
Check 'with no background only the icons are there' ((Differs $none $dockless) -lt 2)
if ((Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\Dwm).ForceEffectMode) {
  Check 'liquid glass is clear' ((Contrast $liquid) -gt 2 * (Contrast $frosted))
  Check 'and bends what is behind it' ((Differs $liquid $dockless) -gt 12)
}
# How smoothly it moves, with nothing but the processor to draw it.
function Pace($look) {
  $dock = Start-Process $Exe -ArgumentList '--portable' -PassThru; Wait { ((Bar).R - (Bar).L) -gt 200 } 15000 | Out-Null; Start-Sleep 2; Behind
  $a = (Bar).L; $b = (Bar).R; 1..3 | % { Glide $a ($H - 45) $b ($H - 45) 40; Glide $b ($H - 45) $a ($H - 45) 40 }; Away
  $r = (Report) -split "`n" | Select-String 'frames,'; Run $Exe '--quit'; Start-Sleep 1; "    $r"
}
'Pace'
Pace; (Get-Content $Config -Raw) -replace 'background = "none"', 'background = "frosted"' | Set-Content $Config -NoNewline -Encoding ascii
Pace; (Get-Content $Config -Raw) -replace 'background = "frosted"', 'background = "liquid"' | Set-Content $Config -NoNewline -Encoding ascii
Pace
'Following'
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru; Wait { ((Bar).R - (Bar).L) -gt 200 } 15000 | Out-Null; Away; Start-Sleep 3; Behind
$a = Strip $y
[U]::Move($win, [int](($W - 1100) / 2) + 20, $H - 420) | Out-Null; Start-Sleep -m 400; $b = Strip $y
Check 'the glass follows a window that moves' ((Differs $a $b) -gt 8)
Get-Process -Id $stripes.Id | Stop-Process; Start-Sleep 1; $c = Strip $y; Shot 'nothing-behind'
Check 'and lets go of one that closes' ((Differs $b $c) -gt 12)
$cpu = $dock.TotalProcessorTime; Start-Sleep 3; $dock.Refresh(); "    idle: $([int]($dock.TotalProcessorTime - $cpu).TotalMilliseconds)ms of CPU in 3s, $([int]($dock.WorkingSet64 / 1MB)) MB"
Run $Exe '--quit'
Finish
