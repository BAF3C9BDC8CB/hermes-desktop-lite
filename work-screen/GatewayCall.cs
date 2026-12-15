using System.Drawing.Imaging;
using System.Text.Json;
using System.Text.Json.Nodes;
using static LiteControl.Problem;
using static ScreenLab.Native;

namespace LiteControl;

internal sealed partial class Engine
{
    static Size GatewaySize(Request q, JsonObject a, Size source)
    {
        int max = a["max_image_dimension"]?.GetValue<int>() ?? q.Number("max",0,32768);
        int side = Math.Max(source.Width, source.Height);
        Check(max >= 0 && source.Width > 0 && source.Height > 0 && (long)source.Width * source.Height <= 40000000,
            "capture_size", "Invalid capture area.");
        if (max == 0 || max >= side) return source;
        return new Size(Math.Max(1, (int)Math.Round(source.Width * (double)max / side)),
            Math.Max(1, (int)Math.Round(source.Height * (double)max / side)));
    }

    object GatewayDesktop(Request q, JsonObject a, Rectangle area, bool virtualScreen)
    {
        var size = GatewaySize(q, a, area.Size);
        byte[] png;
        if (size == area.Size) png = ScreenPixels(area);
        else
        {
            using var source = new Bitmap(area.Width, area.Height, PixelFormat.Format24bppRgb);
            using (var g = Graphics.FromImage(source)) g.CopyFromScreen(area.Location, Point.Empty, area.Size);
            using var image = new Bitmap(source, size);
            using var stream = new MemoryStream();
            image.Save(stream, ImageFormat.Png);
            png = stream.ToArray();
        }
        Guard();
        return new { ok = true, backend = "lite", screen_width = area.Width, screen_height = area.Height,
            screenshot_width = size.Width, screenshot_height = size.Height, screenshot_png_b64 = png,
            screenshot_mime_type = "image/png", scope = virtualScreen ? "virtual" : "primary" };
    }

    async Task<object> GatewayCapture(Request q, JsonObject a, Target t)
    {
        var layout = t.Current;
        var size = GatewaySize(q, a, layout.Bounds.Size);
        bool pixels = a["include_screenshot"]?.GetValue<bool>() != false;
        // The gateway omits tree_format on the vision-only path.
        bool tree = a["include_accessibility_tree"]?.GetValue<bool>() ?? (a["tree_format"] != null || !pixels);
        Check(pixels || tree, "invalid_capture", "Choose pixels or accessibility data.");
        int limit = Math.Clamp(a["max_elements"]?.GetValue<int>() ?? 250, 1, 512);
        var elements = new Dictionary<int, GatewayElement>();
        string revision = t.Observe();
        string? warning = null;
        byte[]? image = pixels ? await WindowProbe.Snapshot(t, size, wholeWindow:true) : null;
        Guard();
        if (tree)
        {
            try
            {
                var inspection = await WindowProbe.Inspect(t, true, true);
                foreach (var n in inspection.Tree!.Value.GetProperty("nodes").EnumerateArray())
                {
                    if (elements.Count >= limit) break;
                    if (n.GetProperty("offscreen").GetBoolean() || n.GetProperty("bounds") is not {ValueKind: JsonValueKind.Object} b) continue;
                    int index = n.GetProperty("node").GetInt32();
                    var rect = new Rectangle(b.GetProperty("x").GetInt32(), b.GetProperty("y").GetInt32(),
                        b.GetProperty("width").GetInt32(), b.GetProperty("height").GetInt32());
                    var field = n.GetProperty("field");
                    elements[index] = new(index, $"s{revision}:{index}", n.GetProperty("role").ToString(),
                        n.GetProperty("label").GetString(), rect, field.ValueKind == JsonValueKind.Number ? field.GetInt32() : null);
                }
            }
            catch (Problem failure) when (pixels && failure.Code is "uia_timeout" or "probe_failed")
            {
                warning = failure.Code;
                elements.Clear();
            }
        }
        Guard();
        Check(!t.Refresh() && layout == t.Current && revision == t.Revision, "stale_observation", "Window changed during capture.");
        frames[t.H] = new(t.Id, layout, q.Need("channel"), size, revision, elements);
        var title = Win.Title(t.H);
        int X(int x) => (int)Math.Round(x * (double)size.Width / layout.Bounds.Width);
        int Y(int y) => (int)Math.Round(y * (double)size.Height / layout.Bounds.Height);
        var rows = elements.Values.Select(el => new
        {
            element_index = el.Index, element_token = el.Token, role = el.Role, label = el.Label,
            frame = new { x = X(el.Rect.Left + layout.Client.Left - layout.Bounds.Left),
                y = Y(el.Rect.Top + layout.Client.Top - layout.Bounds.Top), w = X(el.Rect.Width), h = Y(el.Rect.Height) }
        }).ToArray();
        return new { ok = true, backend = "lite", pid = t.Id, window_id = (long)t.H, capture_id = revision,
            app_name = t.App + ".exe", window_title = title, window_bounds = Win.Box(layout.Bounds),
            screenshot_width = size.Width, screenshot_height = size.Height, screenshot_mime_type = "image/png",
            screenshot_png_b64 = image, elements = rows, element_count = rows.Length, warning,
            tree_markdown = tree ? title + "\n" + string.Join("\n",rows.Select(e => $"[{e.element_index}] {e.role} {e.label}")) : null };
    }

