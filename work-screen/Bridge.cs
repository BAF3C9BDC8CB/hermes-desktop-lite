using System.Diagnostics;
using System.Text.Json;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal static class Bridge
{
    internal static string? Label => Environment.GetEnvironmentVariable("LITE_CONTROL_SESSION");
    internal static bool Only => Environment.GetEnvironmentVariable("LITE_CONTROL_MODE") == "work";
    internal static async Task<int> CheckCall(string tool)
    {
        try
        {
            using var input = Wire.ReadConsoleJson();
            var a = input.RootElement;
            string Text(JsonElement obj, string key) => obj.ValueKind == JsonValueKind.Object && obj.TryGetProperty(key, out var v) ? v.ToString() : "";
            a.TryGetProperty("target", out var exact);
            string Get(string key) => Text(exact, key) is { Length: > 0 } value ? value : Text(a, key);
            var request = new Request("gate", new()
            {
                ["session"] = Label ?? throw new Problem("missing_session", "No Lite device session"),
                ["tool"] = tool,
                ["pid"] = Get("pid"),
                ["window"] = Get("window_id"),
                ["strict"] = Only ? "1" : "0",
                ["front"] = Text(a, "delivery_mode") == "foreground" ? "1" : "0",
                ["desktop"] = Text(a, "scope") == "desktop" || Text(exact, "kind") == "desktop" ? "1" : "0"
            });
            request.Validate();
            var json = await Program.Client(request);
            using var result = JsonDocument.Parse(json);
            var r = result.RootElement;
            if (r.GetProperty("ok").GetBoolean())
            {
                if (r.TryGetProperty("work_screen", out var screen) && screen.GetBoolean()) Console.Write("work-screen");
                else if (r.TryGetProperty("reframe", out var flag) && flag.GetBoolean()) Console.Write("reframe");
                return 0;
            }
            return Refuse(Text(r, "code"), Text(r, "error"));
        }
        catch (Exception ex) { return Refuse("work_screen_unavailable", ex.Message); }
    }
    internal static async Task<int> Desktop()
    {
        try
        {
            using var input = Wire.ReadConsoleJson();
            var req = new Request("desktop", new() { ["session"] = Label ?? throw new Problem("missing_session", "No Lite session") });
            using var reply = JsonDocument.Parse(await Program.Client(req));
            var data = reply.RootElement;
            if (!data.GetProperty("ok").GetBoolean()) return Refuse(data.GetProperty("code").ToString(), data.GetProperty("error").ToString());
            int width = data.GetProperty("width").GetInt32(), height = data.GetProperty("height").GetInt32();
            string? path = null;
            var png = data.GetProperty("png");
            if (input.RootElement.TryGetProperty("screenshot_out_file", out var name) && name.ValueKind == JsonValueKind.String)
            {
                path = Path.GetFullPath(name.GetString()!);
                Check(!path.StartsWith(@"\\") && !path[2..].Contains(':') && path.EndsWith(".png", StringComparison.OrdinalIgnoreCase),
                    "invalid_output", "Choose a local PNG file.");
                using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                file.Write(png.GetBytesFromBase64());
            }
            Console.WriteLine(Wire.Encode(new { ok = true, screen_width = width, screen_height = height,
                screenshot_width = width, screenshot_height = height, screenshot_file_path = path,
                screenshot_png_b64 = path == null ? png.GetString() : null, scope = "virtual", coordinate_space = "display_physical_px" }));
            return 0;
        }
        catch (Exception e) { return Refuse("work_screen_capture_failed", e.Message); }
    }
    internal static int Refuse(string code, string detail)
    {
        // Preserve the Cua CLI's logical error envelope for unmodified gateways.
        Console.WriteLine(JsonSerializer.Serialize(new
        {
            isError = true,
            ok = false,
            code,
            message = detail,
            tree_markdown = detail,
            effect = "not_delivered"
        }));
        return 1;
    }
}

