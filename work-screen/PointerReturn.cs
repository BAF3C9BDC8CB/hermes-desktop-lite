using System.Runtime.InteropServices;
using static LiteControl.Problem;

namespace LiteControl;

// A foreground gesture borrows the desktop pointer. Never infer ownership from
// the final coordinates alone: a user can move away and back between samples.
internal sealed class PointerReturn
{
    [StructLayout(LayoutKind.Sequential)]
    struct LastInput { public uint Size, Time; }
    [DllImport("user32")] static extern bool GetLastInputInfo(ref LastInput info);
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point p);
    [DllImport("user32")] static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32")] static extern bool GetClipCursor(out ScreenLab.Native.Rect clip);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);

    readonly Point origin;
    readonly Rectangle monitor;
    readonly bool shared;
    Point last;
    uint? stamp;
    bool changed, moved, ended;
    internal string? Result { get; private set; }

    static uint? LastStamp()
    {
        var input = new LastInput { Size = (uint)Marshal.SizeOf<LastInput>() };
        return GetLastInputInfo(ref input) ? input.Time : null;
    }

    internal PointerReturn(bool shared)
    {
        this.shared = shared;
        Check(GetPhysicalCursorPos(out origin), "pointer_unavailable", "Cannot read the desktop pointer.");
        last = origin;
        monitor = Screen.FromPoint(origin).Bounds;
        stamp = LastStamp();
    }

    internal void BeforeMove(bool releasing)
    {
        if (!GetPhysicalCursorPos(out var actual) || actual != last)
        {
            changed = true;
            if (releasing) return;
            throw new Problem("pointer_changed", "Pointer moved during foreground input.");
        }
        if (!shared && (stamp == null || LastStamp() != stamp)) changed = true;
    }

    internal void Sent(Point position, uint time)
    {
        last = position;
        moved = true;
        stamp = time;
    }

    internal void Finish()
    {
        if (ended) return;
        ended = true;
        if (!moved) return;
        if (shared) { Result = "shared"; return; }
        Result = "left_in_place";
        if (changed || stamp == null || LastStamp() != stamp || !GetPhysicalCursorPos(out var p) || p != last) return;
        if (origin == last) { Result = "unchanged"; return; }
        if (GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 || GetAsyncKeyState(4) < 0 ||
            GetAsyncKeyState(5) < 0 || GetAsyncKeyState(6) < 0) return;
        if (Screen.FromPoint(origin).Bounds != monitor || !monitor.Contains(origin) ||
            !GetClipCursor(out var clip) || !clip.Bounds.Contains(origin)) return;
        if (LastStamp() != stamp || !GetPhysicalCursorPos(out p) || p != last) return;
        Result = SetPhysicalCursorPos(origin.X, origin.Y) && GetPhysicalCursorPos(out p) && p == origin
            ? "restored" : "unconfirmed";
    }
}
