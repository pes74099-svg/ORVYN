# Smoke-test an installed ORVYN.exe with an isolated profile (no real user data).
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools/installed-smoke.ps1
param(
  [string]$Exe = "$env:LOCALAPPDATA\Programs\ORVYN\ORVYN.exe",
  [int]$Port = 9340
)
$ErrorActionPreference = "Stop"
$games = @("RDR2","GTA5","Cyberpunk2077","witcher3","eldenring","Starfield","bg3","HogwartsLegacy","HalfSwordUE5-Win64-Shipping")
if (Get-Process -Name $games -ErrorAction SilentlyContinue) { throw "game running; installed smoke paused" }
if (-not (Test-Path $Exe)) { throw "missing $Exe" }
. "$PSScriptRoot\lib\orvyn-test.ps1"
$qa = "D:\build\qa"
$appdata = Join-Path $qa "smoke-appdata"
$local = Join-Path $qa "smoke-localappdata"
Remove-Item (Join-Path $appdata "Orvyn") -Recurse -Force -ErrorAction SilentlyContinue
$p = Start-OrvynTest -Exe $Exe -Profile "qa-smoke" -Port $Port -AppData $appdata -LocalAppData $local
try {
  if ((Wait-OrvynCdp $Port 45000) -lt 0) { throw "CDP did not start" }
  Start-Sleep -Seconds 2
  $env:ORVYN_CDP_PORT = "$Port"
  & node "$PSScriptRoot\smoke-test.js"
  $code = $LASTEXITCODE
  Remove-Item Env:\ORVYN_CDP_PORT -ErrorAction SilentlyContinue
  $store = Join-Path $appdata "Orvyn\store.json"
  $storeOk = Test-Path $store
  $session = Join-Path $appdata "Orvyn\session.json"
  $result = [pscustomobject]@{ Exe=$Exe; SmokeExit=$code; StoreCreated=$storeOk; SessionFile=(Test-Path $session); Profile=$appdata }
  $result | ConvertTo-Json | Out-File (Join-Path $qa "installed-smoke.json") -Encoding UTF8
  $result | Format-List
  if (-not $storeOk) { throw "store.json was not created" }
} finally {
  Remove-Item Env:\ORVYN_CDP_PORT -ErrorAction SilentlyContinue
  Stop-OrvynTest $p
}
exit $code
