using System.Diagnostics;
using System.Text.Json.Nodes;

namespace LiteControl;

// Preview pixels stay inside this process. Only status and explicit user
// actions travel back to the local Lite instance.
internal sealed class Watcher : ApplicationContext
{
    readonly Request request;
    readonly System.Windows.Forms.Timer poll = new() { Interval = 30 };
    readonly System.Windows.Forms.Timer video = new() { Interval = 100 };
    readonly Process? host;
    readonly bool preview;
    readonly string? question = Environment.GetEnvironmentVariable("LITE_PREVIEW_QUESTION");
    PreviewWindow? viewer;
    readonly PointerChannel? pointer;
    Screen? source;
    bool dismissed, announced;
    int unchangedFrames;

    Watcher(string label, bool preview)
    {
        request = new Request("peek", new() { ["session"] = label });
        request.Validate();
        this.preview = preview;
        if (preview)
        {
            try { pointer = new PointerChannel(label); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { /* Image-only preview. */ }
            viewer = new PreviewWindow(Command, pointer == null ? null : pointer.Read);
        }
        if (int.TryParse(Environment.GetEnvironmentVariable("LITE_CONTROL_PARENT"), out var pid))
            host = Process.GetProcessById(pid);
        poll.Tick += Poll;
        video.Tick += RefreshFrame;
        poll.Start();
    }

    internal static int Run(string label, bool preview)
    {
        using var watcher = new Watcher(label, preview);
        Application.Run(watcher);
        return 0;
    }

    async void Poll(object? sender, EventArgs args)
    {
        poll.Stop();
        if (host?.HasExited == true) { ExitThread(); return; }
        try
        {
            var line = await Program.Client(request);
            var status = JsonNode.Parse(line)!;
            Console.WriteLine(line);
            source = null;
            var active = preview && !dismissed && status["ok"]?.GetValue<bool>() == true &&
                status["display_active"]?.GetValue<bool>() == true && status["route"]?.ToString() != "main";
            if (active && status["displays"] is JsonArray displays)
            {
                var display = displays.FirstOrDefault(d => d?["owned_virtual"]?.GetValue<bool>() == true);
                if (display != null)
                    source = Screen.AllScreens.FirstOrDefault(s => !s.Primary && Win.DisplayId(s) == display["id"]?.ToString());
            }
            if (source == null || viewer == null)
            {
                video.Stop();
                if (viewer?.Visible == true) viewer.Conceal();
                announced = false;
                unchangedFrames = 0;
                video.Interval = 100;
            }
            else
            {
                bool paused = status["paused"]?.GetValue<bool>() == true;
                string[] apps = (status["windows"] as JsonArray ?? []).Select(row => row?["app"]?.ToString())
                    .OfType<string>().Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
                viewer.ShowWork(source.Bounds.Size, apps, paused, paused ? null : question);
                video.Enabled = !paused && question == null;
            }
        }
        catch (TimeoutException) { Console.WriteLine(Wire.Encode(new { ok = false, code = "waiting" })); }
        catch (IOException) { ExitThread(); return; }
        poll.Interval = 380;
        poll.Start();
    }

    void Command(string action)
    {
        if (action == "hide")
        {
            dismissed = true;
            video.Stop();
            viewer?.Conceal();
        }
        try { Console.WriteLine("preview " + action); }
        catch (IOException) { ExitThread(); }
    }

    void RefreshFrame(object? sender, EventArgs args)
    {
        if (source == null || viewer == null || !viewer.NeedsFrame) return;
        var area = source.Bounds;
        bool Valid() => Screen.AllScreens.Any(s => !s.Primary && s.DeviceName == source.DeviceName && s.Bounds == area)
            && Screen.AllScreens.All(s => s.DeviceName == source.DeviceName || !area.IntersectsWith(s.Bounds));
        if (!Valid() || (long)area.Width * area.Height > 16000000) { viewer.NoFrame(); return; }
        try
        {
            viewer.ReadFrame(area);
            if (!Valid()) { viewer.NoFrame(); return; }
            unchangedFrames = viewer.PublishFrame() ? 0 : Math.Min(12, unchangedFrames + 1);
            video.Interval = viewer.PointerLive ? 55 : unchangedFrames switch { >= 12 => 500, >= 6 => 250, _ => 100 };
            if (!announced) { Command("ready"); announced = true; }
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or ArgumentException or System.Runtime.InteropServices.ExternalException)
        {
            viewer.NoFrame();
        }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) { video.Dispose(); poll.Dispose(); viewer?.Dispose(); pointer?.Dispose(); host?.Dispose(); }
        base.Dispose(disposing);
    }
}
