# Clicks its way through the settings window and watches the dock follow.
# Usage: tests\settings.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
. "$PSScriptRoot\common.ps1"

$dock = Start-Process $Exe -PassThru
Wait { [U]::IsWindowVisible([U]::FindWindow('DockInput', [NullString]::Value)) } 10000 | Out-Null
Away; Start-Sleep 2

'Settings window'
$policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
New-Item $policy -Force | Out-Null; Set-ItemProperty $policy 'Dock.exe' '--remote-debugging-port=9333 --remote-allow-origins=*'
Start-Process $Exe -ArgumentList '--settings'
$script:page = $null
Wait { try { $script:page = (Invoke-RestMethod http://127.0.0.1:9333/json -TimeoutSec 2) | ? type -eq 'page' | select -First 1 } catch { }; $null -ne $script:page } 30000 | Out-Null
$ws = New-Object Net.WebSockets.ClientWebSocket; $none = [Threading.CancellationToken]::None
Check 'the settings window opens' ($null -ne $script:page)
if (-not $script:page) {
  Shot 'no-settings'
  Get-CimInstance Win32_Process | ? { $_.Name -match 'Dock|webview' } | % { "    $($_.Name) $($_.CommandLine)".Substring(0, [math]::Min(400, "    $($_.Name) $($_.CommandLine)".Length)) }
  "    window: $([U]::FindWindow('DockSettings', [NullString]::Value))"
  (Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue).pv
  Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Level = 2; StartTime = (Get-Date).AddMinutes(-2) } -ErrorAction SilentlyContinue | % { $_.Message.Split("`n")[0] }
  exit 1
}
"    $($script:page.url.Substring(0, [math]::Min(60, $script:page.url.Length)))"
if (-not $ws.ConnectAsync([Uri]$script:page.webSocketDebuggerUrl, $none).Wait(10000)) { throw 'no connection' }
$script:id = 0
# Runs JavaScript in the settings page and gives back what it returns.
function Js($code) {
  $script:id++
  $m = @{ id = $script:id; method = 'Runtime.evaluate'; params = @{ expression = $code; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Depth 5 -Compress
  $ws.SendAsync([ArraySegment[byte]][Text.Encoding]::UTF8.GetBytes($m), 'Text', $true, $none).Wait()
  $buf = New-Object byte[] 65536
  do { $text = ''; do { $got = $ws.ReceiveAsync([ArraySegment[byte]]$buf, $none); if (-not $got.Wait(10000)) { throw "no answer to: $code" }; $text += [Text.Encoding]::UTF8.GetString($buf, 0, $got.Result.Count) } until ($got.Result.EndOfMessage); $r = $text | ConvertFrom-Json } until ($r.id -eq $script:id)
  if ($r.result.exceptionDetails) { Write-Host "    js: $($r.result.exceptionDetails.exception.description)" }
  $r.result.result.value
}
$press = 'window.press = (q, t) => { const e = [...document.querySelectorAll(q)].find((e) => !t || e.textContent.includes(t)); e.click(); return !!e; };'
Check 'and lists the icons on the dock' (Wait { (Js 'document.querySelectorAll(".icon canvas").length') -ge 8 } 20000)
Js $press | Out-Null; Start-Sleep 1; Shot 'settings-icons'
Js 'press(".choice", "Dark")' | Out-Null
Check 'choosing a style saves it' (Wait { (Get-Content $Config -Raw) -match 'icon_style = "dark"' } 3000)
Start-Sleep 1; Shot 'style-dark'
Js 'press(".choice", "Vivid")' | Out-Null; Start-Sleep 1; Shot 'style-vivid'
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
$ws.Dispose(); [U]::PostMessage([U]::FindWindow('DockSettings', [NullString]::Value), 0x10, 0, 0) | Out-Null
Check 'closing the window ends it' (Wait { @(Get-CimInstance Win32_Process -Filter "Name = 'Dock.exe'" | ? CommandLine -match 'settings').Count -eq 0 } 6000)
Remove-Item $policy -Force
Edit 'theme = "dark"' 'theme = "auto"'

Run $Exe '--quit'
Finish
