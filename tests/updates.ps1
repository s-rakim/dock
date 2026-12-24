# Moving in, being there after a restart, updating in place, and coming back
# from a crash, all as somebody's own installed dock would.
# Usage: tests\updates.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Crash {
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, int pid);
  [DllImport("kernel32.dll")] static extern IntPtr CreateRemoteThread(IntPtr p, IntPtr s, IntPtr z, IntPtr f, IntPtr a, uint c, IntPtr t);
  // Has the process run code where there is none.
  public static void Now(int pid) { CreateRemoteThread(OpenProcess(0x1fffff, false, pid), IntPtr.Zero, IntPtr.Zero, (IntPtr)16, IntPtr.Zero, 0, IntPtr.Zero); }
}
'@
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
# Windows would ask whether to open something from the internet, and wait.
function Download { $i = New-Object Diagnostics.ProcessStartInfo $down; $i.UseShellExecute = $false; [Diagnostics.Process]::Start($i) | Out-Null }
Remove-Item "$env:APPDATA\Dock", "$env:LOCALAPPDATA\Dock" -Recurse -Force -ErrorAction SilentlyContinue
$downloads = "$env:TEMP\Downloads test"; New-Item -ItemType Directory -Force $downloads | Out-Null
Copy-Item $Exe "$downloads\Dock.exe"; $down = "$downloads\Dock.exe"
Set-Content $down -Stream Zone.Identifier "[ZoneTransfer]`r`nZoneId=3"

