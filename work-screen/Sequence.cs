using System.Globalization;
using System.Text.Json;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed partial class Engine
{
    internal const int MaxActions = 64;
    bool moreSteps;
    sealed record Step(Request Input, int Delay, List<Point>? Path);

    // Validate the whole plan before accepting any input. Window membership,
    // focus and hit-testing still need live checks immediately before delivery.
    static Step PrepareStep(Request batch, JsonElement item, Size area, bool followsClick)
    {
        Check(item.ValueKind == JsonValueKind.Object, "invalid_step", "Each step must be an action object.");
        var args = new Dictionary<string, string>();
        foreach (var property in item.EnumerateObject())
        {
            var kind = property.Name switch
            {
                "action" or "key" or "via" or "text" or "path" or "value" => JsonValueKind.String,
                "x" or "y" or "field" or "steps" or "delay_ms" => JsonValueKind.Number,
                "entries" => JsonValueKind.Array,
                _ => throw new Problem("unknown_step_field", $"Unknown step field '{property.Name}'. " +
                    (item.TryGetProperty("action", out var a) && a.ToString() == "drag"
                        ? "Use path with an SVG string, e.g. \"M 10 30 L 80 30\"."
                        : "Specify the target, revision and feedback once outside actions."))
            };
            Check(property.Value.ValueKind == kind && (kind != JsonValueKind.Number || property.Value.TryGetInt32(out _)),
                "invalid_step_type", property.Name == "path" ? "path must be an SVG string, e.g. \"M 10 30 L 80 30\"." :
                $"{property.Name} must be a {(kind == JsonValueKind.Number ? "whole number" : kind.ToString().ToLowerInvariant())}.");
            Check(args.TryAdd(property.Name, property.Value.ToString()), "duplicate_step_field", "Duplicate step field: " + property.Name);
        }
        int delay = args.ContainsKey("delay_ms") ? new Request("", args).Number("delay_ms", 0, 5000) : 0;
        args.Remove("delay_ms");
        Check(args.Remove("action", out var action) && action != "sequence", "invalid_step", "Provide a non-nested input action.");
        string scope = batch.Has("display") ? "display" : "window";
        args.Add(scope, batch.Need(scope));
        args.Add("revision", batch.Need("revision"));
        var input = new Request(action!, args);
        Check(input.IsInput, "invalid_action", "Only input actions can be grouped.");
        input.Validate();
        List<Point>? path = null;
        var via = args.GetValueOrDefault("via", "auto");
        switch (action)
        {
            case "drag":
                path = Stroke.Parse(input.Need("path"));
                Check(path.All(new Rectangle(Point.Empty, area).Contains), "outside_target", "Path exceeds the observed area.");
                break;
            case "click": case "hover": case "double_click": case "right_click": case "scroll":
                Check(new Rectangle(Point.Empty, area).Contains(Messages.PointOf(input)), "outside_target", "Point exceeds the observed area.");
                if (action == "scroll") Check(input.Number("steps", -10, 10) != 0, "invalid_steps", "Wheel count must be nonzero.");
                break;
            case "key":
                if (via == "foreground") ForegroundInput.Chord(input.Need("key"));
                else Messages.ParseKey(input.Need("key"));
                break;
            case "type":
                var text = input.Need("text");
                Check(text.Length is > 0 and <= 1024 && !text.Any(char.IsControl), "invalid_text", "Use single-line text.");
                if (scope == "window" && via != "foreground")
                {
                    Check(input.Has("field") ? via is "auto" or "uia" : via == "message" || via == "auto" && followsClick,
                        "invalid_method", "Prefer inspect then type with field or fill. Without a field, click an empty native edit immediately before type.");
                    if (input.Has("field")) input.Number("field", 1);
                }
                if (scope == "display" || via == "message")
                    Check(!text.Any(char.IsSurrogate), "unsupported_text", "Use an inspected field for supplementary characters.");
                break;
            case "fill": Controls.ParseFields(input); break;
            default:
                input.Number("field", 1);
                if (action == "toggle") Check(input.Need("value") is "on" or "off", "invalid_value", "Use on or off.");
                if (action is "range" or "scroll_to")
                    Check(double.TryParse(input.Need("value"), NumberStyles.Float, CultureInfo.InvariantCulture, out var v) &&
                        double.IsFinite(v) && (action == "range" || v is >= 0 and <= 100), "invalid_value", "Expected a numeric value in range.");
                break;
        }
        return new(input, delay, path);
    }

    async Task<object> Sequence(Request batch)
    {
        Target? target = batch.Has("window") ? Binding(batch) : null;
        Overview? display = target == null ? overview : null;
        if (target != null) target.Match(batch);
        else Check(display != null && display.Revision == batch.Need("revision"),
            "stale_observation", "Capture the work display before starting a sequence.");
        var layout = target?.Current;
        var size = layout?.Client.Size ?? display!.Area.Size;
        var plan = new List<Step>();
        var results = new List<object>();
        Dictionary<int, HashSet<long>> windows = [];
        int index = 0;
        long entered = foregroundEntries;
        bool anyInput = false;
        try
        {
            using var json = JsonDocument.Parse(batch.Need("actions"));
            var actions = json.RootElement;
            Check(actions.ValueKind == JsonValueKind.Array && actions.GetArrayLength() is >= 1 and <= MaxActions,
                "invalid_sequence", $"Choose 1 to {MaxActions} actions.");
            foreach (var item in actions.EnumerateArray())
            {
                index++;
                var step = PrepareStep(batch, item, size, plan.LastOrDefault()?.Input.Command == "click");
                if (step.Input.Has("field") || step.Input.Command == "fill")
                    Check(target?.Probe != null, "unknown_field", "Inspect this window first.");
                plan.Add(step);
            }
        }
        catch (Exception e)
        {
            return Failure(e, false);
        }

        // Keep inspected objects in the same isolated provider for this request.
        // Re-discovery by numeric index could target a different control.
        using var fields = target?.Probe;
        if (target != null) { target.Probe = null; Present(target); }
        var owners = target != null ? new[] { target.Id } : display!.Stack.Select(l => l.Target.Id).Distinct().ToArray();
        windows = owners.ToDictionary(pid => pid, pid => Observation.Windows(pid, true));
        bool verified = true;
        (Point Point, nint Handle, Rectangle Bounds)? edit = null;
        index = 0;
        try
        {
            foreach (var step in plan)
            {
                index++;
                MayHaveActed = false;
                moreSteps = index < plan.Count;
                for (int ms = step.Delay; ms > 0; ms -= 50)
                {
                    Guard();
                    await Task.Delay(Math.Min(ms, 50));
                }
                Guard();
                Check(windows.All(pair => pair.Value.SetEquals(Observation.Windows(pair.Key, true))),
                    "windows_changed", "The application opened or closed a window or menu. Observe before continuing.");
                object response;
                if (target != null)
                {
                    Check(!target.Refresh() && target.Current == layout, "target_changed", "Target layout changed.");
                    if (target.Moved && work != null)
                        Check(Destination("virtual").Bounds.Contains(target.Current.Client), "target_changed", "Target left the work display.");
                    if (index > 1) step.Input.Options["revision"] = target.Observe();
                    // A posted click does not establish keyboard focus. Keep the
                    // exact native recipient for an immediately following type.
                    if (step.Input.Command == "click" && moreSteps && plan[index].Input.Command == "type" &&
                        !plan[index].Input.Has("field") && plan[index].Input.Options.GetValueOrDefault("via") != "foreground")
                    {
                        var point = Messages.Absolute(target, Messages.PointOf(step.Input));
                        var child = Messages.Recipient(target, point);
                        if (Messages.IsEdit(child)) edit = (point, child, Win.Client(child));
                        else Check(plan[index].Input.Options.GetValueOrDefault("via") == "message", "unknown_field",
                            "No native text field at this point. Inspect the window and use fill or type with a field ID.");
                    }
                    if (step.Input.Command == "type" && edit is { } selected)
                    {
                        Check(Messages.Recipient(target, selected.Point) == selected.Handle && Win.Client(selected.Handle) == selected.Bounds,
                            "target_changed", "The clicked field moved or was replaced.");
                        response = await Act(step.Input, target, clickedEdit: selected);
                        edit = null;
                    }
                    else response = await Act(step.Input, target, step.Path, fields: fields);
                }
                else
                {
                    // DisplayAction rechecks the original stack and the hit HWND.
                    overview = display;
                    response = await DisplayAction(step.Input);
                }
                anyInput |= MayHaveActed;
                var result = JsonSerializer.SerializeToElement(response, Wire.Json);
                var effect = result.GetProperty("effect").GetString();
                Check(effect != "unknown", "unknown_effect", "Input could not be verified. Check the target before continuing.");
                Guard();
                verified &= effect == "verified";
                results.Add(new { action = step.Input.Command, route = result.GetProperty("route").GetString(), effect,
                    pointer_recovery = result.TryGetProperty("pointer_recovery", out var recovery) ? recovery.GetString() : null });
            }
            return new { ok = true, action = "sequence", completed = results.Count, results,
                effect = verified ? "verified" : "unverified", foreground_entries = foregroundEntries - entered, recapture_required = true };
        }
        catch (Exception e) { return Failure(e, MayHaveActed); }
        finally
        {
            MayHaveActed |= anyInput;
            moreSteps = false;
            target?.Invalidate();
            overview = null;
        }

        object Failure(Exception e, bool attempted) => new
        {
            ok = false, action = "sequence", completed = results.Count, results,
            appeared_windows = e is Problem { Code: "windows_changed" } ?
                WindowDetails(windows.SelectMany(pair => Observation.Windows(pair.Key, true).Except(pair.Value))) : null,
            failed_step = index > 0 ? index : (int?)null,
            code = e is Problem p ? p.Code : "invalid_sequence",
            error = e.Message, effect = attempted ? "unknown" : results.Count > 0 ? "partial" : "not_attempted",
            failed_step_attempted = attempted, foreground_entries = foregroundEntries - entered, recapture_required = true
        };
    }
}
