using System.Diagnostics;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

// Keep one current bitmap and two sets of tile fingerprints, only for the
// duration of the requested wait. Encode only the frame that will be returned.
internal sealed class Observation : IDisposable
{
    const int Tile = 64;
    Bitmap? latest;
    ulong[]? baseline, previous;
    Rectangle delta;
    internal static void CheckPath(string path) =>
        Check(!path.StartsWith(@"\\") && !path[2..].Contains(':') && !File.Exists(path) &&
            Directory.Exists(Path.GetDirectoryName(path)), "invalid_output", "Choose a new local PNG filename.");

    internal static HashSet<long> Windows(int pid, bool menus = false)
    {
        var set = new HashSet<long>();
        EnumWindows((h, _) =>
        {
            if (Pid(h) == pid && IsWindowVisible(h) && !IsIconic(h) &&
                (Win.Usable(h) || menus && Win.Class(h) == "#32768")) set.Add((long)h);
            return true;
        }, 0);
        return set;
    }

    internal static void Limit(Size s) =>
        Check(s.Width > 0 && s.Height > 0 && (long)s.Width * s.Height <= 12000000,
            "capture_size", "Choose a smaller target for frame comparison.");

    static ulong[] Fingerprints(Bitmap frame)
    {
        int width = frame.Width, height = frame.Height, columns = (width + Tile - 1) / Tile;
        var hashes = new ulong[columns * ((height + Tile - 1) / Tile)];
        var bits = frame.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        try
        {
            var line = new int[width];
            for (int y = 0; y < height; y++)
            {
                Marshal.Copy(bits.Scan0 + bits.Stride * y, line, 0, width);
                int cell = y / Tile * columns;
                for (int x = 0; x < width; cell++)
                {
                    ulong hash = hashes[cell];
                    int end = Math.Min(width, x + Tile);
                    for (; x < end; x++) hash = unchecked((hash ^ (uint)(line[x] & 0xffffff)) * 1099511628211UL);
                    hashes[cell] = hash;
                }
            }
        }
        finally { frame.UnlockBits(bits); }
        return hashes;
    }

    internal bool Add(Bitmap frame)
    {
        if (latest != null && latest.Size != frame.Size) baseline = previous = null;
        latest?.Dispose();
        latest = frame;
        var hashes = Fingerprints(frame);
        bool same = previous != null && hashes.AsSpan().SequenceEqual(previous);
        previous = hashes;
        baseline ??= hashes;
        int columns = (frame.Width + Tile - 1) / Tile;
        delta = Rectangle.Empty;
        for (int i = 0; i < hashes.Length; i++)
            if (hashes[i] != baseline[i])
            {
                var box = new Rectangle(i % columns * Tile, i / columns * Tile, Tile, Tile);
                delta = delta.IsEmpty ? box : Rectangle.Union(delta, box);
            }
        delta.Intersect(new Rectangle(Point.Empty, frame.Size));
        return same;
    }
    internal bool Changed => !delta.IsEmpty;
    internal Rectangle Region(bool crop)
    {
        var full = new Rectangle(Point.Empty, latest!.Size);
        if (!crop || !Changed) return full;
        var region = Rectangle.Intersect(full, Rectangle.Inflate(delta, 32, 32));
        return (long)region.Width * region.Height * 2 < (long)full.Width * full.Height ? region : full;
    }
    internal byte[] Png(bool crop)
    {
        var area = Region(crop);
        using var output = new MemoryStream();
        using var part = area.Size == latest!.Size ? null : latest.Clone(area, PixelFormat.Format32bppArgb);
        (part ?? latest).Save(output, ImageFormat.Png);
        Check(output.Length < 22 * 1024 * 1024, "size_limit", "Use a smaller capture area.");
        return output.ToArray();
    }
    public void Dispose() => latest?.Dispose();

