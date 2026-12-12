using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace ScreenLab;

// A private stdio transport keeps cursor state and element handles out of other sessions.
internal sealed class Driver : IAsyncDisposable
{
    readonly Process process;
    readonly string session = "lab" + Guid.NewGuid().ToString("N")[..12];
    int id;
    internal Driver()
    {
        var info = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "cua-driver.exe"), "mcp --direct")
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardInputEncoding = new UTF8Encoding(false)
        };
        info.Environment.Remove("HERMES_LITE_SHARED_POINTER");
        info.Environment["DO_NOT_TRACK"] = "1";
        process = Process.Start(info) ?? throw new InvalidOperationException("不能启动 Cua");
        process.BeginErrorReadLine();
    }
    async Task<JsonNode> Rpc(string method, object args, CancellationToken ct)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(10));
        var key = ++id;
        await process.StandardInput.WriteLineAsync(JsonSerializer.Serialize(new { jsonrpc = "2.0", id = key, method, @params = args }));
        while (await process.StandardOutput.ReadLineAsync(timeout.Token) is string line)
        {
            if (!line.StartsWith('{')) continue;
            var data = JsonNode.Parse(line)!;
            if (data["id"]?.GetValue<int>() != key) continue;
            var r = data["result"] ?? throw new InvalidOperationException(data["error"]?.ToString());
            if (r["isError"]?.GetValue<bool>() == true)
            {
                var msg = r["content"]?[0]?["text"]?.ToString().Split('\n')[0] ?? "Cua 调用失败";
                throw new InvalidOperationException(msg[..Math.Min(msg.Length, 200)]);
            }
            return r;
        }
        throw new EndOfStreamException("Cua 已退出");
    }
    async Task<JsonNode> Call(string name, object args, CancellationToken ct)
    {
        var values = JsonSerializer.SerializeToNode(args)!.AsObject();
        values["session"] = session;
        var r = await Rpc("tools/call", new { name, arguments = values }, ct);
        return r["structuredContent"] ?? r;
    }
    internal async Task<string> Start(CancellationToken ct)
    {
        var server = await Rpc("initialize", new { protocolVersion = "2025-06-18", capabilities = new { }, clientInfo = new { name = "ScreenLab", version = "1.0" } }, ct);
        await process.StandardInput.WriteLineAsync("""{"jsonrpc":"2.0","method":"notifications/initialized"}""");
        await Call("start_session", new { }, ct);
        return server["serverInfo"]?["version"]?.ToString() ?? "unknown";
    }
    internal async Task Move(Point position, CancellationToken ct)
    {
        // Desktop scope would move the user's physical pointer.
        await Call("move_cursor", new { scope = "window", x = position.X, y = position.Y }, ct);
        await Task.Delay(170, ct);
        var state = await Call("get_agent_cursor_state", new { }, ct);
        var p = state["position"];
        Native.Require(state["enabled"]?.GetValue<bool>() == true && p != null &&
            Math.Abs(p["x"]!.GetValue<double>() - position.X) < 1 && Math.Abs(p["y"]!.GetValue<double>() - position.Y) < 1,
            "Cua 指针位置未确认");
    }

    public async ValueTask DisposeAsync()
    {
        try
        {
            if (!process.HasExited)
            {
                process.StandardInput.Close();
                await Task.WhenAny(process.WaitForExitAsync(), Task.Delay(1400));
                if (!process.HasExited)
                    process.Kill();
            }
        }
        finally { process.Dispose(); }
    }
}
