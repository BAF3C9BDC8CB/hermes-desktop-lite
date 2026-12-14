using System.Diagnostics;
using System.Drawing.Imaging;
using System.Text;
using System.Text.Json;
using static LiteControl.Problem;

namespace LiteControl;

// UIA can spend the entire call inside another application's provider. PrintWindow
// is synchronous too. Keep both out of the control server and its message pump.
internal sealed class WindowProbe : IDisposable
{
    readonly Process process;
    readonly bool pixels;
    readonly Target target;

    WindowProbe(Target target, bool pixels)
    {
        this.target = target;
        this.pixels = pixels;
        var info = new ProcessStartInfo(Environment.ProcessPath!, $"--window-probe {Environment.ProcessId}")
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
            RedirectStandardOutput = true, StandardInputEncoding = new UTF8Encoding(false),
            StandardOutputEncoding = new UTF8Encoding(false)
        };
        process = Process.Start(info) ?? throw new Problem("probe_failed", "Could not start the window helper.");
    }

    public void Dispose()
    {
        try { if (!process.HasExited) process.Kill(); }
        catch (InvalidOperationException) { /* exited before Kill */ }
        finally { process.Dispose(); }
    }

    async Task<JsonElement> Exchange(object request, Action? begin = null)
    {
        using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(3));
        try
        {
            await process.StandardInput.WriteLineAsync(Wire.Encode(request).AsMemory(), limit.Token);
            var result = await Read();
            if (result.TryGetProperty("prepared", out _) && begin != null)
            {
                // Only the live session may commit an input. Recheck the target,
                // revision, pause and stop state immediately before authorizing it.
                begin();
                await process.StandardInput.WriteLineAsync("commit".AsMemory(), limit.Token);
                result = await Read();
            }
            return result;

            async Task<JsonElement> Read()
            {
                string? line = await process.StandardOutput.ReadLineAsync(limit.Token);
                if (line == null) throw new Problem("probe_failed", "Window helper exited. Observe again.");
                var data = JsonSerializer.Deserialize<JsonElement>(line);
                if (data.GetProperty("ok").GetBoolean()) return data;
                throw new Problem(data.GetProperty("code").GetString()!, data.GetProperty("error").GetString()!);
            }
        }
        catch (OperationCanceledException)
        {
            throw new Problem(pixels ? "capture_timeout" : "uia_timeout",
                "Window did not respond. Use a work-screen pixel capture (app=screen) before continuing. Do not repeat unconfirmed input.");
        }
    }

    object Identity => new { pid = target.Id, hwnd = (long)target.H, marker = target.Marker };

    internal static async Task<JsonElement> Inspect(Target t, bool labels)
    {
        var probe = new WindowProbe(t, false);
        try
        {
            var result = await probe.Exchange(new { probe.Identity, labels });
            Check(!t.Refresh(), "stale_observation", "Window moved during inspection.");
            t.Probe = probe;
            return result.GetProperty("fields");
        }
        catch { probe.Dispose(); throw; }
    }

    internal static async Task<(string effect, string route)> Act(Target t, Request request, Action begin)
    {
        var probe = t.Probe ?? throw new Problem("unknown_field", "Inspect this window before using a control.");
        t.Probe = null;
        try
        {
            var result = await probe.Exchange(request, begin);
            return (result.GetProperty("effect").GetString()!, result.GetProperty("route").GetString()!);
        }
        catch (Problem e) when (e.Code == "occupied_field" && t.Revision == request.Need("revision"))
        {
            t.Probe = probe;
            throw;
        }
        finally { if (t.Probe != probe) probe.Dispose(); }
    }

    internal static async Task<byte[]> Snapshot(Target t, Size size, bool wholeWindow = false)
    {
        using var probe = new WindowProbe(t, true);
        var result = await probe.Exchange(new { probe.Identity, width = size.Width, height = size.Height, wholeWindow });
        return result.GetProperty("png").GetBytesFromBase64();
    }

    internal static int Run(int parent)
    {
        using var owner = Process.GetProcessById(parent);
        if (owner.MainModule?.FileName != Environment.ProcessPath) return 1;
        owner.Exited += (_, _) => Environment.Exit(0);
        owner.EnableRaisingEvents = true;
        using var input = new StreamReader(Console.OpenStandardInput(), Encoding.UTF8);
        try
        {
            var first = JsonSerializer.Deserialize<JsonElement>(input.ReadLine()!);
            var id = first.GetProperty("identity");
            using var t = new Target(id.GetProperty("pid").GetInt32(), (nint)id.GetProperty("hwnd").GetInt64(),
                id.GetProperty("marker").GetString()!);
            Check(t.Live, "target_changed", "Window identity changed.");
            if (first.TryGetProperty("width", out var width))
            {
                var size = new Size(width.GetInt32(), first.GetProperty("height").GetInt32());
                using var bmp = Win.Snapshot(t.H, size, first.GetProperty("whole_window").GetBoolean());
                using var bytes = new MemoryStream();
                bmp.Save(bytes, ImageFormat.Png);
                Console.WriteLine(Wire.Encode(new { ok = true, png = bytes.ToArray() }));
                return 0;
            }
            var fields = Controls.Inspect(t, first.GetProperty("labels").GetBoolean());
            Console.WriteLine(Wire.Encode(new { ok = true, fields }));
            void Commit()
            {
                Console.WriteLine(Wire.Encode(new { ok = true, prepared = true }));
                Check(input.ReadLine() == "commit" && !owner.HasExited && !t.Refresh(), "target_changed", "Window changed.");
            }
            while (input.ReadLine() is string line)
            {
                var req = JsonSerializer.Deserialize<Request>(line, Wire.Json)!;
                req.Validate();
                Check(req.Window == t.H && req.Command is "invoke" or "type", "invalid_target", "Wrong field target.");
                try
                {
                    var (effect, route) = req.Command == "invoke" ? Controls.Invoke(t, req, Commit)
                        : Controls.SetValue(t, req, req.Need("text"), Commit).GetAwaiter().GetResult();
                    Console.WriteLine(Wire.Encode(new { ok = true, effect, route }));
                    break;
                }
                catch (Problem e) when (e.Code == "occupied_field") { Console.WriteLine(Wire.Encode(Wire.Error(e))); }
            }
            return 0;
        }
        catch (Exception ex) { Console.WriteLine(Wire.Encode(Wire.Error(ex))); return 1; }
    }
}