    // PrintWindow and potentially slow providers stay in the isolated process.
    internal static void Run(Target t, JsonElement msg, TextReader input)
    {
        using var frames = new Observation();
        while (true)
        {
            Check(!t.Refresh(), "stale_observation", "Window moved during observation.");
            if (msg.TryGetProperty("crop", out var option))
            {
                bool crop = option.GetBoolean();
                var area = frames.Region(crop);
                Console.WriteLine(Wire.Encode(new { ok = true, area.X, area.Y, area.Width, area.Height, png = frames.Png(crop) }));
                return;
            }
            Limit(t.Current.Client.Size);
            bool same = frames.Add(Win.Snapshot(t.H, t.Current.Client.Size));
            Console.WriteLine(Wire.Encode(new { ok = true, same, frames.Changed }));
            if (input.ReadLine() is not string next) return;
            msg = JsonSerializer.Deserialize<JsonElement>(next);
        }
    }
}

internal sealed partial class Engine
{
    async Task<object> InspectImage(Request q, Target t, string revision)
    {
        var size = t.Current.Client.Size;
        Check(size.Width > 0 && size.Height > 0 && (long)size.Width * size.Height <= 40000000,
            "capture_size", "Invalid capture area");
        var pixels = WindowProbe.Snapshot(t, size);
        var fields = WindowProbe.Inspect(t, q.Has("labels"), q.Has("tree"));
        await Task.WhenAll(pixels, fields);
        Guard();
        Check(!t.Refresh() && t.Revision == revision, "stale_observation", "Target changed during inspection.");
        var bytes = await pixels;
        string? path = q.Options.GetValueOrDefault("output");
        if (path != null)
        {
            using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            file.Write(bytes);
        }
        var inspection = await fields;
        return new { ok = true, revision, target = t.Info(), fields = inspection.Fields, tree = inspection.Tree, path, scope = "client",
            size.Width, size.Height, png = path == null ? bytes : null };
    }

    object[] WindowDetails(IEnumerable<long> ids) => ids.Distinct().Take(32).Select(id =>
    {
        var h = (nint)id;
        long owner = Win.GetWindow(h, 4);
        return (object)new { window = id, pid = Pid(h), owner_window = owner == 0 ? (long?)null : owner,
            attached = targets.TryGetValue(h, out var target) && target.Live,
            display = Win.DisplayId(Screen.FromHandle(h)), window_class = Win.Class(h) };
    }).ToArray();

