# ORVYN flash-test v2: whole-window capture (WebView2 included) + foreign-color frames.
# Detects full black/white flashes and black/white flashes in the top chrome strip.
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/flash-test.ps1 -Seconds 5
#   ... -ExpectedHex "#202124" -OutDir D:\build\qa\flash
param(
  [int]$Seconds = 5,
  [int]$MaxFps = 0,
  [string]$ProcessName = "ORVYN",
  [string]$ExpectedHex = "",
  [string]$OutDir = "",
  [int]$Width = 1280,
  [int]$Height = 800
)
$ErrorActionPreference = "Stop"
$games = @("RDR2","GTA5","Cyberpunk2077","witcher3","eldenring","Starfield","bg3","HogwartsLegacy","HalfSwordUE5-Win64-Shipping")
$runningGames = Get-Process -Name $games -ErrorAction SilentlyContinue
if ($runningGames) { Write-Warning "game process running; flash-test paused to avoid disturbing it"; exit 2 }
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public class FlashCap {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr hWnd, bool alt);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out RECT value, int size);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT r);

  public static RECT Bounds(IntPtr h) {
    RECT r;
    if (DwmGetWindowAttribute(h, 9, out r, Marshal.SizeOf(typeof(RECT))) == 0 && r.Right > r.Left && r.Bottom > r.Top) return r;
    GetWindowRect(h, out r); return r;
  }
  public static void Prepare(IntPtr h, int w, int hgt) {
    ShowWindow(h, 9); SetWindowPos(h, IntPtr.Zero, 0, 0, w, hgt, 0x0002 | 0x0004);
    SwitchToThisWindow(h, true); SetForegroundWindow(h); System.Threading.Thread.Sleep(180);
  }
  public static Bitmap Grab(IntPtr h) {
    RECT r = Bounds(h); int w = Math.Max(1, r.Right-r.Left), hgt = Math.Max(1, r.Bottom-r.Top);
    var bmp = new Bitmap(w, hgt, PixelFormat.Format32bppArgb);
    using (var g = Graphics.FromImage(bmp)) g.CopyFromScreen(r.Left, r.Top, 0, 0, new Size(w, hgt), CopyPixelOperation.SourceCopy);
    return bmp;
  }
  // returns: black%, white%, topBlack%, topWhite%, expectedBase% (top strip)
  public static double[] Analyze(Bitmap bmp, int er, int eg, int eb, bool hasExpected) {
    int w = bmp.Width, h = bmp.Height, step = 4, topH = Math.Min(h, 120);
    var data = bmp.LockBits(new Rectangle(0,0,w,h), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
    byte[] buf = new byte[Math.Abs(data.Stride) * h]; Marshal.Copy(data.Scan0, buf, 0, buf.Length); bmp.UnlockBits(data);
    long all=0, black=0, white=0, top=0, tblack=0, twhite=0, basec=0;
    for (int y=0; y<h; y+=step) {
      int row = y * Math.Abs(data.Stride);
      for (int x=0; x<w; x+=step) {
        int i = row + x*4; byte b=buf[i], g=buf[i+1], r=buf[i+2];
        bool bl = r<8 && g<8 && b<8, wh = r>247 && g>247 && b>247;
        all++; if (bl) black++; if (wh) white++;
        if (y < topH) {
          top++; if (bl) tblack++; if (wh) twhite++;
          if (hasExpected && Math.Abs(r-er)<=20 && Math.Abs(g-eg)<=20 && Math.Abs(b-eb)<=20) basec++;
        }
      }
    }
    return new double[] { 100.0*black/all, 100.0*white/all, 100.0*tblack/top, 100.0*twhite/top, top>0 ? 100.0*basec/top : 0 };
  }
}
"@ -ReferencedAssemblies System.Drawing

$p = Get-CimInstance Win32_Process -Filter "Name='$ProcessName.exe'" -ErrorAction SilentlyContinue |
  Where-Object { $_.CommandLine -match "--profile\s+qa-master" } |
  ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } |
  Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } |
  Select-Object -First 1
if (-not $p) {
  $p = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue |
    Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } |
    Sort-Object StartTime -Descending | Select-Object -First 1
}
if (-not $p) { Write-Warning "ORVYN not found"; exit 1 }
$hwnd = $p.MainWindowHandle
[FlashCap]::Prepare($hwnd, $Width, $Height)
if ($OutDir) { New-Item -ItemType Directory -Force $OutDir | Out-Null }

$hasExpected = $ExpectedHex -match '^#[0-9a-fA-F]{6}$'
$er=0;$eg=0;$eb=0
if ($hasExpected) { $er=[convert]::ToByte($ExpectedHex.Substring(1,2),16); $eg=[convert]::ToByte($ExpectedHex.Substring(3,2),16); $eb=[convert]::ToByte($ExpectedHex.Substring(5,2),16) }
$minInt = if ($MaxFps -gt 0) { 1000.0/$MaxFps } else { 0 }
$end=(Get-Date).AddSeconds($Seconds); $frame=0; $foreign=0; $fullBlack=0; $fullWhite=0; $topFlash=0; $lowBase=0
$t0=[Diagnostics.Stopwatch]::StartNew(); $saved=0
while ((Get-Date) -lt $end) {
  $t1=[Diagnostics.Stopwatch]::GetTimestamp()
  $bmp=[FlashCap]::Grab($hwnd)
  $frame++
  $a=[FlashCap]::Analyze($bmp, $er, $eg, $eb, $hasExpected)
  $bad=$false
  if ($a[0] -gt 92) { $fullBlack++; $bad=$true }
  if ($a[1] -gt 92) { $fullWhite++; $bad=$true }
  if ($a[2] -gt 65 -or $a[3] -gt 65) { $topFlash++; $bad=$true }
  if ($hasExpected -and $a[4] -lt 18) { $lowBase++; $bad=$true }
  if ($bad) {
    $foreign++
    if ($OutDir -and $saved -lt 12) { $bmp.Save((Join-Path $OutDir ("foreign-{0:D3}.png" -f $saved)), [Drawing.Imaging.ImageFormat]::Png); $saved++ }
  }
  $bmp.Dispose()
  if ($minInt -gt 0) {
    $el=([Diagnostics.Stopwatch]::GetTimestamp()-$t1)*1000/[Diagnostics.Stopwatch]::Frequency
    $r=$minInt-$el; if ($r -gt 0) { Start-Sleep -Milliseconds $r }
  }
}
$t0.Stop()
Write-Output "Captures: $frame"
Write-Output "Effective FPS: $([math]::Round($frame/$t0.Elapsed.TotalSeconds,1))"
Write-Output "Foreign frames: $foreign  (full-black: $fullBlack, full-white: $fullWhite, top-flash: $topFlash, low-base: $lowBase)"
if ($hasExpected) { Write-Output "Expected top color: $ExpectedHex" }
if ($foreign -eq 0) { Write-Output "RESULT: OK - no foreign-color frames" } else { Write-Output "RESULT: FAIL - $foreign foreign-color frame(s)" }
exit $foreign
