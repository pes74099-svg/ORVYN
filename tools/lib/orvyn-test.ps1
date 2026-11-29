# Shared isolated ORVYN test-instance helpers.
$ErrorActionPreference = "Stop"

function Start-OrvynTest {
  param([string]$Exe, [string]$Profile, [int]$Port, [string]$AppData, [string]$LocalAppData)
  if (-not (Test-Path $Exe)) { throw "missing $Exe" }
  $loader = Join-Path (Split-Path $Exe) "WebView2Loader.dll"
  if (-not (Test-Path $loader)) { Copy-Item "C:\orbit\rustbrowser-setup\WebView2Loader.dll" $loader -Force }
  Get-CimInstance Win32_Process -Filter "Name='orvyn.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -match "--profile\s+$([regex]::Escape($Profile))" } |
    ForEach-Object { taskkill /PID $_.ProcessId /T /F 2>$null | Out-Null }
  New-Item -ItemType Directory -Force $AppData, $LocalAppData | Out-Null
  # Clean isolated profile: a stale recovery banner or panel state from a
  # previous killed run would make the first click toggle instead of open.
  Remove-Item (Join-Path $AppData "Orvyn") -Recurse -Force -ErrorAction SilentlyContinue
  $oldA=$env:APPDATA; $oldL=$env:LOCALAPPDATA; $oldP=$env:ORVYN_CDP_PORT
  $env:APPDATA=$AppData; $env:LOCALAPPDATA=$LocalAppData; $env:ORVYN_CDP_PORT="$Port"
  try { $p = Start-Process -FilePath $Exe -ArgumentList @("--profile",$Profile) -PassThru } finally {
    $env:APPDATA=$oldA; $env:LOCALAPPDATA=$oldL; $env:ORVYN_CDP_PORT=$oldP
  }
  return $p
}

function Stop-OrvynTest($p) {
  if ($p -and -not $p.HasExited) { taskkill /PID $p.Id /T /F 2>$null | Out-Null }
  Start-Sleep -Milliseconds 700
}

function Wait-OrvynCdp([int]$Port, [int]$TimeoutMs = 45000) {
  $sw=[Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
    try { $null = Invoke-RestMethod "http://127.0.0.1:$Port/json/version" -TimeoutSec 1; return $sw.ElapsedMilliseconds } catch {}
    Start-Sleep -Milliseconds 150
  }
  return -1
}

function Get-ProcessTree([int]$RootPid) {
  $all = Get-CimInstance Win32_Process -ErrorAction SilentlyContinue
  $kids = @{}
  foreach ($p in $all) { $pp=[int]$p.ParentProcessId; if (-not $kids.ContainsKey($pp)) { $kids[$pp]=@() }; $kids[$pp] += $p }
  $out=@(); $q=[Collections.Queue]::new(); $q.Enqueue($RootPid)
  while ($q.Count -gt 0) {
    $id=[int]$q.Dequeue(); $proc=Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($proc) { $out += $proc }
    if ($kids.ContainsKey($id)) { foreach ($k in $kids[$id]) { $q.Enqueue([int]$k.ProcessId) } }
  }
  return $out
}

function Measure-OrvynGroup([int]$RootPid, [int]$Seconds = 3) {
  $procs = Get-ProcessTree $RootPid
  $mem = ($procs | Measure-Object WorkingSet64 -Sum).Sum / 1MB
  $handles = ($procs | Measure-Object HandleCount -Sum).Sum
  $cpu0 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  Start-Sleep -Seconds $Seconds
  $procs = Get-ProcessTree $RootPid
  $cpu1 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalMilliseconds } | Measure-Object -Sum).Sum
  $cores = [Environment]::ProcessorCount
  [pscustomobject]@{
    Processes=$procs.Count
    MemoryMB=[math]::Round($mem,1)
    Handles=$handles
    IdleCpuPct=[math]::Round((($cpu1-$cpu0)/($Seconds*1000.0*$cores))*100,2)
  }
}
