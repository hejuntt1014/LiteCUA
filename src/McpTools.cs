using System.Text.Json;
using System.Text.Json.Nodes;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed class McpTools
{
    readonly string label = "mcp-" + Guid.NewGuid().ToString("N");
    bool active, virtualMode;

    static readonly Dictionary<string, (string Description, string Fields)> Tools = new()
    {
        ["status"] = ("Check driver, active display, pause state and managed windows without starting a task.", ""),
        ["windows"] = ("List desktop windows. Filter by executable name, without a path. Include titles only when needed.", "app titles"),
        ["start"] = ("Start local control. Default work screen moves only selected windows. Use window mode only for explicit in-place operation. Finish when done.", "mode"),
        ["use_window"] = ("Bind the exact PID and HWND, move it to the work screen or attach in window mode, and return its image. Fit fills the work area without maximizing.", "pid! window! fit"),
        ["capture"] = ("Get a fresh PNG and revision. Choose a window (client pixels) or the complete virtual display (display-relative pixels).", "window display"),
        ["inspect"] = ("Read a managed window's editable controls and buttons with a fresh revision. Labels are opt-in.", "window! labels"),
        ["act"] = ("Act once on a fresh revision. Use window + client x/y or display + display x/y. Drag uses a single SVG stroke. Inspect before type or invoke. Verify with a new capture.", "action! window display revision! x y via path steps field text key"),
        ["release"] = ("Restore one window. For human assistance use primary=true with its PID, then wait for the person before re-binding.", "window! primary pid"),
        ["finish"] = ("Return all windows and close the work screen. Call before ending the task, including on failure.", "")
    };

    static object Schema(string key) => key switch
    {
        "window" or "pid" or "field" => new { type = "integer", minimum = 1 },
        "x" or "y" => new { type = "integer", minimum = 0 },
        "steps" => new { type = "integer", minimum = -10, maximum = 10, description = "Non-zero wheel notches. Negative scrolls down." },
        "fit" or "titles" or "labels" or "primary" => new { type = "boolean" },
        "via" => new { type = "string", @enum = new[] { "pen", "message", "uia", "auto" }, description = "Pen for visible work-screen ink. Default message for gestures, auto for text." },
        "action" => new { type = "string", @enum = new[] { "click", "drag", "scroll", "select", "cursor", "type", "invoke", "key", "right_click", "double_click" } },
        "display" => new { type = "string", @enum = new[] { "virtual" } },
        "mode" => new { type = "string", @enum = new[] { "work", "window" } },
        "key" => new { type = "string", description = "Single window key: Enter, Tab, Backspace, Delete, Escape, Space, Home, End, PageUp, PageDown, Left, Right, Up, Down or F1–F12." },
        "path" => new { type = "string", description = "One client-space SVG stroke, e.g. M 30 85 L 80 95 Q 110 125 150 90" },
        _ => new { type = "string" }
    };

    static string[] Keys(string fields) => fields.Split(' ', StringSplitOptions.RemoveEmptyEntries);
    internal static object List() => new
    {
        tools = Tools.Select(t => new
        {
            name = t.Key, description = t.Value.Description,
            inputSchema = new
            {
                type = "object", additionalProperties = false,
                properties = Keys(t.Value.Fields).ToDictionary(k => k.TrimEnd('!'), k => Schema(k.TrimEnd('!'))),
                required = Keys(t.Value.Fields).Where(k => k.EndsWith('!')).Select(k => k.TrimEnd('!')).ToArray()
            }
        }).ToArray()
    };

    static Dictionary<string, string> Parse(string name, JsonElement args)
    {
        Check(Tools.TryGetValue(name, out var tool), "unknown_tool", "Unknown tool.");
        var values = new Dictionary<string, string>();
        var keys = Keys(tool.Fields);
        if (args.ValueKind != JsonValueKind.Undefined)
        {
            Check(args.ValueKind == JsonValueKind.Object, "invalid_arguments", "Expected an object.");
            foreach (var p in args.EnumerateObject())
            {
                Check(keys.Contains(p.Name) || keys.Contains(p.Name + "!"), "invalid_argument", "Unexpected field: " + p.Name);
                bool flag = p.Name is "titles" or "labels" or "fit" or "primary";
                bool number = p.Name is "x" or "y" or "steps" or "pid" or "window" or "field";
                Check(flag ? p.Value.ValueKind is JsonValueKind.True or JsonValueKind.False :
                    number ? p.Value.ValueKind == JsonValueKind.Number && p.Value.TryGetInt64(out _) :
                    p.Value.ValueKind == JsonValueKind.String, "invalid_argument", "Invalid value for " + p.Name);
                if (flag && !p.Value.GetBoolean()) continue;
                values.Add(p.Name, flag ? "true" : p.Value.ToString());
            }
        }
        foreach (string key in keys.Where(k => k.EndsWith('!')))
            Check(values.ContainsKey(key[..^1]), "argument_required", "Missing " + key[..^1]);
        return values;
    }

    async Task<JsonObject> Send(string name, Dictionary<string, string> options)
    {
        options["session"] = label;
        var q = new Request(name, options);
        q.Validate();
        var response = JsonNode.Parse(await Program.Client(q))!.AsObject();
        if (response["code"]?.ToString() == "not_started") active = false;
        return response;
    }

    internal async Task<JsonObject> Call(string name, JsonElement args, CancellationToken ct)
    {
        var options = Parse(name, args);
        ct.ThrowIfCancellationRequested();
        if (name is "windows" or "status") return await Send(name, options);
        if (name == "start")
        {
            string mode = options.GetValueOrDefault("mode", "work");
            Check(mode is "work" or "window", "invalid_mode", "Choose work or window.");
            bool useWork = mode == "work";
            Check(!active || useWork == virtualMode, "active_session", "Finish the current session before changing mode.");
            options.Clear();
            options["owner-pid"] = Environment.ProcessId.ToString();
            if (useWork) options["virtual"] = "true";
            var reply = await Send("start", options);
            active = reply["ok"]?.GetValue<bool>() == true;
            virtualMode = active && useWork;
            return reply;
        }
        if (name == "finish") return await Finish();
        Check(active, "not_started", "Start a task first. If the user stopped control, wait for a new request.");
        if (name == "use_window")
        {
            Check(virtualMode || !options.ContainsKey("fit"), "invalid_argument", "Fit requires work mode.");
            if (virtualMode) options["display"] = "virtual";
            var result = await Send(virtualMode ? "move" : "attach", options);
            if (result["ok"]?.GetValue<bool>() != true) return result;
            ct.ThrowIfCancellationRequested();
            options = new() { ["window"] = options["window"] };
            name = "capture";
        }
        if (name == "capture") options["inline"] = "true";
        if (name == "act")
        {
            name = options["action"];
            options.Remove("action");
            Check(name is "click" or "drag" or "scroll" or "select" or "cursor" or "type" or "invoke" or "key" or "right_click" or "double_click",
                "invalid_action", "Unsupported action.");
            if (options.ContainsKey("via"))
                Check(name == "type" ? options["via"] is "auto" or "message" or "uia" :
                    name is "click" or "drag" && options["via"] is "message" or "pen", "invalid_method", "Unsupported input route.");
            if (options.ContainsKey("display")) Check(name is "click" or "scroll" or "select", "invalid_target", "Choose a window.");
        }
        if (name == "release")
        {
            if (options.Remove("primary")) options["display"] = "primary";
            else Check(!options.ContainsKey("pid"), "invalid_argument", "A PID is only needed for primary handoff.");
        }
        return await Send(name, options);
    }

    internal void Interrupt() => Worker.Interrupt(label);

    internal async Task<JsonObject> Finish()
    {
        if (!active) return new JsonObject { ["ok"] = true, ["stopped"] = true };
        var result = await Send("stop", new());
        if (result["ok"]?.GetValue<bool>() == true || result["code"]?.ToString() is "not_started" or "cleanup_incomplete")
            active = false;
        return result;
    }
}
