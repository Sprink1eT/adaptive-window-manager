using System.Diagnostics;
using System.Globalization;
using Microsoft.UI.Dispatching;

namespace WinUIStage;

internal sealed class SettingsProcess(SettingsState state, SpikeLog log) : IDisposable
{
    private readonly DispatcherQueue queue = DispatcherQueue.GetForCurrentThread();
    private Process? child;

    internal void Open(long opened)
    {
        if (child is { HasExited: false } current)
        {
            current.Refresh();
            Native.SetForegroundWindow(current.MainWindowHandle);
            return;
        }
        if (child is { } previous) Collect(previous);

        string executable = Environment.ProcessPath ?? throw new InvalidOperationException("ProcessPath");
        var start = new ProcessStartInfo(executable) { WorkingDirectory = AppContext.BaseDirectory, UseShellExecute = false };
        start.ArgumentList.Add("--settings-child");
        start.ArgumentList.Add(opened.ToString(CultureInfo.InvariantCulture));
        start.ArgumentList.Add("--settings-state");
        start.ArgumentList.Add(state.Encode());
        var next = Process.Start(start) ?? throw new InvalidOperationException("Settings process");
        child = next;
        next.Exited += (_, _) => queue.TryEnqueue(() =>
        {
            if (ReferenceEquals(child, next)) Collect(next);
        });
        next.EnableRaisingEvents = true;
        Native.AllowSetForegroundWindow((uint)next.Id);
        log.Write("settings-child", next.Id);
    }

    private void Collect(Process exited)
    {
        child = null;
        try
        {
            string path = StatePath(exited.Id);
            if (File.Exists(path))
            {
                state.Load(File.ReadAllText(path));
                File.Delete(path);
            }
            log.Write("settings-child-exit", exited.Id, exited.ExitCode);
        }
        finally { exited.Dispose(); }
    }

    internal static void SaveChildState(SettingsState state) =>
        File.WriteAllText(StatePath(Environment.ProcessId), state.Encode());

    private static string StatePath(int pid) => Path.Combine(SpikeLog.DirectoryPath, $"settings-{pid}.state");

    public void Dispose()
    {
        if (child is not { } current) return;
        if (!current.HasExited)
        {
            current.Refresh();
            current.CloseMainWindow();
            if (!current.WaitForExit(2500))
            {
                current.Kill();
                current.WaitForExit();
            }
        }
        Collect(current);
    }
}
