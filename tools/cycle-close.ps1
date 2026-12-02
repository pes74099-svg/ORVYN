# ORVYN: циклы запуск/закрытие для проверки стабильности (Этап 1.1).
#
# Окно запускается свёрнутым (SW_SHOWMINNOACTIVE), поэтому тест не забирает
# фокус у игры/другой программы. Закрытие — штатное WM_CLOSE; если окно не
# вышло за отведённое время, процесс завершается принудительно (только свой PID)
# и это отдельно отмечается в логе.
#
# Использование:
#   powershell -File tools/cycle-close.ps1 -Cycles 50
#   powershell -File tools/cycle-close.ps1 -Cycles 10 -Mode kill
#
# Лог: D:\build\qa\cycles.log (JSONL, по строке на цикл + summary).

param(
  [int]$Cycles = 50,
  [ValidateSet("graceful", "kill")][string]$Mode = "graceful",
  [string]$Log = "D:\build\qa\cycles.log",
  [int]$SettleMs = 1200,
  [int]$LaunchTimeoutMs = 30000,
  [int]$CloseTimeoutMs = 20000
)

$ErrorActionPreference = "Stop"
$Helper = "D:\build\perf\bin\PerfInput.exe"
$Sandbox = "D:\build\sandbox"
$Bin = Join-Path $Sandbox "bin\ORVYN.exe"
$Data = Join-Path $Sandbox "data"

foreach ($p in @($Helper, $Bin)) {
  if (-not (Test-Path $p)) { throw "не найдено: $p" }
}
New-Item -ItemType Directory -Force (Split-Path $Log) | Out-Null

# Изолированные данные: %APPDATA%\Orvyn и установленная копия не затрагиваются.
$env:ORVYN_DATA_DIR = $Data
$env:APPDATA = Join-Path $Sandbox "appdata"
$env:LOCALAPPDATA = Join-Path $Sandbox "localappdata"
Remove-Item Env:\ORVYN_CDP_PORT -ErrorAction SilentlyContinue
Remove-Item Env:\ORBIT_CDP_PORT -ErrorAction SilentlyContinue

function Write-Log($obj) {
  ($obj | ConvertTo-Json -Compress) | Add-Content -Path $Log -Encoding UTF8
}

function Get-Ctfmon {
  $p = Get-Process ctfmon -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($p) { return $p.Id } else { return 0 }
}

$started = Get-Date
$ok = 0; $forced = 0; $failed = 0
$ctf0 = Get-Ctfmon
Write-Log @{ event = "start"; mode = $Mode; cycles = $Cycles; ctfmon = $ctf0; at = $started.ToString("o") }

for ($i = 1; $i -le $Cycles; $i++) {
  $t0 = Get-Date
  $rec = @{ event = "cycle"; i = $i; mode = $Mode }

  # Свой PID до запуска: на случай, если инстанс уже висит и не даст профиль.
  $p = Start-Process -FilePath $Bin -ArgumentList @("--profile", "sandbox") `
    -WorkingDirectory (Split-Path $Bin) -WindowStyle Minimized -PassThru
  $rec.pid = $p.Id

  $win = $null
  while (((Get-Date) - $t0).TotalMilliseconds -lt $LaunchTimeoutMs) {
    $win = (& $Helper window $p.Id | ConvertFrom-Json)
    if ($win.ok) { break }
    if ($p.HasExited) { break }
    Start-Sleep -Milliseconds 100
  }
  $rec.launchMs = [int]((Get-Date) - $t0).TotalMilliseconds

  if (-not $win.ok) {
    $rec.ok = $false
    $rec.error = if ($p.HasExited) { "exited before window" } else { "no window" }
    $failed++
    Write-Log $rec
    if (-not $p.HasExited) { taskkill /PID $p.Id /T /F 2>$null | Out-Null }
    continue
  }

  $rec.title = $win.title
  Start-Sleep -Milliseconds $SettleMs
  $ctfBefore = Get-Ctfmon

  if ($Mode -eq "kill") {
    # Сценарий принудительного завершения: только свой PID и его дерево.
    taskkill /PID $p.Id /T /F 2>$null | Out-Null
    $rec.killed = $true
  } else {
    & $Helper close $p.Id | Out-Null
  }

  $exited = $p.WaitForExit($CloseTimeoutMs)
  if (-not $exited) {
    taskkill /PID $p.Id /T /F 2>$null | Out-Null
    $p.WaitForExit(5000) | Out-Null
    $forced++
    $rec.forced = $true
  } else {
    $ok++
  }

  Start-Sleep -Milliseconds 400
  $ctfAfter = Get-Ctfmon
  $rec.exitMs = [int]((Get-Date) - $t0).TotalMilliseconds
  $rec.ok = $true
  $rec.ctfBefore = $ctfBefore
  $rec.ctfAfter = $ctfAfter
  $rec.ctfChanged = ($ctfBefore -ne $ctfAfter)
  if ($rec.ctfChanged) { $rec.warning = "ctfmon PID changed" }
  Write-Log $rec
  Write-Host ("{0}/{1} pid={2} launch={3}ms exit={4}ms ctfmon={5}{6}" -f `
    $i, $Cycles, $rec.pid, $rec.launchMs, $rec.exitMs, $ctfAfter, $(if ($rec.ctfChanged) { " CHANGED" } else { "" }))
}

$summary = @{
  event = "summary"; mode = $Mode; cycles = $Cycles; ok = $ok; forced = $forced; failed = $failed
  ctfmonStart = $ctf0; ctfmonEnd = (Get-Ctfmon)
  seconds = [int]((Get-Date) - $started).TotalSeconds
}
Write-Log $summary
$summary | ConvertTo-Json -Compress