    static GatewayElement Element(JsonObject a, GatewayFrame frame, Target t, string key = "element_token")
    {
        string token = a[key]?.ToString() ?? "";
        if (frame.Revision != t.Revision || !int.TryParse(token.Split(':').Last(), out int index) ||
            !frame.Elements.TryGetValue(index, out var element) ||
            (key == "element_token" && token != element.Token))
            throw new Problem("stale_element", "Capture the current controls and use their new tokens.");
        return element;
    }

    static Point Pixel(JsonObject a, GatewayFrame frame, string prefix = "")
    {
        int x = a[prefix+"x"]?.GetValue<int>() ?? -1;
        int y = a[prefix+"y"]?.GetValue<int>() ?? -1;
        var r = frame.Layout;
        var image = frame.Pixels;
        Check(x >= 0 && y >= 0 && x < image.Width && y < image.Height, "outside_window", "Choose a pixel in the screenshot.");
        return new((int)((x + .5) * r.Bounds.Width / image.Width) + r.Bounds.Left - r.Client.Left,
            (int)((y + .5) * r.Bounds.Height / image.Height) + r.Bounds.Top - r.Client.Top);
    }

    static Point Center(GatewayElement el) => new(el.Rect.Left + el.Rect.Width/2, el.Rect.Top + el.Rect.Height/2);

    static HashSet<nint> OwnedWindows(int pid, bool visibleOnly)
    {
        var set = new HashSet<nint>();
        EnumWindows((h, _) =>
        {
            if (Pid(h) == pid && (!visibleOnly || Win.Usable(h) && !IsIconic(h))) set.Add(h);
            return true;
        }, 0);
        return set;
    }

    static string KeyName(string key) => key.ToLowerInvariant() switch
    {
        "option" => "Alt", "control" or "cmd" or "command" => "Ctrl", "return" => "Enter",
        "esc" => "Escape", "page_up" or "page up" => "PageUp", "page_down" or "page down" => "PageDown",
        "arrowup" => "Up", "arrowdown" => "Down", "arrowleft" => "Left", "arrowright" => "Right",
        _ => key
    };

