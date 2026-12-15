using System.Diagnostics;
using System.IO.Pipes;
using System.Security.Principal;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using static LiteControl.Problem;

namespace LiteControl;

internal static class GatewayEndpoint
{
    const string Missing = "cua-driver daemon is not running on this endpoint";
    internal static int Run(string[] args)
    {
        try
        {
            int socket = Array.IndexOf(args, "--socket");
            Check(socket >= 1 && socket + 1 < args.Length, "missing_endpoint", "A private gateway endpoint is required.");
            string pipe = args[socket + 1];
            Check(Regex.IsMatch(pipe, @"\Ahermes-lite-[a-f0-9]{16}-(shared-)?hcua-([a-fA-F0-9]{10}|[a-fA-F0-9]{32})\z"),
                "invalid_endpoint", "Invalid gateway endpoint.");
            if (args[0] == "serve")
            {
                int mode = Array.IndexOf(args, "--permission-mode");
                Check(mode < 0 || mode + 1 < args.Length && args[mode + 1] == "standard",
                    "unsupported_mode", "Desktop sessions use standard permissions.");
                return Worker.Pump(() => Serve(pipe));
            }
            if (args[0] == "mcp") return GatewaySchema.Mcp(pipe).GetAwaiter().GetResult();
            string tool = args[0] switch
            {
                "status" => "$status", "stop" => "$stop",
                "call" when socket == 3 => args[1],
                _ => throw new Problem("invalid_command", "Expected a gateway command.")
            };
            var data = args[0] == "call" ? JsonNode.Parse(args[2])!.AsObject() : new JsonObject();
            var result = Call(pipe, tool, data).GetAwaiter().GetResult();
            if (result["code"]?.ToString() == "session_ended")
            {
                Console.Error.WriteLine($"session '{data["session"]}' has ended; call start_session to start it again");
            }
            Console.WriteLine(result.ToJsonString(Wire.Json));
            return result["isError"]?.GetValue<bool>() == true ? 1 : 0;
        }
        catch (TimeoutException) { Console.Error.WriteLine(Missing); return 1; }
        catch (Exception error) { return Bridge.Refuse(error is Problem p ? p.Code : "gateway_error", error.Message); }
    }

