# ORVYN perf-suite: startup, memory by process roles, idle CPU, handles, frame rate.
# Compares ORVYN with installed Chrome and Firefox using isolated temporary profiles.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools/perf-suite.ps1
param(
  [string]$Exe = "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe",
  [string]$Out = "C:\orbit\qa\perf-baseline.json",
  [int]$IdleSeconds = 5
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Assert-NoGame "perf-suite"
$root = "C:\orbit"
$qa = "D:\build\qa"
$chrome = "C:\Program Files\Google\Chrome\Application\chrome.exe"
$firefox = "C:\Program Files\Mozilla Firefox\firefox.exe"
$cores = [Environment]::ProcessorCount

function Get-Tree([int]$rootPid) {
  $all = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue
  $kids = @{}
  foreach ($p in $all) {
    $pp = [int]$p.ParentProcessId
    if (-not $kids.ContainsKey($pp)) { $kids[$pp] = @() }
    $kids[$pp] += $p
  }
  $out = @(); $queue = [Collections.Queue]::new(); $queue.Enqueue($rootPid)
  while ($queue.Count -gt 0) {
    $id = [int]$queue.Dequeue()
    $proc = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($proc) { $out += $proc }
    if ($kids.ContainsKey($id)) { foreach ($k in $kids[$id]) { $queue.Enqueue([int]$k.ProcessId) } }
  }
  return $out
}

function Measure-Group([int]$rootPid, [int]$seconds) {
  $procs = Get-Tree $rootPid
  $mem = ($procs | Measure-Object WorkingSet64 -Sum).Sum / 1MB
  $handles = ($procs | Measure-Object HandleCount -Sum).Sum
  $cpu0 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  Start-Sleep -Seconds $seconds
  $procs = Get-Tree $rootPid
  $cpu1 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  $cpuPct = [math]::Round((($cpu1 - $cpu0) / ($seconds * 1000.0 * $cores)) * 100, 2)
  [pscustomobject]@{
    Processes = $procs.Count
    MemoryMB = [math]::Round($mem, 1)
    Handles = $handles
    IdleCpuPct = $cpuPct
  }
}

function Wait-Window($p, [int]$timeoutMs = 30000) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    $p.Refresh()
    if ($p.HasExited) { throw "process exited: $($p.ExitCode)" }
    if ($p.MainWindowHandle -ne [IntPtr]::Zero) { return $sw.ElapsedMilliseconds }
    # Chrome's window can belong to a child process, not the launcher PID.
    $win = Get-Tree $p.Id | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } | Select-Object -First 1
    if ($win) { return $sw.ElapsedMilliseconds }
    Start-Sleep -Milliseconds 200
  }
  return -1
}

function Wait-Cdp([int]$port, [int]$timeoutMs = 30000) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
    try { $null = Invoke-RestMethod "http://127.0.0.1:$port/json/version" -TimeoutSec 1; return $sw.ElapsedMilliseconds } catch {}
    Start-Sleep -Milliseconds 100
  }
  return -1
}

function Frame-Fps([int]$port) {
  try {
    $targets = Invoke-RestMethod "http://127.0.0.1:$port/json/list" -TimeoutSec 2
    $ui = $targets | Where-Object { $_.type -eq "page" } | Select-Object -First 1
    if (-not $ui) { return $null }
    $js = @'
(async () => new Promise((resolve) => {
  let n = 0; const t0 = performance.now(); let worst = 0; let last = t0;
  function f(t) { n++; worst = Math.max(worst, t - last); last = t;
    if (t - t0 < 1000) requestAnimationFrame(f);
    else resolve({ fps: Math.round(n * 1000 / (t - t0) * 10) / 10, worstFrameMs: Math.round(worst * 10) / 10 });
  } requestAnimationFrame(f);
}))()
'@
    $env:ORVYN_CDP_PORT = "$port"
    $raw = node (Join-Path $root "tools\ui-eval.js") $js 2>$null
    Remove-Item Env:\ORVYN_CDP_PORT -ErrorAction SilentlyContinue
    if ($raw) { return $raw | ConvertFrom-Json } else { return $null }
  } catch { return $null }
}

