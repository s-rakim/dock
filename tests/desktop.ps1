# Drives a real dock on a real desktop and photographs each step.
# Usage: tests\desktop.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path; $Exe = (Resolve-Path $Exe).Path
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public struct RECT { public int L, T, R, B; }
public struct POINT { public int X, Y; }
[StructLayout(LayoutKind.Sequential)] public struct APPBAR { public int cb; public IntPtr h; public uint msg, edge; public RECT rc; public IntPtr lp; }
public static class U {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint b, out RECT r, uint f);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern bool FlashWindow(IntPtr h, bool b);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("shell32.dll")] public static extern IntPtr SHAppBarMessage(uint m, ref APPBAR d);
  [DllImport("user32.dll")] static extern bool EnumDisplaySettings(string d, int m, byte[] mode);
  [DllImport("user32.dll")] static extern int ChangeDisplaySettings(byte[] mode, uint f);
  // DEVMODEA: 156 bytes, with its size at 36 and the resolution at 108.
  public static void Resolution(int w, int h) {
    var m = new byte[156]; BitConverter.GetBytes((short)156).CopyTo(m, 36);
    for (int i = 0; EnumDisplaySettings(null, i, m); i++)
      if (BitConverter.ToInt32(m, 108) == w && BitConverter.ToInt32(m, 112) == h) { ChangeDisplaySettings(m, 0); return; }
  }
  [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint f, IntPtr n);
  [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr h);
  // What Explorer sends when a file is let go over a window.
  public static void Drop(IntPtr target, string file) {
    var name = Encoding.Unicode.GetBytes(file + "\0\0");
    var h = GlobalAlloc(0x42, (IntPtr)(20 + name.Length)); var p = GlobalLock(h);
    Marshal.WriteInt32(p, 0, 20); Marshal.WriteInt32(p, 16, 1); Marshal.Copy(name, 0, p + 20, name.Length);
    GlobalUnlock(h); PostMessage(target, 0x233, h, IntPtr.Zero);
  }
  public static string Class(IntPtr h) { var s = new StringBuilder(128); GetClassName(h, s, 128); return s.ToString(); }
  public static int BarState() { var d = new APPBAR(); d.cb = Marshal.SizeOf(d); return (int)SHAppBarMessage(4, ref d); }
}
'@
[U]::SetProcessDPIAware() | Out-Null
[U]::Resolution(1920, 1080); Start-Sleep 2
$W = [U]::GetSystemMetrics(0); $H = [U]::GetSystemMetrics(1); "$W x $H"
$script:failed = 0; $script:n = 0
function Check($what, $ok) { if ($ok) { "  ok    $what" } else { "  FAIL  $what"; $script:failed++ } }
function Shot($name) {
  $script:n++
  $b = New-Object Drawing.Bitmap $W, $H; $g = [Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("$Out\$('{0:d2}' -f $script:n)-$name.png"); $g.Dispose(); $b.Dispose()
}
function Wait($test, $ms = 5000) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $ms) { if (& $test) { return $true }; Start-Sleep -m 50 }; return $false }
function Bar { $r = New-Object RECT; [U]::GetWindowRect([U]::FindWindow('DockInput', [NullString]::Value), [ref]$r) | Out-Null; $r }
function Work { $r = New-Object RECT; [U]::SystemParametersInfo(0x30, 0, [ref]$r, 0) | Out-Null; $r }
function Tray { [U]::IsWindowVisible([U]::FindWindow('Shell_TrayWnd', [NullString]::Value)) }
function Point($x, $y) { [U]::SetCursorPos($x, $y) | Out-Null; [U]::mouse_event(1, 1, 0, 0, 0); [U]::mouse_event(1, -1, 0, 0, 0) }
function Glide($x0, $y0, $x1, $y1, $steps = 25) { 1..$steps | % { Point ([int]($x0 + ($x1 - $x0) * $_ / $steps)) ([int]($y0 + ($y1 - $y0) * $_ / $steps)); Start-Sleep -m 12 } }
function Down { [U]::mouse_event(2, 0, 0, 0, 0) }
function Up { [U]::mouse_event(4, 0, 0, 0, 0) }
function Click { Down; Start-Sleep -m 60; Up }
function RightClick { [U]::mouse_event(8, 0, 0, 0, 0); Start-Sleep -m 60; [U]::mouse_event(16, 0, 0, 0, 0) }
function Key($k) { [U]::keybd_event($k, 0, 0, 0); [U]::keybd_event($k, 0, 2, 0) }
function Away { Point ([int]($W / 2)) 200; Start-Sleep -m 700 }
# Middle of the nth icon at rest, 52px icons with a 7px gap at 100% scaling.
function Icon($n) { (Bar).L + 7 + 59 * $n + 29 }
# The newest running app sits just left of the line, itself followed by three icons.
function Newest { (Bar).R - 7 - 59 * 3 - 15 - 29 }
function Line { (Bar).R - 7 - 59 * 3 - 7 }
# Start-Process -Wait would also wait for the dock that --install starts.
function Run($exe, $arg) { (Start-Process $exe -ArgumentList $arg -PassThru).WaitForExit(15000) | Out-Null }
$Config = "$env:APPDATA\Dock\config.toml"
function Pins { ([regex]::Matches((Get-Content $Config -Raw), '\[\[pin\]\]')).Count }
function Names { @(Select-String -Path $Config -Pattern '^name = "(.*)"' | % { $_.Matches[0].Groups[1].Value }) }
function Edit($from, $to) { (Get-Content $Config -Raw) -replace $from, $to | Set-Content $Config -NoNewline -Encoding ascii; Start-Sleep 2 }

