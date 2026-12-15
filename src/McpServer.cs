using System.Collections.Concurrent;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace LiteControl;

// Line-delimited JSON-RPC over stdio. The reader stays available for
// notifications while one serialized desktop action holds the input device.
internal sealed class McpServer(bool padAssist)
{
    static readonly string[] Versions = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
    // MCP property names are case-sensitive; only the CLI payload uses snake_case.
    static readonly JsonSerializerOptions Rpc = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };
    readonly McpTools tools = new(padAssist);
    readonly ConcurrentDictionary<string, CancellationTokenSource> pending = new();
    readonly object output = new();
    readonly CancellationTokenSource disconnected = new();
    Task last = Task.CompletedTask;
    bool initialized;

    internal static Task<int> Run(bool padAssist) => new McpServer(padAssist).ReadLoop();

    void Reply(object message)
    {
        lock (output)
        {
            if (disconnected.IsCancellationRequested) return;
            try { Console.WriteLine(JsonSerializer.Serialize(message, Rpc)); }
            catch (IOException) { disconnected.Cancel(); }
        }
    }
    void Error(JsonElement? id, int code, string message) =>
        Reply(new { jsonrpc = "2.0", id, error = new { code, message } });

    async Task<int> ReadLoop()
    {
        using var input = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false), true);
        try
        {
            while (!disconnected.IsCancellationRequested && await input.ReadLineAsync() is string line)
            {
                if (string.IsNullOrWhiteSpace(line)) continue;
                if (Encoding.UTF8.GetByteCount(line) > 131072) { Error(null, -32600, "Message too large"); continue; }
                try { Dispatch(JsonSerializer.Deserialize<JsonElement>(line)); }
                catch (JsonException) { Error(null, -32700, "Invalid JSON"); }
            }
        }
        catch (IOException) { /* The client closed the pipe. */ }
        finally
        {
            disconnected.Cancel();
            try { await last; }
            finally
            {
                try { await tools.Finish(); }
                catch (Exception e) { Console.Error.WriteLine("LiteCUA cleanup: " + e.Message); }
                disconnected.Dispose();
            }
        }
        return 0;
    }

    void Dispatch(JsonElement rpc)
    {
        if (rpc.ValueKind != JsonValueKind.Object ||
            !rpc.TryGetProperty("jsonrpc", out var v) || v.ToString() != "2.0" ||
            !rpc.TryGetProperty("method", out var key) || key.ValueKind != JsonValueKind.String)
        {
            Error(null, -32600, "Invalid request"); return;
        }
        string method = key.GetString()!;
        rpc.TryGetProperty("params", out var param);
        if (!rpc.TryGetProperty("id", out var id))
        {
            if (method == "notifications/cancelled" && param.ValueKind == JsonValueKind.Object &&
                param.TryGetProperty("requestId", out var target) && pending.TryGetValue(target.GetRawText(), out var token))
            {
                try { token.Cancel(); } catch (ObjectDisposedException) { /* completed */ }
            }
            return;
        }
        if (id.ValueKind is not (JsonValueKind.Number or JsonValueKind.String))
        {
            Error(null, -32600, "Expected a string or numeric id"); return;
        }
        if (method == "initialize")
        {
            if (param.ValueKind != JsonValueKind.Object || !param.TryGetProperty("protocolVersion", out var version))
            { Error(id, -32602, "Missing protocolVersion"); return; }
            initialized = true;
            Reply(new { jsonrpc = "2.0", id, result = new
            {
                protocolVersion = Versions.Contains(version.ToString()) ? version.ToString() : Versions[0],
                capabilities = new { tools = new { listChanged = false } },
                serverInfo = new { name = "litecua", version = Bundle.Version },
                instructions = "Start once. use_window supports placement=work or here. For forms prefer inspect(image=true, labels=true) then act_sequence using fill, choose, toggle and invoke with those field IDs. For async changes wait for element_enabled with the exact label. after=auto only checks pixel stability. Verify results, especially unverified input. On interruption check completed and failed_step. Check dialog owners before binding. Finish at task end. Never restart automatically after a user stop."
            } });
            return;
        }
        if (method == "ping") { Reply(new { jsonrpc = "2.0", id, result = new { } }); return; }
        if (!initialized) { Error(id, -32002, "Initialize first"); return; }
        if (method == "tools/list") { Reply(new { jsonrpc = "2.0", id, result = McpTools.List() }); return; }
        if (method != "tools/call") { Error(id, -32601, "Method not found"); return; }
        if (param.ValueKind != JsonValueKind.Object || !param.TryGetProperty("name", out var tool) ||
            tool.ValueKind != JsonValueKind.String)
        { Error(id, -32602, "Expected a tool name"); return; }
        param.TryGetProperty("arguments", out var args);
        var source = CancellationTokenSource.CreateLinkedTokenSource(disconnected.Token);
        if (pending.Count >= 32 || !pending.TryAdd(id.GetRawText(), source))
        {
            source.Dispose();
            Error(id, -32600, "Duplicate id or too many in-flight requests"); return;
        }
        Task previous = last;
        last = Task.Run(async () =>
        {
            try { await previous; await Invoke(id, tool.GetString()!, args, source.Token); }
            finally
            {
                pending.TryRemove(id.GetRawText(), out _);
                source.Dispose();
            }
        });
    }

    async Task Invoke(JsonElement id, string name, JsonElement args, CancellationToken ct)
    {
        if (ct.IsCancellationRequested) return;
        using var stop = ct.Register(tools.Interrupt);
        JsonObject result;
        try { result = await tools.Call(name, args, ct); }
        catch (Exception e) { result = JsonSerializer.SerializeToNode(Wire.Error(e), Wire.Json)!.AsObject(); }
        if (ct.IsCancellationRequested)
        {
            try { await tools.Finish(); }
            catch (Exception e) { Console.Error.WriteLine("LiteCUA cancelled: " + e.Message); }
            return;
        }
        bool isError = result["ok"]?.GetValue<bool>() != true;
        var data = result["png"]?.GetValue<string>();
        result.Remove("png");
        var metadata = result["observation"] ?? result;
        var content = new List<object> { new { type = "text", text = metadata.ToJsonString(Wire.Json) } };
        if (data != null) content.Add(new { type = "image", mimeType = "image/png", data });
        Reply(new { jsonrpc = "2.0", id, result = new { content, isError } });
    }
}
