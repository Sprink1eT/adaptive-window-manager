namespace WinUIStage;

internal sealed class AppearanceSettings
{
    internal bool Wheel = true, Preview = true, Reduced, Light;
    internal int Material, Speed = 1;
    internal int Anchor; // 0=屏幕边缘，1=分组旁
    internal double Idle;
}

// 吸附位置需重启后保留；其余外观项仍为会话内状态，故只持久化这一项到调试目录的单文件。
internal static class AnchorStore
{
    private static string FilePath => Path.Combine(SpikeLog.DirectoryPath, "dock-anchor.txt");

    internal static int Load()
    {
        try { return File.ReadAllText(FilePath).Trim() == "1" ? 1 : 0; }
        catch (Exception) { return 0; }
    }

    internal static void Save(int anchor)
    {
        try
        {
            Directory.CreateDirectory(SpikeLog.DirectoryPath);
            File.WriteAllText(FilePath, anchor == 1 ? "1" : "0");
        }
        catch (Exception) { }
    }
}

internal sealed class StackGroup(IEnumerable<string> ids)
{
    internal readonly List<string> Members = [.. ids];
    internal string? Current = ids.FirstOrDefault();
    internal int Version;
}

internal readonly record struct Intent(string Id, int Version);

internal sealed class StackController(StackGroup group, AppearanceSettings settings, int notch)
{
    internal StackGroup Group => group;
    internal string? Hovered { get; private set; }
    internal bool Inside { get; private set; }
    internal long Changed { get; private set; }
    internal long Left { get; private set; }
    private int remainder;

    internal void Hover(bool inside, string? id, long now)
    {
        if (Inside == inside && Hovered == id) return;
        Inside = inside;
        Hovered = inside ? id : null;
        Changed = now;
        if (!inside)
        {
            remainder = 0;
            Left = now;
        }
    }

    internal Intent? Wheel(int delta)
    {
        if (!settings.Wheel || group.Members.Count < 2)
        {
            remainder = 0;
            return null;
        }
        remainder += delta;
        int steps = -(remainder / notch);
        remainder %= notch;
        if (steps == 0) return null;
        int n = group.Members.Count;
        int start = group.Current is null ? 0 : group.Members.IndexOf(group.Current);
        return Click(group.Members[(start + steps % n + n) % n]);
    }

    internal Intent? Click(string id) => group.Members.Contains(id) ? new(id, group.Version) : null;
    internal bool Valid(Intent intent) => intent.Version == group.Version && group.Members.Contains(intent.Id);

    internal bool Confirm(Intent intent, string? actual)
    {
        // 过期回报不能覆盖后来一次激活。
        if (!Valid(intent) || actual != intent.Id) return false;
        group.Current = actual;
        group.Version++;
        return true;
    }

    internal void Remove(string id)
    {
        if (!group.Members.Remove(id)) return;
        group.Version++;
        if (group.Current == id) group.Current = null;
        if (Hovered == id) Hovered = null;
        remainder = 0;
    }
}
