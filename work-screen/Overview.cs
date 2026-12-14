using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed partial class Engine
{
    sealed record Layer(Target Target, Layout Layout);
    sealed record Overview(string Revision, Rectangle Area, Layer[] Stack);
    Overview? overview;
    sealed record PointerTarget(Target Target, Layout Layout, nint Receiver, Point Absolute, bool CanType);
    PointerTarget? seat;
    Point hotspot;
    long showUntil;
    internal Point? WorkHotspot => Environment.TickCount64 < showUntil && pauseReason == null ? hotspot : null;
    void TrackPointer(Point absolute)
    {
        hotspot = absolute;
        showUntil = Environment.TickCount64 + 580;
    }

    void RememberPointer(Target t, LocalPointer pointer, bool canType)
    {
        seat = new PointerTarget(t, t.Current, pointer.Receiver, pointer.Last, canType);
    }

    PointerTarget? CurrentSeat(Overview view)
    {
        var last = seat;
        if (last == null || !view.Stack.Any(l => l.Target == last.Target && l.Layout == last.Layout) ||
            !Win.IsWindowEnabled(last.Target.H) || !Win.IsWindowEnabled(last.Receiver) ||
            GetAncestor(last.Receiver, 2) != last.Target.H || WindowFromPoint(last.Absolute) != last.Receiver)
            return null;
        return last;
    }

    // Owned dialogs and transient menus share the work area. Only observe them
    // while their parent is managed. Never move or restore a transient surface.
    readonly Dictionary<nint, Target> transient = [];

    bool RelatedPopup(nint h, Rectangle area)
    {
        uint thread = GetWindowThreadProcessId(h, out var id);
        if (thread == 0 || !targets.Values.Any(t => t.Id == id && t.Moved && t.Live) ||
            !IsWindowVisible(h) || IsIconic(h) || !Win.IsWindowEnabled(h) ||
            Win.Class(h) is "SysShadow" or "tooltips_class32" || !Win.Usable(h) ||
            !area.Contains(Win.Client(h))) return false;
        var root = GetAncestor(h, 3);
        if (root != h)
            return targets.TryGetValue(root, out var parent) && parent.Id == id && parent.Live &&
                parent.Moved && area.Contains(Win.Client(root));
        // Some frameworks create an unowned popup on the same UI thread.
        return IsPopup(h) && targets.Values.Any(t => t.Id == id && t.Moved && t.Live &&
            GetWindowThreadProcessId(t.H, out _) == thread && area.Contains(Win.Client(t.H)));
    }
    void ClearTransient()
    {
        foreach (var t in transient.Values) t.Dispose();
        transient.Clear();
        seat = null;
    }

    // EnumWindows supplies stacking order. Actual hit-testing below remains
    // authoritative when a window has holes or a new popup covers the pixel.
    Layer[] Layers(Rectangle area)
    {
        var order = new List<nint>();
        EnumWindows((h, _) =>
        {
            if (IsWindowVisible(h) && !IsIconic(h)) order.Add(h);
            return true;
        }, 0);
        var stack = new List<Target>();
        foreach (var h in order)
        {
            if (targets.TryGetValue(h, out var t))
            {
                if (t.Moved && t.Live) stack.Add(t);
                continue;
            }
            if (!RelatedPopup(h, area)) continue;
            if (!transient.TryGetValue(h, out t) || !t.Live)
            {
                if (t != null) { transient.Remove(h); t.Dispose(); }
                transient[h] = t = new Target(Pid(h), h);
            }
            stack.Add(t);
        }
        foreach (var popup in transient.Values.Where(p => !stack.Contains(p)).ToArray())
        {
            transient.Remove(popup.H);
            popup.Dispose();
        }
        return stack.Select(t => new Layer(t, Layout.Read(t.H)))
            .Where(item => area.Contains(item.Layout.Client)).ToArray();
    }

    static Rectangle Relative(Rectangle r, Rectangle area) =>
        new(r.X - area.X, r.Y - area.Y, r.Width, r.Height);

    object Describe(Overview view, string? path)
    {
        Guard();
        Check(view.Area == Destination("virtual").Bounds && view.Stack.SequenceEqual(Layers(view.Area)),
            "stale_observation", "The work display changed. Observe it again.");
        overview = view;
        var last = CurrentSeat(view);
        return new
        {
            ok = true,
            path,
            width = view.Area.Width,
            height = view.Area.Height,
            scope = "virtual",
            coordinate_space = "display_physical_px",
            revision = view.Revision,
            pointer = last == null ? null : new {
                x = last.Absolute.X - view.Area.X, y = last.Absolute.Y - view.Area.Y,
                window = (long)last.Target.H, keyboard = last.CanType
            },
            windows = view.Stack.Select((item, z) => new
            {
                window = (long)item.Target.H,
                pid = item.Target.Id,
                app = item.Target.App,
                popup = !item.Target.Moved,
                z,
                bounds = Win.Box(Relative(item.Layout.Bounds, view.Area)),
                client = Win.Box(Relative(item.Layout.Client, view.Area))
            }).ToArray()
        };
    }

    Overview ObserveDisplay()
    {
        var area = Destination("virtual").Bounds;
        Check(Screen.AllScreens.All(s => s.DeviceName == work!.DeviceName || !s.Bounds.IntersectsWith(area)),
            "display_changed", "Desktop regions overlap");
        return new Overview(Guid.NewGuid().ToString("N"), area, Layers(area));
    }

    async Task<object> DisplayAction(Request q)
    {
        if (q.Command == "observe") return Describe(ObserveDisplay(), null);
        if (q.Command == "capture") return await Capture(q, null);
        var view = overview ?? throw new Problem("stale_observation", "Observe the work display first.");
        Check(q.Need("revision") == view.Revision, "stale_observation", "Observe the work display again.");
        overview = null;
        var area = Destination("virtual").Bounds;
        Check(view.Area == area && view.Stack.SequenceEqual(Layers(area)),
            "stale_observation", "Window positions or order changed. Observe the work display again.");
        if (q.Command is "key" or "type")
        {
            var last = CurrentSeat(view);
            Check(last?.CanType == true, "focus_required", "Click the intended control on the work screen first.");
            var focused = last!.Target;
            var keys = new Request(q.Command, new(q.Options)
            {
                ["window"] = ((long)focused.H).ToString(), ["revision"] = focused.Observe()
            });
            keys.Options.Remove("display");
            if (q.Command == "type") keys.Options["via"] = "message";
            Check(focused.Current == last.Layout, "stale_observation", "Input control moved.");
            return await Act(keys, focused, keyboard: last.Receiver);
        }
        var path = q.Command == "drag" ? Stroke.Parse(q.Need("path")) : null;
        if (path != null && q.Options.GetValueOrDefault("via") == "desktop")
        {
            Check(view.Stack.Length == 0 && targets.Count == 0, "busy", "Release work windows before a desktop gesture.");
            var surface = new LocalPointer(area, path);
            void Begin() { Guard(); seat = null; MayHaveActed = true; }
            var input = await surface.Perform(false, Begin, Guard, penCursor, TrackPointer);
            return new { ok = true, action = "drag", route = "desktop_pointer", input, effect = "unverified", recapture_required = true };
        }
        var point = path?[0] ?? Messages.PointOf(q);
        Check(point.X < area.Width && point.Y < area.Height, "outside_display", "Choose a work display pixel.");
        point.Offset(area.Location);
        nint actual = GetAncestor(WindowFromPoint(point), 2);
        var hit = view.Stack.FirstOrDefault(l => l.Target.H == actual && l.Layout.Bounds.Contains(point));
        Check(hit != null,
            "occluded", "Choose a visible part of a managed window.");
        var t = hit!.Target;
        t.Refresh();
        Check(hit.Layout == t.Current, "stale_observation", "Target moved. Observe again.");
        var client = hit.Layout.Client;
        Check(q.Command == "select" || client.Contains(point), "outside_window", "Choose a client pixel.");
        var localPath = path?.Select(p => new Point(p.X + area.Left - client.Left, p.Y + area.Top - client.Top)).ToList();
        if (localPath != null)
            foreach (var p in localPath) Messages.Absolute(t, p);
        Present(t);
        if (q.Command == "select")
        {
            seat = null;
            Check(GetAncestor(WindowFromPoint(point), 2) == t.H, "occluded", "Target is covered.");
            return new { ok = true, action = "select", window = (long)t.H, pid = t.Id, recapture_required = true };
        }
        var local = new Request(q.Command, new(q.Options)
        {
            ["window"] = ((long)t.H).ToString(),
            ["revision"] = t.Observe(),
            ["x"] = (point.X - client.X).ToString(),
            ["y"] = (point.Y - client.Y).ToString()
        });
        local.Options.Remove("display");
        Check(t.Current == hit.Layout, "stale_observation", "Target moved. Observe again.");
        return await Act(local, t, localPath);
    }
}
