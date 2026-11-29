# ORVYN extended flash-test: detect foreign-color frames (black/white/other)
# on ORVYN window client area via PrintWindow (GDI).
# Limitation: WebView2 content is DWM-composited and does not appear via PrintWindow
# (WebView2 area is always black). Test covers chrome bar, panels and empty areas.
param(
  [int]$Seconds = 3,
  [int]$MaxFps = 0,
  [string]$TitlePart = "ORVYN",
  [string]$ExpectedHex = "#202124"
)

Add-Type -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public class Cap {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hDC, uint nFlags);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT rc);
  public struct RECT { public int Left, Top, Right, Bottom; }
  public static System.Drawing.Bitmap Capture(IntPtr hWnd) {
    GetClientRect(hWnd, out var rc);
    int w = rc.Right - rc.Left, h = rc.Bottom - rc.Top;
    if (w <= 0 || h <= 0) return null;
    var bmp = new Bitmap(w, h, PixelFormat.Format24bppRgb);
    using (var g = Graphics.FromImage(bmp)) { var hdc = g.GetHdc(); try { PrintWindow(hWnd, hdc, 2); } finally { g.ReleaseHdc(hdc); } }
    return bmp;
  }
}
"@

function Get-OrvynHwnd {
  $p = Get-Process -Name "ORVYN" -ErrorAction SilentlyContinue
  if (-not $p) { return $null }
  if ($p.MainWindowHandle -eq [IntPtr]::Zero) { return $null }
  return $p.MainWindowHandle
}

$hwnd = Get-OrvynHwnd
if (-not $hwnd) { Write-Warning "ORVYN not found"; exit 1 }

$er=[convert]::ToByte($ExpectedHex.Substring(1,2),16)
$eg=[convert]::ToByte($ExpectedHex.Substring(3,2),16)
$eb=[convert]::ToByte($ExpectedHex.Substring(5,2),16)
$minInt = if ($MaxFps -gt 0) { 1000.0/$MaxFps } else { 0 }
$end=[DateTime]::Now.AddSeconds($Seconds)
$frame=0;$foreign=0;$black=0;$white=0;$base=0;$firstFullMs=$null
$t0=[Diagnostics.Stopwatch]::StartNew()
while ([DateTime]::Now -lt $end) {
  $t1=[Diagnostics.Stopwatch]::GetTimestamp()
  $bmp=[Cap]::Capture($hwnd)
  if ($bmp) {
    $frame++
    $w=$bmp.Width;$h=$bmp.Height
    $nonBase=$false;$isBlack=$true;$isWhite=$true;$hasBase=$false
    $sx=[math]::Max(1,[int]($w/8));$sy=[math]::Max(1,[int]($h/8))
    for($y=0;$y -lt $h;$y+=$sy) { for($x=0;$x -lt $w;$x+=$sx) {
      $c=$bmp.GetPixel($x,$y)
      if($c.R -ne 0 -or $c.G -ne 0 -or $c.B -ne 0){$isBlack=$false}
      if($c.R -ne 255 -or $c.G -ne 255 -or $c.B -ne 255){$isWhite=$false}
      if($c.R -ge $er-18 -and $c.R -le $er+18 -and $c.G -ge $eg-18 -and $c.G -le $eg+18 -and $c.B -ge $eb-18 -and $c.B -le $eb+18){$hasBase=$true}else{$nonBase=$true}
    }}
    $bmp.Dispose()
    if($nonBase){$foreign++}
    if($isBlack){$black++}
    if($isWhite){$white++}
    if($hasBase -and -not $nonBase){$base++}
    if($firstFullMs -eq $null -and $hasBase -and -not $nonBase){$firstFullMs=$t0.Elapsed.TotalMilliseconds}
  }
  if($minInt -gt 0){
    $el=([Diagnostics.Stopwatch]::GetTimestamp()-$t1)*1000/[Diagnostics.Stopwatch]::Frequency
    $r=$minInt-$el
    if($r -gt 0){Start-Sleep -Milliseconds $r}
  }
}
$t0.Stop()
Write-Output "Captures: $frame"
Write-Output "Foreign-color frames: $foreign"
Write-Output "Black frames: $black  White frames: $white  Base-only: $base"
if($firstFullMs){Write-Output "Time to first full frame (ms): $firstFullMs"}
Write-Output "Effective FPS: $([math]::Round($frame/$t0.Elapsed.TotalSeconds,1))"
if($foreign -eq 0){Write-Output "RESULT: OK - no foreign-color frames"}else{Write-Output "RESULT: FAIL - $foreign foreign-color frame(s)"}
exit $foreign
