using System.Drawing.Imaging;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using static LiteControl.Problem;

namespace LiteControl;

// The driver maps screenshot positions to physical window bounds. On a
// system-DPI window, PrintWindow needs a full logical surface before scaling.
internal sealed partial class Engine
{
    object Frame(Request q)
    {
        Guard();
        var target = Binding(q);
        var h = target.H;
        target.Valid();
        var latest = Layout.Read(h);
        Check(frames.TryGetValue(h, out var seen) && seen.Pid == target.Id &&
            target.Id == q.Number("pid", 1) && target.Moved && work != null &&
            work.Bounds.Contains(latest.Client) && latest.Display == seen.Layout.Display &&
            latest.ScreenBounds == seen.Layout.ScreenBounds &&
            latest.Bounds == new Rectangle(q.Number("x", int.MinValue), q.Number("y", int.MinValue),
                q.Number("w", 1), q.Number("h", 1)),
            "stale_observation", "Window changed. Capture it again.");
        int width = q.Number("width", 1, 16384), height = q.Number("height", 1, 16384);
        Check((long)width * height <= 40000000, "capture_size", "Invalid frame size");
        using var image = Win.Snapshot(h, new Size(width, height), wholeWindow: true);
        Guard();
        Check(target.Live && latest == Layout.Read(h), "stale_observation", "Window changed during capture.");
        // A late move before the driver's observation is harmless. Pin input
        // to the bounds shared by the driver and the corrected image.
        frames[h] = (target.Id, latest);
        using var data = new MemoryStream();
        image.Save(data, ImageFormat.Png);
        return new { ok = true, png = Convert.ToBase64String(data.GetBuffer(), 0, (int)data.Length) };
    }
}

internal static class WorkFrame
{
    internal static async Task<int> Forward(string original)
    {
        try
        {
            var result = ReadResult();
            var path = result["screenshot_file_path"]?.ToString();
            if (result["isError"]?.GetValue<bool>() == true ||
                (string.IsNullOrEmpty(path) && string.IsNullOrEmpty(result["screenshot_png_b64"]?.ToString())))
            {
                Console.WriteLine(result.ToJsonString(Wire.Json));
                return 0;
            }
            var args = JsonNode.Parse(original)!;
            var request = new Request("frame", new()
            {
                ["session"] = Bridge.Label ?? throw new Problem("missing_session", "No Lite session"),
                ["pid"] = result["pid"]!.ToString(),
                ["window"] = result["window_id"]!.ToString(),
                ["x"] = result["window_bounds"]!["x"]!.ToString(),
                ["y"] = result["window_bounds"]!["y"]!.ToString(),
                ["w"] = result["window_bounds"]!["width"]!.ToString(),
                ["h"] = result["window_bounds"]!["height"]!.ToString(),
                ["width"] = result["screenshot_width"]!.ToString(),
                ["height"] = result["screenshot_height"]!.ToString()
            });
            request.Validate();
            var frame = JsonNode.Parse(await Program.Client(request))!;
            if (frame["ok"]?.GetValue<bool>() != true)
                return Bridge.Refuse(frame["code"]!.ToString(), frame["error"]!.ToString());
            var png = frame["png"]!.ToString();
            if (!string.IsNullOrEmpty(path))
                ReplaceScratch(path, args["screenshot_out_file"]?.ToString(), png);
            if (string.IsNullOrEmpty(path) || result["screenshot_png_b64"] != null)
                result["screenshot_png_b64"] = png;
            Console.WriteLine(result.ToJsonString(Wire.Json));
            return 0;
        }
        catch (Exception e) { return Bridge.Refuse("frame_failed", e.Message); }
    }

    static JsonObject ReadResult()
    {
        // Driver output can be pretty-printed and its stdout can outlive the reply.
        using var input = Console.OpenStandardInput();
        using var buffer = new MemoryStream();
        var block = new byte[32768];
        while (buffer.Length < 64 * 1024 * 1024)
        {
            int n = input.Read(block);
            if (n == 0) break;
            buffer.Write(block, 0, n);
            var bytes = buffer.GetBuffer().AsSpan(0, (int)buffer.Length).TrimEnd(" \t\r\n"u8);
            if (bytes.IsEmpty || bytes[^1] != '}') continue;
            var reader = new Utf8JsonReader(bytes, isFinalBlock: false, state: default);
            if (JsonDocument.TryParseValue(ref reader, out var document))
            {
                using (document) return JsonNode.Parse(document.RootElement.GetRawText())!.AsObject();
            }
        }
        throw new InvalidDataException("Incomplete window capture");
    }

    static void ReplaceScratch(string path, string? requested, string png)
    {
        if (path.StartsWith(@"\\?\", StringComparison.Ordinal)) path = path[4..];
        string name = Path.GetFileName(path);
        Check(requested != null && Regex.IsMatch(name, @"\Ahermes-cua-shot-[0-9a-fA-F]{12}\.png\z") &&
            string.Equals(Path.Combine(Path.GetTempPath(), name), path, StringComparison.OrdinalIgnoreCase) &&
            string.Equals(Path.GetFullPath(requested), path, StringComparison.OrdinalIgnoreCase) &&
            File.Exists(path) && !File.GetAttributes(path).HasFlag(FileAttributes.ReparsePoint),
            "invalid_output", "Use inline capture or a temporary gateway screenshot.");
        // Replace the temporary directory entry, never truncate a linked file.
        string scratch = path + "." + Guid.NewGuid().ToString("N");
        try
        {
            using (var stream = new FileStream(scratch, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                stream.Write(Convert.FromBase64String(png));
            File.Move(scratch, path, true);
        }
        finally { File.Delete(scratch); }
    }
}
