using System.Text.Json;
using System.Text.Json.Nodes;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed class McpTools(bool padAssist)
{
    readonly string label = "mcp-" + Guid.NewGuid().ToString("N");
    bool active, workAvailable;
    string defaultPlacement = "work";

    static readonly Dictionary<string, (string Description, string Fields)> Tools = new()
    {
        ["status"] = ("Check driver, active display, pause state and managed windows without starting a task.", ""),
        ["windows"] = ("List visible windows across displays, including dialogs. Check owner_window, pid and display. Filter by executable name and request titles only when needed.", "app titles"),
        ["start"] = ("Start one task. Mode sets the default window placement. Both placements can coexist. Repeating start changes the default and preserves bound windows.", "mode"),
        ["use_window"] = ("Bind a PID and HWND and return its image. Use placement=work to move it or placement=here to keep it where it is. A dialog on another screen can be bound separately, without finishing the task.", "pid! window! placement fit"),
        ["capture"] = ("Get a fresh PNG and revision. Choose a window (client pixels) or the complete virtual display (display-relative pixels).", "window display"),
        ["observe"] = ("Refresh geometry and revision without pixels, for scripts between verified strokes. Capture to check the actual result.", "window display"),
        ["inspect"] = ("Read a managed window's editable controls and buttons with a fresh revision. Labels are opt-in.", "window! labels"),
        ["act"] = ("Act on a fresh window or work-display revision. Default gestures choose an input route from the control under the pointer. Drag one SVG path in image pixels. For display text and keys, click the intended field first. Inspect before window field actions. Verify with a fresh capture.", "action! window display revision! x y via path steps field text key"),
        ["release"] = ("Restore one window. For human assistance use primary=true with its PID, then wait for the person before re-binding.", "window! primary pid"),
        ["finish"] = ("Return all windows and close the work screen. Call before ending the task, including on failure.", "")
    };

    static object Schema(string key) => key switch
    {
        "window" or "pid" or "field" => new { type = "integer", minimum = 1 },
        "x" or "y" => new { type = "integer", minimum = 0 },
        "steps" => new { type = "integer", minimum = -10, maximum = 10, description = "Non-zero wheel notches. Negative scrolls down." },
        "fit" or "titles" or "labels" or "primary" => new { type = "boolean" },
        "via" => new { type = "string", @enum = new[] { "pen", "message", "uia", "auto" }, description = "Prefer auto for work-screen gestures. Explicit pen can take over the system pointer. Use UIA with inspected fields." },
        "action" => new { type = "string", @enum = new[] { "click", "drag", "scroll", "select", "cursor", "type", "invoke", "key", "right_click", "double_click" } },
        "display" => new { type = "string", @enum = new[] { "virtual" } },
        "mode" => new { type = "string", @enum = new[] { "work", "window" } },
        "placement" => new { type = "string", @enum = new[] { "work", "here" },
            description = "work opens the work display as needed. here leaves the window on its current monitor. Omit to use the session default." },
        "key" => new { type = "string", description = "Single window key: Enter, Tab, Backspace, Delete, Escape, Space, Home, End, PageUp, PageDown, Left, Right, Up, Down or F1–F12." },
        "path" => new { type = "string", description = "One SVG stroke relative to the captured window or display, e.g. M 30 85 L 80 95 Q 110 125 150 90" },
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
        if (response["code"]?.ToString() == "not_started") active = workAvailable = false;
        return response;
    }

    async Task<JsonObject> Start(bool work)
    {
        var options = new Dictionary<string, string> { ["owner-pid"] = Environment.ProcessId.ToString() };
        if (work) options["virtual"] = "true";
        if (work && padAssist) options["pad-assist"] = "true";
        var reply = await Send("start", options);
        if (reply["ok"]?.GetValue<bool>() == true)
        {
            active = true;
            workAvailable = reply["display_active"]?.GetValue<bool>() == true;
        }
        return reply;
    }

    internal async Task<JsonObject> Call(string name, JsonElement args, CancellationToken ct)
    {
        var options = Parse(name, args);
        ct.ThrowIfCancellationRequested();
        if (name is "windows" or "status") return await Send(name, options);
        if (name == "start")
        {
            string mode = options.GetValueOrDefault("mode", active && defaultPlacement == "here" ? "window" : "work");
            Check(mode is "work" or "window", "invalid_mode", "Choose work or window.");
            var reply = await Start(mode == "work");
            if (active && reply["ok"]?.GetValue<bool>() == true)
                reply["default_placement"] = defaultPlacement = mode == "work" ? "work" : "here";
            return reply;
        }
        if (name == "finish") return await Finish();
        Check(active, "not_started", "Start a task first. If the user stopped control, wait for a new request.");
        if (name == "use_window")
        {
            string placement = options.Remove("placement", out var value) ? value : defaultPlacement;
            Check(placement is "work" or "here", "invalid_argument", "Choose placement work or here.");
            bool move = placement == "work";
            Check(move || !options.ContainsKey("fit"), "invalid_argument", "Fit requires placement work.");
            if (move && !workAvailable)
            {
                var opened = await Start(true);
                if (opened["ok"]?.GetValue<bool>() != true) return opened;
                ct.ThrowIfCancellationRequested();
            }
            if (move) options["display"] = "virtual";
            var result = await Send(move ? "move" : "attach", options);
            if (result["ok"]?.GetValue<bool>() != true) return result;
            ct.ThrowIfCancellationRequested();
            return await CaptureAfterMove(options["window"], move, ct);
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
                    name is "click" or "drag" && options["via"] is "message" or "pen" or "auto", "invalid_method", "Unsupported input route.");
            if (options.ContainsKey("display")) Check(name is not ("invoke" or "cursor"), "invalid_target", "Choose a window.");
        }
        if (name == "release")
        {
            if (options.Remove("primary")) options["display"] = "primary";
            else Check(!options.ContainsKey("pid"), "invalid_argument", "A PID is only needed for primary handoff.");
        }
        return await Send(name, options);
    }

    async Task<JsonObject> CaptureAfterMove(string window, bool moved, CancellationToken ct)
    {
        // The first frame after a monitor/DPI change can still show the old
        // client viewport. Only the initial work-screen binding pays this cost.
        Task<JsonObject> Read() => Send("capture", new() { ["window"] = window, ["inline"] = "true" });
        var latest = await Read();
        if (!moved) return latest;
        for (int i = 0; i < 2 && latest["ok"]?.GetValue<bool>() == true; i++)
        {
            string? prior = latest["png"]?.GetValue<string>();
            await Task.Delay(125, ct);
            latest = await Read();
            if (prior != null && prior == latest["png"]?.GetValue<string>()) return latest;
        }
        if (latest["observation"] is JsonObject frame)
            frame["viewport_changing"] = true;
        return latest;
    }

    internal void Interrupt() => Worker.Interrupt(label);

    internal async Task<JsonObject> Finish()
    {
        if (!active) return new JsonObject { ["ok"] = true, ["stopped"] = true };
        var result = await Send("stop", new());
        if (result["ok"]?.GetValue<bool>() == true || result["code"]?.ToString() is "not_started" or "cleanup_incomplete")
            active = workAvailable = false;
        return result;
    }
}
