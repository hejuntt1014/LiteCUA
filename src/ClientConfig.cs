using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace LiteControl;

// Keep the user's configuration byte-for-byte outside the edited member.
// In particular, OpenCode accepts comments and trailing commas.
internal static class ClientConfig
{
    const string Begin = "# >>> LiteCUA";
    const string End = "# <<< LiteCUA";
    static readonly JsonDocumentOptions Options = new() { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };

    internal static string Merge(string client, string original, string exe, bool remove)
    {
        string command = JsonSerializer.Serialize(exe.Replace('\\', '/'), Wire.Json);
        if (client == "codex")
        {
            string block = $"[mcp_servers.litecua]\ncommand = {command}\nargs = [\"mcp\"]\nstartup_timeout_sec = 30\ntool_timeout_sec = 90";
            return Section(original, block, remove, false);
        }
        if (client == "dsh")
        {
            string block = "- insert:\n    - id: mcp-litecua\n      name: '@deepseek-ai/dsh-mcp-client'\n      config:\n" +
                $"        serverName: litecua\n        transport: stdio\n        command: {command}\n        args: [\"mcp\"]";
            return Section(original, block, remove, true);
        }

        bool opencode = client == "opencode";
        string group = opencode ? "mcp" : "mcpServers";
        string text = string.IsNullOrWhiteSpace(original) ? "{}" : original;
        using var check = JsonDocument.Parse(text, Options);
        if (check.RootElement.ValueKind != JsonValueKind.Object) throw new InvalidDataException("Expected a JSON object.");
        var root = Find(text, group);
        string native = "{\"type\":\"local\",\"command\":[" + command + ",\"mcp\"]}";
        string value = opencode ? native : "{\"type\":\"stdio\",\"command\":" + command + ",\"args\":[\"mcp\"]}";
        string member = "\"litecua\": " + value;
        if (root == null)
        {
            if (remove) return original;
            if (opencode) member = "\"servers\": { " + member + " }";
            return Insert(text, $"\"{group}\": {{ {member} }}");
        }
        var (_, a, b) = root.Value;
        var fragment = text[a..b];
        if (opencode)
        {
            var servers = Find(fragment, "servers");
            if (servers != null)
            {
                if (Find(fragment, "litecua") != null) throw new InvalidDataException("Conflicting OpenCode server layouts.");
                b = a + servers.Value.end;
                a += servers.Value.start;
                fragment = text[a..b];
            }
            else if (!remove && !check.RootElement.GetProperty(group).EnumerateObject().Any())
            {
                return text[..a] + Insert(fragment, "\"servers\": { " + member + " }") + text[b..];
            }
            else
            {
                // Preserve a v1 config's flat server table.
                value = "{\"type\":\"local\",\"command\":[" + command + ",\"mcp\"],\"enabled\":true,\"timeout\":90000}";
                member = "\"litecua\": " + value;
            }
        }
        var tool = Find(fragment, "litecua");
        if (tool == null)
        {
            if (remove) return original;
            return text[..a] + Insert(fragment, member) + text[b..];
        }
        var (k, from, to) = tool.Value; // UTF-16 offsets within the server table
        JsonNode? owner = JsonNode.Parse(fragment[from..to], null, Options);
        if (!JsonNode.DeepEquals(owner, JsonNode.Parse(value)))
            throw new InvalidDataException("An existing litecua entry has different settings. It was left unchanged.");
        if (!remove) return original;
        // Delete the member and exactly one adjacent comma. Preserve comments.
        int right = to;
        SkipTrivia(fragment, ref right);
        var stripped = fragment.Remove(k, to - k);
        if (right < fragment.Length && fragment[right] == ',') stripped = stripped.Remove(right - (to-k), 1);
        else
        {
            int left = LastComma(fragment[..k]);
            if (left >= 0) stripped = stripped.Remove(left, 1);
        }
        string edited = text[..a] + stripped + text[b..];
        using var valid = JsonDocument.Parse(edited, Options);
        return edited;
    }

