$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Assert-NoGame "quit-check"
$qa = "D:\build\qa"
$p = Start-OrvynTest -Exe "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe" -Profile "qa-quit" -Port 9343 -AppData (Join-Path $qa "quit-appdata") -LocalAppData (Join-Path $qa "quit-localappdata")
try {
  if ((Wait-OrvynCdp 9343 45000) -lt 0) { throw "CDP did not start" }
  Start-Sleep -Seconds 2
  $dialogsBefore = @([OrvynQA.OrvynQaWin32]::FindByTitle("Fail Fast")).Count
  node "$PSScriptRoot\quit-check.js" --port 9343
  if ($LASTEXITCODE -ne 0) { throw "quit command failed" }
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $exited = $false
  $dialogs = 0
  while ($sw.ElapsedMilliseconds -lt 12000) {
    if ($p.HasExited) { $exited = $true; break }
    $dialogs += @([OrvynQA.OrvynQaWin32]::FindByTitle("Fail Fast")).Count
    Start-Sleep -Milliseconds 100
  }
  $p.Refresh()
  $neededKill = -not $p.HasExited
  $result = [ordered]@{
    path = "UserEvent::Quit (UI button)"
    exited = $exited
    exitMs = [int]$sw.ElapsedMilliseconds
    neededKill = $neededKill
    failFastDialogs = $dialogs
    dialogsBefore = $dialogsBefore
  }
  $result | ConvertTo-Json
  if (-not $exited -or $dialogs -gt $dialogsBefore) { exit 1 }
  exit 0
} finally {
  # No forced kill on success: the test is specifically about graceful exit.
  if (-not $p.HasExited) { Stop-OrvynTest $p }
}
