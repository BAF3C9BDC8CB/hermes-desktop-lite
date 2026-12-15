using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal static class Bridge
{
    internal static string? Label => Environment.GetEnvironmentVariable("LITE_CONTROL_SESSION");
    internal static bool Only => Environment.GetEnvironmentVariable("LITE_CONTROL_MODE") == "work";
    internal static Request RequestFor(string tool, JsonObject args, JsonObject lease, string session, string policy)
    {
        string delivery = args["delivery_mode"]?.ToString() ?? "background";
        Check(delivery is "background" or "foreground", "invalid_delivery", "Expected background or foreground.");
        return new Request("gate", new()
        {
            ["session"] = session, ["tool"] = tool, ["gateway"] = args.ToJsonString(Wire.Json),
            ["policy"] = policy, ["channel"] = lease["channel"]!.ToString(),
            ["max"] = lease["max"]!.ToString(), ["cursor"] = lease["cursor"]!.ToString(), ["shared"] = lease["shared"]!.ToString()
        });
    }

    internal static object List(string tool, JsonObject args)
    {
        var windows = JsonSerializer.SerializeToElement(Win.Windows(new Request("windows",
            new() { ["titles"] = "true" })), Wire.Json).GetProperty("windows").EnumerateArray()
            .Where(w => args["pid"] == null || args["pid"]!.ToString() == w.GetProperty("pid").ToString())
            .Select((w, i) => new {
                pid = w.GetProperty("pid").GetInt32(), window_id = w.GetProperty("window").GetInt64(),
                app_name = w.GetProperty("app").GetString() + ".exe", title = w.GetProperty("title").GetString(),
                is_on_screen = !w.GetProperty("minimized").GetBoolean(), z_index = 512 - i,
                window_bounds = w.GetProperty("bounds"), owner_window = w.GetProperty("owner_window"),
                display = w.GetProperty("display")
            }).ToArray();
        if (tool == "list_apps")
            return new { ok = true, apps = windows.DistinctBy(w => w.pid).Select(w => new
                { w.pid, name = w.app_name, w.app_name, is_running = true }) };
        return new { ok = true, windows };
    }

    internal static int Refuse(string code, string detail, bool uncertain = false)
    {
        Console.WriteLine(JsonSerializer.Serialize(new { isError = true, ok = false, code,
            message = detail, tree_markdown = detail, effect = uncertain ? "unknown" : "not_delivered" }));
        return 1;
    }
}

internal sealed partial class Engine
{
    readonly Process? hostProcess = Owner();
    static Process? Owner()
    {
        var parent = Environment.GetEnvironmentVariable("LITE_CONTROL_PARENT") ?? Environment.GetEnvironmentVariable("HERMES_LITE_OWNER");
        if (!int.TryParse(parent, out var id)) return null;
        return Process.GetProcessById(id);
    }

    sealed record GatewayElement(int Index, string Token, string Role, string? Label, Rectangle Rect, int? Field);
    sealed record GatewayFrame(int Pid, Layout Layout, string Channel, Size Pixels, string Revision,
        Dictionary<int, GatewayElement> Elements);
    readonly Dictionary<nint, GatewayFrame> frames = [];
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

    [DllImport("user32")] static extern bool SetForegroundWindow(nint h);
    async Task FocusGateway(nint h, int pid)
    {
        Guard();
        Check(Pid(h) == pid && Win.Usable(h) && Win.IsWindowEnabled(h), "target_changed", "Check the selected window.");
        if (GetForegroundWindow() != h)
        {
            MayHaveActed = true;
            if (IsIconic(h)) Win.SetPlacement(h, Win.SavedPlacement(h), 9);
            SetForegroundWindow(h);
            await Task.Delay(85);
        }
        Guard();
        Check(Pid(h) == pid && GetForegroundWindow() == h, "focus_denied", "Windows did not focus the requested window.");
    }

