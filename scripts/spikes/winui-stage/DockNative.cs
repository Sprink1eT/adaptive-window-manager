using System.Diagnostics;
using System.Runtime.InteropServices;

namespace WinUIStage;

internal static partial class Native
{
    [DllImport("user32")] internal static extern bool BringWindowToTop(nint hwnd);
    [DllImport("kernel32")] internal static extern uint GetCurrentThreadId();
    [DllImport("user32")] internal static extern bool AttachThreadInput(uint source, uint dest, bool attach);
    [DllImport("user32")] internal static extern uint GetDpiForWindow(nint hwnd);
    [DllImport("user32")] internal static extern nint WindowFromPoint(Point point);
    [DllImport("user32", CharSet = CharSet.Unicode)] internal static extern nint GetProp(nint hwnd, string key);
    [DllImport("user32", EntryPoint = "SendMessageTimeoutW")]
    internal static extern nint SendTimeout(nint hwnd, uint msg, nuint wp, nint lp, uint flags, uint ms, out nint result);
    [DllImport("user32")] internal static extern bool DrawIconEx(nint dc, int x, int y, nint icon,
        int width, int height, int step, nint brush, uint flags);
    [DllImport("gdi32")] internal static extern bool GdiFlush();
    [DllImport("gdi32")] internal static extern int SetBkMode(nint dc, int mode);
    [DllImport("gdi32")] internal static extern uint SetTextColor(nint dc, uint color);
    [DllImport("gdi32", CharSet = CharSet.Unicode)]
    internal static extern nint CreateFont(int height, int width, int angle, int orientation, int weight,
        uint italic, uint underline, uint strike, uint charset, uint precision, uint clip, uint quality,
        uint pitch, string face);
    [DllImport("user32", CharSet = CharSet.Unicode)]
    internal static extern int DrawText(nint dc, string text, int count, ref Rect box, uint format);
}

internal sealed record Target(nint Handle, uint Pid, string Class, long Born)
{
    internal static Target? Identify(nint hwnd)
    {
        if (Native.GetWindowThreadProcessId(hwnd, out uint pid) == 0 || pid == 0) return null;
        try
        {
            using var process = Process.GetProcessById((int)pid);
            var cls = Native.WindowClass(hwnd);
            return cls.Length == 0 ? null : new(hwnd, pid, cls, process.StartTime.ToFileTimeUtc());
        }
        catch (Exception) { return null; }
    }

    internal int FixtureIndex { get; init; }
    internal nint Icon { get; init; }

    internal bool Matches(Target? other) => other != null && Handle == other.Handle &&
        Pid == other.Pid && Class == other.Class && Born == other.Born;

    internal bool Live => Native.GetWindowThreadProcessId(Handle, out uint pid) != 0 &&
        pid == Pid && Native.WindowClass(Handle) == Class &&
        (FixtureIndex == 0 || Native.GetProp(Handle, "AWM_FIXTURE_ID") == FixtureIndex);
    internal bool Verified => Live && Matches(Identify(Handle));
    internal bool Protected => Class == "AWMFixtureProtected" || Native.GetProp(Handle, "AWM_PROTECTED") == 1;
}

internal sealed class StackWindows(Dictionary<string, Target> targets, StackController controller, SpikeLog log)
{
    internal Target this[string id] => targets[id];

    internal void Refresh()
    {
        var group = controller.Group;
        var front = Native.GetForegroundWindow();
        for (int i = group.Members.Count - 1; i >= 0; --i)
        {
            var id = group.Members[i];
            var target = targets[id];
            if (!target.Live)
            {
                controller.Remove(id);
                log.Write("remove", id, "closed/reused");
            }
            else if (front == target.Handle && group.Current != id && target.Verified)
                controller.Confirm(new(id, group.Version), id);
        }
    }

    internal void Activate(Intent? request)
    {
        if (request is not { } intent) return;
        var target = targets[intent.Id];
        if (!controller.Valid(intent) || !target.Verified || Native.IsIconic(target.Handle))
        {
            log.Write("activate", intent.Id, "skip stale/minimized");
            return;
        }
        // 非激活窗收到滚轮时不一定持有前台权限。只在本组前台线程短暂共享输入队列。
        var front = Native.GetForegroundWindow();
        var owner = targets.Values.FirstOrDefault(item => item.Handle == front && item.Verified);
        uint source = Native.GetCurrentThreadId();
        uint dest = owner is null ? 0 : Native.GetWindowThreadProcessId(front, out _);
        uint to = Native.GetWindowThreadProcessId(target.Handle, out _);
        bool linked = dest != 0 && to != dest && Native.AttachThreadInput(source, to, true);
        bool attached = dest != 0 && Native.AttachThreadInput(source, dest, true);
        try
        {
            if (Native.GetForegroundWindow() == front && target.Live && controller.Valid(intent))
            {
                Native.BringWindowToTop(target.Handle);
                Native.SetForegroundWindow(target.Handle);
            }
        }
        finally
        {
            if (attached) Native.AttachThreadInput(source, dest, false);
            if (linked) Native.AttachThreadInput(source, to, false);
        }
        bool ok = Native.GetForegroundWindow() == target.Handle && target.Live && controller.Confirm(intent, intent.Id);
        log.Write("activate", intent.Id, ok ? "success" : "denied/unconfirmed");
    }
}
