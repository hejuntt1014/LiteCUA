using System.Text;
using System.Text.Json;
using ScreenLab;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed record Client(string Name, string Title, string Config, string Skill, bool Detected, bool Installed);
internal sealed record Installed(string Config, string Skill, string Digest);
internal sealed class Installation
{
    public string? Binary { get; set; }
    public Dictionary<string, Installed> Clients { get; set; } = new();
}

internal sealed class Integration
{
    internal static readonly string[] Names = ["codex", "claude", "opencode", "dsh"];
    readonly string home;
    readonly bool isolated;
    readonly string manifest;
    readonly Installation state;
    readonly Lazy<string> build = new(() => Bundle.Hash(Bundle.Exe));
    bool prepared;
    internal readonly string Exe;

    internal Integration(string? root = null)
    {
        isolated = root != null;
        home = root == null ? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) : Path.GetFullPath(root);
        var dir = isolated ? Path.Combine(home, "AppData", "Local", "LiteCUA") : Bundle.Local;
        manifest = Path.Combine(dir, "integrations.json");
        Exe = Path.Combine(dir, "bin", "LiteCUA.exe");
        state = File.Exists(manifest) ? JsonSerializer.Deserialize<Installation>(File.ReadAllBytes(manifest), Wire.Json)
            ?? throw new InvalidDataException("Invalid LiteCUA state") : new Installation();
    }

    string Root(string variable, string fallback) =>
        !isolated && Environment.GetEnvironmentVariable(variable) is { Length: > 0 } value ? Path.GetFullPath(value) : fallback;
    string At(string path) => Path.GetFullPath(Path.Combine(home, path));
    bool Available(string name, string directory) => Directory.Exists(directory) || !isolated &&
        (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';', StringSplitOptions.RemoveEmptyEntries)
            .Any(d => new[] { ".exe", ".cmd", ".ps1" }.Any(suffix => File.Exists(Path.Combine(d.Trim('"'), name + suffix))));

    internal Client[] Clients()
    {
        string codex = Root("CODEX_HOME", At(".codex"));
        string claude = Root("CLAUDE_CONFIG_DIR", At(".claude"));
        string open = Root("OPENCODE_CONFIG_DIR", Path.Combine(Root("XDG_CONFIG_HOME", At(".config")), "opencode"));
        string dsh = Root("DSH_HOME", At(".dsh"));
        string agents = At(".agents");
        Client Item(string name, string title, string folder, string config, string skillRoot)
        {
            bool known = state.Clients.ContainsKey(name);
            bool detected = Available(name, folder) || File.Exists(config);
            return new(name, title, config, Path.Combine(skillRoot, "skills", "litecua", "SKILL.md"), detected, known);
        }
        var openConfig = Path.Combine(open, File.Exists(Path.Combine(open, "opencode.jsonc")) ? "opencode.jsonc" : "opencode.json");
        var claudeConfig = !isolated && !string.IsNullOrWhiteSpace(Environment.GetEnvironmentVariable("CLAUDE_CONFIG_DIR"))
            ? Path.Combine(claude, ".claude.json") : At(".claude.json");
        return [
            Item("codex", "Codex", codex, Path.Combine(codex, "config.toml"), agents),
            Item("claude", "Claude Code", claude, claudeConfig, claude),
            Item("opencode", "OpenCode", open, Root("OPENCODE_CONFIG", openConfig), agents),
            Item("dsh", "DeepSeek Harness", dsh, Path.Combine(dsh, "cordis.patch.yml"), Root("DSH_AGENTS_HOME", agents))
        ];
    }

    internal static object Run(string[] args)
    {
        var parts = args.ToList();
        bool dry = parts.Remove("--dry-run");
        int index = parts.IndexOf("--home");
        string? root = null;
        if (index >= 0)
        {
            Check(index + 1 < parts.Count && Path.IsPathFullyQualified(parts[index + 1]), "invalid_home", "Use an absolute home path.");
            root = parts[index + 1];
            parts.RemoveRange(index, 2);
        }
        if (parts is ["clients"]) return new { ok = true, clients = new Integration(root).Clients() };
        if (parts is ["doctor"])
        {
            var model = new Integration(root);
            return new { ok = true, version = Bundle.Version, engine = Request.Version, executable = Bundle.Exe,
                windows = Environment.OSVersion.Version.ToString(), interactive = Environment.UserInteractive,
                installed_executable = model.Exe, clients = model.Clients(), driver = Topology.Diagnose(), busy = Worker.Running() };
        }
        Check(parts.Count == 2 && parts[0] is "install" or "update" or "uninstall",
            "invalid_argument", "Use install, update or uninstall with a client name, detected, or all.");
        return Apply(parts[0], parts[1], dry, root);
    }

    internal static object Apply(string action, string selection, bool dry, string? root = null)
    {
        using var mutex = new Mutex(false, @"Local\LiteCUA-Setup", out var first);
        Check(first, "setup_busy", "Another installer is busy.");
        var app = new Integration(root);
        var all = app.Clients();
        var chosen = all.Where(c => selection == c.Name || selection == "all" ||
            selection == "detected" && (c.Detected || c.Installed)).ToList();
        Check(chosen.Count != 0, "no_clients", "Select codex, claude, opencode, dsh, detected or all.");
        var results = new List<object>();
        bool success = true;
        foreach (var client in chosen)
        {
            try
            {
                string status = app.Change(client, action, dry);
                results.Add(new { client = client.Name, ok = true, status, config = client.Config, skill = client.Skill });
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException or InvalidDataException or Problem)
            {
                success = false;
                results.Add(new { client = client.Name, ok = false, error = e.Message });
            }
        }
        return new { ok = success, dry_run = dry, executable = app.Exe, results };
    }

    static byte[]? Existing(string path) => File.Exists(path) ? File.ReadAllBytes(path) : null;
    static string Digest(byte[] bytes) => Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(bytes));
    static void ApplyFile(string path, byte[]? before, byte[]? after)
    {
        var current = Existing(path);
        Check(current == null ? before == null : before != null && current.SequenceEqual(before),
            "modified", "A file changed while connecting. Retry after the client has finished saving.");
        if (after == null) File.Delete(path);
        else if (before == null || !before.SequenceEqual(after)) Bundle.Write(path, after);
    }

    void Publish(bool dry)
    {
        if (prepared) return;
        var old = File.Exists(Exe) ? Bundle.Hash(Exe) : null;
        Check(old == null || old == state.Binary || old == build.Value, "binary_conflict", "The install path contains another executable.");
        if (dry) return;
        if (old != build.Value)
        {
            // Windows does not allow replacing the image of a connected MCP
            // process in place. Rename just the verified, owned image.
            if (old != null)
            {
                string saved = Exe + "." + Guid.NewGuid().ToString("N") + ".previous";
                File.Move(Exe, saved);
                try { Bundle.Write(Exe, File.ReadAllBytes(Bundle.Exe)); }
                catch { File.Move(saved, Exe); throw; }
                try { File.Delete(saved); }
                catch (IOException) { /* Client still has this version open. */ }
                catch (UnauthorizedAccessException) { /* Running binaries can remain locked until exit. */ }
            }
            else Bundle.Write(Exe, File.ReadAllBytes(Bundle.Exe));
        }
        state.Binary = build.Value;
        prepared = true;
    }

    string Change(Client item, string action, bool dry)
    {
        bool remove = action == "uninstall";
        bool known = state.Clients.TryGetValue(item.Name, out var installed);
        if (remove && !known) return "not_installed";
        if (action == "update" && !known) return "not_installed";
        Check(!known || installed!.Config == item.Config && installed.Skill == item.Skill,
            "configuration_moved", "Restore the previous client config location before updating the integration.");
        var before = Existing(item.Config);
        bool bom = before != null && before.AsSpan().StartsWith(Encoding.UTF8.Preamble);
        string text = before == null ? "" : new UTF8Encoding(false, true).GetString(before, bom ? 3 : 0, before.Length - (bom ? 3 : 0));
        string updated = ClientConfig.Merge(item.Name, text, Exe, remove);
        if (!known && updated == text)
            throw new InvalidDataException("Existing LiteCUA registration kept. Remove the manual entry first.");
        byte[]? cfg = before == null && remove ? null :
            Encoding.UTF8.GetBytes((bom ? "\ufeff" : "") + updated);
        var oldSkill = Existing(item.Skill);
        var expected = state.Clients.Values.FirstOrDefault(c => c.Skill == item.Skill)?.Digest;
        bool owned = oldSkill == null || expected != null && Digest(oldSkill) == expected;
        bool shared = state.Clients.Any(row => row.Key != item.Name && row.Value.Skill == item.Skill);
        var skill = Encoding.UTF8.GetBytes(Bundle.SkillFor(Exe));
        Check(owned || remove, "custom_skill", "An existing or edited litecua skill was kept. Resolve it before installing.");
        var next = remove ? shared || !owned ? oldSkill : null : skill;
        if (!remove) Publish(dry);
        if (dry) return remove ? "would_remove" : "would_connect";

        var manifestBefore = Existing(manifest);
        ApplyFile(item.Config, before, cfg);
        try
        {
            ApplyFile(item.Skill, oldSkill, next);
            try
            {
                if (remove) state.Clients.Remove(item.Name);
                else
                {
                    state.Clients[item.Name] = new(item.Config, item.Skill, Digest(skill));
                    foreach (var other in state.Clients.Where(pair => pair.Value.Skill == item.Skill).ToArray())
                        state.Clients[other.Key] = other.Value with { Digest = Digest(skill) };
                }
                ApplyFile(manifest, manifestBefore, JsonSerializer.SerializeToUtf8Bytes(state, Wire.Json));
            }
            catch { ApplyFile(item.Skill, next, oldSkill); throw; }
        }
        catch
        {
            if (known) state.Clients[item.Name] = installed!;
            else state.Clients.Remove(item.Name);
            ApplyFile(item.Config, cfg, before);
            throw;
        }
        return remove ? owned ? "removed" : "custom_skill_kept" : known ? "updated" : "connected";
    }
}
