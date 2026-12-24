# Programs that behave the way real ones do and well-mannered ones don't:
# whatever they get up to, the dock must show one icon each, the right one, and
# be able to start it again.
# Usage: tests\apps.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"

$lab = "$env:LOCALAPPDATA\Dock Lab"
Remove-Item $lab -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$lab\Updater\app-1.0" | Out-Null
Add-Type -OutputAssembly "$lab\Odd.exe" -OutputType WindowsApplication -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
using System; using System.Diagnostics; using System.Drawing; using System.IO; using System.Runtime.InteropServices; using System.Windows.Forms;
static class Odd {
  [StructLayout(LayoutKind.Sequential, Pack = 4)] struct Key { public Guid Set; public uint Id; }
  [StructLayout(LayoutKind.Sequential)] struct Var { public ushort Type, A, B, C; public IntPtr P, Q; }
  [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IStore { void GetCount(out uint c); void GetAt(uint i, out Key k); void GetValue(ref Key k, out Var v); void SetValue(ref Key k, ref Var v); void Commit(); }
  [DllImport("shell32.dll")] static extern int SHGetPropertyStoreForWindow(IntPtr h, ref Guid iid, out IStore s);
  static void Tell(Form f, uint id, string text) {
    var iid = typeof(IStore).GUID; IStore s; SHGetPropertyStoreForWindow(f.Handle, ref iid, out s);
    var k = new Key { Set = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), Id = id };
    var v = new Var { Type = 31, P = Marshal.StringToCoTaskMemUni(text) }; s.SetValue(ref k, ref v);
  }
  static void After(int ms, Action a) { var t = new Timer { Interval = ms }; t.Tick += (s, e) => { t.Stop(); a(); }; t.Start(); }
  static Form Show(string title) { var f = new Form { Text = title, StartPosition = FormStartPosition.Manual, Location = new Point(100, 100), Size = new Size(500, 300) }; f.Show(); return f; }
  [STAThread] static void Main(string[] args) {
    var name = Path.GetFileNameWithoutExtension(Application.ExecutablePath); Form f;
    switch (name) {
      case "Blink": f = Show("Blink"); var on = true; var t = new Timer { Interval = 250 }; t.Tick += (s, e) => { on = !on; f.Text = on ? "Blink" : ""; }; t.Start(); break;
      case "Late": f = Show("Late"); After(700, () => Tell(f, 5, "Lab.Late")); break;
      case "Stuck": f = Show("Stuck"); After(1500, () => System.Threading.Thread.Sleep(14000)); break;
      case "Splash": var first = Show("Loading"); After(900, () => { first.Close(); After(250, () => Show("Splash")); }); break;
      case "Plain Words": f = Show("Plain Words"); Tell(f, 2, Application.ExecutablePath + " --again"); Tell(f, 4, "Plain Words"); Tell(f, 5, "Lab.Plain"); break;
      case "Update": Process.Start(Path.Combine(Directory.GetDirectories(Path.GetDirectoryName(Application.ExecutablePath), "app-*")[0], args[1])); return;
      default: Show(name); break;
    }
    Application.Run();
  }
}
'@
foreach ($app in 'Blink', 'Late', 'Stuck', 'Splash', 'Plain Words', 'Updater\Update', 'Updater\app-1.0\Fresh', 'Pinned Later') { Copy-Item "$lab\Odd.exe" "$lab\$app.exe" }
$bar = "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
New-Item -ItemType Directory -Force $bar | Out-Null
$sh = New-Object -ComObject WScript.Shell
function Link($name, $target, $arguments = '') { $l = $sh.CreateShortcut("$bar\$name.lnk"); $l.TargetPath = $target; $l.Arguments = $arguments; $l.Save() }
function Count($text, $pattern) { [regex]::Matches($text, $pattern).Count }
function Close-Lab { Get-Process Blink, Late, Stuck, Splash, 'Plain Words', Fresh, 'Pinned Later' -ErrorAction SilentlyContinue | Stop-Process -Force }

'Pins'
Link 'Fresh' "$lab\Updater\app-1.0\Fresh.exe"
Link 'Updater' "$lab\Updater\Update.exe" '--processStart Fresh.exe'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband'
$blob = (Get-ItemProperty $key -ErrorAction SilentlyContinue).Favorites
if ($blob) { "    list: $([Convert]::ToBase64String($blob))" }
$known = @(); if ($blob) { $text = [Text.Encoding]::Unicode.GetString($blob) + [Text.Encoding]::Unicode.GetString($blob, 1, $blob.Length - 1); $known = @([regex]::Matches($text, '[\w.-]+_[a-z0-9]{13}![\w.-]+').Value | select -Unique) }
"    store apps on the taskbar: $($known -join ', ')"
if ($blob) { Set-ItemProperty $key Favorites ([byte[]]((7, 1, 2, 3) + $blob)) } # as if Windows had put something new in front
Remove-Item "$env:APPDATA\Dock" -Recurse -Force -ErrorAction SilentlyContinue
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru
Wait { [U]::IsWindowVisible([U]::FindWindow('DockInput', [NullString]::Value)) } 10000 | Out-Null
Away; Start-Sleep 3
$r = Report; $r
Check 'shortcuts on the taskbar come over' ($r -cmatch '(?m)^pinned +Fresh ' -and $r -cmatch '(?m)^pinned +Updater ')
foreach ($a in $known) { Check "so does $a" ($r -cmatch "(?m)^pinned .*$([regex]::Escape($a))") }
if ($blob) { Set-ItemProperty $key Favorites $blob }
Link 'Pinned Later' "$lab\Pinned Later.exe"
if ($blob) { Set-ItemProperty $key Favorites ([byte[]]($blob + 255)) }
Check 'something pinned to the taskbar later turns up too' (Wait { (Report) -cmatch '(?m)^pinned +Pinned Later ' } 6000)
if ($blob) { Set-ItemProperty $key Favorites $blob }

