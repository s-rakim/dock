# The menu bar and its island, used the way a person would.
# Usage: tests\bar.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"
Set-Content "$env:TEMP\friends.ps1" @'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$n = 0..2 | % { $i = New-Object Windows.Forms.NotifyIcon; $i.Icon = [Drawing.SystemIcons]::(('Information', 'Warning', 'Shield')[$_]); $i.Text = "Tray app $_"; $i.Visible = $true; $i }
# A player that plays nothing, but says that it does.
$null = [Windows.Media.Playback.MediaPlayer, Windows.Media, ContentType = WindowsRuntime]; $null = [Windows.Storage.Streams.RandomAccessStreamReference, Windows.Storage.Streams, ContentType = WindowsRuntime]
$p = New-Object Windows.Media.Playback.MediaPlayer; $p.CommandManager.IsEnabled = $false; $s = $p.SystemMediaTransportControls
'IsEnabled', 'IsPlayEnabled', 'IsPauseEnabled', 'IsNextEnabled', 'IsPreviousEnabled' | % { $s.$_ = $true }
$b = New-Object Drawing.Bitmap 300, 300; $g = [Drawing.Graphics]::FromImage($b)
$g.FillRectangle((New-Object Drawing.Drawing2D.LinearGradientBrush (New-Object Drawing.Point 0, 0), (New-Object Drawing.Point 300, 300), ([Drawing.Color]::OrangeRed), ([Drawing.Color]::DeepPink)), 0, 0, 300, 300)
$g.FillEllipse([Drawing.Brushes]::Gold, 80, 80, 140, 140); $b.Save("$env:TEMP\cover.png")
$d = $s.DisplayUpdater; $d.Type = 'Music'; $d.MusicProperties.Title = 'Paper Lanterns'; $d.MusicProperties.Artist = 'The Test Pattern'
Add-Type -AssemblyName System.Runtime.WindowsRuntime; $null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$wait = [WindowsRuntimeSystemExtensions].GetMethods() | ? { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } | select -First 1
$file = $wait.MakeGenericMethod([Windows.Storage.StorageFile]).Invoke($null, @([Windows.Storage.StorageFile]::GetFileFromPathAsync("$env:TEMP\cover.png"))).Result
$d.Thumbnail = [Windows.Storage.Streams.RandomAccessStreamReference]::CreateFromFile($file)
$t = New-Object Windows.Media.SystemMediaTransportControlsTimelineProperties; $t.EndTime = [TimeSpan]::FromSeconds(214); $t.MaxSeekTime = $t.EndTime; $t.Position = [TimeSpan]::FromSeconds(73)
$go = New-Object Windows.Forms.Timer; $go.Interval = 300
$go.add_Tick({ if ((Test-Path "$env:TEMP\play") -and -not $script:on) { $script:on = $true; $d.Update(); $s.UpdateTimelineProperties($t); $s.PlaybackStatus = 'Playing' }; if ((Test-Path "$env:TEMP\pause") -and $script:on) { $script:on = $null; Remove-Item "$env:TEMP\play", "$env:TEMP\pause"; $s.PlaybackStatus = 'Paused' } })
$go.Start(); [Windows.Forms.Application]::Run()
'@
Remove-Item "$env:APPDATA\Dock", "$env:TEMP\play", "$env:TEMP\pause" -Recurse -Force -ErrorAction SilentlyContinue
$friends = Start-Process powershell -ArgumentList '-File', "$env:TEMP\friends.ps1" -WindowStyle Hidden -PassThru
function Rect($class) { $h = [U]::FindWindow($class, [NullString]::Value); if ([U]::IsWindowVisible($h)) { $r = New-Object RECT; [U]::GetWindowRect($h, [ref]$r) | Out-Null; $r } }
function Tall($r) { if ($r) { $r.B - $r.T } else { 0 } }
function Island { Rect 'DockIsland' }
function Pretend($what, $value) { [U]::PostMessage([U]::FindWindow('DockHost', [NullString]::Value), 0x800C, $what, $value) | Out-Null }
# Middle of something on the bar.
function Spot($name) { if ((Report) -match "$name (\d+)-(\d+)") { ([int]$matches[1] + [int]$matches[2]) / 2 } else { throw "no $name on the bar" } }
function Press($x, $y) { Point ([int]$x) ([int]$y); Start-Sleep -m 150; Click }
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru

'The menu bar'
Check 'it is there' (Wait { (Tall (Rect 'DockBar')) -eq 28 } 15000)
Check 'windows keep clear of it' (Wait { (Work).T -eq 28 } 5000)
Start-Process notepad; Wait { [U]::Class([U]::GetForegroundWindow()) -eq 'Notepad' } 20000 | Out-Null; Start-Sleep 2
Check 'it knows the app in front' ((Report) -match 'front: Some\(\(\d+, ".*Notepad'); Away; Shot 'bar'
(Report) -split "`n" | Select-String 'front|Status|island|places' | % { "    $_" }
# It has to stay with what it chose: its own shade must not talk it round.
$ink = (Report) -match 'white true'; Start-Sleep 12; Check "it settles on one ink (white $ink)" (((Report) -match 'white true') -eq $ink)
Press (Spot 'Start') 14; Check 'the Windows menu opens' (Wait { $null -ne (Rect '#32768') } 3000); Shot 'windows-menu'; Key 0x1B; Start-Sleep -m 500
Press (Spot 'App') 14; Check 'and the menu of the app' (Wait { $null -ne (Rect '#32768') } 3000); Shot 'app-menu'; Key 0x1B; Start-Sleep -m 500

