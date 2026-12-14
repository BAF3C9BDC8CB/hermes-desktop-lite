using System.ComponentModel;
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

    internal static async Task<string> Draw(Target target, IReadOnlyList<Point> path, Action begin, Action verify)
    {
        Check(OperatingSystem.IsWindowsVersionAtLeast(10, 0, 17763) && Environment.Is64BitProcess,
            "pen_unavailable", "Pen input requires 64-bit Windows 10 1809 or later.");
        var points = path.Select(p => Messages.Absolute(target, p)).ToArray();
        var recipient = Messages.Recipient(target, points[0]);
        foreach (var point in points)
            Check(Messages.Recipient(target, point) == recipient, "occluded", "The stroke must stay on one visible control.");
        var device = CreateSyntheticPointerDevice(PenType, 1, 3);
        if (device == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        void Send(Point p, uint flags)
        {
            var packet = new Packet { Type = PenType, PointerType = PenType, X = p.X, Y = p.Y, Flags = flags, Pressure = 512 };
            if (!InjectSyntheticPointerInput(device, ref packet, 1)) throw new Win32Exception(Marshal.GetLastWin32Error());
        }
        Point last = points[0];
        bool touching = false;
        try
        {
            begin();
            for (int i = 0; i < points.Length; i++)
            {
                verify();
                Check(Messages.Recipient(target, points[i]) == recipient, "target_changed", "Pen recipient changed.");
                Send(points[i], (i == 0 ? Down : Update) | Contact);
                touching = true;
                last = points[i];
                await Task.Delay(5);
            }
            verify();
            Send(last, Up);
            touching = false;
            return "unverified";
        }
        finally
        {
            try { if (touching) Send(last, Up | 0x8000); }
            finally { DestroySyntheticPointerDevice(device); }
        }
    }
}
