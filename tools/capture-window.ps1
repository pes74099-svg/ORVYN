# Capture the visible ORVYN window (including WebView2 content) to PNG.
# CopyFromScreen is used because PrintWindow does not render DWM-composited WebView2.
param(
  [Parameter(Mandatory=$true)][string]$Out,
  [string]$ProcessName = "ORVYN",
  [int]$Width = 1362,
  [int]$Height = 862,
  [int]$DelayMs = 180
)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot\lib\orvyn-test.ps1"
Close-FailFastDialogs
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public class OrvynCapture {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT r);
  [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr hWnd, bool alt);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out RECT value, int size);
  public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
  public static bool IsFullscreen(IntPtr h) {
    RECT r; GetWindowRect(h, out r);
    return r.Left <= 0 && r.Top <= 0 && (r.Right-r.Left) >= GetSystemMetrics(0) && (r.Bottom-r.Top) >= GetSystemMetrics(1);
  }

  public static IntPtr FindByPid(int pid) {
    IntPtr best = IntPtr.Zero; int bestArea = 0;
    EnumWindows((h, l) => {
      uint wp; GetWindowThreadProcessId(h, out wp);
      if (wp != (uint)pid || !IsWindowVisible(h)) return true;
      RECT r; GetWindowRect(h, out r);
      int area = Math.Max(0, r.Right-r.Left) * Math.Max(0, r.Bottom-r.Top);
      if (area > bestArea && area > 40000) { bestArea = area; best = h; }
      return true;
    }, IntPtr.Zero);
    return best;
  }

  public static RECT Bounds(IntPtr h) {
    RECT r;
    // Baseline снят по GetWindowRect (включая 1 px рамки). DWM extended
    // bounds меньше на невидимую рамку, из-за чего размеры не совпадали.
    GetWindowRect(h, out r);
    if (r.Right > r.Left && r.Bottom > r.Top) return r;
    if (DwmGetWindowAttribute(h, 9, out r, Marshal.SizeOf(typeof(RECT))) == 0 && r.Right > r.Left && r.Bottom > r.Top) return r;
    return r;
  }

  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hWnd, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hWnd, ref POINT p);

  // Только клиентская область: невидимые 8 px рамки окна прозрачны,
  // и CopyFromScreen иначе захватывает чужие окна за ними.
  public static RECT ClientBounds(IntPtr h) {
    RECT c; GetClientRect(h, out c);
    POINT p; p.X = 0; p.Y = 0; ClientToScreen(h, ref p);
    RECT r;
    r.Left = p.X; r.Top = p.Y;
    r.Right = p.X + (c.Right - c.Left);
    r.Bottom = p.Y + (c.Bottom - c.Top);
    return r;
  }

  public static void Prepare(IntPtr h, int width, int height) {
    ShowWindow(h, 9);
    SetWindowPos(h, IntPtr.Zero, 0, 0, width, height, 0x0004 | 0x0040); // NOZORDER | SHOWWINDOW
    SwitchToThisWindow(h, true);
    // Foreground lock: attach to the current foreground thread so
    // SetForegroundWindow is allowed even when another app (or another
    // ORVYN instance) currently owns the foreground.
    IntPtr fg = GetForegroundWindow();
    uint fgPid;
    uint fgThread = GetWindowThreadProcessId(fg, out fgPid);
    uint myThread = GetCurrentThreadId();
    bool attached = fgThread != 0 && fgThread != myThread && AttachThreadInput(myThread, fgThread, true);
    BringWindowToTop(h);
    SetForegroundWindow(h);
    if (attached) AttachThreadInput(myThread, fgThread, false);
    System.Threading.Thread.Sleep(180);
  }
  public static void Capture(IntPtr h, string path, int width, int height) {
    ShowWindow(h, 9); // SW_RESTORE
    SetWindowPos(h, IntPtr.Zero, 0, 0, width, height, 0x0004 | 0x0040); // NOZORDER | SHOWWINDOW
    SwitchToThisWindow(h, true);
    SetForegroundWindow(h);
    System.Threading.Thread.Sleep(180);
    RECT r = ClientBounds(h);
    int w = Math.Max(1, r.Right - r.Left);
    int hgt = Math.Max(1, r.Bottom - r.Top);
    using (var bmp = new Bitmap(w, hgt, PixelFormat.Format32bppArgb)) {
      using (var g = Graphics.FromImage(bmp)) {
        g.CopyFromScreen(r.Left, r.Top, 0, 0, new Size(w, hgt), CopyPixelOperation.SourceCopy);
      }
      bmp.Save(path, ImageFormat.Png);
    }
  }
}
"@ -ReferencedAssemblies System.Drawing

$p = Get-CimInstance Win32_Process -Filter "Name='$ProcessName.exe'" -ErrorAction SilentlyContinue |
  Where-Object { $_.CommandLine -match "--profile\s+qa-master" } |
  ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } |
  Select-Object -First 1
if (-not $p) {
  # Fallback: newest instance, not the user's long-running browser.
  $p = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue |
    Sort-Object StartTime -Descending | Select-Object -First 1
}
if (-not $p) { throw "ORVYN process not found" }
$hwnd = $p.MainWindowHandle
if ($hwnd -eq [IntPtr]::Zero) { $hwnd = [OrvynCapture]::FindByPid($p.Id) }
if ($hwnd -eq [IntPtr]::Zero) { throw "ORVYN window not found (pid $($p.Id))" }

# Safety: never steal focus from a fullscreen game or an unknown foreground app.
$fg = [OrvynCapture]::GetForegroundWindow()
$fgPid = 0
[OrvynCapture]::GetWindowThreadProcessId($fg, [ref]$fgPid) | Out-Null
$fgName = (Get-Process -Id $fgPid -ErrorAction SilentlyContinue).ProcessName
$allowed = @("ORVYN", "explorer", "powershell", "pwsh", "node", "OpenCode", "Code", "WindowsTerminal", "notepad")
if ($fg -ne $hwnd -and ($fgName -notin $allowed -or [OrvynCapture]::IsFullscreen($fg))) {
  throw "refusing to capture: foreground is '$fgName' (not ORVYN); GUI QA must not disturb other apps"
}

Close-FailFastDialogs
# Foreground lock may refuse the first switch (e.g. from the agent window).
for ($i = 0; $i -lt 5; $i++) {
  [OrvynCapture]::Prepare($hwnd, $Width, $Height)
  if ([OrvynCapture]::GetForegroundWindow() -eq $hwnd) { break }
  Start-Sleep -Milliseconds 250
}
[OrvynCapture]::Capture($hwnd, $Out, $Width, $Height)
$fg2 = [OrvynCapture]::GetForegroundWindow()
if ($fg2 -ne $hwnd) { Remove-Item $Out -Force -ErrorAction SilentlyContinue; throw "ORVYN did not become foreground; refused to save a foreign window" }
if ($DelayMs -gt 0) { Start-Sleep -Milliseconds $DelayMs }
Write-Output $Out