    async Task<object> Route(Request q)
    {
        bool main = q.Need("policy") == "main";
        bool strict = q.Need("policy") == "work" || (!main && Bridge.Only);
        if (session == null)
        {
            if (main) session = q.Session;
            else await Start(new Request("start", new() { ["session"] = q.Session }));
        }
        Guard();
        var tool = q.Need("tool");
        var a = JsonNode.Parse(q.Need("gateway"))!.AsObject();
        var channel = q.Need("channel");
        bool front = a["delivery_mode"]?.ToString() == "foreground" || tool == "bring_to_front";
        if (strict && front) throw new Problem("work_screen_only", "Foreground input is disabled.");
        if (tool == "get_desktop_state")
        {
            bool useWork = !main && work != null && routeMode != "main";
            Check(useWork || !strict, "work_screen_only", "Capture a work window first.");
            var area = useWork ? Destination("virtual").Bounds : Screen.PrimaryScreen!.Bounds;
            seat = null;
            return GatewayDesktop(q, a, area, useWork);
        }
        Check(int.TryParse(a["pid"]?.ToString(), out int pid) && pid > 0 && pid != hostProcess?.Id,
            "invalid_target", "Choose a window PID.");
        nint.TryParse(a["window_id"]?.ToString(), out var h);
        if (h == 0 && tool is "scroll" or "bring_to_front")
        {
            var matches = frames.Where(p => p.Value.Pid == pid && p.Value.Channel == channel).ToArray();
            if (matches.Length == 1) h = matches[0].Key;
        }
        Check(h != 0 && Pid(h) == pid, "target_changed", "Select an exact PID and window.");
        if (tool == "bring_to_front")
        {
            await FocusGateway(h, pid);
            return new { ok = true, backend = "lite", verified = true, effect = "verified", window_id = (long)h };
        }
        if (tool == "get_window_state")
        {
            frames.Remove(h);
            return await GatewayCapture(q, a, await Schedule(q, pid, h, strict, main));
        }

        if (!frames.TryGetValue(h, out var seen) || seen.Pid != pid || seen.Channel != channel ||
            !targets.TryGetValue(h, out var target) || !target.Live || seen.Layout != Layout.Read(h))
            throw new Problem("stale_observation", "Capture this exact window in the current session before input.");
        target.Valid();
        Check(!strict || target.Moved, "work_screen_only", "Capture a work window first.");
        if (target.Moved)
        {
            Check(work != null && Destination("virtual").Bounds.Contains(seen.Layout.Client),
                "target_changed", "Window left the work screen.");
            Present(target);
        }
        routeMode = target.Moved ? "work" : "main";
        return await GatewayInput(q, a, target, seen, front);
    }

    async Task<Target> Schedule(Request q, int pid, nint h, bool strict, bool main)
    {
        bool eligible = !main && Win.Usable(h) && Win.IsWindowEnabled(h);
        if (eligible && work == null && Environment.TickCount64 >= retryDisplayAfter)
        {
            try { await Start(new Request("start", new() { ["session"] = q.Session, ["virtual"] = "true" })); }
            catch
            {
                retryDisplayAfter = Environment.TickCount64 + (displayFailure == null ? 5000 : 30000);
                fallback = displayFailure?.Code ?? "display_unavailable";
            }
        }
        bool move = eligible && work != null;
        if (!move && strict) throw displayFailure ?? new Problem("work_screen_only", "Work display unavailable or window not movable.");
        if (!targets.TryGetValue(h, out var t) || (move && (!t.Moved || IsIconic(h))))
        {
            var options = new Dictionary<string,string> { ["pid"] = pid.ToString(), ["window"] = h.ToString() };
            if (move) options["display"] = "virtual";
            await Bind(new Request(move ? "move" : "attach", options));
            t = targets[h];
        }
        t.Refresh();
        if (t.Moved)
        {
            Check(move && Destination("virtual").Bounds.Contains(t.Current.Client), "target_changed", "Recapture after window handoff.");
            Present(t);
        }
        Guard();
        routeMode = t.Moved ? "work" : "main";
        if (t.Moved) fallback = null;
        return t;
    }
}
