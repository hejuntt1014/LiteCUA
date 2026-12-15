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
        ["start"] = ("Start one task. Mode sets the default window placement. Pointer sets in-place behavior. Work-screen actions remain independent. Repeating start preserves bound windows.", "mode pointer"),
        ["use_window"] = ("Bind a PID and HWND and return its image. Use placement=work to move it or placement=here to keep it where it is. A dialog on another screen can be bound separately, without finishing the task.", "pid! window! placement fit"),
        ["capture"] = ("Get a fresh PNG and revision, optionally waiting for an after condition. Choose a window (client pixels) or virtual display (display pixels).", "window display after timeout_ms crop label"),
        ["observe"] = ("Refresh geometry and revision without pixels, for scripts between verified strokes. Capture to check the actual result.", "window display"),
        ["inspect"] = ("List controls, actions and states. Use image=true for a PNG with the same revision, labels=true for accessible names, tree=true for the UIA hierarchy including static text.", "window! labels image tree"),
        ["read"] = ("Read one inspected text field or visible grid cell. Row and column are zero-based. Limited to 2048 characters.", "window! revision! field! row column"),
        ["act"] = ("Use a fresh revision. Set after=auto for a PNG and next revision in this call. Check effect and wait.matched separately. Inspect before using field actions. Use fill for empty fields only. For display text and keys, click the field first.", "action! window display revision! x y via path steps field text key after timeout_ms crop label value entries"),
        ["act_sequence"] = ("Run predictable inputs with one window or display revision. Each item uses act arguments without target or revision. Prefer inspect then fill for forms. Check completed, one-based failed_step and the actual result. Add after=auto for a final image or wait for a named control.", "window display revision! actions! after timeout_ms crop label"),
        ["release"] = ("Restore one window. For human assistance use primary=true with its PID, then wait for the person before re-binding.", "window! primary pid"),
        ["finish"] = ("Return all windows and close the work screen. Call before ending the task, including on failure.", "")
    };

    static object Schema(string key) => key switch
    {
        "window" or "pid" or "field" => new { type = "integer", minimum = 1 },
        "actions" => new { type = "array", minItems = 1, maxItems = Engine.MaxActions,
            items = new { type = "object", additionalProperties = false, required = new[] { "action" },
                properties = Keys("action x y via path steps field text key value entries delay_ms").ToDictionary(k => k,
                    k => k == "action" ? new { type = "string", @enum = Request.Inputs } : Schema(k)) } },
        "delay_ms" => new { type = "integer", minimum = 0, maximum = 5000, description = "Optional delay before this step." },
        "x" or "y" or "row" or "column" => new { type = "integer", minimum = 0 },
        "steps" => new { type = "integer", minimum = -10, maximum = 10, description = "Non-zero wheel notches. Negative scrolls down." },
        "fit" or "titles" or "labels" or "primary" or "image" or "tree" => new { type = "boolean" },
        "via" => new { type = "string", @enum = new[] { "pen", "message", "uia", "auto", "foreground" }, description = "Default auto. Prefer inspected fields. Pen may move the mouse. Foreground uses real input only on an already focused in-place window, including key chords like Ctrl+Shift+Z. Never escalate automatically." },
        "action" => new { type = "string", @enum = Request.Inputs.Concat(["select", "cursor"]) },
        "after" => new { type = "string", @enum = new[] { "auto", "stable", "changed", "window_appeared", "window_closed", "element_appeared", "element_enabled" },
            description = "auto waits for a stable frame. changed compares to a baseline. Window and element conditions require a window. Timeout returns the last available state." },
        "label" => new { type = "string", description = "Exact accessible name for element conditions." },
        "timeout_ms" => new { type = "integer", minimum = 100, maximum = 5000, description = "Observation budget, default 1500." },
        "crop" => new { type = "boolean", description = "With after, crop small changes. Add image_region.x and .y to image coordinates before acting." },
        "value" => new { type = "string", description = "toggle: on/off. range: numeric value. scroll_to: vertical percentage 0..100." },
        "entries" => new { type = "array", minItems = 1, maxItems = 8, items = new { type = "object", additionalProperties = false,
            properties = new { field = new { type = "integer", minimum = 1 }, text = new { type = "string", minLength = 1, maxLength = 1024 } },
            required = new[] { "field", "text" } } },
        "display" => new { type = "string", @enum = new[] { "virtual" } },
        "mode" => new { type = "string", @enum = new[] { "work", "window" } },
        "pointer" => new { type = "string", @enum = new[] { "independent", "shared" }, description = "Default independent. Use shared only on user request. It leaves explicit foreground mouse actions at the endpoint." },
        "placement" => new { type = "string", @enum = new[] { "work", "here" },
            description = "work opens the work display as needed. here leaves the window on its current monitor. Omit to use the session default." },
        "key" => new { type = "string", description = "Enter, Tab, Backspace, Delete, Escape, Space, Home, End, PageUp, PageDown, Left, Right, Up, Down or F1–F12. Explicit foreground also accepts letters, digits and Ctrl/Alt/Shift combinations." },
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
                bool flag = p.Name is "titles" or "labels" or "fit" or "primary" or "crop" or "image" or "tree";
                bool number = p.Name is "x" or "y" or "steps" or "pid" or "window" or "field" or "timeout_ms" or "row" or "column";
                Check(flag ? p.Value.ValueKind is JsonValueKind.True or JsonValueKind.False :
                    p.Name is "entries" or "actions" ? p.Value.ValueKind == JsonValueKind.Array :
                    number ? p.Value.ValueKind == JsonValueKind.Number && p.Value.TryGetInt64(out _) :
                    p.Value.ValueKind == JsonValueKind.String, "invalid_argument", "Invalid value for " + p.Name);
                if (flag && !p.Value.GetBoolean()) continue;
                values.Add(p.Name == "timeout_ms" ? "timeout-ms" : p.Name, flag ? "true" : p.Value.ToString());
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

    async Task<JsonObject> Start(bool work, string? pointer = null)
    {
        var options = new Dictionary<string, string> { ["owner-pid"] = Environment.ProcessId.ToString() };
        if (work) options["virtual"] = "true";
        if (pointer != null) options["pointer"] = pointer;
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
            var reply = await Start(mode == "work", options.GetValueOrDefault("pointer"));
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
        if (name == "capture" || name == "inspect" && options.Remove("image")) options["inline"] = "true";
        if (name == "act_sequence")
        {
            name = "sequence";
            if (options.ContainsKey("after")) options["inline"] = "true";
        }
        if (name == "act")
        {
            name = options["action"];
            options.Remove("action");
            Check(name != "sequence" && (new Request(name, options).IsInput || name is "select" or "cursor"),
                "invalid_action", "Unsupported action.");
            if (options.ContainsKey("after")) options["inline"] = "true";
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
