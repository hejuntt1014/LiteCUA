using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;
using ScreenLab;
using static LiteControl.Problem;

namespace LiteControl;

internal static class Standalone
{
    [DllImport("kernel32")] static extern bool FreeConsole();
    internal static void Configure()
    {
        // The public distribution never binds to an inherited Hermes turn.
        foreach (var key in new[] { "LITE_CONTROL_SESSION", "LITE_CONTROL_MODE", "LITE_CONTROL_SCOPED", "LITE_CONTROL_PARENT",
            "LITE_PREVIEW_QUESTION", "LITE_PREVIEW_TINT", "LITE_PREVIEW_RECT", "LITE_PREVIEW_COLORS" })
            Environment.SetEnvironmentVariable(key, null);
        Environment.SetEnvironmentVariable("LITE_PREVIEW_LANG", Bundle.English ? "en" : "zh");
    }

    internal static int? Handle(string[] args)
    {
        if (args is ["setup", "--lang", var language])
        {
            Check(language is "en" or "zh", "invalid_language", "Choose en or zh.");
            System.Globalization.CultureInfo.CurrentUICulture =
                System.Globalization.CultureInfo.GetCultureInfo(language == "zh" ? "zh-CN" : "en-US");
            args = ["setup"];
        }
        if (args is [] or ["setup"] or ["--setup"])
        {
            FreeConsole();
            Application.EnableVisualStyles();
            Application.Run(new SetupWindow());
            return 0;
        }
        if (args is ["mcp"] or ["mcp", "--pad-assist"])
            return McpServer.Run(args.Length == 2).GetAwaiter().GetResult();
        if (args is ["pad-info"])
        {
            using var pad = PrecisionPad.Find();
            var settings = PadSettings.Read();
            return Print(new { ok = true, supported = pad != null, descriptor = pad?.Description,
                settings, automatic = pad != null && settings?.Active == true,
                initial_pixels_per_mm = PrecisionPad.InitialGain() });
        }
        if (args is ["--version"] or ["version"]) { Console.WriteLine("LiteCUA " + Bundle.Version); return 0; }
        if (args is ["licenses"]) return Print(Bundle.Licenses());
        if (args is ["skill"] or ["skill", "--session", _]) { Console.Write(Bundle.Skill); return 0; }
        if (args[0] is "clients" or "install" or "uninstall" or "update" or "doctor")
            return Print(Integration.Run(args));
        if (args is ["help"] or ["-h"] or ["--help"])
            return Print(new
            {
                ok = true, name = "LiteCUA", version = Bundle.Version, engine = Request.Version,
                usage = "LiteCUA COMMAND [--session NAME] [--option VALUE] | LiteCUA request --file task.json | LiteCUA help request",
                setup = new[] { "setup [--lang en|zh]", "doctor", "clients", "install CLIENT|detected|all [--dry-run]", "update CLIENT|all [--dry-run]",
                    "uninstall CLIENT|all [--dry-run]", "skill", "licenses", "mcp [--pad-assist]", "pad-info" },
                clients = Integration.Names,
                display = new[] { "diagnose", "driver-install", "driver-restart", "driver-repair", "driver-uninstall" },
                workspace = Request.Help(),
                lifecycle = "start --virtual [--pad-assist] [--owner-pid PID] or start --pointer independent|shared for in-place windows. Stop with stop or Esc. MCP binds automatically."
            });
        if (args[0] == "--window-probe" || args[0].StartsWith("driver-")) return null;
        var q = Request.Parse(args);
        Check(q.Command is not ("gate" or "peek" or "frame" or "desktop"), "unknown_command", "Use LiteCUA help.");
        q.Validate();
        if (q.Command == "diagnose") return Print(new { ok = true, diagnostic = Topology.Diagnose() });
        if (q.Command == "capture" && q.Has("output")) q.Options["output"] = Path.GetFullPath(q.Need("output"));
        var reply = Program.Client(q).GetAwaiter().GetResult();
        Console.WriteLine(reply);
        using var json = JsonDocument.Parse(reply);
        return json.RootElement.GetProperty("ok").GetBoolean() ? 0 : 1;
    }

    static int Print(object result)
    {
        var line = Wire.Encode(result);
        Console.WriteLine(line);
        using var doc = JsonDocument.Parse(line);
        return doc.RootElement.TryGetProperty("ok", out var ok) && ok.ValueKind == JsonValueKind.False ? 1 : 0;
    }
}

internal sealed partial class Engine
{
    Process? standaloneOwner;
    WorkHud? hud;
    bool stopRequested;
    void BindOwner(Request q)
    {
        if (!q.Has("owner-pid")) return;
        using var current = Process.GetCurrentProcess();
        Process owner;
        try { owner = Process.GetProcessById(q.Number("owner-pid", 1)); }
        catch (ArgumentException) { throw new Problem("invalid_owner", "Owner process is no longer running."); }
        if (owner.Id == current.Id || owner.HasExited || owner.SessionId != current.SessionId)
        {
            owner.Dispose();
            throw new Problem("invalid_owner", "Choose a live owner in this desktop session.");
        }
        standaloneOwner = owner;
    }
    void ValidateOwner(Request q)
    {
        Check(!q.Has("owner-pid") || standaloneOwner?.Id == q.Number("owner-pid", 1),
            "owner_mismatch", "The active workspace already has a different owner.");
    }

    internal Screen? WorkDisplay => work;
    internal string[] Applications => targets.Values.Where(t => t.Live).Select(t => t.App).Distinct().ToArray();
    internal bool Paused => pauseReason != null;
    internal void RequestStop()
    {
        stopRequested = true;
        interrupt?.Set();
    }
}
