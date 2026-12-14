using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed partial class Engine
{
    sealed record Layer(Target Target, Layout Layout);
    sealed record Overview(string Revision, Rectangle Area, Layer[] Stack);
    Overview? overview;

    // Enumerate top to bottom. Never let a managed rectangle substitute for
    // the real hit test: another app or a popup can cover the selected pixel.
    Layer[] Layers(Rectangle area)
    {
        var stack = new List<Target>();
        EnumWindows((h, _) =>
        {
            if (!targets.TryGetValue(h, out var t) || !t.Moved || !t.Live ||
                !IsWindowVisible(h) || IsIconic(h)) return true;
            stack.Add(t);
            return true;
        }, 0);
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
        return new
        {
            ok = true,
            path,
            width = view.Area.Width,
            height = view.Area.Height,
            scope = "virtual",
            coordinate_space = "display_physical_px",
            revision = view.Revision,
            windows = view.Stack.Select((item, z) => new
            {
                window = (long)item.Target.H,
                pid = item.Target.Id,
                app = item.Target.App,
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
        var point = Messages.PointOf(q);
        Check(point.X < area.Width && point.Y < area.Height, "outside_display", "Choose a work display pixel.");
        point.Offset(area.Location);
        var hit = view.Stack.FirstOrDefault(l => l.Layout.Bounds.Contains(point));
        Check(hit != null && GetAncestor(WindowFromPoint(point), 2) == hit.Target.H,
            "occluded", "Choose a visible part of a managed window.");
        var t = hit!.Target;
        t.Refresh();
        Check(hit.Layout == t.Current, "stale_observation", "Target moved. Observe again.");
        var client = hit.Layout.Client;
        Check(q.Command == "select" || client.Contains(point), "outside_window", "Choose a client pixel.");
        Present(t);
        if (q.Command == "select")
        {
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
        Check(t.Current == hit.Layout, "stale_observation", "Target moved. Observe again.");
        return await Act(local, t);
    }
}
