$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Assert-NoGame "newtab-bench"
$qa = "D:\build\qa"
$p = Start-OrvynTest -Exe "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe" -Profile "qa-bench" -Port 9342 -AppData (Join-Path $qa "bench-appdata") -LocalAppData (Join-Path $qa "bench-localappdata")
try {
  if ((Wait-OrvynCdp 9342 45000) -lt 0) { throw "CDP did not start" }
  Start-Sleep -Seconds 2
  node "$PSScriptRoot\newtab-bench.js" --port 9342 --count 10
  exit $LASTEXITCODE
} finally {
  Stop-OrvynTest $p
}
