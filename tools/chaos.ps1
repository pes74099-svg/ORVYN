# ORVYN chaos test: isolated instance + random UI actions, invariant checks.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools/chaos.ps1 -Minutes 120
param(
  [int]$Minutes = 120,
  [string]$Exe = "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe",
  [int]$Port = 9336,
  [string]$Out = "C:\orbit\qa\chaos-summary.json"
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Assert-NoGame "chaos"
$qa = "D:\build\qa"
$log = Join-Path $qa "chaos.jsonl"
$p = Start-OrvynTest -Exe $Exe -Profile "qa-chaos" -Port $Port -AppData (Join-Path $qa "chaos-appdata") -LocalAppData (Join-Path $qa "chaos-localappdata")
$samples = @()
try {
  $cdp = Wait-OrvynCdp $Port 45000
  if ($cdp -lt 0) { throw "CDP did not start" }
  Start-Sleep -Milliseconds 700
  $node = Start-Process -FilePath "node" -ArgumentList @("$PSScriptRoot\chaos.js","--port","$Port","--minutes","$Minutes","--log",$log) -PassThru -NoNewWindow
  $sw=[Diagnostics.Stopwatch]::StartNew()
  while (-not $node.HasExited -and $sw.Elapsed.TotalMinutes -lt ($Minutes + 5)) {
    Start-Sleep -Seconds 30
    $node.Refresh()
    if ($node.HasExited) { break }
    if ($p.HasExited) { Write-Warning "ORVYN died during chaos"; break }
    $m = Measure-OrvynGroup $p.Id 1
    $samples += [pscustomobject]@{ Minute=[math]::Round($sw.Elapsed.TotalMinutes,1); MemoryMB=$m.MemoryMB; Handles=$m.Handles }
    Write-Output ("min {0}: {1} MB, {2} handles" -f [math]::Round($sw.Elapsed.TotalMinutes,1), $m.MemoryMB, $m.Handles)
  }
  if (-not $node.HasExited) { taskkill /PID $node.Id /T /F 2>$null | Out-Null }
  $node.WaitForExit(10000) | Out-Null
  $node.Refresh()
  $code = $node.ExitCode
  $first = $samples | Select-Object -First 1
  $last = $samples | Select-Object -Last 1
  $growth = if ($first -and $last -and $first.MemoryMB -gt 0) { [math]::Round(($last.MemoryMB-$first.MemoryMB)/$first.MemoryMB*100,1) } else { 0 }
  $summary = [pscustomobject]@{
    Minutes=$Minutes; ExitCode=$code; OrvynAlive=(-not $p.HasExited); Samples=$samples.Count
    MemoryFirstMB=$first.MemoryMB; MemoryLastMB=$last.MemoryMB; MemoryGrowthPct=$growth
    HandlesFirst=$first.Handles; HandlesLast=$last.Handles; Log=$log
  }
  $summary | ConvertTo-Json -Depth 4 | Out-File $Out -Encoding UTF8
  $summary | Format-List
  exit $code
} finally {
  Stop-OrvynTest $p
}
