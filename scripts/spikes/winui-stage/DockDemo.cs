using System.Text.Json;

namespace WinUIStage;

internal static class DockDemo
{
    internal static Dictionary<string, Target> Members(string folder)
    {
        var result = new Dictionary<string, Target>();
        using var json = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(folder, "run", "members.json")));
        foreach (var entry in json.RootElement.EnumerateArray())
        {
            string id = entry.GetProperty("id").GetString()!;
            var target = Target.Identify((nint)entry.GetProperty("hwnd").GetInt64());
            if (id.Length != 1 || !"ABCD".Contains(id) || target == null ||
                target.Pid != entry.GetProperty("pid").GetUInt32() ||
                target.Class != (id == "D" ? "AWMFixtureProtected" : "AWMFixtureTarget") ||
                Native.GetProp(target.Handle, "AWM_FIXTURE_ID") != id[0] - 'A' + 1)
                throw new InvalidDataException("fixture identity");
            Native.SendTimeout(target.Handle, 0x7f, 1, 0, 2, 30, out nint icon);
            result.Add(id, target with { FixtureIndex = id[0] - 'A' + 1, Icon = icon });
        }
        if (string.Concat(result.Keys) != "ABCD") throw new InvalidDataException("fixture order");
        return result;
    }

    internal static DockWindow Start(string folder, SpikeLog log, Action exit)
    {
        var members = Members(folder);
        var tokens = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(folder, "tokens.json"))).RootElement;
        var theme = new DockTokens(tokens, Native.GetDpiForWindow(members["A"].Handle));
        var settings = new AppearanceSettings { Idle = theme.Idle, Anchor = AnchorStore.Load() };
        var controller = new StackController(new(members.Keys), settings, theme.Notch);
        return new(theme, controller, settings, new(members, controller, log), log, exit);
    }
}