'Coming from 1.1.0'
Start-Sleep 1; Run $Exe '--quit'; $before = Names
$text = (Get-Content $Config -Raw) -replace '(?m)^taskbar = .*\r?\n', '' # it kept no such list
$text = $text -replace '(?s)\[\[pin\]\]\s+name = "Fresh".*?(?=\[\[|$)', '' # and lost some
$text += "`n[[pin]]`nname = 'Desktop Window Manager'`ntarget = 'C:\Windows\System32\dwm.exe'`n"
Set-Content $Config $text -NoNewline -Encoding ascii
$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru; Start-Sleep 4
$after = Names; "    before: $($before -join ', ')"; "    after:  $($after -join ', ')"
Check 'what was missing comes back, once, and nothing else changes' ((($before | sort) -join '|') -eq (($after | sort) -join '|'))
Edit '(?s)\[\[pin\]\]\s+name = "Updater".*?(?=\[\[|$)' ''
Run $Exe '--quit'; $dock = Start-Process $Exe -ArgumentList '--portable' -PassThru; Start-Sleep 4
Check 'what is taken off the dock stays off' (-not ((Names) -contains 'Updater'))

'Odd apps'
foreach ($app in 'Blink', 'Late', 'Splash', 'Plain Words') { Start-Process "$lab\$app.exe" }
Start-Process ms-settings:
Start-Sleep 5
# Windows only steps in for a stuck program once somebody tries to use it.
Start-Process "$lab\Stuck.exe"; Start-Sleep 3
1..14 | % { Point 300 250; Click; Key 0x41; Start-Sleep -m 500 }
"    stand-in: $([U]::FindWindow('Ghost', [NullString]::Value))"; Shot 'stuck'
Start-Sleep 2; $r = Report; $r; Shot 'odd-apps'
foreach ($app in 'Blink', 'Late', 'Stuck', 'Splash', 'Plain Words') { Check "$app has one icon and keeps it" ((Count $r "(?i)new icon for .*\\\\$app.exe") -eq 1 -and (Count $r "icon gone: ($app|Loading)") -eq 0) }
$new = @([regex]::Matches($r, 'new icon for .*').Value)
Check 'nothing of Windows itself is taken for an app' ($r -notmatch 'dwm.exe')
Check 'a Store app is recognised at once' ((Count $r 'new icon for .*"Settings"') -eq 1 -and $r -notmatch 'ApplicationFrameHost')
$dead = @([regex]::Matches($r, '(?m)^(pinned |running)  .*?\]  (.*?)\r?$') | % { $_.Groups[2].Value } | ? { $_.Trim() -and $_ -notmatch '^shell:' } | ? { -not (Test-Path -LiteralPath ($_ -replace '(\.exe|\.lnk) .*$', '$1').Trim()) })
Check "every icon leads somewhere $($dead -join ', ')" ($dead.Count -eq 0)
Close-Lab; Get-Process SystemSettings -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1

'The gear'
Away; Settle 'Settings'; $x = (Bar).R - 7 - 59 * 4 + 29
Glide ($W / 2) 200 $x $y; Start-Sleep -m 300; Shot 'gear'; Click
Check 'it opens Settings' (Wait { (Get-Process SystemSettings -ErrorAction SilentlyContinue) -and [U]::Class([U]::GetForegroundWindow()) -eq 'ApplicationFrameWindow' } 30000)
Start-Sleep 1; Away; Get-Process SystemSettings -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1; Settle 'Settings'

'An app that updates itself'
Move-Item "$lab\Updater\app-1.0" "$lab\Updater\app-2.0"
Link 'Fresh' "$lab\Updater\app-2.0\Fresh.exe"
$names = Names
Away; $x = Icon (1 + $names.IndexOf('Fresh')); Glide ($W / 2) 200 $x $y; Click
Check 'its pin still starts it' (Wait { Get-Process Fresh -ErrorAction SilentlyContinue } 5000)
Start-Sleep 2; Shot 'updated'; $r = Report
Check 'under the icon it already had' ((Count $r 'new icon for .*Fresh.exe') -eq 0)
Close-Lab; Start-Sleep 1

'A newer version'
New-Item -ItemType Directory -Force "$lab\new" | Out-Null; Copy-Item $Exe "$lab\new\Dock.exe"
Start-Process "$lab\new\Dock.exe" -ArgumentList '--portable'; Start-Sleep 5
Check 'takes over from the one that is running' (@(Get-Process Dock).Path -contains "$lab\new\Dock.exe" -and @(Get-Process Dock | ? Path -eq $Exe).Count -eq 0)
Check 'with the taskbar still hidden' (-not (Tray))

Run $Exe '--quit'
foreach ($app in 'Fresh', 'Updater', 'Pinned Later') { Remove-Item "$bar\$app.lnk" -ErrorAction SilentlyContinue }
Start-Sleep 1; Remove-Item $lab -Recurse -Force -ErrorAction SilentlyContinue
Finish
