using System.Text.Json;
using System.Text.Json.Nodes;

namespace LiteControl;

internal static class GatewaySchema
{
    const string Window = "pid window_id ";
    const string Pointer = Window + "element_token x y delivery_mode modifier ";
    internal static readonly Dictionary<string, string> Tools = new()
    {
        ["start_session"] = "", ["get_session"] = "", ["end_session"] = "",
        ["get_config"] = "", ["set_config"] = "key value max_image_dimension capture_scope",
        ["set_agent_cursor_enabled"] = "enabled cursor_id",
        ["list_apps"] = "", ["list_windows"] = "pid on_screen_only",
        ["get_window_state"] = Window + "include_screenshot include_accessibility_tree max_elements max_depth tree_format screenshot_out_file max_image_dimension",
        ["get_desktop_state"] = "screenshot_out_file max_image_dimension",
        ["click"] = Pointer + "button", ["double_click"] = Pointer + "button",
        ["right_click"] = Pointer, ["middle_click"] = Pointer, ["move_cursor"] = Window + "x y",
        ["scroll"] = Pointer + "direction amount", ["type_text"] = Window + "text delivery_mode",
        ["press_key"] = Window + "key delivery_mode", ["hotkey"] = Window + "keys delivery_mode",
        ["drag"] = Window + "from_x from_y to_x to_y from_element to_element path modifier button delivery_mode",
        ["set_value"] = Window + "element_token value", ["bring_to_front"] = Window
    };

    static object Property(string field) => field switch
    {
        "pid" or "window_id" or "max_elements" or "max_depth" or "max_image_dimension" or "from_x" or "from_y"
            or "to_x" or "to_y" or "x" or "y" or "amount" or "from_element" or "to_element" => new { type = "integer" },
        "on_screen_only" or "include_screenshot" or "include_accessibility_tree" or "enabled" => new { type = "boolean" },
        "modifier" or "keys" => new { type = "array", items = new { type = "string" } },
        "delivery_mode" => new { type = "string", @enum = new[] { "background", "foreground" } },
        "tree_format" => new { type = "string", @enum = new[] { "elements", "markdown" } },
        "button" => new { type = "string", @enum = new[] { "left", "middle", "right" } },
        "value" => new { },
        _ => new { type = "string" }
    };
    static object List() => new
    {
        tools = Tools.Select(pair => new {
            name = pair.Key, description = pair.Key.Replace('_', ' '),
            capabilities = pair.Key == "scroll" ? new[] { "input.scroll.coordinates" } : Array.Empty<string>(),
            inputSchema = new {
                type = "object", additionalProperties = false,
                properties = ("session " + pair.Value).Split(' ', StringSplitOptions.RemoveEmptyEntries).ToDictionary(k => k, Property)
            }
        })
    };

    internal static async Task<int> Mcp(string pipe)
    {
        using var input = new StreamReader(Console.OpenStandardInput(), System.Text.Encoding.UTF8);
        while (await input.ReadLineAsync() is string line)
        {
            if (string.IsNullOrWhiteSpace(line)) continue;
            JsonNode? id = null;
            try
            {
                var msg = JsonNode.Parse(line)!.AsObject();
                id = msg["id"];
                if (id == null) continue;
                object result = msg["method"]?.ToString() switch {
                    "initialize" => new { protocolVersion = "2025-06-18", capabilities = new { tools = new { } },
                        serverInfo = new { name = "lite-control", version = Request.Version } },
                    "ping" => new { },
                    "tools/list" => List(),
                    "tools/call" => await Invoke(pipe, msg["params"]!.AsObject()),
                    _ => throw new Problem("method_not_found", "Unsupported method.")
                };
                Console.WriteLine(JsonSerializer.Serialize(new { jsonrpc = "2.0", id, result }));
            }
            catch (Exception ex)
            {
                Console.WriteLine(JsonSerializer.Serialize(new { jsonrpc = "2.0", id, error = new { code = -32602, message = ex.Message } }));
            }
        }
        return 0;
    }

    static async Task<object> Invoke(string pipe, JsonObject p)
    {
        var result = await GatewayEndpoint.Call(pipe, p["name"]!.GetValue<string>(), p["arguments"]?.AsObject() ?? new());
        var image = result["screenshot_png_b64"]?.ToString();
        result.Remove("screenshot_png_b64");
        var content = new List<object> { new { type = "text", text = result.ToJsonString() } };
        if (image != null) content.Add(new { type = "image", data = image, mimeType = "image/png" });
        return new { content, structuredContent = result, isError = result["isError"]?.GetValue<bool>() == true };
    }
}
