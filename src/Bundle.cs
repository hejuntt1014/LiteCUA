using System.Reflection;
using System.Security.Cryptography;
using System.Text;

namespace LiteControl;

internal static class Bundle
{
    internal const string Version = "0.1.0-preview.7";
    internal static bool English => !System.Globalization.CultureInfo.CurrentUICulture.Name.StartsWith("zh", StringComparison.OrdinalIgnoreCase);
    internal static string Local => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "LiteCUA");
    internal static string Exe => Environment.ProcessPath ?? throw new InvalidOperationException("Missing application path");

    internal static byte[] Read(string name)
    {
        using var file = typeof(Bundle).Assembly.GetManifestResourceStream("bundle." + name)
            ?? throw new InvalidDataException("Missing resource: " + name);
        using var data = new MemoryStream();
        file.CopyTo(data);
        return data.ToArray();
    }

    internal static string Skill => Encoding.UTF8.GetString(Read("SKILL.md"));
    internal static string SkillFor(string path) => Skill.Replace("`LiteCUA.exe help`", "`" + path + " help`", StringComparison.Ordinal);

    internal static void Write(string path, byte[] bytes)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        string temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            File.WriteAllBytes(temporary, bytes);
            File.Move(temporary, path, true);
        }
        finally { File.Delete(temporary); }
    }

    internal static string Hash(string path)
    {
        using var file = File.OpenRead(path);
        return Convert.ToHexString(SHA256.HashData(file));
    }

    internal static object Licenses()
    {
        string dir = Path.Combine(Local, "notices", Version);
        foreach (var resource in typeof(Bundle).Assembly.GetManifestResourceNames().Where(x => x.StartsWith("bundle.")))
        {
            var name = resource["bundle.".Length..];
            if (name == "LICENSE" || name.EndsWith(".txt") || name.EndsWith(".md") && name != "SKILL.md")
                Write(Path.Combine(dir, name), Read(name));
        }
        return new { ok = true, path = dir };
    }
}
