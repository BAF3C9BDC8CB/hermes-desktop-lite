using System.Diagnostics;
using System.Globalization;
using System.Text.Json;
using System.Windows.Automation;
using static LiteControl.Problem;

namespace LiteControl;

internal static partial class Controls
{
    static (string role, string[] actions, object? state) Describe(AutomationElement e, ControlType type)
    {
        if (type == ControlType.Edit || type == ControlType.Document)
        {
            bool text = e.TryGetCurrentPattern(TextPattern.Pattern, out _);
            bool value = e.TryGetCurrentPattern(ValuePattern.Pattern, out var v);
            if (value && !((ValuePattern)v).Current.IsReadOnly) return ("edit", ["type", "read"], null);
            if (text || value) return ("document", ["read"], null);
        }
        if ((type == ControlType.CheckBox || type == ControlType.Button) && e.TryGetCurrentPattern(TogglePattern.Pattern, out var toggle))
            return ("toggle", ["toggle"], new { value = ((TogglePattern)toggle).Current.ToggleState.ToString().ToLowerInvariant() });
        if (type == ControlType.Button && e.TryGetCurrentPattern(InvokePattern.Pattern, out _))
            return ("button", ["invoke"], null);
        string role = type.ProgrammaticName.Split('.').Last().ToLowerInvariant();
        if (type == ControlType.RadioButton || type == ControlType.ListItem || type == ControlType.TabItem ||
            type == ControlType.ComboBox || type == ControlType.TreeItem)
        {
            var actions = new List<string>();
            bool? selected = null, expanded = null;
            if (e.TryGetCurrentPattern(SelectionItemPattern.Pattern, out var item))
            {
                actions.Add("choose");
                selected = ((SelectionItemPattern)item).Current.IsSelected;
            }
            if (e.TryGetCurrentPattern(ExpandCollapsePattern.Pattern, out var tree))
            {
                var mode = ((ExpandCollapsePattern)tree).Current.ExpandCollapseState;
                if (mode != ExpandCollapseState.LeafNode)
                {
                    actions.AddRange(["expand", "collapse"]);
                    expanded = mode == ExpandCollapseState.Expanded;
                }
            }
            return (role, [..actions], new { selected, expanded });
        }
        if ((type == ControlType.Slider || type == ControlType.Spinner || type == ControlType.ScrollBar) &&
            e.TryGetCurrentPattern(RangeValuePattern.Pattern, out var slider))
        {
            var limits = ((RangeValuePattern)slider).Current;
            if (!limits.IsReadOnly) return (role, ["range"], new { limits.Value, limits.Minimum, limits.Maximum, limits.SmallChange });
        }
        bool scroll = e.TryGetCurrentPattern(ScrollPattern.Pattern, out var sc) && ((ScrollPattern)sc).Current.VerticallyScrollable;
        if ((type == ControlType.DataGrid || type == ControlType.Table) && e.TryGetCurrentPattern(GridPattern.Pattern, out var grid))
        {
            var data = ((GridPattern)grid).Current;
            return ("grid", scroll ? ["read", "scroll_to"] : ["read"], new { data.RowCount, data.ColumnCount });
        }
        if (scroll)
            return (role, ["scroll_to"], new { percent = ((ScrollPattern)sc).Current.VerticalScrollPercent });
        return (role, [], null);
    }

    internal static object Read(Target t, Request req)
    {
        var field = Resolve(t, req, null);
        var element = field.Element;
        bool cell = field.Role == "grid";
        if (cell)
        {
            var grid = (GridPattern)element.GetCurrentPattern(GridPattern.Pattern);
            element = grid.GetItem(req.Number("row", 0, grid.Current.RowCount - 1),
                req.Number("column", 0, grid.Current.ColumnCount - 1));
            var c = element.Current;
            Check(c.ProcessId == t.Id && !c.IsOffscreen && !c.IsPassword && Frame(element).IntersectsWith(field.Bounds),
                "cell_unavailable", "Choose a visible cell within the inspected grid.");
        }
        else Check(field.Role is "edit" or "document" && !req.Has("row") && !req.Has("column"),
            "unknown_field", "Use an inspected text field or a grid with row and column.");
        const int limit = 2048;
        string text;
        if (element.TryGetCurrentPattern(TextPattern.Pattern, out var reader))
        {
            var pieces = new System.Text.StringBuilder();
            foreach (var range in ((TextPattern)reader).GetVisibleRanges())
            {
                pieces.Append(range.GetText(limit + 1 - pieces.Length));
                if (pieces.Length > limit) break;
            }
            text = pieces.ToString();
        }
        else if (element.TryGetCurrentPattern(ValuePattern.Pattern, out var value))
            text = ((ValuePattern)value).Current.Value;
        else if (cell) text = element.Current.Name;
        else throw new Problem("text_unavailable", "Text is unavailable.");
        Check(!element.Current.IsPassword && !t.Refresh(), "target_changed", "Control changed while reading.");
        return new { ok = true, text = text[..Math.Min(text.Length, limit)], truncated = text.Length > limit, revision = req.Need("revision") };
    }

    internal static bool WaitElement(Target t, string label, bool enabled, int ms)
    {
        var root = AutomationElement.FromHandle(t.H);
        var match = new PropertyCondition(AutomationElement.NameProperty, label);
        var watch = Stopwatch.StartNew();
        do
        {
            if (!t.Live) return false;
            foreach (AutomationElement element in root.FindAll(TreeScope.Descendants, match))
            {
                var c = element.Current;
                if (c.ProcessId == t.Id && !c.IsPassword && !c.IsOffscreen && (!enabled || c.IsEnabled) &&
                    Frame(element).IntersectsWith(t.Current.Client)) return true;
            }
            if (watch.ElapsedMilliseconds + 75 >= ms) break;
            Thread.Sleep(75);
        } while (watch.ElapsedMilliseconds < ms);
        return false;
    }

