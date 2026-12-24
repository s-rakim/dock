# Updates over the air, start to finish. GitHub's part is played by a server on
# this machine, which offers a version 9.9.9.
# Usage: tests\overair.ps1 -Exe Dock.exe -Out shots
param([string]$Exe, [string]$Out = 'shots')
if (-not $env:CI) { 'This sends github.com to this very machine for a while and trusts a made-up certificate. Only for test machines.'; exit 1 }
. "$PSScriptRoot\common.ps1"
$feed = "$env:TEMP\feed"; New-Item -ItemType Directory -Force $feed | Out-Null
$hosts = "$env:SystemRoot\System32\drivers\etc\hosts"; $was = [IO.File]::ReadAllText($hosts)
Set-Content "$feed\serve.py" @'
import hashlib, http.server, json, os, ssl, sys
os.chdir(sys.argv[1])
class Feed(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        host, data = self.headers["Host"], open("Dock.exe", "rb").read()
        open("log.txt", "a").write(f"{host}{self.path}\n")
        if (host, self.path) == ("api.github.com", "/repos/s-rakim/dock/releases/latest"):
            home = "https://github.com/s-rakim/dock/releases/download/v9.9.9/"
            self.reply(200, json.dumps({"tag_name": "v9.9.9", "draft": False, "prerelease": False, "assets": [
                {"name": n, "state": "uploaded", "size": len(data), "digest": "sha256:" + hashlib.sha256(data).hexdigest(), "browser_download_url": home + n}
                for n in ("Dock.exe", "Dock_ARM64.exe")]}).encode())
        elif self.path.startswith("/s-rakim/dock/releases/download/v9.9.9/"):
            self.reply(302, b"", Location="https://github.com/file") # as the real one does
        elif self.path == "/file":
            self.reply(200, data[:-1] + b"!" if os.path.exists("tamper") else data)
        else:
            self.reply(404, b"")
    def reply(self, code, body, **headers):
        self.send_response(code)
        for k, v in {**headers, "Content-Length": len(body)}.items(): self.send_header(k, str(v))
        self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
server = http.server.ThreadingHTTPServer(("127.0.0.1", 443), Feed)
tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); tls.load_cert_chain("cert.pem", "key.pem")
server.socket = tls.wrap_socket(server.socket, server_side=True)
server.serve_forever()
'@ -Encoding ascii
function Offer($n) { [IO.File]::WriteAllBytes("$feed\Dock.exe", [IO.File]::ReadAllBytes($Exe) + (New-Object byte[] $n)); (Get-FileHash "$feed\Dock.exe").Hash }
function Has($hash) { try { (Get-FileHash $installed).Hash -eq $hash } catch { $false } } # there may be none for a moment
function Said { Js 'document.querySelector(".content-body").textContent' }
function Settings { [U]::FindWindow('DockSettings', [NullString]::Value) }

$openssl = "$env:ProgramFiles\Git\usr\bin\openssl.exe"
$p = Start-Process $openssl -ArgumentList "req -x509 -newkey rsa:2048 -nodes -keyout `"$feed\key.pem`" -out `"$feed\cert.pem`" -days 2 -subj /CN=github.com -addext subjectAltName=DNS:github.com,DNS:api.github.com" -PassThru -WindowStyle Hidden; $p.WaitForExit(20000) | Out-Null
$cert = Import-Certificate "$feed\cert.pem" -CertStoreLocation Cert:\LocalMachine\Root
$server = Start-Process python -ArgumentList "`"$feed\serve.py`" `"$feed`"" -PassThru -WindowStyle Hidden -RedirectStandardError "$feed\error.txt"
try {
  [IO.File]::WriteAllText($hosts, "$was`r`n127.0.0.1 github.com`r`n127.0.0.1 api.github.com`r`n")
  Remove-Item "$env:APPDATA\Dock", "$env:LOCALAPPDATA\Dock" -Recurse -Force -ErrorAction SilentlyContinue
  Listen
  $first = Offer 1000
  Start-Process $Exe; Wait { Alive } 15000 | Out-Null; Away

  'With the button'
  Start-Process $installed -ArgumentList '--settings', 'page:general'
  Check 'the settings open' (Attach)
  Js 'press("nav button", "General")' | Out-Null; Start-Sleep -m 500
  Js 'press(".push", "Check for Updates")' | Out-Null
  Check 'a new version is found' (Wait { (Said) -match 'Update to 9\.9\.9' } 15000); Shot 'found'
  Set-Content "$feed\tamper" 1; $before = (Docks)[0].ProcessId; $mine = (Get-FileHash $installed).Hash
  Js 'press(".push", "Update to")' | Out-Null
  Check 'a download that was tampered with is refused' ((Wait { (Said) -match 'work' } 20000) -and (Has $mine) -and (Docks)[0].ProcessId -eq $before)
  Remove-Item "$feed\tamper"
  Js 'press(".push", "Check for Updates")' | Out-Null; Wait { (Said) -match 'Update to 9\.9\.9' } 15000 | Out-Null
  $window = Settings
  Js 'press(".push", "Update to")' | Out-Null
  Check 'a sound one is put in place' (Wait { Has $first } 20000)
  Check 'and takes over' (Wait { (Alive) -and (Docks)[0].ProcessId -ne $before } 15000)
  Check 'and the settings come back' (Wait { (Settings) -ne 0 -and (Settings) -ne $window -and [U]::IsWindowVisible((Settings)) } 20000)
  Check 'on the page they were on' ((Attach) -and (Wait { (Said) -match 'Check for Updates' } 10000)); Start-Sleep 1; Shot 'updated'
  [U]::PostMessage((Settings), 0x10, 0, 0) | Out-Null

  'By itself'
  # It looks a minute and a half after starting, and waits for three minutes
  # without anyone at the mouse.
  Away; $second = Offer 2000; $before = (Docks)[0].ProcessId; $t = [Diagnostics.Stopwatch]::StartNew()
  Check 'the next version arrives' (Wait { Test-Path "$env:LOCALAPPDATA\Dock\Update\Dock.exe" } 120000)
  Check 'but not while someone may be working' ((Docks)[0].ProcessId -eq $before -and (Has $first))
  Check 'and is put in place once they are gone' (Wait { Start-Sleep 1; Has $second } 150000)
  Check 'and takes over' (Wait { (Alive) -and (Docks)[0].ProcessId -ne $before } 15000)
  "    after $([int]$t.Elapsed.TotalSeconds) seconds"; Shot 'by-itself'
} finally {
  [IO.File]::WriteAllText($hosts, $was); Stop-Process $server -Force -ErrorAction SilentlyContinue; $cert | Remove-Item; Remove-Item $policy -Force
  Get-Content "$feed\log.txt", "$feed\error.txt" -ErrorAction SilentlyContinue | select -Last 12 | % { "    $_" }
}
Run $installed '--uninstall'
Finish
