using System.Runtime.InteropServices;
using static ScreenLab.Native;
using Kind = LiteControl.PadRecognizer.Kind;

namespace LiteControl;

// Only user-originated HID reports during a work contact reach this router.
// Bind a gesture to a foreground client at contact start. Never redirect a
// delayed tap to a new focus, another child or the desktop.
internal sealed class PadGestures(GesturePanel? panel, PadSettings settings, Rectangle primary)
{
    readonly PadRecognizer recognizer = new(settings);
    readonly long ready = Environment.TickCount64 + 90;
    readonly record struct Recipient(nint Window, nint Root, int Process, uint Thread, Rectangle Client, Point Start);
    Recipient? target;
    readonly Queue<(Recipient To, PadRecognizer.Action Action, long Time)> pending = new();
    bool ignore, native, suppressed;
    internal int Taps, Buttons, Scrolls, Posted, Skipped;
    internal bool Pending => pending.Count > 0;
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32")] static extern int GetSystemMetrics(int index);
    [DllImport("user32")] static extern bool IsHungAppWindow(nint window);

    internal void NativeEvent()
    {
        native = recognizer.Tracking;
        suppressed = false;
        Skipped += pending.Count;
        pending.Clear();
    }

    internal void Suppression() => suppressed = true;

    Recipient? Resolve()
    {
        if (!GetPhysicalCursorPos(out var point) || !primary.Contains(point)) return null;
        var h = WindowFromPoint(point);
        var root = GetAncestor(h, 2);
        var thread = GetWindowThreadProcessId(h, out int pid);
        if (thread == 0 || pid <= 0 || pid == Environment.ProcessId || root == 0 ||
            root != GetForegroundWindow() || Pid(root) != pid || !Win.IsWindowEnabled(h) ||
            !Win.IsWindowEnabled(root) || !IsWindowVisible(h) || IsHungAppWindow(root) ||
            Win.Class(root) is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd" or "#32768")
            return null;
        if (!Win.GetClientRect(h, out var rect)) return null;
        Point origin = default;
        if (!Win.ClientToScreen(h, ref origin)) return null;
        var client = new Rectangle(origin, rect.Bounds.Size);
        return client.Contains(point) ? new(h, root, pid, thread, client, point) : null;
    }

    internal void Feed(PrecisionPad.Frame frame)
    {
        if (!recognizer.Tracking && frame.Count > 0)
        {
            native = false;
            target = panel == null ? Resolve() : null;
            ignore = panel == null && (target == null || Environment.TickCount64 < ready);
        }
        var result = recognizer.Feed(frame, Environment.TickCount64);
        if (!result.HasValue || ignore || native) return;
        var action = result.Value;
        switch (action.Type)
        {
            case Kind.Tap: Taps++; break;
            case Kind.Press: Buttons++; break;
            case Kind.Wheel: Scrolls++; break;
        }
        if (panel != null)
        {
            if (panel.Waiting == (int)action.Type) panel.Offer((int)action.Type, action.Delta);
            return;
        }
        if (!suppressed || target is not { } to || pending.Count >= 12) { Skipped++; return; }
        pending.Enqueue((to, action, Environment.TickCount64));
    }

    static bool Modified() => GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 || GetAsyncKeyState(4) < 0 ||
        GetAsyncKeyState(16) < 0 || GetAsyncKeyState(17) < 0 || GetAsyncKeyState(18) < 0;

    internal void Flush()
    {
        long now = Environment.TickCount64;
        while (pending.TryPeek(out var item))
        {
            bool scroll = item.Action.Type == Kind.Wheel;
            if (now - item.Time < (scroll ? 48 : 96)) return;
            pending.Dequeue();
            if (now - item.Time > 220 || !suppressed || Modified() || Resolve() is not { } here ||
                here with { Start = item.To.Start } != item.To ||
                Math.Abs(here.Start.X - item.To.Start.X) > 5 || Math.Abs(here.Start.Y - item.To.Start.Y) > 5)
            {
                Skipped++;
                continue;
            }
            try
            {
                var h = here.Window;
                if (scroll)
                {
                    if (PostMessageW(h, 0x20a, item.Action.Delta << 16, Messages.Packed(here.Start))) Posted++;
                    else Skipped++;
                }
                else
                {
                    if (GetSystemMetrics(23) != 0) { Skipped++; continue; }
                    int xy = Messages.Packed(Win.Local(h, here.Start));
                    if (!PostMessageW(h, 0x201, 1, xy)) { Skipped++; continue; }
                    if (Pid(h) == here.Process && PostMessageW(h, 0x202, 0, xy)) Posted++;
                    else Skipped++;
                }
            }
            catch (Exception ex) when (ex is Problem or System.ComponentModel.Win32Exception)
            {
                // A disappearing or resized control invalidates the gesture.
                Skipped++;
            }
        }
    }
}