    static string Section(string text, string body, bool remove, bool yaml)
    {
        string nl = text.Contains("\r\n") ? "\r\n" : "\n";
        string block = Begin + nl + body.Replace("\n", nl) + nl + End;
        int first = text.IndexOf(Begin, StringComparison.Ordinal);
        if (first >= 0)
        {
            if (!text.AsSpan(first).StartsWith(block) || text.LastIndexOf(Begin, StringComparison.Ordinal) != first)
                throw new InvalidDataException("LiteCUA's configuration was customized. It was left unchanged.");
            if (!remove) return text;
            int end = first + block.Length;
            if (text.AsSpan(end).StartsWith(nl)) end += nl.Length;
            var result = text[..first] + text[end..];
            if (yaml && !Regex.IsMatch(result, @"(?m)^[ \t]*[^#\s]")) result += "[]" + nl;
            return result;
        }
        if (remove) return text;
        if (text.Contains(End) || Regex.IsMatch(text, yaml ? @"(?im)^\s*(?:serverName\s*:\s*['""]?litecua\b|.*\bid\s*:\s*['""]?mcp-litecua\b)" :
            @"(?im)^[ \t]*(?:\[?\s*['""]?mcp_servers['""]?\s*\.\s*['""]?litecua\b|mcp_servers\s*=|litecua\s*=)"))
            throw new InvalidDataException("Existing MCP configuration requires manual review.");
        if (yaml)
        {
            var content = Regex.Replace(text, @"(?m)^[ \t]*#.*$", "").Trim();
            if (content == "[]") text = Regex.Replace(text, @"(?m)^[ \t]*\[\][ \t]*\r?\n?", "");
            else if (content.Length > 0 && (!content.StartsWith("- ") || content.EndsWith("...")))
                throw new InvalidDataException("Expected a DSH patch list. Existing configuration preserved.");
        }
        if (text.Length > 0 && !text.EndsWith('\n')) text += nl;
        return text + block + nl;
    }

    static (int key, int start, int end)? Find(string text, string key)
    {
        var bytes = Encoding.UTF8.GetBytes(text);
        var reader = new Utf8JsonReader(bytes, new JsonReaderOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip });
        if (!reader.Read() || reader.TokenType != JsonTokenType.StartObject) throw new InvalidDataException("Expected an object for the MCP settings.");
        (int, int, int)? found = null;
        int Char(long offset) => Encoding.UTF8.GetCharCount(bytes, 0, (int)offset);
        while (reader.Read() && reader.TokenType == JsonTokenType.PropertyName)
        {
            bool match = reader.ValueTextEquals(key);
            var name = reader.TokenStartIndex;
            reader.Read();
            var start = reader.TokenStartIndex;
            reader.Skip();
            if (!match) continue;
            if (found != null) throw new InvalidDataException("Duplicate configuration entries.");
            found = (Char(name), Char(start), Char(reader.BytesConsumed));
        }
        return found;
    }

    static string Insert(string text, string pair)
    {
        int index = 0;
        SkipTrivia(text, ref index);
        var at = index + 1;
        index++;
        SkipTrivia(text, ref index);
        string nl = text.Contains("\r\n") ? "\r\n" : "\n";
        return text.Insert(at, nl + "  " + pair + (text[index] == '}' ? nl : ","));
    }
    static void SkipTrivia(string s, ref int i)
    {
        while (i < s.Length)
        {
            if (char.IsWhiteSpace(s[i])) { i++; continue; }
            if (s.AsSpan(i).StartsWith("//")) { int end = s.IndexOf('\n', i); i = end < 0 ? s.Length : end + 1; continue; }
            if (s.AsSpan(i).StartsWith("/*")) { int end = s.IndexOf("*/", i + 2, StringComparison.Ordinal); i = end < 0 ? s.Length : end + 2; continue; }
            break;
        }
    }

    static int LastComma(string prefix)
    {
        int i = prefix.LastIndexOf(',');
        while (i >= 0)
        {
            int next = i + 1;
            SkipTrivia(prefix, ref next);
            if (next == prefix.Length)
            {
                // A trailing comment may also contain a comma.
                try { using var doc = JsonDocument.Parse(prefix[..i] + "}", Options); return i; }
                catch (JsonException) { }
            }
            i = i == 0 ? -1 : prefix.LastIndexOf(',', i - 1);
        }
        return -1;
    }
}
