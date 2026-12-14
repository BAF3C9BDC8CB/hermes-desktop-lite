using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace LiteControl;

internal sealed class Problem(string code, string message) : Exception(message)
{
    internal string Code { get; } = code;
    internal object? Diagnostic { get; init; }
    internal static void Check(bool ok, string code, string message)
    {
        if (!ok) throw new Problem(code, message);
    }
}

internal sealed record Request(string Command, Dictionary<string, string> Options)
{
    internal const int Limit = 32768;
    internal const string Version = "2.0.15";
    static readonly Dictionary<string, string> Grammar = new()
    {
        ["gate"] = "tool pid window strict front desktop",
        ["desktop"] = "",
        ["frame"] = "pid window x y w h width height",
        ["takeback"] = "",
        ["return-all"] = "",
        ["peek"] = "",
        ["status"] = "",
        ["diagnose"] = "",
        ["displays"] = "",
        ["windows"] = "app titles",
        ["start"] = "virtual",
        ["stop"] = "",
        ["pause"] = "",
        ["resume"] = "",
        ["attach"] = "pid window",
        ["move"] = "pid window display",
        ["release"] = "window pid display",
        ["observe"] = "window display",
        ["select"] = "display revision x y",
        ["inspect"] = "window labels",
        ["capture"] = "window display output",
        ["cursor"] = "window revision x y",
        ["scroll"] = "window display revision x y steps",
        ["type"] = "window revision field text via",
        ["invoke"] = "window revision field",
        ["click"] = "window display revision x y via",
        ["drag"] = "window revision path via",
    };
    static readonly string[] Flags = ["titles", "virtual", "labels"];
    internal string Session => Options.GetValueOrDefault("session", "local");
    internal string Need(string key) => Options.GetValueOrDefault(key) ?? throw new Problem("argument_required", "Missing --" + key);
    internal bool Has(string key) => Options.ContainsKey(key);
    internal int Number(string key, int min = 0, int max = int.MaxValue)
    {
        if (int.TryParse(Need(key), out int n) && n >= min && n <= max) return n;
        throw new Problem("invalid_argument", "Invalid --" + key);
    }
    internal nint Window => long.TryParse(Need("window"), out long id) && id > 0 ? (nint)id : throw new Problem("invalid_window", "Expected a positive decimal HWND");
    internal bool IsInput => Command is "click" or "scroll" or "type" or "drag" or "invoke";
    internal void Validate()
    {
        Problem.Check(Grammar.TryGetValue(Command, out var args), "unknown_command", "Use lite-control help");
        Problem.Check(Regex.IsMatch(Session, @"\A[A-Za-z0-9_-]{1,72}\z"), "invalid_session", "Use a short session label");
        var allowed = args!.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        foreach (var (name, value) in Options)
        {
            Problem.Check(!string.IsNullOrEmpty(name) && value != null && (name == "session" || allowed.Contains(name)), "unknown_option", "Unsupported --" + name);
            if (Flags.Contains(name)) Problem.Check(value == "true", "invalid_flag", "Flag --" + name + " takes no value");
        }
        if (Command is "capture" or "observe" or "click" or "select" or "scroll")
        {
            Problem.Check(Has("window") ^ Has("display"), "invalid_target", "Choose either --window or --display virtual");
            Problem.Check(!Has("display") || Need("display") == "virtual", "invalid_target", "Choose the owned virtual display");
        }
        if (Command == "release" && Has("display"))
            Problem.Check(Need("display") == "primary" && Number("pid", 1) > 0, "invalid_target", "Choose --display primary and the target PID.");
        if (Command == "capture")
        {
            Problem.Check(Path.IsPathFullyQualified(Need("output")) && Path.GetExtension(Need("output")).Equals(".png", StringComparison.OrdinalIgnoreCase),
                "invalid_output", "Choose an absolute local .png path");
        }
    }
    internal static Request Parse(string[] args)
    {
        if (args.Length == 1 && args[0] == "request")
        {
            using var obj = Wire.ReadConsoleJson();
            var values = new Dictionary<string, string>();
            foreach (var p in obj.RootElement.EnumerateObject())
            {
                Problem.Check(p.Value.ValueKind is JsonValueKind.String or JsonValueKind.Number or JsonValueKind.True,
                    "invalid_argument", "Expected string, number or true");
                values.Add(p.Name, p.Value.ValueKind == JsonValueKind.True ? "true" : p.Value.ToString());
            }
            if (!values.Remove("command", out string? command)) throw new Problem("argument_required", "Missing command");
            return new(command, values);
        }
        var options = new Dictionary<string, string>();
        for (int i = 1; i < args.Length; i++)
        {
            if (!args[i].StartsWith("--")) throw new Problem("invalid_argument", "Use --name value");
            var key = args[i][2..];
            var value = Flags.Contains(key) ? "true" : ++i < args.Length ? args[i] : throw new Problem("argument_required", "Missing --" + key + " value");
            Problem.Check(options.TryAdd(key, value), "duplicate_argument", "Duplicate --" + key);
        }
        return new(args[0], options);
    }
    internal static object Help() => new
    {
        ok = true,
        version = Version,
        usage = "lite-control COMMAND [--session NAME] [--option VALUE] | lite-control request < request.json",
        commands = Grammar.Where(p => p.Key is not ("gate" or "peek" or "frame" or "desktop")).ToDictionary(),
        flags = Flags,
        coordinates = "physical pixels relative to the client area; use observe or capture before input",
        safety = "No foreground escalation. Each input consumes one revision. Never repeat an uncertain effect."
    };
}

internal static class Wire
{
    // Windows PowerShell 5.1 may prefix UTF-8 pipeline input with a BOM.
    internal static JsonDocument ReadConsoleJson()
    {
        if (!Console.IsInputRedirected) return JsonDocument.Parse(Console.In.ReadToEnd());
        using var reader = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(true), false);
        return JsonDocument.Parse(reader.ReadToEnd());
    }
    internal static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping
    };
    internal static string Encode(object value) => JsonSerializer.Serialize(value, Json);
    internal static object Error(Exception ex, bool uncertain = false) => new
    {
        ok = false,
        code = ex is Problem p ? p.Code : ex is OperationCanceledException ? "timeout" : "operation_failed",
        error = ex.Message,
        diagnostic = (ex as Problem)?.Diagnostic,
        effect = uncertain ? "unknown" : "not_attempted",
        recapture_required = uncertain || ex is Problem { Code: "stale_observation" or "target_changed" }
    };
    internal static async Task Write(Stream stream, string text, CancellationToken ct)
    {
        var bytes = Encoding.UTF8.GetBytes(text);
        await stream.WriteAsync(BitConverter.GetBytes(bytes.Length), ct);
        await stream.WriteAsync(bytes, ct);
        await stream.FlushAsync(ct);
    }
    internal static async Task<string> Read(Stream stream, int limit, CancellationToken ct)
    {
        var header = new byte[4];
        await stream.ReadExactlyAsync(header, ct);
        int n = BitConverter.ToInt32(header);
        Problem.Check(n > 0 && n <= limit, "size_limit", "Frame outside limit");
        byte[] data = new byte[n];
        await stream.ReadExactlyAsync(data, ct);
        return Encoding.UTF8.GetString(data);
    }
}