# A fresh runner sits on the first-login privacy page; the agent's console covers the rest.
Get-Process WWAHost, UserOOBEBroker, SystemPropertiesPerformance, SystemPropertiesAdvanced, wsl -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process WindowsTerminal, conhost -ErrorAction SilentlyContinue | ? { $_.MainWindowHandle -ne 0 } | % { [U]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }
$dialog = [U]::FindWindow('#32770', 'System Properties'); if ($dialog -ne 0) { [U]::PostMessage($dialog, 0x10, 0, 0) | Out-Null }
Start-Sleep 1
if ([U]::Class([U]::GetForegroundWindow()) -eq 'Windows.UI.Core.CoreWindow') { Key 0x1B; Start-Sleep 1 }
$state = [U]::BarState(); $work = Work
Shot 'before'

'Starting'
$dock = Start-Process $Exe -PassThru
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
$width = (Bar).R - (Bar).L
Start-Process notepad
Wait { [U]::Class([U]::GetForegroundWindow()) -eq 'Notepad' } 20000 | Out-Null
Check 'a running app joins the dock' (Wait { ((Bar).R - (Bar).L) -ge $width + 58 } 10000)
Away; Start-Sleep 2
Shot 'notepad-running'
$y = $H - 40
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
Get-Process notepad | Stop-Process; Start-Sleep 1
$x = Icon 1
Glide ($W / 2) 200 $x $y; Down; Glide $x $y $x ($H - 330); Start-Sleep -m 300; Shot 'dragged-out'; Up; Start-Sleep -m 700
Check 'dragging it off removes it' ((Pins) -eq $pins)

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
Edit 'autohide = false' 'autohide = true'; Away; Start-Sleep 1
Check 'the dock gives its space back' ((Work).B -eq $H)
Check 'and gets out of the way' ((Bar).B - (Bar).T -le 2)
Shot 'hidden'
Glide ($W / 2) 200 ($W / 2) ($H - 1); Start-Sleep -m 700
Check 'pushing the bottom edge brings it out' ((Bar).B - (Bar).T -gt 60)
Shot 'revealed'
Away; Edit 'autohide = true' 'autohide = false'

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
$dock = Start-Process $Exe -PassThru; Start-Sleep 3
Check 'it starts again' (-not (Tray))
Run $Exe '--quit'
Check 'quitting brings the taskbar back' ((Wait { (Tray) } 3000) -and [U]::BarState() -eq $state)
Check 'nothing is left running' (Wait { -not (Get-Process Dock -ErrorAction SilentlyContinue) } 3000)
Get-CimInstance Win32_Process -Filter "Name = 'Dock.exe'" | % { "    still here: $($_.CommandLine)" }

'Installing'
Run $Exe '--install'; Start-Sleep 3
$home2 = "$env:LOCALAPPDATA\Programs\Dock"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
Check 'installed copy is running' ((Get-Process Dock).Path -contains "$home2\Dock.exe")
Check 'and opens at login' ((Get-ItemProperty $run).Dock -eq "`"$home2\Dock.exe`"")
Run "$home2\Dock.exe" '--uninstall'
Check 'uninstalling removes every trace' (Wait { -not (Test-Path $home2) -and -not (Test-Path "$env:APPDATA\Dock") -and -not (Get-ItemProperty $run).Dock } 8000)
Check 'and leaves the taskbar as it was' ((Tray) -and [U]::BarState() -eq $state)
Shot 'after'

if ($script:failed) { "`n$script:failed checks failed"; exit 1 } else { "`nAll good" }
