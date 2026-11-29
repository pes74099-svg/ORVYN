# Panel stress: 20 open/close cycles per panel + Escape/outside, isolated profile.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools/panel-test.ps1
param(
  [string]$Exe = "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe",
  [int]$Port = 9338,
  [int]$Cycles = 20
)
$ErrorActionPreference = "Stop"
$games = @("RDR2","GTA5","Cyberpunk2077","witcher3","eldenring","Starfield","bg3","HogwartsLegacy","HalfSwordUE5-Win64-Shipping")
if (Get-Process -Name $games -ErrorAction SilentlyContinue) { throw "game running; panel test paused" }
. "$PSScriptRoot\lib\orvyn-test.ps1"
$qa = "D:\build\qa"
$p = Start-OrvynTest -Exe $Exe -Profile "qa-panels" -Port $Port -AppData (Join-Path $qa "panels-appdata") -LocalAppData (Join-Path $qa "panels-localappdata")
try {
  if ((Wait-OrvynCdp $Port 45000) -lt 0) { throw "CDP did not start" }
  Start-Sleep -Seconds 2
  & node "$PSScriptRoot\panel-test.js" --port $Port --cycles $Cycles
  $code = $LASTEXITCODE
} finally {
  Stop-OrvynTest $p
}
exit $code