# What Explorer will start with, and how much of the taskbar can be seen.
function Written { (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3').Settings[8] -band 1 }
function OnScreen { $h1 = [U]::FindWindow('Shell_TrayWnd', [NullString]::Value); $r = New-Object RECT; if ([U]::IsWindowVisible($h1)) { [U]::GetWindowRect($h1, [ref]$r) | Out-Null; [math]::Max(0, $H - $r.T) } else { 0 } }
$written = Written

'Opening the download'
Download
Check 'the dock comes up' (Wait { Alive } 15000)
Check 'from a place of its own' ((Docks)[0].ExecutablePath -eq $installed)
Check 'which Windows will start again' ((Get-ItemProperty $run).Dock -eq "`"$installed`"")
Check 'without asking about it every time' (-not (Get-Item $installed -Stream Zone.Identifier -ErrorAction SilentlyContinue))
$first = (Docks)[0].ProcessId
Download
# Windows takes long over the first web page it ever shows.
$t = [Diagnostics.Stopwatch]::StartNew()
$shown = Wait { [U]::IsWindowVisible([U]::FindWindow('DockSettings', [NullString]::Value)) } 60000
Check "opening it once more shows the settings ($([int]$t.Elapsed.TotalSeconds)s)" $shown
Check 'and leaves the dock alone' ((Docks)[0].ProcessId -eq $first)
[U]::PostMessage([U]::FindWindow('DockSettings', [NullString]::Value), 0x10, 0, 0) | Out-Null

'A restart'
# Windows says goodbye, and the dock doesn't bring the taskbar back for that.
[U]::PostMessage([U]::FindWindow('DockHost', [NullString]::Value), 0x16, 1, 0) | Out-Null
Check 'the dock goes when the computer does' (Wait { (Docks).Count -eq 0 } 8000); Start-Sleep 2
Check 'and leaves the taskbar hidden automatically' ([U]::BarState() -eq 1 -and (Written) -eq 1 -and (Test-Path "$env:APPDATA\Dock\taskbar.state"))
# Signing in: Explorer comes first, with a taskbar of its own.
Stop-Process -Name explorer -Force; $t = [Diagnostics.Stopwatch]::StartNew()
Wait { Tray } 15000 | Out-Null; $came = $t.ElapsedMilliseconds; $last = $came; $most = 0
while ($t.ElapsedMilliseconds -lt $came + 7000) { $n = OnScreen; if ($n -gt 4) { $last = $t.ElapsedMilliseconds }; $most = [math]::Max($most, $n); Start-Sleep -m 25 }
"    up to $most pixels of the taskbar for $($last - $came) ms, then $(OnScreen)"
Check 'the taskbar gets out of the way by itself' ($last - $came -lt 4000 -and (OnScreen) -le 4); Shot 'signed-in'
Start-Process ((Get-ItemProperty $run).Dock.Trim('"')); Check 'then the dock comes up' (Wait { Alive } 20000)
# The power goes instead: everything stops at once, then Windows starts what is
# on its list, possibly before there is a taskbar.
Get-Process Dock | Stop-Process -Force; Stop-Process -Name explorer -Force; Start-Sleep -m 300
$line = (Get-ItemProperty $run).Dock.Trim('"')
Start-Process $line
Wait { [U]::FindWindow('Shell_TrayWnd', [NullString]::Value) -ne 0 } 8000 | Out-Null
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }
# The ARM machines take the chance to ask about privacy again.
Start-Sleep 2; Get-Process WWAHost, UserOOBEBroker -ErrorAction SilentlyContinue | Stop-Process -Force
Check 'the dock is there again' (Wait { Alive } 30000)
Start-Sleep 4; Check 'and the taskbar stays away' (Alive); Shot 'restarted'
Check 'with its space kept free' (Wait { (Work).B -eq $H - 83 } 5000)

'An update'
$new = "$env:TEMP\new Dock.exe"; $bytes = [IO.File]::ReadAllBytes($Exe) + [byte[]](1..64); [IO.File]::WriteAllBytes($new, $bytes)
$hash = (Get-FileHash $new).Hash; $before = (Docks)[0].ProcessId
Start-Process $installed -ArgumentList '--apply', "`"$new`""
# How much of it is on the screen, at most: hidden automatically, it leaves a
# sliver of two pixels at the edge.
$looks = $most = 0; $t = [Diagnostics.Stopwatch]::StartNew()
while ($t.ElapsedMilliseconds -lt 7000) {
  $looks++; $r = New-Object RECT; $bar = [U]::FindWindow('Shell_TrayWnd', [NullString]::Value)
  if ([U]::IsWindowVisible($bar)) { [U]::GetWindowRect($bar, [ref]$r) | Out-Null; $most = [math]::Max($most, $H - $r.T) }
  Start-Sleep -m 15
}
Check 'the new version takes over' ((Replaced $before) -and (Get-FileHash $installed).Hash -eq $hash)
Check "without the taskbar showing up in between ($most pixels of it in $looks looks)" ($most -le 2)
Start-Sleep 28
Check 'and leaves nothing of the old one' (Wait { @(Get-ChildItem (Split-Path $installed)).Count -eq 1 } 15000)
$fetch = Start-Process $installed -ArgumentList '--fetch-update', '0.1.0' -PassThru; $fetch.WaitForExit(60000) | Out-Null
$got = "$env:LOCALAPPDATA\Dock\Update\Dock.exe"
# GitHub answers so many strangers an hour, and these machines share an address.
$refused = $false
if ($fetch.ExitCode -ne 0) { try { Invoke-WebRequest https://api.github.com/repos/s-rakim/dock/releases/latest -UseBasicParsing | Out-Null } catch { $refused = [int]$_.Exception.Response.StatusCode -in 403, 429; "    GitHub says: $($_.Exception.Message)" } }
if ($refused) {
  '    --    too many requests from here, so the latest release comes straight from its page'
  New-Item -ItemType Directory -Force (Split-Path $got) | Out-Null
  $name = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'Dock_ARM64.exe' } else { 'Dock.exe' }
  Invoke-WebRequest "https://github.com/s-rakim/dock/releases/latest/download/$name" -OutFile $got -UseBasicParsing
} else { Check 'the latest release can be fetched from GitHub and is genuine' ($fetch.ExitCode -eq 0 -and (Test-Path $got)) }
if (Test-Path $got) { "    $((Get-Item $got).VersionInfo.FileVersion), $((Get-FileHash $got).Hash)" }
$fetch = Start-Process $installed -ArgumentList '--fetch-update', '999.0' -PassThru; $fetch.WaitForExit(60000) | Out-Null
Check 'and is left alone when it is not newer' ($fetch.ExitCode -eq 1)

'A crash'
$before = (Docks)[0].ProcessId; [Crash]::Now($before)
Check 'the dock comes back by itself' (Wait { Replaced $before } 30000)
$before = (Docks)[0].ProcessId; Stop-Process -Id $before -Force; Start-Sleep 4
Check 'but not when it was ended on purpose' ((Docks).Count -eq 0 -and (Tray))

'Not at login'
(Get-Content $Config -Raw) -replace 'open_at_login = true', 'open_at_login = false' | Set-Content $Config -NoNewline -Encoding ascii
Remove-ItemProperty $run Dock
Download
Check 'it stays where it is' ((Wait { Alive } 15000) -and (Docks)[0].ExecutablePath -eq $down)
Check 'and off the list' (-not (Get-ItemProperty $run).Dock)
Run $installed '--quit'; Start-Sleep 1

'Coming from the published version'
(Get-Content $Config -Raw) -replace 'open_at_login = false', 'open_at_login = true' | Set-Content $Config -NoNewline -Encoding ascii
$published = "$downloads\old"; New-Item -ItemType Directory -Force $published | Out-Null; Copy-Item $got "$published\Dock.exe"
Start-Process "$published\Dock.exe" -ArgumentList '--portable'
Check 'it runs' ((Wait { Alive } 15000) -and (Docks)[0].ExecutablePath -like "$published*")
Download
Check 'opening the new one replaces it' (Wait { (Alive) -and (Docks)[0].ExecutablePath -eq $installed } 20000)
Check 'and it stays for good' ((Get-ItemProperty $run).Dock -eq "`"$installed`"")
Start-Sleep 3; Check 'with the taskbar still away' (Alive)

'Uninstalling'
$state = 0
Run $installed '--uninstall'
$dir = Split-Path $installed
Check 'removes every trace' (Wait { -not (Test-Path $dir) -and -not (Test-Path "$env:APPDATA\Dock") -and -not (Test-Path "$env:LOCALAPPDATA\Dock") -and -not (Get-ItemProperty $run).Dock } 15000)
if (Test-Path $dir) { Get-ChildItem $dir | % { "    left: $($_.Name)" } }
Check 'and leaves the taskbar as it was' ((Tray) -and [U]::BarState() -eq $state -and (Written) -eq $written)
Remove-Item $downloads, $new -Recurse -Force -ErrorAction SilentlyContinue
Finish
