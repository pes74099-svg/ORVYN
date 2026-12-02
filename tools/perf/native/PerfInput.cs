// PerfInput — native helper for the ORVYN vs Chrome vs Firefox benchmark.
//
// Responsibilities:
//  * find / resize / focus a browser window (by root PID only),
//  * inject real keyboard input (SendInput) and stamp the exact send time,
//  * capture a screen region and report when it changes (first paint, focus ring),
//  * report process-tree working set / private bytes / CPU time / handles.
//
// Written for the .NET Framework 4 csc (C# 5): no interpolation, no out-var.
//
// Every command prints one JSON object on stdout.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

static class PerfInput
{
    // ---------------- Win32 ----------------

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    struct POINT { public int X, Y; }

    delegate bool EnumProc(IntPtr h, IntPtr l);

    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern int GetWindowTextLength(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr SetActiveWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);

    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT
    {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct MOUSEINPUT
    {
        public int dx;
        public int dy;
        public uint mouseData;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct HARDWAREINPUT
    {
        public uint uMsg;
        public ushort wParamL;
        public ushort wParamH;
    }

    [StructLayout(LayoutKind.Explicit, Size = 32)]
    struct InputUnion
    {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
        [FieldOffset(0)] public HARDWAREINPUT hi;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct INPUT
    {
        public int type;
        public InputUnion U;
    }

    [DllImport("user32.dll", SetLastError = true)]
    static extern uint SendInput(uint n, INPUT[] inputs, int cbSize);
    [DllImport("user32.dll")]
    static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")]
    static extern void SwitchToThisWindow(IntPtr h, bool alt);

    const int INPUT_KEYBOARD = 1;
    const uint KEYEVENTF_KEYUP = 0x0002;
    const uint KEYEVENTF_UNICODE = 0x0004;

    // ---------------- process metrics ----------------

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct PROCESSENTRY32W
    {
        public uint dwSize;
        public uint cntUsage;
        public uint th32ProcessID;
        public IntPtr th32DefaultHeapID;
        public uint th32ModuleID;
        public uint cntThreads;
        public uint th32ParentProcessID;
        public int pcPriClassBase;
        public uint dwFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
        public string szExeFile;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_MEMORY_COUNTERS_EX
    {
        public uint cb;
        public uint PageFaultCount;
        public UIntPtr PeakWorkingSetSize;
        public UIntPtr WorkingSetSize;
        public UIntPtr QuotaPeakPagedPoolUsage;
        public UIntPtr QuotaPagedPoolUsage;
        public UIntPtr QuotaPeakNonPagedPoolUsage;
        public UIntPtr QuotaNonPagedPoolUsage;
        public UIntPtr PagefileUsage;
        public UIntPtr PeakPagefileUsage;
        public UIntPtr PrivateUsage;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct FILETIME { public uint dwLowDateTime; public uint dwHighDateTime; }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern bool Process32FirstW(IntPtr snap, ref PROCESSENTRY32W pe);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern bool Process32NextW(IntPtr snap, ref PROCESSENTRY32W pe);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")]
    static extern bool GetProcessTimes(IntPtr h, out FILETIME creation, out FILETIME exit, out FILETIME kernel, out FILETIME user);
    [DllImport("kernel32.dll")]
    static extern bool GetProcessHandleCount(IntPtr h, out uint count);
    [DllImport("psapi.dll")]
    static extern bool GetProcessMemoryInfo(IntPtr h, ref PROCESS_MEMORY_COUNTERS_EX counters, uint cb);

    // ---------------- JSON helpers ----------------

    static string J(string s)
    {
        if (s == null) return "null";
        StringBuilder b = new StringBuilder("\"");
        foreach (char c in s)
        {
            switch (c)
            {
                case '"': b.Append("\\\""); break;
                case '\\': b.Append("\\\\"); break;
                case '\n': b.Append("\\n"); break;
                case '\r': b.Append("\\r"); break;
                case '\t': b.Append("\\t"); break;
                default:
                    if (c < 32) b.Append("\\u").Append(((int)c).ToString("x4", CultureInfo.InvariantCulture));
                    else b.Append(c);
                    break;
            }
        }
        return b.Append('"').ToString();
    }

    static string N(double v)
    {
        return v.ToString("0.###", CultureInfo.InvariantCulture);
    }

    static double NowMs()
    {
        return (DateTime.UtcNow - new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc)).TotalMilliseconds;
    }

    // ---------------- window helpers ----------------

    static IntPtr FindMain(uint pid)
    {
        IntPtr best = IntPtr.Zero;
        int bestArea = 0;
        EnumWindows(delegate(IntPtr h, IntPtr l)
        {
            uint p;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            if (!IsWindowVisible(h)) return true;
            if (GetWindow(h, 4) != IntPtr.Zero) return true; // GW_OWNER: skip tool windows
            if (GetWindowTextLength(h) == 0) return true;
            // GetWindowRect, не DWM bounds: у свёрнутого окна DWM-границы пустые,
            // а обычный rect сохраняет размер (пусть и за экраном).
            RECT r;
            GetWindowRect(h, out r);
            int area = Math.Max(0, r.Right - r.Left) * Math.Max(0, r.Bottom - r.Top);
            if (area > bestArea && area > 40000) { bestArea = area; best = h; }
            return true;
        }, IntPtr.Zero);
        return best;
    }

    static RECT Bounds(IntPtr h)
    {
        RECT r;
        if (DwmGetWindowAttribute(h, 9, out r, Marshal.SizeOf(typeof(RECT))) == 0 && r.Right > r.Left && r.Bottom > r.Top) return r;
        GetWindowRect(h, out r);
        return r;
    }

    static string Title(IntPtr h)
    {
        StringBuilder sb = new StringBuilder(512);
        GetWindowText(h, sb, sb.Capacity);
        return sb.ToString();
    }

    static bool ForceForeground(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return false;
        ShowWindow(hwnd, 9); // SW_RESTORE
        if (GetForegroundWindow() == hwnd) return true;

        IntPtr fg = GetForegroundWindow();
        uint fgPid;
        uint fgThread = GetWindowThreadProcessId(fg, out fgPid);
        uint targetPid;
        uint targetThread = GetWindowThreadProcessId(hwnd, out targetPid);

        bool attached = false;
        if (fgThread != 0 && targetThread != 0 && fgThread != targetThread)
            attached = AttachThreadInput(fgThread, targetThread, true);

        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetActiveWindow(hwnd);

        if (attached) AttachThreadInput(fgThread, targetThread, false);

        for (int i = 0; i < 40; i++)
        {
            if (GetForegroundWindow() == hwnd) return true;
            // One synthetic Alt tap unlocks the Windows foreground lock for a
            // background caller; never repeat it, it disturbs other windows.
            if (i == 8)
            {
                keybd_event(0x12, 0, 0, UIntPtr.Zero);
                keybd_event(0x12, 0, KEYEVENTF_KEYUP, UIntPtr.Zero);
                SwitchToThisWindow(hwnd, true);
            }
            SetForegroundWindow(hwnd);
            Thread.Sleep(15);
        }
        return GetForegroundWindow() == hwnd;
    }

    // ---------------- keyboard ----------------

    static ushort Vk(char c)
    {
        return (ushort)char.ToUpperInvariant(c);
    }

    static void AddKey(List<INPUT> list, ushort vk, bool up)
    {
        INPUT i = new INPUT();
        i.type = INPUT_KEYBOARD;
        i.U.ki.wVk = vk;
        i.U.ki.wScan = 0;
        i.U.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
        list.Add(i);
    }

    static void AddChar(List<INPUT> list, char ch, bool up)
    {
        INPUT i = new INPUT();
        i.type = INPUT_KEYBOARD;
        i.U.ki.wVk = 0;
        i.U.ki.wScan = (ushort)ch;
        i.U.ki.dwFlags = KEYEVENTF_UNICODE | (up ? KEYEVENTF_KEYUP : 0);
        list.Add(i);
    }

    static void Flush(List<INPUT> list)
    {
        if (list.Count == 0) return;
        INPUT[] arr = list.ToArray();
        SendInput((uint)arr.Length, arr, Marshal.SizeOf(typeof(INPUT)));
        list.Clear();
    }

    static readonly Dictionary<string, ushort> Named = BuildNamed();

    static Dictionary<string, ushort> BuildNamed()
    {
        Dictionary<string, ushort> m = new Dictionary<string, ushort>();
        m["ctrl"] = 0x11; m["control"] = 0x11;
        m["shift"] = 0x10;
        m["alt"] = 0x12;
        m["win"] = 0x5B;
        m["enter"] = 0x0D; m["return"] = 0x0D;
        m["tab"] = 0x09;
        m["esc"] = 0x1B; m["escape"] = 0x1B;
        m["space"] = 0x20;
        m["backspace"] = 0x08;
        m["delete"] = 0x2E;
        m["left"] = 0x25; m["right"] = 0x27; m["up"] = 0x26; m["down"] = 0x28;
        m["home"] = 0x24; m["end"] = 0x23;
        m["f5"] = 0x74; m["f6"] = 0x75; m["f10"] = 0x79;
        for (char c = 'a'; c <= 'z'; c++) m[c.ToString()] = (ushort)char.ToUpperInvariant(c);
        for (char c = '0'; c <= '9'; c++) m[c.ToString()] = (ushort)c;
        return m;
    }

    // spec: tokens joined by '|', e.g. "ctrl+t|text:http://x|enter"
    static double SendSpec(string spec)
    {
        List<INPUT> buf = new List<INPUT>();
        string[] tokens = spec.Split('|');
        double stamp = 0;
        foreach (string raw in tokens)
        {
            string tok = raw.Trim();
            if (tok.Length == 0) continue;
            if (tok.StartsWith("text:", StringComparison.Ordinal))
            {
                string text = tok.Substring(5);
                foreach (char ch in text)
                {
                    AddChar(buf, ch, false);
                    AddChar(buf, ch, true);
                }
                Flush(buf);
                Thread.Sleep(1);
                continue;
            }
            if (tok.StartsWith("sleep:", StringComparison.Ordinal))
            {
                Flush(buf);
                int ms;
                int.TryParse(tok.Substring(6), out ms);
                Thread.Sleep(ms);
                continue;
            }
            string[] parts = tok.Split('+');
            List<ushort> mods = new List<ushort>();
            ushort key = 0;
            for (int i = 0; i < parts.Length; i++)
            {
                string p = parts[i].Trim().ToLowerInvariant();
                ushort vk;
                if (!Named.TryGetValue(p, out vk)) continue;
                if (i < parts.Length - 1) mods.Add(vk); else key = vk;
            }
            if (key == 0) continue;
            foreach (ushort m in mods) AddKey(buf, m, false);
            AddKey(buf, key, false);
            AddKey(buf, key, true);
            for (int i = mods.Count - 1; i >= 0; i--) AddKey(buf, mods[i], true);
            stamp = NowMs();
            Flush(buf);
            Thread.Sleep(2);
        }
        if (stamp == 0) stamp = NowMs();
        return stamp;
    }

    // ---------------- screen watching ----------------

    static int[] Grab(int x, int y, int w, int h)
    {
        if (w <= 0 || h <= 0) return new int[0];
        int[] px = new int[w * h];
        using (Bitmap bmp = new Bitmap(w, h, PixelFormat.Format32bppArgb))
        {
            using (Graphics g = Graphics.FromImage(bmp))
            {
                g.CopyFromScreen(x, y, 0, 0, new Size(w, h), CopyPixelOperation.SourceCopy);
            }
            BitmapData data = bmp.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            try
            {
                unsafe
                {
                    byte* p = (byte*)data.Scan0;
                    int stride = data.Stride;
                    for (int row = 0; row < h; row++)
                    {
                        int* src = (int*)(p + row * stride);
                        for (int col = 0; col < w; col++) px[row * w + col] = src[col] & 0x00FFFFFF;
                    }
                }
            }
            finally { bmp.UnlockBits(data); }
        }
        return px;
    }

    // ---------------- process tree ----------------

    class PInfo
    {
        public uint pid;
        public string name;
        public ulong ws;
        public ulong priv;
        public uint handles;
        public double cpuMs;
    }

    static List<PROCESSENTRY32W> SnapshotProcs()
    {
        List<PROCESSENTRY32W> list = new List<PROCESSENTRY32W>();
        IntPtr snap = CreateToolhelp32Snapshot(0x00000002, 0); // TH32CS_SNAPPROCESS
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return list;
        try
        {
            PROCESSENTRY32W pe = new PROCESSENTRY32W();
            pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
            if (Process32FirstW(snap, ref pe))
            {
                do
                {
                    list.Add(pe);
                    pe.dwSize = (uint)Marshal.SizeOf(typeof(PROCESSENTRY32W));
                } while (Process32NextW(snap, ref pe));
            }
        }
        finally { CloseHandle(snap); }
        return list;
    }

    static bool ReadProc(uint pid, out PInfo info)
    {
        info = null;
        IntPtr h = OpenProcess(0x0410, false, pid); // QUERY_INFORMATION | VM_READ
        if (h == IntPtr.Zero) h = OpenProcess(0x1000, false, pid); // QUERY_LIMITED_INFORMATION
        if (h == IntPtr.Zero) return false;
        try
        {
            PInfo p = new PInfo();
            p.pid = pid;
            FILETIME c, e, k, u;
            if (GetProcessTimes(h, out c, out e, out k, out u))
            {
                ulong kk = ((ulong)k.dwHighDateTime << 32) | k.dwLowDateTime;
                ulong uu = ((ulong)u.dwHighDateTime << 32) | u.dwLowDateTime;
                p.cpuMs = (kk + uu) / 10000.0;
            }
            PROCESS_MEMORY_COUNTERS_EX mc = new PROCESS_MEMORY_COUNTERS_EX();
            mc.cb = (uint)Marshal.SizeOf(typeof(PROCESS_MEMORY_COUNTERS_EX));
            if (GetProcessMemoryInfo(h, ref mc, mc.cb))
            {
                p.ws = mc.WorkingSetSize.ToUInt64();
                p.priv = mc.PrivateUsage.ToUInt64();
            }
            uint hc;
            if (GetProcessHandleCount(h, out hc)) p.handles = hc;
            info = p;
            return true;
        }
        finally { CloseHandle(h); }
    }

    static string TreeJson(uint root, string filterCsv)
    {
        List<PROCESSENTRY32W> all = SnapshotProcs();
        Dictionary<uint, List<uint>> kids = new Dictionary<uint, List<uint>>();
        Dictionary<uint, string> names = new Dictionary<uint, string>();
        foreach (PROCESSENTRY32W pe in all)
        {
            names[pe.th32ProcessID] = pe.szExeFile;
            uint pp = pe.th32ParentProcessID;
            if (!kids.ContainsKey(pp)) kids[pp] = new List<uint>();
            kids[pp].Add(pe.th32ProcessID);
        }

        List<uint> order = new List<uint>();
        Queue<uint> q = new Queue<uint>();
        q.Enqueue(root);
        HashSet<uint> seen = new HashSet<uint>();
        while (q.Count > 0)
        {
            uint id = q.Dequeue();
            if (seen.Contains(id)) continue;
            seen.Add(id);
            order.Add(id);
            if (kids.ContainsKey(id))
                foreach (uint k in kids[id]) q.Enqueue(k);
        }

        HashSet<string> filter = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (!string.IsNullOrEmpty(filterCsv))
            foreach (string s in filterCsv.Split(',')) if (s.Trim().Length > 0) filter.Add(s.Trim());

        StringBuilder sb = new StringBuilder();
        sb.Append("{\"root\":").Append(root).Append(",\"procs\":[");
        bool first = true;
        ulong sumWs = 0, sumPriv = 0;
        double sumCpu = 0;
        long sumHandles = 0;
        int count = 0;
        foreach (uint id in order)
        {
            PInfo pi;
            if (!ReadProc(id, out pi)) continue;
            string nm;
            if (!names.TryGetValue(id, out nm)) nm = "";
            if (filter.Count > 0 && !filter.Contains(nm)) continue;
            pi.name = nm;
            if (!first) sb.Append(',');
            first = false;
            sb.Append("{\"pid\":").Append(pi.pid)
              .Append(",\"name\":").Append(J(pi.name))
              .Append(",\"ws\":").Append(pi.ws)
              .Append(",\"priv\":").Append(pi.priv)
              .Append(",\"handles\":").Append(pi.handles)
              .Append(",\"cpuMs\":").Append(N(pi.cpuMs)).Append('}');
            sumWs += pi.ws; sumPriv += pi.priv; sumCpu += pi.cpuMs; sumHandles += pi.handles;
            count++;
        }
        sb.Append("],\"ws\":").Append(sumWs)
          .Append(",\"priv\":").Append(sumPriv)
          .Append(",\"cpuMs\":").Append(N(sumCpu))
          .Append(",\"handles\":").Append(sumHandles)
          .Append(",\"count\":").Append(count).Append('}');
        return sb.ToString();
    }

    // ---------------- commands ----------------

    static int Main(string[] rawArgs)
    {
        try
        {
            if (rawArgs.Length < 1) { Console.WriteLine("{\"ok\":false,\"err\":\"usage\"}"); return 2; }
            string cmd = rawArgs[0].ToLowerInvariant();
            if (cmd == "fg")
            {
                IntPtr fgWin = GetForegroundWindow();
                uint fgPid0;
                GetWindowThreadProcessId(fgWin, out fgPid0);
                Console.WriteLine("{\"hwnd\":" + fgWin.ToInt64() + ",\"pid\":" + fgPid0 + ",\"title\":" + J(Title(fgWin)) + "}");
                return 0;
            }
            if (rawArgs.Length < 2) { Console.WriteLine("{\"ok\":false,\"err\":\"usage\"}"); return 2; }
            uint pid = 0;
            uint.TryParse(rawArgs[1], out pid);
            IntPtr hwnd = pid != 0 ? FindMain(pid) : IntPtr.Zero;

            switch (cmd)
            {
                case "wrect":
                {
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false}"); return 1; }
                    RECT rc;
                    GetWindowRect(hwnd, out rc);
                    Console.WriteLine("{\"ok\":true,\"w\":" + (rc.Right - rc.Left) + ",\"h\":" + (rc.Bottom - rc.Top) + "}");
                    return 0;
                }
                case "client":
                {
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false}"); return 1; }
                    RECT rc;
                    GetClientRect(hwnd, out rc);
                    uint dpi = 96;
                    try { dpi = GetDpiForWindow(hwnd); } catch {}
                    Console.WriteLine("{\"ok\":true,\"w\":" + (rc.Right - rc.Left) + ",\"h\":" + (rc.Bottom - rc.Top) + ",\"dpi\":" + dpi + "}");
                    return 0;
                }
                case "window":
                {
                    RECT r = hwnd != IntPtr.Zero ? Bounds(hwnd) : new RECT();
                    Console.WriteLine("{\"ok\":" + (hwnd != IntPtr.Zero ? "true" : "false") +
                        ",\"hwnd\":" + hwnd.ToInt64() + ",\"title\":" + J(hwnd != IntPtr.Zero ? Title(hwnd) : "") +
                        ",\"left\":" + r.Left + ",\"top\":" + r.Top + ",\"w\":" + (r.Right - r.Left) + ",\"h\":" + (r.Bottom - r.Top) + "}");
                    return 0;
                }
                case "alive":
                {
                    Console.WriteLine("{\"alive\":" + (hwnd != IntPtr.Zero || ProcessAlive(pid) ? "true" : "false") + "}");
                    return 0;
                }
                case "waitwin":
                {
                    int limit = rawArgs.Length > 2 ? int.Parse(rawArgs[2], CultureInfo.InvariantCulture) : 30000;
                    Stopwatch sw = Stopwatch.StartNew();
                    while (sw.ElapsedMilliseconds < limit)
                    {
                        IntPtr h = FindMain(pid);
                        if (h != IntPtr.Zero)
                        {
                            Console.WriteLine("{\"ok\":true,\"hwnd\":" + h.ToInt64() + ",\"ms\":" + sw.ElapsedMilliseconds + ",\"t\":" + N(NowMs()) + "}");
                            return 0;
                        }
                        Thread.Sleep(10);
                    }
                    Console.WriteLine("{\"ok\":false,\"ms\":" + sw.ElapsedMilliseconds + "}");
                    return 1;
                }
                case "resize":
                {
                    int w = int.Parse(rawArgs[2], CultureInfo.InvariantCulture);
                    int h = int.Parse(rawArgs[3], CultureInfo.InvariantCulture);
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false}"); return 1; }
                    bool ok = SetWindowPos(hwnd, IntPtr.Zero, 0, 0, w, h, 0x0004 | 0x0010); // NOZORDER | NOACTIVATE
                    Thread.Sleep(120);
                    RECT r = Bounds(hwnd);
                    Console.WriteLine("{\"ok\":" + (ok ? "true" : "false") + ",\"w\":" + (r.Right - r.Left) + ",\"h\":" + (r.Bottom - r.Top) + "}");
                    return ok ? 0 : 1;
                }
                case "focus":
                {
                    bool ok = ForceForeground(hwnd);
                    Console.WriteLine("{\"ok\":" + (ok ? "true" : "false") + ",\"t\":" + N(NowMs()) + "}");
                    return ok ? 0 : 1;
                }
                case "fg":
                {
                    IntPtr fg = GetForegroundWindow();
                    uint fgPid;
                    GetWindowThreadProcessId(fg, out fgPid);
                    Console.WriteLine("{\"hwnd\":" + fg.ToInt64() + ",\"pid\":" + fgPid + ",\"title\":" + J(Title(fg)) + "}");
                    return 0;
                }
                case "shot":
                {
                    // shot <pid> <path> [w] [h] — focus and grab the window area (CopyFromScreen)
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false}"); return 1; }
                    ForceForeground(hwnd);
                    Thread.Sleep(150);
                    string file = rawArgs[2];
                    RECT r = Bounds(hwnd);
                    int w = r.Right - r.Left, h = r.Bottom - r.Top;
                    if (rawArgs.Length > 4) { int.TryParse(rawArgs[3], out w); int.TryParse(rawArgs[4], out h); }
                    using (Bitmap bmp = new Bitmap(w, h))
                    {
                        using (Graphics g = Graphics.FromImage(bmp))
                            g.CopyFromScreen(r.Left, r.Top, 0, 0, new Size(w, h), CopyPixelOperation.SourceCopy);
                        bmp.Save(file, ImageFormat.Png);
                    }
                    Console.WriteLine("{\"ok\":true,\"path\":" + J(file) + "}");
                    return 0;
                }
                case "topmost":
                {
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false}"); return 1; }
                    string mode = rawArgs.Length > 2 ? rawArgs[2].ToLowerInvariant() : "on";
                    IntPtr after = mode == "off" ? new IntPtr(-2) : new IntPtr(-1); // NOTOPMOST / TOPMOST
                    bool ok = SetWindowPos(hwnd, after, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010); // NOSIZE|NOMOVE|NOACTIVATE
                    Console.WriteLine("{\"ok\":" + (ok ? "true" : "false") + ",\"mode\":" + J(mode) + "}");
                    return ok ? 0 : 1;
                }
                case "keys":
                {
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false,\"err\":\"nowindow\"}"); return 1; }
                    if (!ForceForeground(hwnd)) { Console.WriteLine("{\"ok\":false,\"err\":\"nofocus\"}"); return 1; }
                    string spec = rawArgs.Length > 2 ? rawArgs[2] : "";
                    double t = SendSpec(spec);
                    bool fg = GetForegroundWindow() == hwnd;
                    Console.WriteLine("{\"ok\":true,\"t\":" + N(t) + ",\"fg\":" + (fg ? "true" : "false") + "}");
                    return 0;
                }
                case "watchkeys":
                {
                    // watchkeys <pid> <spec> <x> <y> <w> <h> <changedFrac> <timeoutMs> <settleMs> [attempts]
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false,\"err\":\"nowindow\"}"); return 1; }
                    string spec = rawArgs[2];
                    int x = int.Parse(rawArgs[3], CultureInfo.InvariantCulture);
                    int y = int.Parse(rawArgs[4], CultureInfo.InvariantCulture);
                    int w = int.Parse(rawArgs[5], CultureInfo.InvariantCulture);
                    int h = int.Parse(rawArgs[6], CultureInfo.InvariantCulture);
                    double frac = double.Parse(rawArgs[7], CultureInfo.InvariantCulture);
                    int timeout = int.Parse(rawArgs[8], CultureInfo.InvariantCulture);
                    int settle = rawArgs.Length > 9 ? int.Parse(rawArgs[9], CultureInfo.InvariantCulture) : 40;
                    int attempts = rawArgs.Length > 10 ? int.Parse(rawArgs[10], CultureInfo.InvariantCulture) : 1;
                    if (attempts < 1) attempts = 1;
                    RECT r = Bounds(hwnd);
                    int ax = r.Left + x, ay = r.Top + y;

                    for (int att = 1; att <= attempts; att++)
                    {
                        if (!ForceForeground(hwnd)) { Thread.Sleep(120); continue; }
                        Thread.Sleep(120);
                        int[] basePx = Grab(ax, ay, w, h);
                        if (basePx.Length == 0) { Console.WriteLine("{\"ok\":false,\"err\":\"grab\"}"); return 1; }
                        Thread.Sleep(settle);
                        if (GetForegroundWindow() != hwnd) continue;
                        double t0 = SendSpec(spec);
                        Stopwatch sw = Stopwatch.StartNew();
                        double bestFrac = 0;
                        int frames = 0;
                        double tChange = -1;
                        while (sw.ElapsedMilliseconds < timeout)
                        {
                            int[] cur = Grab(ax, ay, w, h);
                            frames++;
                            int changed = 0;
                            for (int i = 0; i < cur.Length; i++)
                            {
                                int a = basePx[i];
                                int b = cur[i];
                                int d = Math.Abs(((a >> 16) & 255) - ((b >> 16) & 255))
                                      + Math.Abs(((a >> 8) & 255) - ((b >> 8) & 255))
                                      + Math.Abs((a & 255) - (b & 255));
                                if (d > 24) changed++;
                            }
                            double f = (double)changed / cur.Length;
                            if (f > bestFrac) bestFrac = f;
                            if (f >= frac)
                            {
                                tChange = NowMs();
                                break;
                            }
                            Thread.Sleep(2);
                        }
                        bool fgOk = GetForegroundWindow() == hwnd;
                        if (tChange > 0 && fgOk)
                        {
                            Console.WriteLine("{\"ok\":true,\"t\":" + N(t0) + ",\"tChange\":" + N(tChange) +
                                ",\"delta\":" + N(tChange - t0) + ",\"frac\":" + N(bestFrac) + ",\"frames\":" + frames +
                                ",\"fg\":true,\"attempts\":" + att + "}");
                            return 0;
                        }
                        if (tChange < 0 && fgOk)
                        {
                            // The key had no visible effect at all (e.g. the
                            // address bar was already focused): not a focus error.
                            Console.WriteLine("{\"ok\":true,\"t\":" + N(t0) + ",\"tChange\":-1,\"delta\":-1,\"frac\":" +
                                N(bestFrac) + ",\"frames\":" + frames + ",\"fg\":true,\"attempts\":" + att + "}");
                            return 1;
                        }
                    }
                    Console.WriteLine("{\"ok\":false,\"err\":\"nofocus\"}");
                    return 1;
                }
                case "close":
                {
                    if (hwnd == IntPtr.Zero) { Console.WriteLine("{\"ok\":false,\"err\":\"nowindow\"}"); return 1; }
                    PostMessage(hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
                    Console.WriteLine("{\"ok\":true}");
                    return 0;
                }
                case "tree":
                {
                    string filter = rawArgs.Length > 2 ? rawArgs[2] : "";
                    Console.WriteLine(TreeJson(pid, filter));
                    return 0;
                }
                default:
                    Console.WriteLine("{\"ok\":false,\"err\":\"unknown\"}");
                    return 2;
            }
        }
        catch (Exception ex)
        {
            Console.WriteLine("{\"ok\":false,\"err\":" + J(ex.Message) + "}");
            return 3;
        }
    }

    static bool ProcessAlive(uint pid)
    {
        if (pid == 0) return false;
        try
        {
            Process p = Process.GetProcessById((int)pid);
            return !p.HasExited;
        }
        catch { return false; }
    }
}
