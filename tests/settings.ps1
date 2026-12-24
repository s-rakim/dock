# Clicks its way through the settings window and watches the dock follow.
# Usage: tests\settings.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"

$dock = Start-Process $Exe -ArgumentList '--portable' -PassThru
Wait { [U]::IsWindowVisible([U]::FindWindow('DockInput', [NullString]::Value)) } 10000 | Out-Null
Away; Start-Sleep 2

'Settings window'
Listen
Start-Process $Exe -ArgumentList '--settings'
Check 'the settings window opens' (Attach)
if (-not $script:page) {
  Shot 'no-settings'
  Get-CimInstance Win32_Process | ? { $_.Name -match 'Dock|webview' } | % { "    $($_.Name) $($_.CommandLine)".Substring(0, [math]::Min(400, "    $($_.Name) $($_.CommandLine)".Length)) }
  "    window: $([U]::FindWindow('DockSettings', [NullString]::Value))"
  (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
  Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Level = 2; StartTime = (Get-Date).AddMinutes(-2) } -ErrorAction SilentlyContinue | % { $_.Message.Split("`n")[0] }
  exit 1
}
Check 'and lists the icons on the dock' (Wait { (Js 'document.querySelectorAll(".icon canvas").length') -ge 8 } 20000)
Start-Sleep 1; Shot 'settings-icons'
Js 'press(".choice", "Dark")' | Out-Null
Check 'choosing a style saves it' (Wait { (Get-Content $Config -Raw) -match 'icon_style = "dark"' } 3000)
Start-Sleep 1; Shot 'style-dark'
# As a virus scanner would: for a moment nobody else may replace the file.
$lock = [IO.File]::Open($Config, 'Open', 'Read', 'Read')
Js 'press(".choice", "Vivid")' | Out-Null; Start-Sleep -m 400; $lock.Close()
Check 'even while something else is reading the file' (Wait { (Get-Content $Config -Raw) -match 'icon_style = "vivid"' } 3000)
Start-Sleep 1; Shot 'style-vivid'
Js 'press(".choice", "Finder")' | Out-Null; Start-Sleep 1
Js 'press(".icon", "Edge"); document.querySelector(".editor").scrollIntoView({ block: "end" })' | Out-Null; Start-Sleep -m 500
Js '(async () => { const c = new OffscreenCanvas(300, 300), g = c.getContext("2d"); g.fillStyle = "#30d158"; g.beginPath(); g.arc(150, 150, 140, 0, 7); g.fill(); g.fillStyle = "#fff"; g.fillRect(130, 60, 40, 180); await usePicture(chosen, new File([await c.convertToBlob()], "mine.png", { type: "image/png" })); })()' | Out-Null
Check 'an icon can have its own picture' (Wait { (Get-Content $Config -Raw) -match "picture = '.*Icons" -and (Get-ChildItem "$env:APPDATA\Dock\Icons\*.png").Count -eq 1 } 4000)
Start-Sleep 1; Shot 'own-picture'
Js 'press(".editor .push", "Reset")' | Out-Null
Check 'and be put back' (Wait { (Get-Content $Config -Raw) -notmatch 'picture =' -and (Get-ChildItem "$env:APPDATA\Dock\Icons\*.png").Count -eq 0 } 4000)
Js 'press("nav button", "Dock")' | Out-Null; Start-Sleep -m 600; Shot 'settings-dock'
Js 'const s = document.querySelector(".slider input"); s.value = 70; s.dispatchEvent(new Event("input"))' | Out-Null
Check 'the size slider resizes the dock' (Wait { (Bar).B - (Bar).T -ge 90 } 4000)
Js 's.value = 52; s.dispatchEvent(new Event("input"))' | Out-Null; Start-Sleep 1
Check 'and its space follows' (Wait { (Work).B -eq $H - 83 } 4000)
Js 'press("nav button", "Windows")' | Out-Null; Start-Sleep -m 600; Shot 'settings-windows'
Js 'press("nav button", "Weather"); document.querySelector("input[type=search]").value = "Nairobi"; document.querySelector("form").requestSubmit()' | Out-Null
$found = Wait { (Js 'document.querySelectorAll(".found button").length') -gt 0 } 15000
Check 'cities can be searched' $found; Shot 'settings-weather'
if ($found) { Js 'press(".found button")' | Out-Null; Check 'and chosen' (Wait { (Get-Content $Config -Raw) -match 'Nairobi' } 3000); Start-Sleep 5 }
Glide ($W / 2) 200 ((Bar).R - 7 - 59 * 2 - 29) $y; Start-Sleep -m 600; Shot 'weather-label'; Click
Check 'the weather opens a forecast' (Wait { $null -ne (Panel) } 2000)
Start-Sleep -m 400; Shot 'forecast'; Away
Js 'press("nav button", "General")' | Out-Null; Start-Sleep -m 500
Js 'press(".push", "Check for Updates")' | Out-Null
$answer = 'This is the latest|A new version is out'
# GitHub answers so many strangers an hour, and these machines share an address.
try { Invoke-WebRequest https://api.github.com/repos/s-rakim/dock/releases/latest -UseBasicParsing | Out-Null } catch { "    GitHub says: $($_.Exception.Message)"; if ([int]$_.Exception.Response.StatusCode -in 403, 429) { $answer = 'That didn.t work' } }
Check "updates can be looked for ($answer)" (Wait { (Js 'document.querySelector(".content-body").textContent') -match $answer } 15000)
Shot 'settings-general'
$ws.Dispose(); [U]::PostMessage([U]::FindWindow('DockSettings', [NullString]::Value), 0x10, 0, 0) | Out-Null
Check 'closing the window ends it' (Wait { @(Get-CimInstance Win32_Process -Filter "Name = 'Dock.exe'" | ? CommandLine -match 'settings').Count -eq 0 } 6000)
Remove-Item $policy -Force
Edit 'theme = "dark"' 'theme = "auto"'

Run $Exe '--quit'
Finish