    async Task<object> GatewayInput(Request q, JsonObject a, Target t, GatewayFrame frame, bool front)
    {
        string tool = q.Need("tool"), verb = tool;
        var args = new Dictionary<string, string> { ["window"] = ((long)t.H).ToString(), ["session"] = q.Session };
        Check(a["modifier"] == null || a["modifier"] is JsonArray { Count: 0 }, "unsupported_modifiers",
            "Pointer modifiers require a supported input route.");
        var el = a["element_token"] != null ? Element(a, frame, t) : null;
        Check(a["element_index"] == null, "stale_element", "Use an element token from a fresh capture.");
        if (el != null) Check(el.Field != null, "element_unavailable", "Choose an actionable control or a screenshot coordinate.");
        var last = seat;
        nint keyboard = 0;
        (Point Point,nint Handle,Rectangle Bounds)? edit = null;
        List<Point>? path = null;
        Point? point = null;
        switch (tool)
        {
            case "click": case "right_click": case "double_click": case "middle_click": case "move_cursor": case "scroll":
                point = el != null ? Center(el) : tool == "scroll" && a["x"] == null && a["y"] == null
                    ? new Point(t.Current.Client.Width/2,t.Current.Client.Height/2) : Pixel(a,frame);
                var location = point.Value;
                Messages.Absolute(t, location);
                args["x"] = location.X.ToString(); args["y"] = location.Y.ToString();
                if (tool == "move_cursor") verb = "cursor";
                if (tool == "click") verb = a["button"]?.ToString() switch
                {
                    null or "left" => "click", "right" => "right_click", "middle" => "middle_click",
                    _ => throw new Problem("invalid_button", "Unknown mouse button.")
                };
                if (tool == "double_click") Check(a["button"]?.ToString() is null or "left", "invalid_button","Use a left double click.");
                if (tool == "scroll")
                {
                    int amount = Math.Clamp(a["amount"]?.GetValue<int>() ?? 3,1,50);
                    string? direction = a["direction"]?.ToString();
                    Check(direction is "down" or "up" or "left" or "right","invalid_direction","Unknown scroll direction.");
                    args["steps"] = (direction is "down" or "left" ? -amount : amount).ToString();
                    if (direction is "left" or "right") args["horizontal"] = "true";
                }
                if (!front && verb == "click" && el?.Role == "Button")
                {
                    args.Remove("x"); args.Remove("y");
                    verb = "invoke"; args["field"] = el.Field!.Value.ToString();
                }
                break;
            case "set_value":
                Check(el?.Field != null && el.Role is "Edit" or "Document", "unknown_field", "Choose an editable field token.");
                args["field"] = el!.Field!.Value.ToString();
                args["text"] = a["value"]?.GetValue<string>() ?? throw new Problem("missing_value","Value required.");
                verb = "replace";
                break;
            case "drag":
                Check(a["button"]?.ToString() is null or "left","invalid_button","Choose a left drag.");
                if (a["path"] is JsonValue stroke)
                {
                    Check(front,"foreground_required","Use the helper for background paths.");
                    path = Stroke.Parse(stroke.GetValue<string>()).Select(p => Pixel(
                        new JsonObject { ["x"]=p.X, ["y"]=p.Y }, frame)).ToList();
                }
                else
                {
                    var from = a["from_element"] != null ? Center(Element(a, frame, t, "from_element")) : Pixel(a,frame,"from_");
                    var to = a["to_element"] != null ? Center(Element(a, frame, t, "to_element")) : Pixel(a,frame,"to_");
                    path = Stroke.Parse($"M {from.X} {from.Y} L {to.X} {to.Y}");
                }
                break;
            case "type_text": case "press_key": case "hotkey":
                if (!front && last?.Target == t && last.CanType && last.Layout == frame.Layout)
                {
                    Check(WindowFromPoint(last.Absolute) == last.Receiver, "target_changed", "Selected control changed.");
                    keyboard = last.Receiver;
                }
                if (tool == "type_text")
                {
                    verb = "type"; args["text"] = a["text"]!.GetValue<string>();
                    if (!front && keyboard != 0 && Messages.IsEdit(keyboard))
                        edit = (last!.Absolute, keyboard, Win.Client(keyboard));
                    else if (!front) args["via"] = "message";
                }
                else
                {
                    verb = "key";
                    args["key"] = tool == "hotkey" ? string.Join("+",a["keys"]!.AsArray().Select(k => KeyName(k!.ToString()))) :
                        KeyName(a["key"]!.GetValue<string>());
                }
                break;
            default: throw new Problem("unknown_tool","Unsupported input action.");
        }
        Guard();
        Check(!t.Refresh() && t.Current == frame.Layout && (!t.Moved || Destination("virtual").Bounds.Contains(frame.Layout.Client)),
            "stale_observation", "Recapture the exact window before input.");
        if (front)
        {
            await FocusGateway(t.H, t.Id);
            Check(!t.Refresh() && t.Current == frame.Layout, "stale_observation", "Window moved during focus.");
            args["via"] = "foreground";
        }
        if (el != null && verb is not ("replace" or "invoke"))
            await WindowProbe.CheckField(t, el.Field!.Value);
        bool shared = !t.Moved && bool.Parse(q.Need("shared"));
        bool visible = bool.Parse(q.Need("cursor")) && !shared;
        if (!visible) agentPointer.Hide();
        if (verb == "cursor")
        {
            if (visible) agentPointer.Update(t, Messages.Absolute(t, point!.Value), PointerPhase.Move, work?.Bounds, explicitMove: true);
            return new { ok = true, backend = "lite", effect = visible ? "verified" : "hidden", path = "visual_pointer" };
        }
        args["revision"] = el != null || a["from_element"] != null ? frame.Revision : t.Observe();
        var action = new Request(verb,args) { GatewayForeground = front, SharedPointer = shared, ShowPointer = visible };
        var existing = front && verb == "double_click" ? OwnedWindows(t.Id, false) : null;
        var result = await Act(action,t,path,keyboard,clickedEdit:edit);
        if (existing != null && GetForegroundWindow() != t.H)
        {
            var created = OwnedWindows(t.Id, true).Except(existing).ToArray();
            Check(created.Length == 1 && created[0] == GetForegroundWindow(),
                "foreground_unavailable", "The double click was delivered. Inspect the open windows before continuing.");
            return new { ok = true, backend = "lite", action = tool, effect = "unverified", path = "foreground",
                window_id = (long)created[0], message = $"New window_id={created[0]}. Capture it before further input." };
        }
        var data = JsonSerializer.SerializeToElement(result, Wire.Json);
        if (!front && tool == "click" && point is Point hit && verb == "click" && t.Live && t.Current == frame.Layout &&
            !t.Moved && WindowFromPoint(Messages.Absolute(t,hit)) is var child && GetAncestor(child,2)==t.H)
            seat = new PointerTarget(t,t.Current,child,Messages.Absolute(t,hit),true);
        var effect = data.GetProperty("effect").GetString();
        return new { ok = true, backend = "lite", action = tool, effect, verified = effect == "verified",
            path = data.GetProperty("route").GetString(), foreground_entries = data.GetProperty("foreground_entries").GetInt64(),
            pointer_recovery = data.GetProperty("pointer_recovery"), pointer_mode = shared ? "shared" : "independent",
            message = effect == "verified" ? "Control state verified." : "Input dispatched. Check the result before repeating." };
    }
}