internal sealed partial class Engine
{
    readonly Process? hostProcess = Owner();
    static Process? Owner()
    {
        if (!int.TryParse(Environment.GetEnvironmentVariable("LITE_CONTROL_PARENT"), out var id)) return null;
        return Process.GetProcessById(id);
    }
    readonly Dictionary<nint, (int Pid, Layout Layout)> frames = [];
    string routeMode = "idle";
    string? fallback;
    long retryDisplayAfter;
    async Task<object> ReturnAll()
    {
        frames.Clear();
        ClearTransient();
        foreach (var t in targets.Values.ToArray())
        {
            await t.Return(); targets.Remove(t.H); t.Dispose();
        }
        routeMode = "idle";
        return Status();
    }

    async Task<object> Route(Request q)
    {
        if (session == null) await Start(new Request("start", new() { ["session"] = q.Session }));
        Guard();
        bool strict = q.Need("strict") == "1";
        string tool = q.Need("tool");
        bool capture = tool == "get_window_state";
        bool front = q.Need("front") == "1" || tool is "bring_to_front" or "focus_app" or "activate_app";
        bool exact = int.TryParse(q.Need("pid"), out var pid) && pid > 0;
        nint.TryParse(q.Need("window"), out var h);
        if (tool == "get_desktop_state" && work != null && routeMode != "main")
            return new { ok = true, work_screen = true };
        if (strict && (front || q.Need("desktop") == "1" || tool == "get_desktop_state"))
            throw new Problem("work_screen_only", "Use a window-scoped background action on the work display.");
        if (!exact || h == 0 || q.Need("desktop") == "1")
        {
            Check(!strict && (targets.Count == 0 || tool == "get_desktop_state"), "exact_window_required",
                "Capture an exact PID and window before acting. No desktop fallback.");
            routeMode = "main";
            fallback = "desktop_request";
            return new { ok = true };
        }
        Check(Pid(h) == pid && hostProcess?.Id != pid, "target_changed", "Stale or inaccessible window. List windows again.");
        if (!capture)
        {
            if (!frames.TryGetValue(h, out var seen) || seen.Pid != pid || seen.Layout != Layout.Read(h))
            {
                frames.Remove(h);
                throw new Problem("stale_observation", "Window changed. Capture this window again before input.");
            }
            if (targets.TryGetValue(h, out var bound))
            {
                bound.Valid();
                Check(work != null && bound.Moved && bound.Live && work.Bounds.Contains(Win.Client(h)), "target_changed", "Recapture window after handoff");
                Present(bound);
                routeMode = "work";
                fallback = front ? "foreground_request" : null;
            }
            else
            {
                Check(!strict, "work_screen_only", "Capture the work window first");
                routeMode = "main";
            }
            return new { ok = true };
        }

        frames.Remove(h);
        bool eligible = Win.Usable(h) && Win.IsWindowEnabled(h);
        if (eligible && work == null && Environment.TickCount64 >= retryDisplayAfter)
        {
            try
            {
                await Start(new Request("start", new() { ["session"] = q.Session, ["virtual"] = "true" }));
            }
            catch (Exception error)
            {
                // A display can become available during a long turn. Retry on
                // a fresh capture, never between observation and input.
                retryDisplayAfter = Environment.TickCount64 + (displayFailure == null ? 5000 : 30000);
                fallback = error is Problem p ? p.Code : "display_unavailable";
            }
        }
        if (eligible && work != null)
        {
            if (!targets.TryGetValue(h, out var target) || !target.Moved || IsIconic(h))
            {
                await Bind(new Request("move", new() { ["pid"] = pid.ToString(), ["window"] = h.ToString(), ["display"] = "virtual" }));
            }
            else
            {
                target.Refresh();
                Present(target);
                Check(work.Bounds.Contains(target.Current.Client), "target_changed", "Window left the work display. Return it before continuing.");
            }
            Guard();
            routeMode = "work";
            fallback = null;
        }
        else
        {
            if (strict && eligible && displayFailure != null) throw displayFailure;
            Check(!strict && !targets.ContainsKey(h), "work_screen_only",
                "Work display unavailable or window not moveable. Check the work display and recapture an available window.");
            routeMode = "main";
            if (!eligible) fallback = "window_unavailable";
        }
        var layout = Layout.Read(h);
        frames[h] = (pid, layout);
        return new { ok = true, reframe = routeMode == "work" && layout.Logical != layout.Client.Size };
    }
}