'What the taskbar was for'
Press (Spot 'Hidden') 14
Check 'the hidden apps open' (Wait { $null -ne (Rect 'TopLevelWindowForOverflowXamlIsland') } 5000)
Start-Sleep 1; $r = Rect 'TopLevelWindowForOverflowXamlIsland'; Shot 'hidden-apps'; Check 'under the bar' ($r -and $r.T -ge 28 -and $r.T -lt 80)
$h1 = [U]::FindWindow('TopLevelWindowForOverflowXamlIsland', [NullString]::Value); $p = New-Object POINT; $p.X = [int](($r.L + $r.R) / 2); $p.Y = [int](($r.T + $r.B) / 2)
Check 'in front of everything else' ([U]::GetAncestor([U]::WindowFromPoint($p), 2) -eq $h1)
Check 'with the taskbar still away' (-not (Tray))
Press (Spot 'Hidden') 14; Check 'and close again' (Wait { $null -eq (Rect 'TopLevelWindowForOverflowXamlIsland') } 4000)
# Their windows are as high as the screen, so look where on it something appears.
function Column { $b = New-Object Drawing.Bitmap 300, $H; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen($W - 350, 0, 0, 0, $b.Size); $g.Dispose(); $b }
function New($a, $b, $from, $to) { $n = $all = 0; for ($y = $from; $y -lt $to; $y += 9) { for ($x = 0; $x -lt 300; $x += 13) { $all++; $p = $a.GetPixel($x, $y); $q = $b.GetPixel($x, $y); if ([math]::Abs($p.R - $q.R) + [math]::Abs($p.G - $q.G) + [math]::Abs($p.B - $q.B) -gt 12) { $n++ } } }; [int](100 * $n / $all) }
# With something in it, Windows makes the list of notifications as high as it can.
function Hangs($what, $before, $most = 10) { $now = Column; $up = New $before $now 60 160; $low = New $before $now ($H - 330) ($H - 130); Check "$what under the bar ($up% of the top is new, $low% of the bottom)" ($up -gt 80 -and $low -le $most) }
Away; $before = Column
Press (Spot 'Network') 14; Start-Sleep 3; Shot 'quick-settings'; Hangs 'Quick Settings open' $before
Press (Spot 'Network') 14; Start-Sleep 2; Check 'and close again' ([U]::Showing('ControlCenterWindow') -eq 0)
Press (Spot 'Clock') 14; Start-Sleep 3; Shot 'notifications'; Hangs 'the notifications open' $before 100
(Report) -split "`n" | Select-String 'hangs from' | % { "    $_" }
Press (Spot 'Clock') 14; Start-Sleep 1; Key 0x1B; Start-Sleep 1

Press (Spot 'Search') 14; Start-Sleep 3; Shot 'search'; Check 'search opens' ([U]::Class([U]::GetForegroundWindow()) -match 'CoreWindow|Search'); Key 0x1B; Start-Sleep -m 700; Key 0x1B; Start-Sleep 1
Press (Spot 'Controls') 14; Start-Sleep 3; Hangs 'Control Center opens' $before; Press (Spot 'Controls') 14; Start-Sleep 2
Press (Spot 'Weather') 14; Check 'the weather asks for a place first' (Wait { [U]::IsWindowVisible([U]::FindWindow('DockSettings', [NullString]::Value)) } 60000); Shot 'weather-page'
[U]::PostMessage([U]::FindWindow('DockSettings', [NullString]::Value), 0x10, 0, 0) | Out-Null; Start-Sleep 1
Add-Content $Config "`n[place]`nname = 'Nairobi, Kenya'`nlatitude = -1.28`nlongitude = 36.82`n" -Encoding ascii
if (Wait { (Report) -match 'it is .* degrees|Weather \d+-\d+' -and ((Spot 'Weather') -gt 0) } 5000) { Start-Sleep 6; Press (Spot 'Weather') 14; Check 'then it shows the forecast' (Wait { $null -ne (Panel) } 8000); $r = Panel; Check 'under the bar' ($r -and $r.T -lt 60); Shot 'forecast'; Start-Sleep 1; Away; Check 'and puts it away again' (Wait { $null -eq (Panel) } 3000) }

