using System.Runtime.InteropServices;
using static LiteControl.Problem;
using static ScreenLab.Native;

namespace LiteControl;

// A press is local to the receiving HWND for the lifetime of one request.
// No system mouse down, focus switch, SetCapture or pointer warp.
internal sealed class LocalPointer
{
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point position);
    internal static bool MouseOn(Rectangle area) => GetPhysicalCursorPos(out var p) && area.Contains(p);
    nint foreground;
    readonly Rectangle area;
    readonly Target? target;
    readonly Point[] points;
    readonly nint recipient;
    int samples, onWork, foregroundChanges, captured;
    readonly int owner;

    [DllImport("user32")] static extern nint GetShellWindow();
    internal LocalPointer(Rectangle area, IReadOnlyList<Point> path)
    {
        this.area = area;
        points = path.Select(p =>
        {
            Check(p.X >= 0 && p.Y >= 0 && p.X < area.Width && p.Y < area.Height, "outside_display", "Path leaves the work display.");
            return new Point(p.X + area.Left, p.Y + area.Top);
        }).ToArray();
        recipient = WindowFromPoint(points[0]);
        owner = Pid(recipient);
        Check(owner > 0 && Pid(GetShellWindow()) == owner && Win.Class(recipient) == "SysListView32" &&
            Win.Class(GetAncestor(recipient, 2)) is "Progman" or "WorkerW",
            "not_desktop", "Choose the desktop background, away from icons and the taskbar.");
        foreach (var p in points) VerifyPoint(p);
    }

    internal LocalPointer(Target target, IReadOnlyList<Point> path)
    {
        this.target = target;
        owner = target.Id;
        area = target.Current.ScreenBounds;
        points = path.Select(p => Messages.Absolute(target, p)).ToArray();
        recipient = Messages.Recipient(target, points[0]);
        foreach (var p in points) VerifyPoint(p);
    }

    // WinUI islands use pointer input and don't consume posted strokes.
    internal bool UsesContacts => Win.Class(recipient) == "Microsoft.UI.Content.DesktopChildSiteBridge";
    internal bool IsEdit => points.Length == 1 && Messages.IsEdit(recipient);
    internal nint Receiver => recipient;
    internal Point Last => points[^1];

    void VerifyPoint(Point p)
    {
        var hit = target == null ? WindowFromPoint(p) : Messages.Recipient(target, p);
        Check(hit == recipient && Pid(recipient) == owner, "target_changed", "The stroke must stay on one unobstructed control.");
    }

    void Sample()
    {
        samples++;
        if (GetForegroundWindow() != foreground) foregroundChanges++;
        if (GetPhysicalCursorPos(out var mouse) && area.Contains(mouse)) onWork++;
        if (Messages.IsCapturing(recipient)) captured++;
    }

    internal async Task<object> Perform(bool contact, Action begin, Action verify, PenCursor cursor,
        Action<Point> position, bool popup = false, MotionStats? stats = null)
    {
        using var pacer = new WorkPen.PenPacer();
        foreground = GetForegroundWindow();
        string receiver = Win.Class(recipient);
        bool mouseStartedOnWork = MouseOn(area);
        if (contact)
        {
            Check(UsesContacts && target != null, "contact_unsupported", "This control has no independent touch route.");
            cursor.Begin(true);
            try { await DrawContact(begin, verify, position, pacer, stats); }
            finally { await cursor.End(Last); }
        }
        else if (target != null && IsEdit && Messages.TryCaret(recipient, Last, begin))
        {
            position(Last);
            Sample();
        }
        else
        {
            stats?.Down();
            await PostGesture(begin, verify, position, pacer, popup);
            stats?.Up();
        }
        return new
        {
            receiver, samples, captured,
            mouse_started_on_work = mouseStartedOnWork,
            mouse_on_work = onWork,
            foreground_changed_samples = foregroundChanges,
            after_contact_mouse_on_work = MouseOn(area),
            capture_still_held = captured > 0 && Messages.IsCapturing(recipient)
        };
    }

    async Task DrawContact(Action begin, Action verify, Action<Point> position, WorkPen.PenPacer pacer, MotionStats? stats)
    {
        using (var pair = new WorkContact(area, points))
        {
            try
            {
                await pair.Start(pacer, verify, stats);
                begin();
                foreach (var p in points)
                {
                    verify();
                    VerifyPoint(p);
                    pair.MoveTo(p);
                    position(p);
                    await pacer.Tick();
                    Sample();
                }
                var waitFrom = Environment.TickCount64;
                while (stats?.WaitingForGesture == true)
                {
                    verify();
                    VerifyPoint(Last);
                    Check(Environment.TickCount64 - waitFrom < 50_000, "panel_timeout", "No gesture received.");
                    pair.MoveTo(Last);
                    await Task.Delay(15);
                    Sample();
                }
                verify();
                pair.Finish();
                await pacer.Tick();
            }
            finally { await pair.Release(pacer); }
            stats?.Up();
            // Wait for queued pointer messages before removing their receiver.
            await Task.Delay(42);
        }
        await Task.Delay(24);
    }

    async Task PostGesture(Action begin, Action verify, Action<Point> position, WorkPen.PenPacer pacer, bool popup)
    {
        var local = points.Select(p => Messages.Packed(Win.Local(recipient, p))).ToArray();
        begin();
        VerifyPoint(points[0]);
        int last = local[0];
        // Qt arms mouse-leave tracking on enter. A leave dispatched before
        // the press can invalidate the whole stroke.
        Messages.Send(recipient, 0x200, 0, last);
        Messages.Send(recipient, 0x201, 1, last);
        try
        {
            position(points[0]);
            if (points.Length == 1)
            {
                if (!popup) await Task.Delay(28);
                Sample();
            }
            for (int i = 1; i < points.Length; i++)
            {
                verify();
                VerifyPoint(points[i]);
                Messages.Send(recipient, 0x200, 1, local[i]);
                last = local[i];
                position(points[i]);
                await pacer.Tick();
                Sample();
            }
        }
        finally
        {
            if (Pid(recipient) == owner && (target == null || target.Live && GetAncestor(recipient, 2) == target.H))
                Messages.Send(recipient, 0x202, 0, last);
        }
        for (int i = 0; i < 12 && captured > 0 && Messages.IsCapturing(recipient); i++) await pacer.Tick();
    }
}