    static async Task<JsonObject> Exchange(string pipe, string tool, JsonObject args)
    {
        using var client = new NamedPipeClientStream(".", pipe, PipeDirection.InOut,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly, TokenImpersonationLevel.Identification);
        await client.ConnectAsync(tool == "$status" ? 180 : 1800);
        using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(35));
        await Wire.Write(client, Wire.Encode(new { tool, args, workspace = Bridge.Label }), limit.Token);
        return JsonNode.Parse(await Wire.Read(client, 32 * 1024 * 1024, limit.Token))!.AsObject();
    }

    internal static async Task<JsonObject> Call(string pipe, string tool, JsonObject args)
    {
        var result = await Exchange(pipe, tool, args);
        if (result["lease"] is JsonObject lease)
        {
            var request = Bridge.RequestFor(tool, args, lease, Bridge.Label!, Bridge.Only ? "work" : "smart");
            request.Validate();
            result = JsonNode.Parse(await Program.Client(request))!.AsObject();
        }
        if (result["ok"]?.GetValue<bool>() == false)
        {
            result["isError"] = true;
            result["message"] ??= result["error"]?.DeepClone();
            return result;
        }
        if (result["screenshot_png_b64"] is JsonValue png && args["screenshot_out_file"] is JsonValue file)
        {
            string path = Path.GetFullPath(file.GetValue<string>());
            Check(path.EndsWith(".png", StringComparison.OrdinalIgnoreCase), "invalid_output", "Choose a PNG path.");
            Observation.CheckPath(path);
            using (var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                stream.Write(Convert.FromBase64String(png.GetValue<string>()));
            result.Remove("screenshot_png_b64");
            result["screenshot_file_path"] = path;
        }
        return result;
    }

    sealed class Session
    {
        internal readonly string Id = Guid.NewGuid().ToString("N");
        internal int Max;
        internal readonly bool Shared = Environment.GetEnvironmentVariable("LITE_GATEWAY_SHARED_POINTER") == "1";
        internal bool Cursor = true;
        internal string Scope = "auto";
        internal Engine? Main;
        internal object Config => new { capture_scope = Scope, max_image_dimension = Max,
            pointer_mode = Shared ? "shared" : "independent", agent_cursor = new { enabled = Cursor && !Shared } };
    }

    sealed class Registry : IAsyncDisposable
    {
        readonly Dictionary<string,Session> sessions = [];
        internal async Task<object> Handle(string tool, JsonObject a, bool scoped, Task disconnected)
        {
            string sid = a["session"]?.GetValue<string>() ?? "";
            if (sid.Length == 0 && sessions.Count == 1) sid = sessions.Keys.Single();
            Check(Regex.IsMatch(sid, @"\A[A-Za-z0-9_.:-]{1,128}\z"), "session_required", "Provide the current session.");
            if (tool == "start_session")
            {
                Check(sessions.Count < 32 || sessions.ContainsKey(sid), "session_limit", "Too many sessions.");
                if (!sessions.ContainsKey(sid)) sessions.Add(sid, new());
                return new { ok = true, active = true, session = sid, capture_scope = sessions[sid].Scope };
            }
            if (!sessions.TryGetValue(sid, out var state)) throw new Problem("session_ended", $"Session '{sid}' has ended.");
            switch (tool)
            {
                case "end_session":
                    sessions.Remove(sid);
                    if (state.Main != null) await state.Main.DisposeAsync();
                    return new { ok = true, active = false, session = sid };
                case "get_session": return new { ok = true, state = "active", session = sid, recording_active = false };
                case "get_config": return state.Config;
                case "set_agent_cursor_enabled":
                    state.Cursor = a["enabled"]!.GetValue<bool>();
                    if (!state.Cursor) state.Main?.HidePointer();
                    return new { ok = true, enabled = state.Cursor && !state.Shared };
                case "set_config":
                    string? key = a["key"]?.ToString();
                    if ((a["max_image_dimension"] ?? (key == "max_image_dimension" ? a["value"] : null)) is JsonNode max)
                    {
                        int n = max.GetValue<int>();
                        Check(n is >= 0 and <= 32768, "invalid_size", "Invalid image dimension.");
                        state.Max = n;
                    }
                    if ((a["capture_scope"] ?? (key == "capture_scope" ? a["value"] : null)) is JsonNode scope)
                    {
                        Check(scope.ToString() is "window" or "desktop" or "auto", "invalid_scope", "Unknown capture scope.");
                        state.Scope = scope.ToString();
                    }
                    return state.Config;
                case "list_windows": case "list_apps": return Bridge.List(tool, a);
            }
            Check(GatewaySchema.Tools.ContainsKey(tool), "unknown_tool", "Unknown desktop tool.");
            var lease = new JsonObject { ["channel"] = state.Id, ["max"] = state.Max, ["cursor"] = state.Cursor, ["shared"] = state.Shared };
            if (scoped) return new { lease };
            state.Main ??= new Engine();
            var request = Bridge.RequestFor(tool, a, lease, "main-" + state.Id, "main");
            request.Validate();
            state.Main.SequenceConnection = disconnected;
            try { return await state.Main.Dispatch(request); }
            catch (Exception error) { return Wire.Error(error, state.Main.MayHaveActed); }
            finally { state.Main.SequenceConnection = null; }
        }
        public async ValueTask DisposeAsync()
        {
            foreach (var session in sessions.Values)
                if (session.Main != null) await session.Main.DisposeAsync();
        }
    }

    static async Task Serve(string name)
    {
        using var owner = int.TryParse(Environment.GetEnvironmentVariable("HERMES_LITE_OWNER"), out int id)
            ? Process.GetProcessById(id) : null;
        using var singleton = new Mutex(false, @"Local\" + name, out bool first);
        Check(first, "already_started", "This endpoint is in use.");
        await using var registry = new Registry();
        bool stop = false;
        while (!stop && owner?.HasExited != true)
        {
            using var pipe = new NamedPipeServerStream(name, PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
            using var life = new CancellationTokenSource(TimeSpan.FromMinutes(11));
            var connection = pipe.WaitForConnectionAsync(life.Token);
            while (!connection.IsCompleted && owner?.HasExited != true) await Task.WhenAny(connection, Task.Delay(500));
            if (!connection.IsCompleted || connection.IsCanceled) { life.Cancel(); break; }
            await connection;
            object result;
            try
            {
                using var limit = new CancellationTokenSource(5000);
                var input = JsonNode.Parse(await Wire.Read(pipe, Request.Limit, limit.Token))!.AsObject();
                var tool = input["tool"]!.GetValue<string>();
                if (tool == "$stop" || tool == "$status")
                {
                    stop = tool == "$stop";
                    result = new { ok = true, running = !stop, backend = "lite" };
                }
                else
                {
                    using var monitor = new CancellationTokenSource();
                    var disconnected = pipe.ReadAsync(new byte[1].AsMemory(), monitor.Token).AsTask();
                    try { result = await registry.Handle(tool, input["args"]!.AsObject(), input["workspace"] != null, disconnected); }
                    finally
                    {
                        monitor.Cancel();
                        try { await disconnected; }
                        catch (Exception e) when (e is OperationCanceledException or IOException) { /* One request per connection. */ }
                    }
                }
            }
            catch (Exception e) { result = Wire.Error(e); }
            try { await Wire.Write(pipe, Wire.Encode(result), life.Token); }
            catch (IOException) { /* Do not replay a lost response. */ }
        }
    }
}
