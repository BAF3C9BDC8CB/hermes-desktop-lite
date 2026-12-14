using System.ComponentModel;
using System.Runtime.InteropServices;

namespace ScreenLab;

internal static class Native
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct Rect
    {
        public int Left, Top, Right, Bottom;
        public Rectangle Bounds => Rectangle.FromLTRB(Left, Top, Right, Bottom);
    }

    [DllImport("user32")] internal static extern nint GetForegroundWindow();
    [DllImport("user32")] internal static extern bool IsWindowVisible(nint h);
    [DllImport("user32")] internal static extern bool IsIconic(nint h);
    [DllImport("user32")] internal static extern bool IsZoomed(nint h);
    [DllImport("user32")] internal static extern uint GetWindowThreadProcessId(nint h, out int pid);
    [DllImport("user32", SetLastError = true)] internal static extern bool GetWindowRect(nint h, out Rect rect);
    [DllImport("user32", SetLastError = true)] internal static extern bool SetWindowPos(nint h, nint after, int x, int y, int w, int height, uint flags);
    [DllImport("user32")] internal static extern nint WindowFromPoint(Point pt);
    [DllImport("user32")] internal static extern bool PrintWindow(nint h, nint dc, uint flags);
    [DllImport("user32")] internal static extern nint GetAncestor(nint h, uint flags);

    internal delegate bool Visit(nint hwnd, nint data);
    [DllImport("user32")] internal static extern bool EnumWindows(Visit callback, nint data);
    [DllImport("user32")] internal static extern bool PostMessageW(nint h, uint message, nint w, nint l);
    internal static int Pid(nint h) { GetWindowThreadProcessId(h, out var pid); return pid; }
    internal static Rectangle Bounds(nint h)
    {
        if (!GetWindowRect(h, out var r)) throw new Win32Exception();
        return r.Bounds;
    }
    internal static void Place(nint h, Rectangle r, bool raise)
    {
        // HWND_TOP is not topmost. Preserve the z order on the return trip.
        const uint noActivate = 0x10, noOwnerZOrder = 0x200, noZOrder = 4;
        if (!SetWindowPos(h, 0, r.X, r.Y, r.Width, r.Height, noActivate | noOwnerZOrder | (raise ? 0 : noZOrder)))
            throw new Win32Exception();
    }
    [DllImport("user32", EntryPoint = "GetWindowLongW", SetLastError = true)] static extern int GetWindowLong(nint h, int index);
    [DllImport("user32", SetLastError = true)] static extern int SetWindowLongW(nint h, int index, int value);
    internal static bool SetNoActivate(nint h, bool enabled)
    {
        const int style = -20, noActivate = 0x08000000;
        var current = GetWindowLong(h, style);
        if (current == 0 && Marshal.GetLastWin32Error() != 0) throw new Win32Exception();
        int next = enabled ? current | noActivate : current & ~noActivate;
        if (next == current) return false;
        int previous = SetWindowLongW(h, style, next);
        if (previous == 0 && Marshal.GetLastWin32Error() != 0) throw new Win32Exception();
        return (previous & noActivate) != (next & noActivate);
    }
    internal static bool IsTopmost(nint h) => (GetWindowLong(h, -20) & 0x8) != 0;
    internal static bool IsPopup(nint h) => (GetWindowLong(h, -16) & unchecked((int)0x80000000)) != 0;

    internal static void PinPreview(nint h)
    {
        const uint noSize = 1, noMove = 2, noActivate = 0x10, noOwnerZOrder = 0x200;
        // This window never activates. Pin the live HWND without changing focus.
        SetWindowPos(h, -1, 0, 0, 0, 0, noSize | noMove | noActivate | noOwnerZOrder);
    }

    internal static void RevealForHandoff(nint h)
    {
        // A background HWND_TOP request may leave the target underneath the foreground window.
        // Only promote an ordinary window for the duration of this explicit handoff.
        const uint noSize = 1, noMove = 2, noActivate = 0x10, noOwnerZOrder = 0x200;
        const uint flags = noSize | noMove | noActivate | noOwnerZOrder;
        nint topmost = -1, normal = -2;
        if (!SetWindowPos(h, topmost, 0, 0, 0, 0, flags))
            throw new Win32Exception();
        if (!SetWindowPos(h, normal, 0, 0, 0, 0, flags) && IsTopmost(h) &&
            !SetWindowPos(h, normal, 0, 0, 0, 0, flags | 0x20))
            throw new Win32Exception();
    }
    internal static void RaiseWithoutFocus(nint window)
    {
        const uint noSize = 1, noMove = 2, noActivate = 0x10, noOwnerZOrder = 0x200;
        if (!SetWindowPos(window, 0, 0, 0, 0, 0, noSize | noMove | noActivate | noOwnerZOrder))
            throw new Win32Exception();
    }

    internal static void Require(bool ok, string message)
    {
        if (!ok) throw new InvalidOperationException(message);
    }
}
