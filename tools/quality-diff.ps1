# ORVYN quality-diff: 40 whole-window screenshots, baseline/current comparison.
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/quality-diff.ps1 -Mode all
#   ... -Mode baseline | capture | diff
# Isolation: separate APPDATA/LOCALAPPDATA, profile qa-master, CDP port 9333.
param(
  [ValidateSet("all","baseline","capture","diff")][string]$Mode = "all",
  [string]$Exe = "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe",
  [int]$Port = 9333,
  [double]$MaxDiffPercent = 0.5
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
# Safety: GUI capture steals foreground for a moment; never do it while a game is running.
$games = @("RDR2","GTA5","Cyberpunk2077","witcher3","eldenring","Starfield","bg3","HogwartsLegacy","HalfSwordUE5-Win64-Shipping")
$runningGames = Get-Process -Name $games -ErrorAction SilentlyContinue
if ($runningGames) {
  throw "game process running ($(($runningGames | Select-Object -ExpandProperty ProcessName -Unique) -join ', ')); GUI QA paused so the game is not disturbed"
}
$root = "C:\orbit"
$qa = "D:\build\qa"
$baseDir = Join-Path $root "qa\quality-baseline"
$curDir = Join-Path $root "qa\quality-current"
$diffDir = Join-Path $root "qa\quality-diff"
$appdata = Join-Path $qa "appdata"
$localappdata = Join-Path $qa "localappdata"

function Start-TestOrvyn {
  if (-not (Test-Path $Exe)) { throw "missing $Exe (build release first)" }
  $loader = Join-Path (Split-Path $Exe) "WebView2Loader.dll"
  if (-not (Test-Path $loader)) {
    Copy-Item (Join-Path $root "rustbrowser-setup\WebView2Loader.dll") $loader -Force
  }
  # Remove only previous QA instances (same isolated profile).
  Get-CimInstance Win32_Process -Filter "Name='orvyn.exe'" -ErrorAction SilentlyContinue |
    Where-Object { $_.CommandLine -match "--profile\s+qa-master" } |
    ForEach-Object { Close-OrvynGracefully (Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue) }
  New-Item -ItemType Directory -Force $appdata, $localappdata | Out-Null
  # Deterministic screenshots: no crash marker / recovery banner from a previous QA kill.
  Remove-Item (Join-Path $appdata "Orvyn") -Recurse -Force -ErrorAction SilentlyContinue
  $oldApp = $env:APPDATA; $oldLocal = $env:LOCALAPPDATA; $oldPort = $env:ORVYN_CDP_PORT
  $env:APPDATA = $appdata; $env:LOCALAPPDATA = $localappdata; $env:ORVYN_CDP_PORT = "$Port"
  try {
    $p = Start-Process -FilePath $Exe -ArgumentList @("--profile","qa-master") -PassThru
  } finally {
    $env:APPDATA = $oldApp; $env:LOCALAPPDATA = $oldLocal; $env:ORVYN_CDP_PORT = $oldPort
  }
  $deadline = (Get-Date).AddSeconds(45)
  while ((Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 250
    try { $null = Invoke-RestMethod "http://127.0.0.1:$Port/json/version" -TimeoutSec 1; break } catch {}
  }
  $winDeadline = (Get-Date).AddSeconds(20)
  while ((Get-Date) -lt $winDeadline) {
    $p.Refresh()
    if ($p.HasExited) { break }
    if ($p.MainWindowHandle -ne [IntPtr]::Zero) { break }
    Start-Sleep -Milliseconds 150
  }
  if ($p.HasExited) { throw "ORVYN test instance exited with $($p.ExitCode)" }
  Start-Sleep -Milliseconds 500
  return $p
}

function Stop-TestOrvyn($p) {
  Close-OrvynGracefully $p
  Start-Sleep -Milliseconds 800
  Close-FailFastDialogs
}

function Invoke-Capture([string]$out) {
  Close-FailFastDialogs
  $p = Start-TestOrvyn
  Start-Sleep -Seconds 1
  # ctfmon Fail Fast может всплыть уже после старта WebView2 и перекрыть снимок.
  Close-FailFastDialogs
  try {
    $env:ORVYN_CDP_PORT = "$Port"
    node (Join-Path $root "tools\quality-capture.js") $out
    if ($LASTEXITCODE -ne 0) { throw "quality-capture failed" }
  } finally {
    Remove-Item Env:\ORVYN_CDP_PORT -ErrorAction SilentlyContinue
    Stop-TestOrvyn $p
  }
}

function Invoke-Diff {
  if (-not (Test-Path $baseDir)) { throw "baseline missing: $baseDir" }
  if (-not (Test-Path $curDir)) { throw "current missing: $curDir" }
  New-Item -ItemType Directory -Force $diffDir | Out-Null
  Add-Type -AssemblyName System.Drawing
  Add-Type -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public class OrvynDiff {
  public static double Compare(string a, string b, string outPath, int threshold) {
    using (var src = new Bitmap(a))
    using (var dst = new Bitmap(b)) {
      int w = Math.Min(src.Width, dst.Width), h = Math.Min(src.Height, dst.Height);
      if (src.Width != dst.Width || src.Height != dst.Height) return 100.0;
      using (var sa = new Bitmap(w, h, PixelFormat.Format32bppArgb))
      using (var sb = new Bitmap(w, h, PixelFormat.Format32bppArgb))
      using (var diff = new Bitmap(w, h, PixelFormat.Format32bppArgb)) {
        using (var g = Graphics.FromImage(sa)) g.DrawImage(src, 0, 0, w, h);
        using (var g = Graphics.FromImage(sb)) g.DrawImage(dst, 0, 0, w, h);
        var ra = sa.LockBits(new Rectangle(0,0,w,h), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        var rb = sb.LockBits(new Rectangle(0,0,w,h), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        var rd = diff.LockBits(new Rectangle(0,0,w,h), ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
        byte[] ba = new byte[Math.Abs(ra.Stride) * h], bb = new byte[Math.Abs(rb.Stride) * h], bd = new byte[Math.Abs(rd.Stride) * h];
        Marshal.Copy(ra.Scan0, ba, 0, ba.Length); Marshal.Copy(rb.Scan0, bb, 0, bb.Length);
        long bad = 0;
        for (int y = 0; y < h; y++) {
          int row = y * Math.Abs(ra.Stride);
          for (int x = 0; x < w; x++) {
            int i = row + x * 4;
            int d = Math.Max(Math.Abs(ba[i]-bb[i]), Math.Max(Math.Abs(ba[i+1]-bb[i+1]), Math.Abs(ba[i+2]-bb[i+2])));
            if (d > threshold) { bad++; bd[i+2]=255; bd[i+1]=40; bd[i]=40; bd[i+3]=255; }
            else { bd[i+2]=(byte)(ba[i+2]/3); bd[i+1]=(byte)(ba[i+1]/3); bd[i]=(byte)(ba[i]/3); bd[i+3]=255; }
          }
        }
        Marshal.Copy(bd, 0, rd.Scan0, bd.Length);
        sa.UnlockBits(ra); sb.UnlockBits(rb); diff.UnlockBits(rd);
        diff.Save(outPath, ImageFormat.Png);
        return 100.0 * bad / (w * (long)h);
      }
    }
  }
}
"@ -ReferencedAssemblies System.Drawing
  $rows = @()
  foreach ($f in Get-ChildItem $baseDir -Filter *.png | Sort-Object Name) {
    $cur = Join-Path $curDir $f.Name
    if (-not (Test-Path $cur)) { $rows += [pscustomobject]@{Name=$f.Name; DiffPercent=100; Status="MISSING"}; continue }
    $out = Join-Path $diffDir $f.Name
    $pct = [OrvynDiff]::Compare($f.FullName, $cur, $out, 16)
    $status = if ($pct -gt $MaxDiffPercent) { "FAIL" } else { "OK" }
    $rows += [pscustomobject]@{Name=$f.Name; DiffPercent=[math]::Round($pct,3); Status=$status}
  }
  $csv = Join-Path $diffDir "summary.csv"
  $rows | Export-Csv $csv -NoTypeInformation -Encoding UTF8
  $rows | Sort-Object DiffPercent -Descending | Select-Object -First 12 | Format-Table -AutoSize
  $fail = @($rows | Where-Object { $_.Status -eq "FAIL" -or $_.Status -eq "MISSING" }).Count
  Write-Output "Images: $($rows.Count)  Fail: $fail  Threshold: $MaxDiffPercent%  CSV: $csv"
  if ($fail -gt 0) { exit 1 }
}

switch ($Mode) {
  "baseline" { Invoke-Capture $baseDir }
  "capture"  { Invoke-Capture $curDir }
  "diff"     { Invoke-Diff }
  "all" {
    if (-not (Test-Path $baseDir) -or @(Get-ChildItem $baseDir -Filter *.png).Count -lt 40) { Invoke-Capture $baseDir }
    Invoke-Capture $curDir
    Invoke-Diff
  }
}
