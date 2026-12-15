using System.Windows.Automation;
using System.Runtime.InteropServices;
using System.Windows.Media;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed record Field(AutomationElement Element, Rectangle Bounds, string Role, string? Label);

internal static partial class Controls
{
    static Rectangle Frame(AutomationElement e)
    {
        var b = e.Current.BoundingRectangle;
        return b.IsEmpty ? Rectangle.Empty : new Rectangle((int)b.X, (int)b.Y, (int)b.Width, (int)b.Height);
    }
    internal static object Inspect(Target t, bool labels)
    {
        var layout = t.Current;
        var root = AutomationElement.FromHandle(t.H);
        var condition = new OrCondition(new[] { ControlType.Edit, ControlType.Document, ControlType.Button,
            ControlType.CheckBox, ControlType.RadioButton, ControlType.ListItem, ControlType.TabItem,
            ControlType.ComboBox, ControlType.TreeItem, ControlType.Slider, ControlType.Spinner,
            ControlType.ScrollBar, ControlType.List, ControlType.DataGrid, ControlType.Table, ControlType.Pane, ControlType.Tree }
            .Select(k => new PropertyCondition(AutomationElement.ControlTypeProperty, k)).ToArray<Condition>());
        var items = new List<object>();
        foreach (AutomationElement e in root.FindAll(TreeScope.Descendants, condition))
        {
            if (items.Count >= 100) break;
            var c = e.Current;
            if (c.IsPassword || c.ProcessId != t.Id || !c.IsEnabled || c.IsOffscreen) continue;
            var rect = Frame(e);
            if (!layout.Client.Contains(rect) || rect.Width < 2 || rect.Height < 2) continue;
            var (role, actions, state) = Describe(e, c.ControlType);
            if (actions.Length == 0) continue;
            int key = items.Count + 1;
            string? name = labels ? c.Name : null;
            t.Fields[key] = new(e, rect, role, name);
            rect.Offset(-layout.Client.X, -layout.Client.Y);
            items.Add(new { field = key, role, actions, state, bounds = Win.Box(rect), label = name?[..Math.Min(100, name.Length)] });
        }
        Check(!t.Refresh(), "stale_observation", "Window moved during inspection");
        return items;
    }
    static Field Resolve(Target t, Request req, string? role)
    {
        var key = req.Number("field", 1);
        if (!t.Fields.TryGetValue(key, out var field) || role != null && field.Role != role)
            throw new Problem("unknown_field", "Inspect again and use the matching control type");
        var e = field.Element;
        var c = e.Current;
        Check(c.IsEnabled && !c.IsOffscreen && !c.IsPassword && c.ProcessId == t.Id && Frame(e) == field.Bounds &&
            (field.Label == null || c.Name == field.Label),
            "stale_observation", "Control changed since inspect");
        var top = AutomationElement.FromHandle(t.H);
        var current = e;
        for (int i = 0; i < 60 && current != null; i++)
        {
            if (Automation.Compare(current, top)) return field;
            current = TreeWalker.RawViewWalker.GetParent(current);
        }
        throw new Problem("stale_observation", "Control no longer belongs to target");
    }
    internal static void ValidateField(Target t, Request req) => Resolve(t, req, null);
    internal static (string effect, string route) Replace(Target t, Request req, Action commit)
    {
        var control = Resolve(t, req, "edit").Element;
        var pattern = (ValuePattern)control.GetCurrentPattern(ValuePattern.Pattern);
        string text = req.Need("text");
        Check(!pattern.Current.IsReadOnly && !text.Contains('\0'), "invalid_value", "Choose a writable field.");
        commit();
        Resolve(t, req, "edit");
        // The WinForms UIA provider focuses the edit before replacing its value.
        // WM_SETTEXT has the same whole-field semantics without activating its parent.
        nint h = PlainEdit(t, control);
        if (h != 0)
        {
            Check(!pattern.Current.IsReadOnly, "invalid_value", "Choose a writable field.");
            Check(SendMessageTimeoutW(h, 0x000c, 0, text, 0x23, 1200, out var accepted) != 0 && accepted != 0,
                "edit_timeout", "Edit replacement was not confirmed");
            return (pattern.Current.Value == text ? "verified" : "unknown", "edit_set_text");
        }
        pattern.SetValue(text);
        return (pattern.Current.Value == text ? "verified" : "unknown", "uia_set_value");
    }
    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern nint SendMessageTimeoutW(nint h, uint msg, nint undo, string text, uint flags, uint ms, out nint result);

