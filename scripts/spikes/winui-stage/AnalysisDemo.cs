using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace WinUIStage;

internal static class AnalysisDemo
{
    [DllImport("user32")] private static extern short GetAsyncKeyState(int key);
    [DllImport("user32")] private static extern nint GetAncestor(nint window, uint mode);

    private static Target? Pick()
    {
        long until = Environment.TickCount64 + 30000;
        bool up = false;
        while (Environment.TickCount64 < until)
        {
            if (GetAsyncKeyState(1) >= 0) up = true;
            else if (up && Native.GetCursorPos(out var point))
            {
                nint window = GetAncestor(Native.WindowFromPoint(point), 2);
                Thread.Sleep(90);
                return window != 0 && Native.GetForegroundWindow() == window ? Target.Identify(window) : null;
            }
            Thread.Sleep(10);
        }
        return null;
    }

    private static bool Allowed(Target target)
    {
        if (!target.Verified || target.Protected) return false;
        try
        {
            using var process = Process.GetProcessById((int)target.Pid);
            string name = process.ProcessName.ToLowerInvariant();
            if (target.FixtureIndex == 0 && name is not ("antigravity" or "windowsterminal" or "msedge" or "winuistage"))
                return false;
            var path = Path.Combine(SpikeLog.DirectoryPath, "..", "..", "settings.json");
            if (!File.Exists(path)) return true;
            using var config = JsonDocument.Parse(File.ReadAllBytes(path));
            return !config.RootElement.TryGetProperty("local_only_apps", out var apps) ||
                !apps.EnumerateArray().Any(app => string.Equals(app.GetString()?.Trim(), name + ".exe",
                    StringComparison.OrdinalIgnoreCase));
        }
        catch (Exception) { return false; }
    }

    internal static string Read(Func<List<Node>> fetch, int budget, out List<Node> result)
    {
        result = [];
        try
        {
            // 诊断独立进程单次只派一个 MTA 任务，卡住就结束进程，不积压新任务。
            result = Task.Run(fetch).WaitAsync(TimeSpan.FromMilliseconds(budget)).GetAwaiter().GetResult();
            return StructureReader.Columns(result)?.ToString() ?? "unknown";
        }
        catch (TimeoutException) { return "timeout"; }
        catch (Exception) { return "failed unknown"; }
    }

    internal static void Run(string[] args, SpikeLog log)
    {
        using var gate = new Mutex(true, @"Local\AdaptiveWM.StructureDemo", out bool owner);
        if (!owner) { log.Write("uia", "-", "busy"); return; }
        if (args is ["--inspect", var folder])
        {
            foreach (var (id, target) in DockDemo.Members(folder))
                if (!Analyze(id, target, log)) return;
        }
        else Analyze("selected", Pick(), log);
    }

    private static bool Analyze(string id, Target? target, SpikeLog log)
    {
        for (int pass = 1; pass <= 2; pass++)
        {
            long start = Stopwatch.GetTimestamp();
            if (target == null || !Allowed(target))
            {
                log.Write("uia", id, "隐私跳过/未确认", "calls=0");
                return true;
            }
            string status = Read(() => StructureReader.Read(target), 300, out var nodes);
            if (!Allowed(target)) { nodes.Clear(); status = "discard"; }
            // 只保留有限的分层样例，不导出遍历顺序、父子关系或任何文本属性。
            var samples = nodes.GroupBy(n => (n.Depth, n.Type, n.Visible)).Take(12).Select(g => g.First())
                .Select(n => $"{n.Type}/{n.Depth}/{(n.Visible ? 1 : 0)}/{n.Box}");
            log.Write("uia", id, pass, status, Stopwatch.GetElapsedTime(start).TotalMilliseconds,
                nodes.Count, string.Join(" ", samples));
            if (status is "timeout" or "discard") return false;
        }
        return true;
    }
}