    internal static (string effect, string route) Adjust(Target t, Request req, Action begin)
    {
        var field = Resolve(t, req, null);
        var e = field.Element;
        var (role, actions, _) = Describe(e, e.Current.ControlType);
        Check(role == field.Role && actions.Contains(req.Command), "unknown_field", "Use one of the actions reported by inspect.");
        double Number(double low, double high)
        {
            Check(double.TryParse(req.Need("value"), NumberStyles.Float, CultureInfo.InvariantCulture, out double value) &&
                double.IsFinite(value) && value >= low && value <= high, "invalid_value", "Use a value within the inspected range.");
            return value;
        }
        Func<bool> check;
        Action change;
        switch (req.Command)
        {
            case "toggle":
                Check(req.Need("value") is "on" or "off", "invalid_value", "Choose on or off.");
                var toggle = (TogglePattern)e.GetCurrentPattern(TogglePattern.Pattern);
                var goal = req.Need("value") == "on" ? ToggleState.On : ToggleState.Off;
                check = () => toggle.Current.ToggleState == goal;
                change = toggle.Toggle;
                break;
            case "choose":
                var item = (SelectionItemPattern)e.GetCurrentPattern(SelectionItemPattern.Pattern);
                check = () => item.Current.IsSelected;
                change = item.Select;
                break;
            case "expand": case "collapse":
                var tree = (ExpandCollapsePattern)e.GetCurrentPattern(ExpandCollapsePattern.Pattern);
                bool open = req.Command == "expand";
                check = () => tree.Current.ExpandCollapseState == (open ? ExpandCollapseState.Expanded : ExpandCollapseState.Collapsed);
                change = open ? tree.Expand : tree.Collapse;
                break;
            case "range":
                var slider = (RangeValuePattern)e.GetCurrentPattern(RangeValuePattern.Pattern);
                double n = Number(slider.Current.Minimum, slider.Current.Maximum);
                check = () => Math.Abs(slider.Current.Value - n) < 0.00001;
                change = () => slider.SetValue(n);
                break;
            case "scroll_to":
                var sc = (ScrollPattern)e.GetCurrentPattern(ScrollPattern.Pattern);
                double percent = Number(0, 100);
                check = () => Math.Abs(sc.Current.VerticalScrollPercent - percent) < 0.5;
                change = () => sc.SetScrollPercent(ScrollPattern.NoScroll, percent);
                break;
            default: throw new Problem("invalid_action", "Unknown control action.");
        }
        bool satisfied = check();
        begin();
        if (!satisfied)
        {
            Resolve(t, req, role);
            if (!check()) change();
            for (int delay = 15; !check() && delay <= 120; delay *= 2) Thread.Sleep(delay);
        }
        return (check() ? "verified" : "unknown", "uia_" + req.Command);
    }

    internal static Dictionary<int, (Request req, string text)> ParseFields(Request req)
    {
        using var entries = JsonDocument.Parse(req.Need("entries"));
        var rows = entries.RootElement;
        Check(rows.ValueKind == JsonValueKind.Array && rows.GetArrayLength() is >= 1 and <= 8,
            "invalid_entries", "Choose one to eight different fields.");
        var fields = new Dictionary<int, (Request req, string text)>();
        foreach (var row in rows.EnumerateArray())
        {
            if (row.ValueKind != JsonValueKind.Object || row.EnumerateObject().Count() != 2 ||
                !row.TryGetProperty("field", out var f) || f.ValueKind != JsonValueKind.Number || !f.TryGetInt32(out int key) ||
                !row.TryGetProperty("text", out var v) || v.ValueKind != JsonValueKind.String ||
                v.GetString() is not { Length: > 0 and <= 1024 } text || text.Any(char.IsControl))
                throw new Problem("invalid_entries", "Each item requires a field number and single-line text.");
            var field = new Request("type", new(req.Options) { ["field"] = key.ToString() });
            Check(key > 0 && fields.TryAdd(key, (field, text)), "invalid_entries", "Invalid or duplicate field.");
        }
        return fields;
    }

    // Validate every target before the first write, then recheck between fields.
    internal static async Task<(string effect, string route)> Fill(Target t, Request req, Action commit)
    {
        var fields = ParseFields(req);
        var initial = Observation.Windows(t.Id);
        foreach (var (field, _) in fields.Values)
        {
            var e = Resolve(t, field, "edit").Element;
            var pattern = (ValuePattern)e.GetCurrentPattern(ValuePattern.Pattern);
            Check(!pattern.Current.IsReadOnly && pattern.Current.Value == "", "occupied_field", "All fields must be empty and writable.");
        }
        int done = 0;
        try
        {
            foreach (var (field, text) in fields.Values)
            {
                Check(t.Live && !t.Refresh() && initial.SetEquals(Observation.Windows(t.Id)), "target_changed", "Window stack changed.");
                var result = await SetValue(t, field, text, () =>
                {
                    commit();
                    Check(initial.SetEquals(Observation.Windows(t.Id)), "target_changed", "Window stack changed.");
                    Resolve(t, field, "edit");
                });
                Check(result.effect == "verified", "unverified", "Value did not match.");
                done++;
            }
        }
        catch (Exception e)
        {
            throw new Problem("fill_interrupted", $"Verified {done} of {fields.Count} fields. Inspect before continuing. {e.Message}");
        }
        return ("verified", "verified_fill");
    }
}