    static nint PlainEdit(Target t, AutomationElement e)
    {
        nint h = e.Current.NativeWindowHandle;
        if (h == 0 || Pid(h) != t.Id || GetAncestor(h, 2) != t.H || !Win.IsWindowEnabled(h)) return 0;
        var name = Win.Class(h);
        return name.Equals("Edit", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("WindowsForms10.EDIT.", StringComparison.OrdinalIgnoreCase) ? h : 0;
    }
    internal static Task<(string effect, string route)> SetClickedEdit(Target t, nint handle, string text, Action begin)
    {
        var control = AutomationElement.FromHandle(handle);
        var state = control.Current;
        Check(state.ControlType == ControlType.Edit && !state.IsPassword && state.IsEnabled && !state.IsOffscreen &&
            state.ProcessId == t.Id && PlainEdit(t, control) == handle && t.Current.Client.Contains(Frame(control)),
            "target_changed", "The clicked edit is unavailable. Inspect the window and use its field ID.");
        return WriteValue(t, control, handle, text, begin);
    }
    internal static Task<(string effect, string route)> SetValue(Target t, Request req, string text, Action begin)
    {
        var control = Resolve(t, req, "edit").Element;
        // Some MSAA-backed providers activate WinForms when SetValue is invoked.
        // Use the exact native edit control when UIA can prove its identity.
        nint h = req.Options.GetValueOrDefault("via") == "uia" ? 0 : PlainEdit(t, control);
        return WriteValue(t, control, h, text, begin);
    }
    static async Task<(string effect, string route)> WriteValue(Target t, AutomationElement control, nint h, string text, Action begin)
    {
        var pattern = (ValuePattern)control.GetCurrentPattern(ValuePattern.Pattern);
        Check(!pattern.Current.IsReadOnly && pattern.Current.Value == "", "occupied_field", "Only writable empty controls are accepted");
        begin();
        if (h == 0)
        {
            Check(pattern.Current.Value == "" && !pattern.Current.IsReadOnly, "target_changed", "Field changed before insertion");
            pattern.SetValue(text);
        }
        else
        {
            Check(PlainEdit(t, control) == h && !control.Current.IsPassword && !pattern.Current.IsReadOnly && pattern.Current.Value == "",
                "target_changed", "Edit changed before insertion");
            Check(SendMessageTimeoutW(h, 0x00c2, 1, text, 0x23, 1200, out _) != 0, "edit_timeout", "Edit insertion was not confirmed");
        }
        for (int delay = 15; pattern.Current.Value != text && delay <= 120; delay *= 2) await Task.Delay(delay);
        return (pattern.Current.Value == text ? "verified" : "unknown", h != 0 ? "edit_replace_sel" : "uia_value");
    }
    internal static (string effect, string route) Invoke(Target t, Request req, Action begin)
    {
        var e = Resolve(t, req, "button").Element;
        var pattern = (InvokePattern)e.GetCurrentPattern(InvokePattern.Pattern);
        nint h = e.Current.NativeWindowHandle;
        string cls = Win.Class(h);
        bool native = h != 0 && Pid(h) == t.Id && GetAncestor(h, 2) == t.H && Win.IsWindowEnabled(h)
            && (cls.Equals("Button", StringComparison.OrdinalIgnoreCase) || cls.StartsWith("WindowsForms10.BUTTON.", StringComparison.OrdinalIgnoreCase));
        begin();
        if (native)
        {
            Check(PostMessageW(h, 0xf5, 0, 0), "message_rejected", "Button rejected the click");
            return ("unverified", "button_click");
        }
        pattern.Invoke();
        return ("unverified", "uia_invoke");
    }
}

internal static partial class Messages
{
    internal static Point PointOf(Request q) => new(q.Number("x"), q.Number("y"));
    internal static Point Absolute(Target t, Point p)
    {
        var r = t.Current.Client;
        Check(p.X >= 0 && p.Y >= 0 && p.X < r.Width && p.Y < r.Height, "outside_window", "Choose a point in the client frame");
        var a = new Point(p.X + r.X, p.Y + r.Y);
        Check(t.Current.ScreenBounds.Contains(a), "offscreen", "Target pixel outside the current display");
        return a;
    }
    internal static nint Recipient(Target t, Point p)
    {
        var child = WindowFromPoint(p);
        Check(child != 0 && Pid(child) == t.Id && GetAncestor(child, 2) == t.H && Win.IsWindowEnabled(child),
            "occluded", "Point is covered or not owned by this target");
        return child;
    }
    internal static int Packed(Point p)
    {
        Check(p.X >= short.MinValue && p.X <= short.MaxValue && p.Y >= short.MinValue && p.Y <= short.MaxValue, "coordinate_overflow", "Coordinates cannot be encoded");
        return (p.Y << 16) | (ushort)p.X;
    }
    internal static void Send(nint hwnd, uint msg, int wp, int lp)
    {
        Check(PostMessageW(hwnd, msg, wp, lp), "message_rejected", "Window rejected the message");
    }
    internal static async Task<string> Scroll(Target t, Request q, Action begin, Action verify, Action<Point, PointerPhase> feedback)
    {
        int steps = q.Number("steps", -50, 50);
        Check(steps != 0, "invalid_steps", "Choose a nonzero signed wheel count");
        var p = Absolute(t, PointOf(q));
        var h = Recipient(t, p);
        int hover = Packed(Win.Local(h, p)), screen = Packed(p);
        begin();
        Send(h, 0x200, 0, hover);
        // WM_MOUSEWHEEL takes physical screen coordinates, not scaled client coordinates.
        for (int i = 0; i < Math.Abs(steps); i++)
        {
            await Task.Delay(75); verify();
            Check(Recipient(t, p) == h, "target_changed", "Scroll recipient changed");
            feedback(p, PointerPhase.Scroll);
            Send(h, q.Has("horizontal") ? 0x20eu : 0x20au, (Math.Sign(steps) * 120) << 16, screen);
        }
        return "unverified";
    }
    internal static async Task<string> Type(Target t, string text, Action begin, Action verify, nint clicked = 0)
    {
        Check(!text.Any(char.IsSurrogate), "unsupported_text", "Use UIA for supplementary characters");
        if (clicked != 0) CheckedReceiver(t, clicked);
        begin();
        foreach (char c in text)
        {
            verify();
            Send(clicked == 0 ? t.H : CheckedReceiver(t, clicked), 0x102, c, 1);
            await Task.Delay(12);
        }
        return "unverified";
    }
    internal static async Task<string> Gesture(Target t, IReadOnlyList<Point> points, Action begin, Action verify, Action<Point> position)
    {
        var absolute = points.Select(p => Absolute(t, p)).ToArray();
        var receiver = Recipient(t, absolute[0]);
        var mapped = absolute.Select(p =>
        {
            Check(Recipient(t, p) == receiver, "target_changed", "Gesture crosses a control boundary");
            return Packed(Win.Local(receiver, p));
        }).ToArray();
        begin();
        Send(receiver, 0x200, 0, mapped[0]);
        await Task.Delay(55); verify();
        Check(Recipient(t, absolute[0]) == receiver, "target_changed", "Pointer target changed");
        int last = mapped[0];
        Send(receiver, 0x201, 1, last);
        try
        {
            position(absolute[0]);
            for (int i = 1; i < mapped.Length; i++)
            {
                await Task.Delay(8); verify();
                Check(Recipient(t, absolute[i]) == receiver, "target_changed", "Pointer target changed");
                last = mapped[i]; Send(receiver, 0x200, 1, last);
                position(absolute[i]);
            }
            await Task.Delay(30);
        }
        finally
        {
            if (t.Live && Pid(receiver) == t.Id && GetAncestor(receiver, 2) == t.H) Send(receiver, 0x202, 0, last);
        }
        return "unverified";
    }
}

internal static class Stroke
{
    internal static List<Point> Parse(string path)
    {
        Check(path.Length is >= 3 and <= 4096 && !string.IsNullOrWhiteSpace(path) && path.TrimStart()[0] is 'M' or 'm' &&
            path.All(c => "MmLlHhVvCcQqZz+-., 0123456789".Contains(c)) && path.Count(c => c is 'M' or 'm') == 1,
            "invalid_path", "Provide one M/L/H/V/Q/C/Z stroke");
        PathGeometry g;
        try
        {
            var curve = Geometry.Parse(path);
            var bounds = curve.Bounds;
            Check(!bounds.IsEmpty && bounds.X >= 0 && bounds.Y >= 0 && bounds.Right <= 32000 && bounds.Bottom <= 32000,
                "invalid_path", "Invalid stroke bounds");
            g = curve.GetFlattenedPathGeometry(0.65, ToleranceType.Absolute);
        }
        catch (Exception e) when (e is FormatException or ArgumentException or InvalidOperationException)
        {
            throw new Problem("invalid_path", "Cannot parse stroke");
        }
        Check(g.Figures.Count == 1, "invalid_path", "Expected a single stroke");
        var fig = g.Figures[0];
        var vertices = new List<System.Windows.Point> { fig.StartPoint };
        foreach (var segment in fig.Segments)
        {
            switch (segment)
            {
                case PolyLineSegment poly: vertices.AddRange(poly.Points); break;
                case LineSegment line: vertices.Add(line.Point); break;
                default: throw new Problem("invalid_path", "Unsupported curve");
            }
        }
        if (fig.IsClosed) vertices.Add(fig.StartPoint);

        // Keep all corners and curve endpoints, including the closing edge.
        // Coarsen only the interpolated points before asking for a shorter stroke.
        const int budget = 768;
        Point Pixel(System.Windows.Point p) => new((int)Math.Round(p.X), (int)Math.Round(p.Y));
        foreach (int spacing in new[] { 6, 8, 10, 12 })
        {
            var output = new List<Point> { Pixel(fig.StartPoint) };
            for (int i = 1; i < vertices.Count && output.Count <= budget; i++)
            {
                var from = vertices[i - 1];
                var delta = vertices[i] - from;
                int count = Math.Max(1, (int)Math.Ceiling(delta.Length / spacing));
                for (int j = 1; j <= count && output.Count <= budget; j++)
                {
                    var point = Pixel(from + delta * ((double)j / count));
                    if (output[^1] != point) output.Add(point);
                }
            }
            if (output.Count > budget) continue;
            Check(output.Count >= 2, "invalid_path", "Empty stroke");
            return output;
        }
        throw new Problem("stroke_limit", "Too many samples for one gesture. Split at a curve endpoint and start the next path there.");
    }
}
