# Drives a real dock on a real desktop and photographs each step.
# Usage: tests\desktop.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"

'Starting'
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru
Check 'dock appears' (Wait { [U]::IsWindowVisible([U]::FindWindow('DockInput', [NullString]::Value)) -and ((Bar).R - (Bar).L) -gt 200 } 10000)
if ($script:failed) {
  Shot 'no-dock'
  "running: $(-not $dock.HasExited), exit code $($dock.ExitCode)"
  Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Level = 2; StartTime = (Get-Date).AddMinutes(-1) } -ErrorAction SilentlyContinue | % Message
  exit 1
}
Away; Start-Sleep 2
$b = Bar
Check "taskbar is hidden" (-not (Tray))
Check "dock is centred ($($b.L)..$($b.R) of $W)" ([math]::Abs(($b.L + $b.R) / 2 - $W / 2) -le 2)
Check "space is reserved for it (work area ends at $((Work).B))" ((Work).B -eq $H - 83)
Check "clicks above it reach the desktop" ([U]::Class([U]::WindowFromPoint((New-Object POINT -Property @{X = $W / 2; Y = $H - 120 }))) -ne 'DockCanvas')
$cpu = $dock.TotalProcessorTime; Start-Sleep 3; $dock.Refresh()
$used = [int]($dock.TotalProcessorTime - $cpu).TotalMilliseconds
Check "idles quietly (${used}ms of CPU in 3s, $([int]($dock.PrivateMemorySize64 / 1MB)) MB)" ($used -lt 90)
$pins = Pins
"  $pins pins:"; Select-String -Path $Config -Pattern '^(name|target)' | % { "    $($_.Line)" }
Shot 'resting'

'Running apps'
Get-Process wsl -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1
Start-Process notepad
Wait { [U]::Class([U]::GetForegroundWindow()) -eq 'Notepad' } 20000 | Out-Null
Check 'a running app joins the dock' (Wait { (Report) -match '(?m)^running .*Notepad' } 10000)
Away; Start-Sleep 2
Shot 'notepad-running'
$win = [U]::GetForegroundWindow()
Glide ($W / 2) 300 (Newest) $y; Start-Sleep -m 600
Check 'icons swell under the cursor' ((Bar).B - (Bar).T -gt 95)
Shot 'magnified'
Click
Check 'clicking the front app minimises it' (Wait { [U]::IsIconic($win) } 2000)
Click
Check 'clicking again brings it back' (Wait { -not [U]::IsIconic($win) -and [U]::GetForegroundWindow() -eq $win } 3000)
Start-Sleep -m 400
RightClick; Start-Sleep -m 700; Shot 'app-menu'; Key 0x1B; Start-Sleep -m 300

'Dragging'
Away; Down; Up
$x = Newest; $to = Icon 1; $first = (Names)[0]
Glide ($W / 2) 200 $x $y; Down; Glide $x $y ($x - 30) ($y - 20) 6; Glide ($x - 30) ($y - 20) $to $y; Start-Sleep -m 300
Shot 'dragging'
Up; Start-Sleep -m 700
Check 'dropping a running app among the pins keeps it' ((Pins) -eq $pins + 1)
Check 'and puts it where it was dropped' ((Names)[1] -eq $first)
Away; Shot 'pinned'
Get-Process notepad | Stop-Process; Start-Sleep 1; Settle '.*Notepad'
$x = Icon 1
Glide ($W / 2) 200 $x $y; Down; Glide $x $y $x ($H - 330); Start-Sleep -m 300; Shot 'dragged-out'; Up; Start-Sleep -m 700
Check 'dragging it off removes it' ((Pins) -eq $pins)
# Opened again before its icon has left, it would keep its place.
Wait { (Report) -match 'icon gone: .*Notepad' } 5000 | Out-Null; Start-Sleep 1

'Previews'
Start-Process notepad; Wait { [U]::Class([U]::GetForegroundWindow()) -eq 'Notepad' } 20000 | Out-Null
$win = [U]::GetForegroundWindow(); Start-Sleep 2
Glide ($W / 2) 300 (Newest) $y; Start-Sleep -m 1200
$r = Panel
Check 'resting on an app shows its windows' ($null -ne $r -and $r.B -lt $H - 80)
Shot 'preview'
[U]::ShowWindow($win, 6) | Out-Null; Start-Sleep -m 500
if ($r) { Glide (Newest) $y ([int](($r.L + $r.R) / 2)) ([int](($r.T + $r.B) / 2 + 10)); Start-Sleep -m 400; Shot 'preview-hover'; Check 'it stays while the pointer is on it' ($null -ne (Panel)); Click }
Check 'clicking a preview brings the window up' (Wait { -not [U]::IsIconic($win) -and [U]::GetForegroundWindow() -eq $win } 3000)
Away; Check 'and it goes away by itself' ($null -eq (Panel))

