# Shared isolated ORVYN test-instance helpers.
$ErrorActionPreference = "Stop"

if (-not ("OrvynQA.OrvynQaWin32" -as [type])) {
  Add-Type -Name OrvynQaWin32 -Namespace OrvynQA -MemberDefinition @"
public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
[DllImport("user32.dll")]
public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern int GetWindowText(IntPtr hWnd, System.Text.StringBuilder text, int count);
[DllImport("user32.dll")]
public static extern bool IsWindowVisible(IntPtr hWnd);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr SendMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
[DllImport("user32.dll")]
public static extern bool SetForegroundWindow(IntPtr hWnd);
public static IntPtr[] FindByTitle(string needle) {
  var list = new System.Collections.Generic.List<IntPtr>();
  EnumWindows(delegate(IntPtr h, IntPtr l) {
    var sb = new System.Text.StringBuilder(512);
    GetWindowText(h, sb, 512);
    if (IsWindowVisible(h) && sb.ToString().IndexOf(needle, System.StringComparison.OrdinalIgnoreCase) >= 0) list.Add(h);
    return true;
  }, IntPtr.Zero);
  return list.ToArray();
}
"@
}

function Assert-NoGame([string]$what = "GUI test") {
  $games = @(
    "RDR2", "GTA5", "Cyberpunk2077", "witcher3", "eldenring", "Starfield",
    "bg3", "HogwartsLegacy", "HalfSwordUE5-Win64-Shipping"
  )
  $running = @(Get-Process -Name $games -ErrorAction SilentlyContinue)
  if ($running.Count -gt 0) {
    $names = ($running | Select-Object -ExpandProperty ProcessName -Unique) -join ", "
    throw "game running ($names): $what paused so the game is not disturbed"
  }
}

function Close-OrvynGracefully($p) {
  if (-not $p -or $p.HasExited) { return }
  try {
    $p.Refresh()
    if ($p.MainWindowHandle -ne [IntPtr]::Zero) {
      [void][OrvynQA.OrvynQaWin32]::SendMessage($p.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
      $p.WaitForExit(5000) | Out-Null
    }
  } catch {}
  if (-not $p.HasExited) { taskkill /PID $p.Id /T /F 2>$null | Out-Null }
}

function Close-FailFastDialogs {
  # ctfmon.exe Fail Fast окна перекрывают capture. Закрываем только их:
  # WM_CLOSE, при необходимости Enter на самой диалоговой кнопке OK.
  Add-Type -AssemblyName System.Windows.Forms -ErrorAction SilentlyContinue
  foreach ($h in [OrvynQA.OrvynQaWin32]::FindByTitle("Fail Fast")) {
    try { [void][OrvynQA.OrvynQaWin32]::SendMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) } catch {}
    Start-Sleep -Milliseconds 150
    if ([OrvynQA.OrvynQaWin32]::FindByTitle("Fail Fast").Count -gt 0) {
      try {
        [void][OrvynQA.OrvynQaWin32]::SetForegroundWindow($h)
        Start-Sleep -Milliseconds 80
        [System.Windows.Forms.SendKeys]::SendWait("{ENTER}")
      } catch {}
    }
  }
}

function Start-OrvynTest {
  param([string]$Exe, [string]$Profile, [int]$Port, [string]$AppData, [string]$LocalAppData)
  if (-not (Test-Path $Exe)) { throw "missing $Exe" }
  $loader = Join-Path (Split-Path $Exe) "WebView2Loader.dll"
  if (-not (Test-Path $loader)) { Copy-Item "C:\orbit\rustbrowser-setup\WebView2Loader.dll" $loader -Force }
  Get-CimInstance Win32_Process -Filter "Name='orvyn.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -match "--profile\s+$([regex]::Escape($Profile))" } |
    ForEach-Object { Close-OrvynGracefully (Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue) }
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
  Close-OrvynGracefully $p
  Start-Sleep -Milliseconds 700
  Close-FailFastDialogs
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