function Test-Orvyn {
  $appdata = Join-Path $qa "perf-appdata"; $local = Join-Path $qa "perf-localappdata"
  New-Item -ItemType Directory -Force $appdata, $local | Out-Null
  if (-not (Test-Path $Exe)) { throw "missing $Exe" }
  $loader = Join-Path (Split-Path $Exe) "WebView2Loader.dll"
  if (-not (Test-Path $loader)) { Copy-Item (Join-Path $root "rustbrowser-setup\WebView2Loader.dll") $loader -Force }
  Get-CimInstance Win32_Process -Filter "Name='orvyn.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -match "--profile\s+qa-perf" } | ForEach-Object { taskkill /PID $_.ProcessId /T /F 2>$null | Out-Null }
  $oldA=$env:APPDATA; $oldL=$env:LOCALAPPDATA; $oldP=$env:ORVYN_CDP_PORT
  $env:APPDATA=$appdata; $env:LOCALAPPDATA=$local; $env:ORVYN_CDP_PORT="9334"
  try { $p = Start-Process -FilePath $Exe -ArgumentList @("--profile","qa-perf") -PassThru } finally {
    $env:APPDATA=$oldA; $env:LOCALAPPDATA=$oldL; $env:ORVYN_CDP_PORT=$oldP
  }
  try {
    $winMs = Wait-Window $p 30000
    $cdpMs = Wait-Cdp 9334 30000
    Start-Sleep -Milliseconds 800
    $idle = Measure-Group $p.Id $IdleSeconds
    $fps = Frame-Fps 9334
    # 10 tabs via CDP
    for ($i=0; $i -lt 10; $i++) {
      try {
        $targets = Invoke-RestMethod "http://127.0.0.1:9334/json/list" -TimeoutSec 2
        $ui = $targets | Where-Object { $_.type -eq "page" } | Select-Object -First 1
        if ($ui) {
          $ws = [Net.WebSockets.ClientWebSocket]::new()
          $ws.ConnectAsync([Uri]$ui.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait(2000) | Out-Null
          $msg = '{"id":1,"method":"Runtime.evaluate","params":{"expression":"window.chrome.webview.postMessage(JSON.stringify({cmd:\"newTab\",url:\"about:blank\"}));true","returnByValue":true}}'
          $bytes = [Text.Encoding]::UTF8.GetBytes($msg)
          $ws.SendAsync([ArraySegment[byte]]::new($bytes), [Net.WebSockets.WebSocketMessageType]::Text, $true, [Threading.CancellationToken]::None).Wait(2000) | Out-Null
          $ws.Dispose()
        }
      } catch {}
      Start-Sleep -Milliseconds 350
    }
    Start-Sleep -Seconds 2
    $ten = Measure-Group $p.Id 3
    return [pscustomobject]@{
      Browser="ORVYN"; WindowMs=$winMs; CdpMs=$cdpMs; MemoryMB=$idle.MemoryMB; Handles=$idle.Handles
      IdleCpuPct=$idle.IdleCpuPct; Fps=$fps.fps; WorstFrameMs=$fps.worstFrameMs; Processes=$idle.Processes
      Memory10TabsMB=$ten.MemoryMB; Handles10Tabs=$ten.Handles
    }
  } finally { if (-not $p.HasExited) { taskkill /PID $p.Id /T /F 2>$null | Out-Null }; Start-Sleep -Milliseconds 500 }
}

function Test-Chrome {
  $profile = Join-Path $qa "chrome-profile"
  Remove-Item $profile -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $profile | Out-Null
  $args = @("--user-data-dir=$profile","--no-first-run","--no-default-browser-check","--disable-sync","--remote-debugging-port=9335","about:blank")
  $sw=[Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $chrome -ArgumentList $args -PassThru
  try {
    $winMs = Wait-Window $p 30000
    $cdpMs = Wait-Cdp 9335 30000
    Start-Sleep -Milliseconds 800
    $idle = Measure-Group $p.Id $IdleSeconds
    for ($i=0; $i -lt 10; $i++) { try { Invoke-RestMethod "http://127.0.0.1:9335/json/new?about:blank" -Method Put -TimeoutSec 2 | Out-Null } catch {}; Start-Sleep -Milliseconds 250 }
    Start-Sleep -Seconds 2
    $ten = Measure-Group $p.Id 3
    return [pscustomobject]@{
      Browser="Chrome"; WindowMs=$winMs; CdpMs=$cdpMs; MemoryMB=$idle.MemoryMB; Handles=$idle.Handles
      IdleCpuPct=$idle.IdleCpuPct; Fps=$null; WorstFrameMs=$null; Processes=$idle.Processes
      Memory10TabsMB=$ten.MemoryMB; Handles10Tabs=$ten.Handles
    }
  } finally {
    if (-not $p.HasExited) { taskkill /PID $p.Id /T /F 2>$null | Out-Null }
    Start-Sleep -Milliseconds 800
    Remove-Item $profile -Recurse -Force -ErrorAction SilentlyContinue
  }
}

function Test-Firefox {
  $profile = Join-Path $qa "firefox-profile"
  Remove-Item $profile -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $profile | Out-Null
  $p = Start-Process -FilePath $firefox -ArgumentList @("-profile", $profile, "-no-remote", "about:blank") -PassThru
  try {
    $winMs = Wait-Window $p 40000
    Start-Sleep -Seconds 2
    $idle = Measure-Group $p.Id $IdleSeconds
    for ($i=0; $i -lt 10; $i++) { Start-Process -FilePath $firefox -ArgumentList @("-profile", $profile, "-no-remote", "-new-tab", "about:blank") | Out-Null; Start-Sleep -Milliseconds 400 }
    Start-Sleep -Seconds 2
    $ten = Measure-Group $p.Id 3
    return [pscustomobject]@{
      Browser="Firefox"; WindowMs=$winMs; CdpMs=$null; MemoryMB=$idle.MemoryMB; Handles=$idle.Handles
      IdleCpuPct=$idle.IdleCpuPct; Fps=$null; WorstFrameMs=$null; Processes=$idle.Processes
      Memory10TabsMB=$ten.MemoryMB; Handles10Tabs=$ten.Handles
    }
  } finally {
    # Only this isolated profile's process tree; never the user's Firefox.
    if (-not $p.HasExited) { taskkill /PID $p.Id /T /F 2>$null | Out-Null }
    Start-Sleep -Milliseconds 1200
    Remove-Item $profile -Recurse -Force -ErrorAction SilentlyContinue
  }
}

New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
$rows = @()
foreach ($fn in @("Test-Orvyn","Test-Chrome","Test-Firefox")) {
  try { $rows += & $fn; Write-Output "$fn done" } catch { Write-Output "$fn FAILED: $_" }
}
$rows | ConvertTo-Json -Depth 4 | Out-File $Out -Encoding UTF8
$rows | Format-Table Browser,WindowMs,MemoryMB,IdleCpuPct,Handles,Fps,Memory10TabsMB,Processes -AutoSize
Write-Output "Saved $Out"
