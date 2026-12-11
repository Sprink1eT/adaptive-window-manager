using System.Diagnostics;
using System.Runtime.InteropServices;

namespace WinUIStage;

internal sealed class WindowArrange(Options options, SpikeLog log)
{
    private readonly Stack<Snapshot> undo = new();
    private readonly record struct Snapshot(nint Window, long Started, string Process, Rect Rect,
        Rect Visible, Placement Placement, uint Pid, string Class);

    internal (Rect Screen, Rect Target)? Apply(long received)
    {
        var window = Native.GetForegroundWindow();
        Native.GetWindowThreadProcessId(window, out uint pid);
        string cls = Native.WindowClass(window);
        string reason = Excluded(window, pid, cls);
        if (reason.Length > 0)
        {
            Native.GetWindowRect(window, out Rect original);
            log.Write("arrange", window, ProcessName(pid), original, "-", "skip", reason);
            return null;
        }

        var placement = new Placement { Length = (uint)Marshal.SizeOf<Placement>() };
        if (!Native.GetWindowPlacement(window, ref placement) || !Native.GetWindowRect(window, out Rect outer))
        {
            log.Write("arrange", window, ProcessName(pid), "-", "-", "failed", "snapshot");
            return null;
        }

        Rect visible = Frame(window, outer);
        var snapshot = new Snapshot(window, ProcessStart(pid), ProcessName(pid), outer, visible, placement, pid, cls);
        if (snapshot.Started == 0)
        {
            log.Write("arrange", window, snapshot.Process, outer, "-", "skip", "process identity unavailable");
            return null;
        }
        var monitor = Native.Monitor(Native.MonitorFromWindow(window, 2));
        Rect work = monitor.Work;
        Rect target = work with { Right = work.Left + work.Width / 3 };
        undo.Push(snapshot);
        return Position(snapshot, monitor.Screen, target, received);
    }

    private (Rect, Rect)? Position(Snapshot snapshot, Rect screen, Rect target, long received)
    {
        nint window = snapshot.Window;
        Rect outer = snapshot.Rect;
        Rect visible = snapshot.Visible;
        if (Native.IsZoomed(window))
        {
            Native.ShowWindow(window, 9);
            if (!Native.GetWindowRect(window, out outer))
            {
                log.Write("arrange", window, snapshot.Process, snapshot.Rect, target, "failed", "restored bounds");
                Undo();
                return null;
            }
            visible = Frame(window, outer);
        }

        var adjusted = new Rect(target.Left - (visible.Left - outer.Left), target.Top - (visible.Top - outer.Top),
            target.Right + (outer.Right - visible.Right), target.Bottom + (outer.Bottom - visible.Bottom));
        bool moved = Native.SetWindowPos(window, 0, adjusted.Left, adjusted.Top, adjusted.Width, adjusted.Height,
            Native.NoActivate | Native.NoZOrder | Native.NoOwnerZOrder);
        long completed = Stopwatch.GetTimestamp();
        int error = moved ? 0 : Marshal.GetLastPInvokeError();
        Native.GetWindowRect(window, out Rect actualOuter);
        Rect actual = Frame(window, actualOuter);
        bool exact = moved && actual == target;
        log.At(completed, "arrange", window, snapshot.Process, snapshot.Rect, target, exact ? "ok" : "failed",
            !moved ? $"SetWindowPos={error}" : exact ? "" : $"actual={actual}", received, completed);
        if (exact) return (screen, target);

        // 应用可能限制最小尺寸。失败时立即恢复，避免留下部分生效的排布。
        Undo();
        return null;
    }

    internal bool Undo()
    {
        if (!undo.TryPeek(out var snapshot))
        {
            log.Write("undo", 0, "-", "-", "-", "skip", "empty");
            return false;
        }
        nint window = snapshot.Window;
        Native.GetWindowThreadProcessId(window, out uint pid);
        Native.GetWindowRect(window, out Rect current);
        if (pid != snapshot.Pid || Native.WindowClass(window) != snapshot.Class || ProcessStart(pid) != snapshot.Started)
        {
            undo.Pop();
            log.Write("undo", window, snapshot.Process, current, snapshot.Rect, "skip", "window identity changed");
            return true;
        }

        var placement = snapshot.Placement;
        bool restored = Native.SetWindowPlacement(window, ref placement);
        int error = restored ? 0 : Marshal.GetLastPInvokeError();
        Native.GetWindowRect(window, out Rect actual);
        var currentPlacement = new Placement { Length = placement.Length };
        bool exact = restored && Native.GetWindowPlacement(window, ref currentPlacement)
            && actual == snapshot.Rect && currentPlacement.ShowCmd == placement.ShowCmd;
        if (exact) undo.Pop();
        log.Write("undo", window, snapshot.Process, current, snapshot.Rect, exact ? "ok" : "failed",
            !restored ? $"SetWindowPlacement={error}" : exact ? "" : $"actual={actual}; showCmd={currentPlacement.ShowCmd}");
        return exact;
    }

    private string Excluded(nint window, uint pid, string cls)
    {
        if (window == 0 || pid == 0) return "no foreground window";
        if (window == Native.GetDesktopWindow() || window == Native.GetShellWindow()
            || cls is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd") return "shell";
        if (pid == Environment.ProcessId) return "self";
        if (options.Benchmark && pid != options.FixturePid) return "outside fixture";
        return Native.IsIconic(window) || !Native.IsWindowVisible(window) ? "minimized or hidden" : "";
    }

    private static Rect Frame(nint window, Rect fallback) =>
        Native.DwmGetWindowAttribute(window, 9, out Rect visible, Marshal.SizeOf<Rect>()) == 0 ? visible : fallback;

    private static string ProcessName(uint pid)
    {
        try { using var process = Process.GetProcessById((int)pid); return process.ProcessName; }
        catch (Exception error) when (error is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception)
        { return "?"; }
    }

    private static long ProcessStart(uint pid)
    {
        try { using var process = Process.GetProcessById((int)pid); return process.StartTime.ToFileTimeUtc(); }
        catch (Exception error) when (error is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception)
        { return 0; }
    }
}
