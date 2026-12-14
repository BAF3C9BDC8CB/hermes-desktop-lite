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
    internal const int Limit = 131072;
    internal const string Version = "2.0.20";
    internal static readonly string[] Inputs = ["click", "drag", "scroll", "type", "invoke", "key", "right_click",
        "double_click", "toggle", "choose", "expand", "collapse", "range", "scroll_to", "fill"];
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
#if LITECUA
        ["start"] = "virtual owner-pid pad-assist",
#else
        ["start"] = "virtual",
#endif
        ["stop"] = "",
        ["pause"] = "",
        ["resume"] = "",
        ["attach"] = "pid window",
        ["move"] = "pid window display fit",
        ["release"] = "window pid display",
        ["observe"] = "window display",
        ["select"] = "display revision x y",
        ["read"] = "window revision field row column",
#if LITECUA
        ["inspect"] = "window labels output inline",
        ["capture"] = "window display output inline",
#else
        ["inspect"] = "window labels output",
        ["capture"] = "window display output",
#endif
        ["cursor"] = "window revision x y",
        ["scroll"] = "window display revision x y steps",
        ["type"] = "window display revision field text via",
        ["key"] = "window display revision key",
        ["right_click"] = "window display revision x y",
        ["double_click"] = "window display revision x y",
        ["invoke"] = "window revision field",
        ["toggle"] = "window revision field value",
        ["choose"] = "window revision field",
        ["expand"] = "window revision field",
        ["collapse"] = "window revision field",
        ["range"] = "window revision field value",
        ["scroll_to"] = "window revision field value",
        ["fill"] = "window revision entries",
        ["sequence"] = "window display revision actions",
        ["click"] = "window display revision x y via",
        ["drag"] = "window display revision path via motion-stats pad-assist gesture-panel",
    };
    static readonly string[] Flags =
    [
        "titles", "virtual", "labels", "fit", "motion-stats", "pad-assist", "gesture-panel", "crop",
#if LITECUA
        "inline",
#endif
    ];
    internal string Session => Options.GetValueOrDefault("session", "local");
    internal string Need(string key) => Options.GetValueOrDefault(key) ?? throw new Problem("argument_required", "Missing --" + key);
    internal bool Has(string key) => Options.ContainsKey(key);
    internal int Number(string key, int min = 0, int max = int.MaxValue)
    {
        if (int.TryParse(Need(key), out int n) && n >= min && n <= max) return n;
        throw new Problem("invalid_argument", "Invalid --" + key);
    }
    internal nint Window => long.TryParse(Need("window"), out long id) && id > 0 ? (nint)id : throw new Problem("invalid_window", "Expected a positive decimal HWND");
    internal bool IsInput => Command == "sequence" || Inputs.Contains(Command);
    internal bool Feedback => Has("after");
    internal int WaitMs => Has("timeout-ms") ? Number("timeout-ms", 100, 5000) : 1500;
    internal void Validate()
    {
        Problem.Check(Grammar.TryGetValue(Command, out var args), "unknown_command", "Use the help command");
        Problem.Check(Regex.IsMatch(Session, @"\A[A-Za-z0-9_-]{1,72}\z"), "invalid_session", "Use a short session label");
        var allowed = args!.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (Feedback)
        {
            Problem.Check(IsInput || Command == "capture", "invalid_action", "Observation requires an action or capture.");
            string condition = Need("after");
            Problem.Check(condition is "auto" or "stable" or "changed" or "window_appeared" or "window_closed" or "element_appeared" or "element_enabled",
                "invalid_condition", "Unknown observation condition");
            Problem.Check(Has("window") || condition is "auto" or "stable" or "changed", "invalid_target", "This condition needs a managed window.");
            Problem.Check(condition is "element_appeared" or "element_enabled" ? Need("label").Length is > 0 and <= 160 : !Has("label"),
                "invalid_argument", "Specify an exact accessible label for element conditions only.");
            _ = WaitMs;
            allowed = [..allowed, "after", "timeout-ms", "crop", "output", "label"];
#if LITECUA
            allowed = [..allowed, "inline"];
#endif
        }
        foreach (var (name, value) in Options)
        {
            Problem.Check(!string.IsNullOrEmpty(name) && value != null && (name == "session" || allowed.Contains(name)), "unknown_option", "Unsupported --" + name);
            if (Flags.Contains(name)) Problem.Check(value == "true", "invalid_flag", "Flag --" + name + " takes no value");
        }
        if (Command == "start" && Has("pad-assist"))
            Problem.Check(Has("virtual"), "invalid_method", "Use --pad-assist with a work screen.");
        if (IsInput || Command is "capture" or "observe" or "select")
        {
            if (Has("gesture-panel")) Problem.Check(Has("motion-stats") && Options.GetValueOrDefault("via", "auto") == "auto",
                "invalid_method", "Use --gesture-panel with --motion-stats on an automatic work gesture.");
            if (Has("pad-assist")) Problem.Check(Options.GetValueOrDefault("via", "auto") == "auto",
                "invalid_method", "Touchpad support requires the automatic work-screen route.");
            Problem.Check(Has("window") ^ Has("display"), "invalid_target", "Choose either --window or --display virtual");
            Problem.Check(!Has("display") || Need("display") == "virtual", "invalid_target", "Choose the owned virtual display");
            Problem.Check(!Has("display") || Command != "type" || (!Has("field") && Options.GetValueOrDefault("via", "auto") is "auto" or "message"),
                "invalid_target", "Choose a window and inspect it for field input.");
        }
        if (Command == "release" && Has("display"))
            Problem.Check(Need("display") == "primary" && Number("pid", 1) > 0, "invalid_target", "Choose --display primary and the target PID.");
        if (Command == "capture" || (Command == "inspect" || Feedback) && (Has("output") || Has("inline")))
        {
#if LITECUA
            if (Has("inline"))
            {
                Problem.Check(!Has("output"), "invalid_output", "Choose either --inline or --output.");
                return;
            }
#endif
            Problem.Check(Path.IsPathFullyQualified(Need("output")) && Path.GetExtension(Need("output")).Equals(".png", StringComparison.OrdinalIgnoreCase),
                "invalid_output", "Choose an absolute local .png path");
            if (Feedback || Command == "inspect") Observation.CheckPath(Need("output"));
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
                Problem.Check(p.Value.ValueKind is JsonValueKind.String or JsonValueKind.Number or JsonValueKind.True ||
                    p.Name is "entries" or "actions" && p.Value.ValueKind == JsonValueKind.Array,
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
#if !LITECUA
        usage = "lite-control COMMAND [--session NAME] [--option VALUE] | lite-control request < request.json",
#endif
        commands = Grammar.Where(p => p.Key is not ("gate" or "peek" or "frame" or "desktop")).ToDictionary(),
        flags = Flags,
        sequence = new
        {
            actions = Inputs, max_actions = Engine.MaxActions,
            fields = new
            {
                action = "input name", x = "integer", y = "integer", steps = "nonzero integer -10..10",
                path = "SVG string, one M/L/H/V/C/Q/Z path", text = "string", key = "single navigation key or F1..F12",
                field = "positive integer from inspect", value = "string", entries = "array of field and text objects",
                via = "gesture: auto, message or pen; type: auto, uia or message", delay_ms = "integer 0..5000 before this step"
            },
            usage = "Use the same window or display and one fresh revision. Add delay_ms (0..5000) before a step if needed. On interruption check completed, failed_step (one-based), failed_step_attempted and the actual result.",
            example = new { command = "sequence", window = 123, revision = "FROM_CAPTURE",
                actions = new object[] { new { action = "click", x = 85, y = 64 }, new { action = "drag", path = "M 80 104 L 230 104" } }, after = "auto" }
        },
        after = "Optional for input and capture: auto, stable, changed, window_appeared, window_closed, element_appeared or element_enabled. Optional --timeout-ms 100..5000, --label for elements and --crop. CLI inputs and inspect return metadata only unless --output NEW_ABSOLUTE.png is specified.",
        controls = "Use inspect actions and revision. read uses zero-based row and column for grids. toggle takes on/off, range takes a number, scroll_to takes 0..100. fill accepts 1..8 entries with field and text.",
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
