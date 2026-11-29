# ORVYN leak check: 100 tab cycles, memory/handle growth threshold 10%.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools/leak-check.ps1 -Cycles 100
param(
  [int]$Cycles = 100,
  [string]$Exe = "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe",
  [int]$Port = 9337,
  [string]$Out = "C:\orbit\qa\leak-check.json"
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Assert-NoGame "leak-check"
$qa = "D:\build\qa"
$p = Start-OrvynTest -Exe $Exe -Profile "qa-leak" -Port $Port -AppData (Join-Path $qa "leak-appdata") -LocalAppData (Join-Path $qa "leak-localappdata")
try {
  if ((Wait-OrvynCdp $Port 45000) -lt 0) { throw "CDP did not start" }
  Start-Sleep -Seconds 3
  $before = Measure-OrvynGroup $p.Id 4
  $node = Start-Process -FilePath "node" -ArgumentList @("$PSScriptRoot\leak-check.js","--port","$Port","--cycles","$Cycles") -PassThru -NoNewWindow -Wait
  $node.Refresh()
  Start-Sleep -Seconds 4
  $after = Measure-OrvynGroup $p.Id 4
  $memPct = if ($before.MemoryMB -gt 0) { [math]::Round(($after.MemoryMB-$before.MemoryMB)/$before.MemoryMB*100,1) } else { 0 }
  $hPct = if ($before.Handles -gt 0) { [math]::Round(($after.Handles-$before.Handles)/$before.Handles*100,1) } else { 0 }
  $summary = [pscustomobject]@{
    Cycles=$Cycles; ExitCode=$node.ExitCode; MemoryBeforeMB=$before.MemoryMB; MemoryAfterMB=$after.MemoryMB; MemoryGrowthPct=$memPct
    HandlesBefore=$before.Handles; HandlesAfter=$after.Handles; HandlesGrowthPct=$hPct
    Pass=($node.ExitCode -eq 0 -and $memPct -le 10 -and $hPct -le 10)
  }
  $summary | ConvertTo-Json -Depth 4 | Out-File $Out -Encoding UTF8
  $summary | Format-List
  if (-not $summary.Pass) { exit 1 }
} finally {
  Stop-OrvynTest $p
}
