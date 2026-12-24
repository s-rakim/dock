# What the desktop tests share: a mouse, a camera, and the dock's whereabouts.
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
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr p, IntPtr after, string c, string n);
  // Visible, and not just as far as it knows. There may be several.
  public static IntPtr Showing(string c) { IntPtr h = IntPtr.Zero; int v; while ((h = FindWindowEx(IntPtr.Zero, h, c, null)) != IntPtr.Zero) if (IsWindowVisible(h) && DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v == 0) return h; return h; }
  public static bool Move(IntPtr h, int x, int y) { return SetWindowPos(h, IntPtr.Zero, x, y, 0, 0, 0x15); }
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
$y = $H - 40; $script:failed = 0; $script:n = 0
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
# An app that closes keeps its icon for a moment, and then the others move up.
# Anything that goes by where icons are has to wait for that.
function Settle($closed) {
  if ($closed) { Wait { (Report) -notmatch "(?m)^running  $closed" } 10000 | Out-Null }
  $same = 0; $was = ''; $t = [Diagnostics.Stopwatch]::StartNew()
  while ($same -lt 12 -and $t.ElapsedMilliseconds -lt 12000) { Start-Sleep -m 120; $b = Bar; $now = "$($b.L) $($b.R)"; if ($now -eq $was) { $same++ } else { $same = 0; $was = $now } }
}
# Middle of the nth icon at rest, 52px icons with a 7px gap at 100% scaling.
function Icon($n) { (Bar).L + 7 + 59 * $n + 29 }
# The newest running app sits just left of the line, itself followed by four icons.
function Newest { (Bar).R - 7 - 59 * 4 - 15 - 29 }
function Line { (Bar).R - 7 - 59 * 4 - 7 }
# Start-Process -Wait would also wait for any dock that this one starts.
function Run($exe, $arg) { (Start-Process $exe -ArgumentList $arg -PassThru).WaitForExit(15000) | Out-Null }
$Config = "$env:APPDATA\Dock\config.toml"
function Pins { ([regex]::Matches((Get-Content $Config -Raw), '\[\[pin\]\]')).Count }
function Names { @(Select-String -Path $Config -Pattern '^name = "(.*)"' | % { $_.Matches[0].Groups[1].Value }) }
function Edit($from, $to) { (Get-Content $Config -Raw) -replace $from, $to | Set-Content $Config -NoNewline -Encoding ascii; Start-Sleep 2 }

function Panel { $h = [U]::FindWindow('DockPanel', [NullString]::Value); if ([U]::IsWindowVisible($h)) { $r = New-Object RECT; [U]::GetWindowRect($h, [ref]$r) | Out-Null; $r } }
function Report { Run $Exe '--report'; Get-Content "$env:APPDATA\Dock\report.txt" -Raw }
$installed = "$env:LOCALAPPDATA\Programs\Dock\Dock.exe"
# Always a list: a lone result has no count. And not Docker.
function Docks { ,@(Get-CimInstance Win32_Process -Filter "Name = 'Dock.exe' or Name like 'Dock.old%'" | ? CommandLine -notmatch '--guard|--settings') }
# Another one than before is up. A dock that crashed takes its time to go.
function Replaced($before) { $d = Docks; $d.Count -eq 1 -and $d[0].ProcessId -ne $before -and (Alive) }
function Alive { -not (Tray) -and ((Bar).R - (Bar).L) -gt 200 -and (Docks).Count -eq 1 }
# Has the settings window's browser take orders, `Attach` finds its page, and
# `Js` runs JavaScript there and gives back what it returns.
$policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
function Listen {
  New-Item $policy -Force | Out-Null; Set-ItemProperty $policy 'Dock.exe' '--remote-debugging-port=9333 --remote-allow-origins=*'
}
$none = [Threading.CancellationToken]::None
function Attach {
  $script:page = $null; $script:id = 0; $script:ws = New-Object Net.WebSockets.ClientWebSocket
  Wait { try { $script:page = (Invoke-RestMethod http://127.0.0.1:9333/json -TimeoutSec 2) | ? type -eq 'page' | select -First 1 } catch { }; $null -ne $script:page } 30000 | Out-Null
  if (-not $script:page) { return $false }
  if (-not $script:ws.ConnectAsync([Uri]$script:page.webSocketDebuggerUrl, $none).Wait(10000)) { throw 'no connection' }
  Js 'window.press = (q, t) => { const e = [...document.querySelectorAll(q)].find((e) => !t || e.textContent.includes(t)); e.click(); return !!e; };' | Out-Null
  $true
}
function Js($code) {
  $script:id++
  $m = @{ id = $script:id; method = 'Runtime.evaluate'; params = @{ expression = $code; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Depth 5 -Compress
  $script:ws.SendAsync([ArraySegment[byte]][Text.Encoding]::UTF8.GetBytes($m), 'Text', $true, $none).Wait()
  $buf = New-Object byte[] 65536
  do { $text = ''; do { $got = $script:ws.ReceiveAsync([ArraySegment[byte]]$buf, $none); if (-not $got.Wait(10000)) { throw "no answer to: $code" }; $text += [Text.Encoding]::UTF8.GetString($buf, 0, $got.Result.Count) } until ($got.Result.EndOfMessage); $r = $text | ConvertFrom-Json } until ($r.id -eq $script:id)
  if ($r.result.exceptionDetails) { Write-Host "    js: $($r.result.exceptionDetails.exception.description)" }
  $r.result.result.value
}
function Finish { if ($script:failed) { "`n$script:failed checks failed"; exit 1 } else { "`nAll good" } }

# A fresh runner sits on the first-login privacy page; the agent's console covers the rest.
Get-Process WWAHost, UserOOBEBroker, SystemPropertiesPerformance, SystemPropertiesAdvanced, wsl -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process WindowsTerminal, conhost, hosted-compute-agent -ErrorAction SilentlyContinue | ? { $_.MainWindowHandle -ne 0 } | % { [U]::ShowWindow($_.MainWindowHandle, 6) | Out-Null }
$dialog = [U]::FindWindow('#32770', 'System Properties'); if ($dialog -ne 0) { [U]::PostMessage($dialog, 0x10, 0, 0) | Out-Null }
Start-Sleep 1
if ([U]::Class([U]::GetForegroundWindow()) -eq 'Windows.UI.Core.CoreWindow') { Key 0x1B; Start-Sleep 1 }
$state = [U]::BarState(); $work = Work
Shot 'before'