'Making way'
Edit 'hiding = "never"' 'hiding = "smart"'
Check 'the dock stays while nothing is in its place' ((Bar).B - (Bar).T -gt 60)
[U]::ShowWindow($win, 3) | Out-Null
Check 'and ducks under a maximised window' (Wait { (Bar).B - (Bar).T -le 2 } 3000)
Shot 'made-way'
[U]::ShowWindow($win, 9) | Out-Null
Check 'then comes back' (Wait { (Bar).B - (Bar).T -gt 60 } 3000)
Edit 'hiding = "smart"' 'hiding = "never"'
Get-Process notepad | Stop-Process; Start-Sleep 1; Settle '.*Notepad'

'Launching'
$x = Icon (1 + (Names).IndexOf('File Explorer'))
Glide ($W / 2) 200 $x $y; Click; Start-Sleep -m 180; Shot 'launching'
Check 'clicking a pin opens the app' (Wait { [U]::Class([U]::GetForegroundWindow()) -eq 'CabinetWClass' } 20000)
Start-Sleep 2; Away; Shot 'launched'

'Dropping files'
Point (Icon 2) $y; Start-Sleep -m 500
[U]::Drop([U]::FindWindow('DockInput', [NullString]::Value), "$env:WINDIR\System32\charmap.exe")
Check 'dropping a program pins it' (Wait { (Pins) -eq $pins + 1 } 4000)
Away; Shot 'dropped'

'Fullscreen'
$form = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; Bounds = "0,0,$W,$H"; BackColor = 'Black'; Text = 'Game' }
$form.Show(); $form.Activate(); [Windows.Forms.Application]::DoEvents()
$canvas = [U]::FindWindow('DockCanvas', [NullString]::Value)
Check 'the dock steps aside for a fullscreen app' (Wait { [Windows.Forms.Application]::DoEvents(); -not [U]::IsWindowVisible($canvas) } 5000)
Shot 'fullscreen'
1..12 | % { Point ([int]($W / 2)) ($H - 1); [Windows.Forms.Application]::DoEvents(); Start-Sleep -m 60 }
Check 'pushing the bottom edge brings it up there too' (Wait { [Windows.Forms.Application]::DoEvents(); [U]::IsWindowVisible($canvas) -and (Bar).B - (Bar).T -gt 60 } 3000); Shot 'over-fullscreen'
Point ([int]($W / 2)) 300; Check 'and it leaves again' (Wait { [Windows.Forms.Application]::DoEvents(); -not [U]::IsWindowVisible($canvas) } 5000)
$form.Close(); $form.Dispose()
Check 'and returns afterwards' (Wait { [Windows.Forms.Application]::DoEvents(); [U]::IsWindowVisible($canvas) } 5000)

'Recycle Bin'
function Bin { $b = New-Object Drawing.Bitmap 40, 40; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen((Bar).R - 56, $H - 60, 0, 0, $b.Size); $b }
function Differs($a, $b) { $d = 0; foreach ($y in 0..39) { foreach ($x in 0..39) { $d += [math]::Abs([int]$a.GetPixel($x, $y).G - $b.GetPixel($x, $y).G) } }; $d / 1600 -gt 2.5 }
Clear-RecycleBin -Force -ErrorAction SilentlyContinue; Start-Sleep 2; $empty = Bin
Add-Type -AssemblyName Microsoft.VisualBasic
Set-Content "$env:TEMP\scrap.txt" 'x'; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile("$env:TEMP\scrap.txt", 'OnlyErrorDialogs', 'SendToRecycleBin')
Check 'the bin fills up' (Wait { Differs (Bin) $empty } 4000)
Shot 'bin-full'
Clear-RecycleBin -Force; Check 'and empties' (Wait { -not (Differs (Bin) $empty) } 4000)