'Apps on it'
$n = 0; while ((Report) -notmatch 'Pin\(0\)' -and $n -lt 1) { $n++; $x = Icon 1; Glide $x 300 $x ($H - 30); Start-Sleep -m 600; RightClick; Wait { $null -ne (Rect '#32768') } 3000 | Out-Null; Shot 'app-menu-dock'; Key 0x41; Start-Sleep 2; Away }
Check 'an app moves up there from its menu' ((Report) -match 'Pin\(0\) \d+-\d+'); Shot 'app-on-bar'
Check 'and it is remembered' ((Get-Content $Config -Raw) -match '\[\[bar_pin\]\]')
$x = Spot 'Pin\(0\)'; Check 'left of the weather' ($x -lt (Spot 'Weather') -and $x -gt (Spot 'Hidden'))
$was = [U]::GetForegroundWindow(); Press $x 14; Check 'a click opens it' (Wait { [U]::GetForegroundWindow() -ne $was -and [U]::GetForegroundWindow() -ne 0 } 15000); Start-Sleep 2; Shot 'app-from-bar'
Point ([int](Spot 'Pin\(0\)')) 14; Start-Sleep -m 200; RightClick; Check 'it has a menu' (Wait { $null -ne (Rect '#32768') } 3000); Shot 'app-bar-menu'; Key 0x52; Start-Sleep 2
Check 'which takes it off again' ((Report) -notmatch 'Pin\(0\)' -and (Get-Content $Config -Raw) -notmatch 'bar_pin')

'Another size'
Point 400 26; Start-Sleep -m 200; Down; Glide 400 26 400 42 10; Start-Sleep -m 300; Up; Start-Sleep 1; Away
Check 'its lower edge can be dragged' ((Tall (Rect 'DockBar')) -in 42..46)
Check 'windows make room' (Wait { (Work).T -eq (Rect 'DockBar').B } 3000)
Check 'and it is remembered' ((Get-Content $Config -Raw) -match 'bar_height = 4\d'); Shot 'taller'
Edit 'bar_height = 4\d(\.\d)?' 'bar_height = 28.0'
Check 'back to normal from the settings' (Wait { (Work).T -eq 28 } 4000)

'The island'
Check 'it sits in the middle' ((Tall (Island)) -in 18..26 -and [math]::Abs(((Island).L + (Island).R) / 2 - $W / 2) -le 2)
Press ($W / 2) 14; Check 'a click opens it' (Wait { (Tall (Island)) -ge 110 } 3000); Start-Sleep 1; Shot 'island-day'
Away; Check 'it closes by itself' (Wait { (Tall (Island)) -in 18..26 } 4000)
Pretend 1 40; Start-Sleep -m 700; Shot 'island-volume'; Check 'it shows the volume' (((Island).R - (Island).L) -gt 200)
Check 'for a moment' (Wait { ((Island).R - (Island).L) -lt 110 } 4000)
Pretend 2 0x152; Start-Sleep -m 700; Shot 'island-charging'; Start-Sleep 4
Pretend 2 18; Start-Sleep -m 700; Shot 'island-low'; Start-Sleep 4
Set-Content "$env:TEMP\play" 1
Check 'it notices music' (Wait { (Report) -match 'Paper Lanterns' } 10000); Start-Sleep -m 600; Shot 'island-song'
Start-Sleep 5; Check 'and stays a little wider while it plays' (((Island).R - (Island).L) -in 150..200); Shot 'island-playing'
# The bar is drawn anew then, and must not end up on top of the island.
Pretend 3 0; Start-Sleep -m 500
Press ($W / 2) 14; Check 'a click opens the player' (Wait { (Tall (Island)) -ge 130 } 3000); Start-Sleep 1; Shot 'island-music'
$cpu = $dock.TotalProcessorTime; Start-Sleep 3; $dock.Refresh(); "    with the player open: $([int]($dock.TotalProcessorTime - $cpu).TotalMilliseconds)ms of CPU in 3s"
Away; Set-Content "$env:TEMP\pause" 1; Check 'and rests once it is paused' (Wait { ((Island).R - (Island).L) -lt 110 } 6000)

'Out of the way'
$w1 = [U]::GetForegroundWindow(); $f = Start-Process powershell -ArgumentList '-Command', "Add-Type -A System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.FormBorderStyle = 'None'; `$f.WindowState = 'Maximized'; `$f.TopMost = `$true; `$f.BackColor = 'Teal'; [Windows.Forms.Application]::Run(`$f)" -WindowStyle Hidden -PassThru
Check 'it is gone for a fullscreen app' (Wait { $null -eq (Rect 'DockBar') -and $null -eq (Island) } 12000); Stop-Process $f
Check 'and comes back' (Wait { $null -ne (Rect 'DockBar') -and $null -ne (Island) } 8000)
Edit 'menu_bar = true' 'menu_bar = false'
Check 'it can be switched off' ($null -eq (Rect 'DockBar') -and $null -eq (Island) -and (Work).T -eq 0)
Edit 'menu_bar = false' 'menu_bar = true'; Start-Sleep 5
$cpu = $dock.TotalProcessorTime; Start-Sleep 3; $dock.Refresh(); $ms = ($dock.TotalProcessorTime - $cpu).TotalMilliseconds
Check "idles quietly ($([int]$ms)ms of CPU in 3s, $([int]($dock.WorkingSet64 / 1MB)) MB)" ($ms -lt 120)
Run $Exe '--quit'; Start-Sleep 1
Check 'quitting gives its space back' ((Work).T -eq 0)
Stop-Process $friends; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process
Finish