    async Task<object> WithObservation(Request q)
    {
        string condition = q.Need("after");
        Target? t = q.Has("window") ? Binding(q) : null;
        if (t != null)
        {
            t.Refresh();
            if (q.IsInput) t.Match(q);
            if (t.Moved && work != null) Check(Destination("virtual").Bounds.Contains(t.Current.Client),
                "target_changed", "Window left the work screen.");
        }
        var area = t?.Current.Client ?? Destination("virtual").Bounds;
        Observation.Limit(area.Size);
        var initial = t == null ? null : Observation.Windows(t.Id);
        using var local = new Observation();
        using var probe = t == null ? null : new WindowProbe(t, true);
        Overview? lastView = null;
        async Task<(bool same, bool changed)> Sample()
        {
            Guard();
            if (t != null)
            {
                Check(!t.Refresh() && t.Current.Client == area, "stale_observation", "Window moved during observation.");
                return await probe!.Sample();
            }
            lastView = ObserveDisplay();
            Check(lastView.Area == area, "display_changed", "Work screen changed during observation.");
            var bitmap = new Bitmap(area.Width, area.Height, PixelFormat.Format32bppArgb);
            try
            {
                using var g = Graphics.FromImage(bitmap);
                g.CopyFromScreen(area.Location, Point.Empty, area.Size, CopyPixelOperation.SourceCopy);
            }
            catch { bitmap.Dispose(); throw; }
            return (local.Add(bitmap), local.Changed);
        }
        bool compare = condition == "changed" || q.Has("crop");
        if (compare) await Sample();
        var result = new JsonObject { ["ok"] = true };
        if (q.IsInput)
        {
            var args = new Dictionary<string, string>(q.Options);
            foreach (var key in new[] { "after", "timeout-ms", "label", "inline", "crop", "output" }) args.Remove(key);
            try
            {
                var action = await Dispatch(new Request(q.Command, args));
                result = JsonSerializer.SerializeToNode(action, Wire.Json)!.AsObject();
                if (q.Command == "sequence" && (pauseReason != null || Expired)) return result;
            }
            catch (Exception error) when (MayHaveActed)
            {
                Guard();
                result = JsonSerializer.SerializeToNode(Wire.Error(error, true), Wire.Json)!.AsObject();
                result["action"] = q.Command;
            }
        }
        var watch = Stopwatch.StartNew();
        bool matched = false, changed = false;
        string? conditionError = null;
        int samples = 0;
        long quiet = 0;
        bool visual = condition is "changed" or "stable" or "auto";
        long[] appeared = [];
        void Update()
        {
            if (t != null) appeared = Observation.Windows(t.Id).Except(initial!).ToArray();
            result["wait"] = JsonSerializer.SerializeToNode(new
            {
                condition, matched, samples, elapsed_ms = watch.ElapsedMilliseconds, error = conditionError,
                changed = compare && samples > 0 ? changed : (bool?)null, appeared,
                appeared_windows = WindowDetails(appeared),
                closed = t != null && !t.Live
            }, Wire.Json);
        }
        try
        {
            if (condition is "element_appeared" or "element_enabled")
            {
                try { matched = await WindowProbe.WaitElement(t!, q.Need("label"), condition == "element_enabled", q.WaitMs); }
                catch (Problem e) when (e.Code is "uia_timeout" or "probe_failed" or "operation_failed")
                {
                    // The pixel reader is independent of the accessibility provider.
                    conditionError = e.Code;
                }
            }
            else do
            {
                Guard();
                if (condition == "window_closed") matched = !t!.Live;
                else if (condition == "window_appeared") matched = Observation.Windows(t!.Id).Except(initial!).Any();
                else
                {
                    var frame = await Sample();
                    samples++;
                    changed = frame.changed;
                    if (!frame.same || samples == 1) quiet = watch.ElapsedMilliseconds;
                    matched = condition == "changed" ? changed : samples > 1 && watch.ElapsedMilliseconds - quiet >= 110;
                }
                long remaining = q.WaitMs - watch.ElapsedMilliseconds;
                if (matched || remaining <= 0) break;
                await Task.Delay((int)Math.Min(visual ? 60 : 45, remaining));
            } while (watch.ElapsedMilliseconds < q.WaitMs);
            Guard();
            Update();
            if (t != null && (!t.Live || !Win.IsWindowEnabled(t.H) || IsIconic(t.H)))
            {
                result["recapture_required"] = true;
                result["frame_unavailable"] = "Target closed or blocked. Check wait.appeared and list windows.";
                return result;
            }
            if (!visual) { changed = (await Sample()).changed; samples++; }
            var view = lastView;
            var region = area with { X = 0, Y = 0 };
            byte[]? png = null;
            if (q.Has("output") || q.Has("inline"))
            {
                if (probe != null) (region, png) = await probe.Export(q.Has("crop"));
                else { region = local.Region(q.Has("crop")); png = local.Png(q.Has("crop")); }
            }
            Guard();
            if (t != null) Check(!t.Refresh() && t.Current.Client == area, "target_changed", "Window changed during capture.");
            string? path = q.Options.GetValueOrDefault("output");
            var description = view != null ? Describe(view, path) : new
            {
                ok = true, path, scope = "client", width = area.Width, height = area.Height, revision = t!.Observe(), target = t.Info()
            };
            if (path != null)
            {
                using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                stream.Write(png!);
            }
            Update();
            result["frame"] = JsonSerializer.SerializeToNode(description, Wire.Json);
            result["revision"] = result["frame"]!["revision"]!.GetValue<string>();
            result["image_returned"] = png != null;
            result["image_region"] = JsonSerializer.SerializeToNode(Win.Box(region), Wire.Json);
            result["recapture_required"] = false;
            if (q.Has("inline")) result["png"] = Convert.ToBase64String(png!);
        }
        catch (Exception error) when (q.IsInput)
        {
            Update();
            result["observation_error"] = JsonSerializer.SerializeToNode(new
            {
                code = error is Problem p ? p.Code : "observation_failed",
                message = error.Message
            }, Wire.Json);
            result["recapture_required"] = true;
        }
        return result;
    }
}