'Menus and themes'
$sep = Line
Glide ($W / 2) 200 $sep $y; Start-Sleep -m 400; RightClick; Start-Sleep -m 700; Shot 'dock-menu'; Key 0x1B; Start-Sleep -m 300
Check 'Escape closes the menu' ([U]::FindWindow('#32768', [NullString]::Value) -eq 0)
Away; Glide ($W / 2) 200 ((Bar).R - 7 - 59 - 29) $y; Start-Sleep -m 500; Shot 'calendar-label'
Away; Edit 'theme = "auto"' 'theme = "dark"'; Start-Sleep 1; Shot 'dark'

'Hiding'
Edit 'hiding = "never"' 'hiding = "always"'; Away; Start-Sleep 1
Check 'the dock gives its space back' ((Work).B -eq $H)
Check 'and gets out of the way' ((Bar).B - (Bar).T -le 2)
Shot 'hidden'
Glide ($W / 2) 200 ($W / 2) ($H - 1); Start-Sleep -m 700
# Something that is always on top, right where the pointer has to go.
$lid = New-Object Windows.Forms.Form -Property @{ FormBorderStyle = 'None'; StartPosition = 'Manual'; Bounds = "0,$($H - 40),$W,40"; BackColor = 'Purple'; Text = 'Lid'; TopMost = $true; ShowInTaskbar = $false }
$lid.Show(); [Windows.Forms.Application]::DoEvents(); Start-Sleep 6; [Windows.Forms.Application]::DoEvents()
1..12 | % { Point ([int]($W / 2)) ($H - 1); [Windows.Forms.Application]::DoEvents(); Start-Sleep -m 60 }
Check 'even from behind something that is always on top' (Wait { [Windows.Forms.Application]::DoEvents(); (Bar).B - (Bar).T -gt 60 } 3000); Shot 'from-behind'
$lid.Close(); $lid.Dispose(); Away; Start-Sleep 1; Glide ($W / 2) 200 ($W / 2) ($H - 1); Start-Sleep -m 700
Check 'pushing the bottom edge brings it out' ((Bar).B - (Bar).T -gt 60)
Shot 'revealed'
Away; Edit 'hiding = "always"' 'hiding = "never"'

'Start menu and tray'
$x = Icon 0
Glide ($W / 2) 200 $x $y; Click; Start-Sleep 2; Shot 'start-menu'; Key 0x1B; Start-Sleep 1
Check 'the taskbar stayed hidden' (-not (Tray))

$x = Line
Glide ($W / 2) 200 $x $y; Start-Sleep -m 400; RightClick; Start-Sleep -m 500
1..4 | % { Key 0x28; Start-Sleep -m 60 }; Key 0x0D
Check 'tray icons can be reached' (Wait { Tray } 2000)
Start-Sleep 1; Shot 'tray'
Key 0x1B; [U]::SetForegroundWindow([U]::FindWindow('CabinetWClass', [NullString]::Value)) | Out-Null; Point ([int]($W / 2)) 200
Check 'and the dock returns afterwards' (Wait { -not (Tray) -and ((Bar).B - (Bar).T) -gt 60 } 8000)

'Explorer restarts'
Stop-Process -Name explorer -Force
Check 'Explorer comes back' (Wait { if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Sleep 2; if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer } }; [U]::FindWindow('Shell_TrayWnd', [NullString]::Value) -ne 0 } 20000)
Start-Sleep 4
Check 'the taskbar is hidden again' (Wait { -not (Tray) } 5000)
Check 'and the dock keeps its space' (Wait { (Work).B -eq $H - 83 } 5000)
Shot 'explorer-restarted'

'Leaving'
Stop-Process -Id $dock.Id -Force
Check 'a crash brings the taskbar back' (Wait { (Tray) } 5000)
Start-Sleep 1
Check 'with its original settings' ([U]::BarState() -eq $state)
Check 'and its original space' (Wait { (Work).B -eq $work.B } 5000)
Shot 'after-crash'
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru; Start-Sleep 3
Check 'it starts again' (-not (Tray))
Run $Exe '--quit'
Check 'quitting brings the taskbar back' ((Wait { (Tray) } 3000) -and [U]::BarState() -eq $state)
Check 'nothing is left running' (Wait { -not (Get-Process Dock -ErrorAction SilentlyContinue) } 3000)
Get-CimInstance Win32_Process -Filter "Name = 'Dock.exe'" | % { "    still here: $($_.CommandLine)" }

Finish
