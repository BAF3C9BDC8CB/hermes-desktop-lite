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

    internal WindowProbe(Target target, bool pixels)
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

    async Task<JsonElement> Exchange(object request, Action? begin = null, Action? verify = null, int timeout = 3000)
    {
        using var limit = new CancellationTokenSource(timeout);
        try
        {
            await process.StandardInput.WriteLineAsync(Wire.Encode(request).AsMemory(), limit.Token);
            var result = await Read();
            while (result.TryGetProperty("prepared", out _) && begin != null)
            {
                // Only the live session may commit an input. Recheck the target,
                // revision, pause and stop state immediately before authorizing it.
                begin();
                begin = verify;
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
    internal static async Task CheckField(Target t, int id)
    {
        var probe = t.Probe ?? throw new Problem("stale_element", "Inspect the current controls.");
        await probe.Exchange(new Request("check_field", new() { ["window"] = ((long)t.H).ToString(), ["field"] = id.ToString() }));
    }
    internal static async Task<(string effect, string route)> WriteClicked(Target t, nint edit, string text, Action begin)
    {
        using var probe = new WindowProbe(t, false);
        var result = await probe.Exchange(new { probe.Identity, edit = (long)edit, text }, begin);
        return (result.GetProperty("effect").GetString()!, result.GetProperty("route").GetString()!);
    }
    internal async Task<JsonElement> ReadControl(Request request)
    {
        try { return await Exchange(request); }
        catch { target.Invalidate(); throw; }
    }

    internal async Task<(bool same, bool changed)> Sample()
    {
        var s = await Exchange(new { Identity, sample = true });
        return (s.GetProperty("same").GetBoolean(), s.GetProperty("changed").GetBoolean());
    }
    internal async Task<(Rectangle, byte[])> Export(bool crop)
    {
        var s = await Exchange(new { crop });
        return (new Rectangle(s.GetProperty("x").GetInt32(), s.GetProperty("y").GetInt32(),
            s.GetProperty("width").GetInt32(), s.GetProperty("height").GetInt32()), s.GetProperty("png").GetBytesFromBase64());
    }
    internal static async Task<bool> WaitElement(Target t, string label, bool enabled, int ms)
    {
        using var probe = new WindowProbe(t, false);
        var s = await probe.Exchange(new { probe.Identity, label, enabled, ms }, timeout: ms + 500);
        return s.GetProperty("matched").GetBoolean();
    }

    internal sealed record Inspection(JsonElement Fields, JsonElement? Tree);
    readonly Dictionary<int, Point> centers = [];
    internal Point? Center(int field) => centers.TryGetValue(field, out var p) ? p : null;
    internal static async Task<Inspection> Inspect(Target t, bool labels, bool tree)
    {
        var probe = new WindowProbe(t, false);
        try
        {
            var result = await probe.Exchange(new { probe.Identity, labels, tree }, timeout: tree ? 5000 : 3000);
            Check(!t.Refresh(), "stale_observation", "Window moved during inspection.");
            foreach (var row in result.GetProperty("fields").EnumerateArray())
            {
                var b = row.GetProperty("bounds");
                probe.centers[row.GetProperty("field").GetInt32()] = new Point(
                    b.GetProperty("x").GetInt32() + b.GetProperty("width").GetInt32() / 2,
                    b.GetProperty("y").GetInt32() + b.GetProperty("height").GetInt32() / 2);
            }
            t.Probe = probe;
            return new(result.GetProperty("fields"), tree ? result.GetProperty("tree") : null);
        }
        catch { probe.Dispose(); throw; }
    }

    internal async Task<(string effect, string route)> Apply(Request request, Action begin, Action? verify)
    {
        var result = await Exchange(request, begin, verify, request.Command == "fill" ? 7500 : 3000);
        return (result.GetProperty("effect").GetString()!, result.GetProperty("route").GetString()!);
    }

    internal static async Task<(string effect, string route)> Act(Target t, Request request, Action begin, Action? verify = null)
    {
        var probe = t.Probe ?? throw new Problem("unknown_field", "Use the fields and revision from inspect. A single input consumes that inspection. Group known field actions in one sequence.");
        t.Probe = null;
        try
        {
            return await probe.Apply(request, begin, verify);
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
            if (first.TryGetProperty("sample", out _)) { Observation.Run(t, first, input); return 0; }
            if (first.TryGetProperty("label", out var label))
            {
                bool matched = Controls.WaitElement(t, label.GetString()!, first.GetProperty("enabled").GetBoolean(), first.GetProperty("ms").GetInt32());
                Console.WriteLine(Wire.Encode(new { ok = true, matched }));
                return 0;
            }
            if (first.TryGetProperty("width", out var width))
            {
                var size = new Size(width.GetInt32(), first.GetProperty("height").GetInt32());
                using var bmp = Win.Snapshot(t.H, size, first.GetProperty("whole_window").GetBoolean());
                using var bytes = new MemoryStream();
                bmp.Save(bytes, ImageFormat.Png);
                Console.WriteLine(Wire.Encode(new { ok = true, png = bytes.ToArray() }));
                return 0;
            }
            void Commit()
            {
                Console.WriteLine(Wire.Encode(new { ok = true, prepared = true }));
                Check(input.ReadLine() == "commit" && !owner.HasExited && !t.Refresh(), "target_changed", "Window changed.");
            }
            if (first.TryGetProperty("edit", out var edit))
            {
                var write = Controls.SetClickedEdit(t, (nint)edit.GetInt64(), first.GetProperty("text").GetString()!, Commit).GetAwaiter().GetResult();
                Console.WriteLine(Wire.Encode(new { ok = true, write.effect, write.route }));
                return 0;
            }
            bool labels = first.GetProperty("labels").GetBoolean();
            var fields = Controls.Inspect(t, labels);
            var tree = first.GetProperty("tree").GetBoolean() ? Controls.Hierarchy(t, labels) : null;
            Console.WriteLine(Wire.Encode(new { ok = true, fields, tree }));
            while (input.ReadLine() is string line)
            {
                var req = JsonSerializer.Deserialize<Request>(line, Wire.Json)!;
                if (req.Command == "check_field" && req.Window == t.H)
                {
                    Controls.ValidateField(t, req);
                    Console.WriteLine("{\"ok\":true}");
                    continue;
                }
                if (req.Command != "replace") req.Validate();
                if (req.Command == "read" && req.Window == t.H)
                {
                    Console.WriteLine(Wire.Encode(Controls.Read(t, req)));
                    continue;
                }
                Check(req.Window == t.H && (req.IsInput || req.Command == "replace"), "invalid_target", "Wrong field target.");
                try
                {
                    var (effect, route) = req.Command switch
                    {
                        "invoke" => Controls.Invoke(t, req, Commit),
                        "replace" => Controls.Replace(t, req, Commit),
                        "type" => Controls.SetValue(t, req, req.Need("text"), Commit).GetAwaiter().GetResult(),
                        "fill" => Controls.Fill(t, req, Commit).GetAwaiter().GetResult(),
                        _ => Controls.Adjust(t, req, Commit)
                    };
                    Console.WriteLine(Wire.Encode(new { ok = true, effect, route }));
                }
                catch (Problem e) when (e.Code == "occupied_field") { Console.WriteLine(Wire.Encode(Wire.Error(e))); }
            }
            return 0;
        }
        catch (Exception ex) { Console.WriteLine(Wire.Encode(Wire.Error(ex))); return 1; }
    }
}
