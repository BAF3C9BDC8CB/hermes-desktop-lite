using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

// Win11 precision touchpad injection. No button, tap or gesture actions.
// https://learn.microsoft.com/windows/win32/input-precisiontouchpad/createsyntheticpointerdevice2
sealed class TouchpadSlide(nint window, Rectangle bounds)
{
    [StructLayout(LayoutKind.Sequential)]
    struct Creation
    {
        public uint type, count, feedback;
        public nint monitor;
        public uint width, height, options;
    }

    // x64 POINTER_TYPE_INFO with the POINTER_TOUCH_INFO union member.
    [StructLayout(LayoutKind.Explicit, Size = 152)]
    struct Packet
    {
        [FieldOffset(0)] public uint type;
        [FieldOffset(12)] public uint id;
        [FieldOffset(20)] public uint flags;
        [FieldOffset(48)] public int x;
        [FieldOffset(52)] public int y;
        [FieldOffset(72)] public uint time;
    }
    [DllImport("user32", SetLastError = true)] static extern nint CreateSyntheticPointerDevice2(ref Creation c);
    [DllImport("user32", SetLastError = true)] static extern bool InjectSyntheticPointerInput(nint device, ref Packet packet, uint count);
    [DllImport("user32")] static extern void DestroySyntheticPointerDevice(nint device);
    [DllImport("user32")] static extern nint GetForegroundWindow();
    [DllImport("user32")] static extern nint WindowFromPoint(Point p);
    [DllImport("user32")] static extern nint GetAncestor(nint h, uint kind);
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point p);
    [DllImport("user32")] static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);

    public static bool Supported => Environment.Is64BitProcess && OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000)
        && NativeLibrary.TryGetExport(GetModuleHandleW("user32.dll"), "CreateSyntheticPointerDevice2", out _);
    [DllImport("kernel32", CharSet = CharSet.Unicode, ExactSpelling = true)] static extern nint GetModuleHandleW(string name);

    static bool Available(nint front) => GetForegroundWindow() == front && GetAsyncKeyState(27) >= 0
        && GetAsyncKeyState(1) >= 0 && GetAsyncKeyState(2) >= 0;
    bool Inside(Point p) => bounds.Contains(p) && GetAncestor(WindowFromPoint(p), 2) == window;

    public void Run(CancellationToken token)
    {
        if (!Supported) throw new NotSupportedException("此系统不支持模拟触控板");
        var spec = new Creation { type = 5, count = 1, feedback = 3, width = 12000, height = 7500, options = 1 };
        var device = CreateSyntheticPointerDevice2(ref spec);
        if (device == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        var packet = new Packet { type = 5, flags = 0x4006, x = 6000, y = 3500 };
        bool down = false;
        var front = GetForegroundWindow();
        try
        {
            if (token.IsCancellationRequested) return;
            var center = new Point(bounds.Left + bounds.Width / 2, bounds.Top + bounds.Height / 2);
            if (!Available(front) || !Inside(center) || !SetPhysicalCursorPos(center.X, center.Y))
                throw new InvalidOperationException("请保持测试面板可见");
            var sw = Stopwatch.StartNew();
            var amplitude = Math.Min(580, bounds.Width / 3);
            while (!token.IsCancellationRequested)
            {
                if (!Available(front) || !GetPhysicalCursorPos(out var p) || !Inside(p) || sw.Elapsed.TotalSeconds > 68)
                    throw new InvalidOperationException("模拟滑动已停止");
                packet.time = (uint)sw.ElapsedMilliseconds + 1;
                packet.x = 6000 + (int)(amplitude * Math.Sin(sw.Elapsed.TotalMilliseconds * Math.Tau / 640));
                if (!InjectSyntheticPointerInput(device, ref packet, 1)) throw new Win32Exception(Marshal.GetLastWin32Error());
                down = true;
                if (token.WaitHandle.WaitOne(7)) break;
            }
        }
        finally
        {
            if (down && packet.time >= 350 && Available(front))
            {
                packet.flags = 0x4000;
                packet.time += 10;
                InjectSyntheticPointerInput(device, ref packet, 1);
            }
            DestroySyntheticPointerDevice(device);
        }
    }
}
