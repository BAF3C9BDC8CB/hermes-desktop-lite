using System.ComponentModel;
using System.Runtime.InteropServices;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

// Keep the primary touch on our non-activating surface. Only the second
// contact reaches the pointer-aware canvas. No drag through the mouse stack.
internal sealed class WorkContact : NativeWindow, IDisposable
{
    const uint Touch = 2, Down = 0x10006, Move = 0x20006, Up = 0x40000, Cancel = 0x48000;
    [StructLayout(LayoutKind.Explicit, Size = 152)]
    struct Packet
    {
        [FieldOffset(0)] public uint Type;
        [FieldOffset(8)] public uint Device;
        [FieldOffset(12)] public uint Id;
        [FieldOffset(20)] public uint Flags;
        [FieldOffset(40)] public Point Position;
    }
    [DllImport("user32", SetLastError = true)] static extern nint CreateSyntheticPointerDevice(uint type, uint count, uint feedback);
    [DllImport("user32", SetLastError = true)] static extern bool InjectSyntheticPointerInput(nint device, [In] Packet[] input, uint count);
    [DllImport("user32")] static extern void DestroySyntheticPointerDevice(nint device);
    [DllImport("user32", SetLastError = true)] static extern bool SetLayeredWindowAttributes(nint h, uint rgb, byte alpha, uint flags);
    [DllImport("user32")] static extern bool ShowWindow(nint h, int cmd);
    readonly Packet[] frame = new Packet[2];
    readonly Point center;
    nint device;
    bool holding, pressed, primary;
    int contactId;

    internal WorkContact(Rectangle area, Point[] path)
    {
        Check(Environment.Is64BitProcess && OperatingSystem.IsWindowsVersionAtLeast(10, 0, 17763),
            "contact_unsupported", "Work-screen touch requires 64-bit Windows 10 1809 or later.");
        center = FindAnchor(area, path);
        try
        {
            CreateHandle(new CreateParams {
                X = center.X - 24, Y = center.Y - 24, Width = 48, Height = 48,
                Style = unchecked((int)0x80000000), ExStyle = 0x08080088
            });
            if (!SetLayeredWindowAttributes(Handle, 0, 1, 2)) throw new Win32Exception();
            ShowWindow(Handle, 4);
            PinPreview(Handle);
            device = CreateSyntheticPointerDevice(Touch, 2, 3);
            if (device == 0) throw new Win32Exception();
        }
        catch { Dispose(); throw; }
    }

    static Point FindAnchor(Rectangle area, Point[] path)
    {
        for (int y = area.Top + 96; y < area.Bottom - 64; y += 96)
        {
            for (int x = area.Right - 64; x > area.Left + 64; x -= 96)
            {
                if (path.All(p => Math.Abs(p.X - x) > 48 || Math.Abs(p.Y - y) > 48))
                    return new Point(x, y);
            }
        }
        throw new Problem("no_anchor", "No free space for the primary touch.");
    }

    protected override void WndProc(ref Message m)
    {
        int id = (int)((long)m.WParam & 0xffff);
        switch (m.Msg)
        {
            case 0x21: case 0x24b: m.Result = 3; return; // No mouse/pointer activation.
            case 0x84: m.Result = 1; return;
            case 0x246:
                if (((long)m.WParam & 0x20000000) != 0) { primary = true; contactId = id; }
                return;
            case 0x247: case 0x24c:
                if (id == contactId) primary = false;
                return;
            case 0x245: case 0x249: case 0x24a: return;
        }
        base.WndProc(ref m);
    }

    static Packet Contact(uint id, Point p, uint flags) =>
        new() { Type = Touch, Device = Touch, Id = id, Position = p, Flags = flags };

    void Send(uint count)
    {
        if (!InjectSyntheticPointerInput(device, frame, count)) throw new Win32Exception();
    }

    internal async Task Start(WorkPen.PenPacer pacer, Action verify, MotionStats? stats)
    {
        await Task.Delay(32);
        verify();
        Check(WindowFromPoint(center) == Handle, "busy", "The touch anchor is covered.");
        frame[0] = Contact(0, center, Down);
        stats?.Down();
        Send(1);
        holding = true;
        frame[0].Flags = Move;
        for (int i = 0; i < 36 && !primary; i++)
        {
            await pacer.Tick();
            verify();
            Send(1);
        }
        Check(primary, "contact_unavailable", "A separate touch contact was not established.");
    }

    internal void MoveTo(Point p)
    {
        Check(primary, "contact_lost", "The primary contact ended.");
        frame[1] = Contact(1, p, pressed ? Move : Down);
        Send(2);
        pressed = true;
    }

    internal void Finish()
    {
        Check(primary, "contact_lost", "The primary contact ended.");
        frame[1].Flags = Up;
        Send(2);
        pressed = false;
    }

    internal async Task Release(WorkPen.PenPacer pacer)
    {
        if (!holding) return;
        // A normal up may reposition the mouse at the auxiliary point after
        // the drawing is complete. Cancel it and let its window consume the up.
        frame[0].Flags = Cancel;
        frame[1].Flags = Cancel;
        Send(pressed ? 2u : 1u);
        holding = pressed = false;
        for (int i = 0; i < 40 && primary; i++) await pacer.Tick();
        Check(!primary, "contact_release_unconfirmed", "Windows did not acknowledge the end of the touch.");
    }

    public void Dispose()
    {
        if (device != 0) DestroySyntheticPointerDevice(device);
        device = 0;
        if (Handle != 0) DestroyHandle();
    }
}
