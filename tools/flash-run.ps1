$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Assert-NoGame "flash-run"
$qa = "D:\build\qa"
$p = Start-OrvynTest -Exe "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe" -Profile "qa-flash" -Port 9341 -AppData (Join-Path $qa "flash-appdata") -LocalAppData (Join-Path $qa "flash-localappdata")
try {
  if ((Wait-OrvynCdp 9341 45000) -lt 0) { throw "CDP did not start" }
  Start-Sleep -Seconds 2
  powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\flash-test.ps1" -Seconds 3 -OutDir (Join-Path $qa "flash")
  exit $LASTEXITCODE
} finally {
  Stop-OrvynTest $p
}
