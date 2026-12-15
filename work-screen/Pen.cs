using System.ComponentModel;
using Microsoft.Win32.SafeHandles;
using System.Runtime.InteropServices;
using static LiteControl.Problem;

namespace LiteControl;

// An explicit work-screen gesture for ink surfaces that ignore posted mouse messages.
internal static class WorkPen
{
    const uint PenType = 3, Contact = 2 | 4, Down = 0x10000, Update = 0x20000, Up = 0x40000;
    // WinUser.h POINTER_TYPE_INFO, with the pen arm of the union on x64.
    [StructLayout(LayoutKind.Explicit, Size = 152)]
    struct Packet
    {
        [FieldOffset(0)] public uint Type;
        [FieldOffset(8)] public uint PointerType;
        [FieldOffset(20)] public uint Flags;
        [FieldOffset(40)] public int X;
        [FieldOffset(44)] public int Y;
        [FieldOffset(112)] public uint Pressure;
    }
    [DllImport("user32", SetLastError = true)] static extern nint CreateSyntheticPointerDevice(uint type, uint count, uint feedback);
    [DllImport("user32", SetLastError = true)] static extern bool InjectSyntheticPointerInput(nint device, ref Packet packet, uint count);
    [DllImport("user32")] static extern void DestroySyntheticPointerDevice(nint device);

    // A short Task.Delay can span a full 15.6 ms Windows timer tick. A private
    // high-resolution timer keeps the message pump free without changing the
    // global timer resolution. Fall back to normal scheduling if unsupported.
    internal sealed class PenPacer : IDisposable
    {
        [DllImport("kernel32", SetLastError = true)]
        static extern SafeWaitHandle CreateWaitableTimerExW(nint attributes, nint name, uint flags, uint access);
        [DllImport("kernel32", SetLastError = true)]
        static extern bool SetWaitableTimer(SafeWaitHandle timer, ref long due, int period, nint completion, nint arg, bool resume);
        readonly EventWaitHandle? wait;
        internal PenPacer()
        {
            var handle = CreateWaitableTimerExW(0, 0, 2, 0x100002);
            if (handle.IsInvalid) { handle.Dispose(); return; }
            wait = new EventWaitHandle(false, EventResetMode.AutoReset) { SafeWaitHandle = handle };
        }
        internal Task Tick()
        {
            long due = -45000; // Relative, in units of 100 ns.
            if (wait == null || !SetWaitableTimer(wait.SafeWaitHandle, ref due, 0, 0, 0, false))
                return Task.Delay(5);
            return Task.Run(() => wait.WaitOne(50));
        }
        public void Dispose() => wait?.Dispose();
    }

    internal static async Task<string> Draw(Target target, IReadOnlyList<Point> path, Action begin, Action verify, PenCursor cursor, Action<Point> position)
    {
        Check(OperatingSystem.IsWindowsVersionAtLeast(10, 0, 17763) && Environment.Is64BitProcess,
            "pen_unavailable", "Pen input requires 64-bit Windows 10 1809 or later.");
        var points = path.Select(p => Messages.Absolute(target, p)).ToArray();
        var recipient = Messages.Recipient(target, points[0]);
        foreach (var point in points)
            Check(Messages.Recipient(target, point) == recipient, "occluded", "The stroke must stay on one visible control.");
        using var pacer = new PenPacer();
        var device = CreateSyntheticPointerDevice(PenType, 1, 3);
        if (device == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        void Send(Point p, uint flags)
        {
            var packet = new Packet { Type = PenType, PointerType = PenType, X = p.X, Y = p.Y, Flags = flags, Pressure = 512 };
            if (!InjectSyntheticPointerInput(device, ref packet, 1)) throw new Win32Exception(Marshal.GetLastWin32Error());
        }
        Point last = points[0];
        bool touching = false, changedStyle = false;
        try
        {
            verify();
            // A normal pointer down activates its top-level window even on another
            // monitor. Suppress activation at the source, never pull focus back.
            changedStyle = ScreenLab.Native.SetNoActivate(target.H, true);
            begin();
            cursor.Begin();
            for (int i = 0; i < points.Length; i++)
            {
                verify();
                Check(Messages.Recipient(target, points[i]) == recipient, "target_changed", "Pen recipient changed.");
                Send(points[i], (i == 0 ? Down : Update) | Contact);
                cursor.Sent(points[i]);
                touching = true;
                last = points[i];
                position(last);
                await pacer.Tick();
            }
            verify();
            Send(last, Up);
            touching = false;
            return "unverified";
        }
        finally
        {
            try { if (touching) Send(last, Up | 0x8000); }
            finally
            {
                DestroySyntheticPointerDevice(device);
                try { if (changedStyle && target.Live) ScreenLab.Native.SetNoActivate(target.H, false); }
                finally { await cursor.End(last); }
            }
        }
    }
}
