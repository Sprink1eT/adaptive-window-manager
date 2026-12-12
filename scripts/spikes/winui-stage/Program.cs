using System.Diagnostics;
using Microsoft.UI.Xaml;

namespace WinUIStage;

internal static class Program
{
    [STAThread]
    static void Main(string[] args)
    {
        Native.SetProcessDpiAwarenessContext(-4);
        using var log = new SpikeLog();
        try
        {
            if (args is ["--stack-tests", ..])
            {
                StackTests.Run();
                if (args.Length > 1) StackTests.Geometry(args[1]);
                log.Write("tests-pass");
                return;
            }
            if (args is ["--inspect", _] or ["--pick"])
            {
                AnalysisDemo.Run(args, log);
                return;
            }
            var options = new Options(args);
            WinRT.ComWrappersSupport.InitializeComWrappers();
            Application.Start(context =>
            {
                try
                {
                    var queue = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();
                    SynchronizationContext.SetSynchronizationContext(
                        new Microsoft.UI.Dispatching.DispatcherQueueSynchronizationContext(queue));
                    _ = new SpikeApp(options, log);
                }
                catch (Exception error)
                {
                    log.Write("startup-error", error);
                    Environment.Exit(1);
                }
            });
        }
        catch (Exception error)
        {
            log.Write("error", error);
            Environment.ExitCode = 1;
        }
    }
}

internal sealed class Options(string[] args)
{
    internal string? Dock => Read("--dock");
    internal bool ColdStage => args.Contains("--cold-stage");
    internal bool GpuStage => Read("--stage") switch
    {
        null or "cpu" => false,
        "gpu" => true,
        _ => throw new ArgumentException("--stage cpu|gpu")
    };
    internal bool SplitSettings => args.Contains("--split-settings");
    internal long SettingsChildOpened => long.TryParse(Read("--settings-child"), out long ticks) ? ticks : 0;
    internal string? SettingsChildState => Read("--settings-state");
    internal int Particles => ReadInt("--particles");
    internal int FixturePid => ReadInt("--fixture-pid");
    internal bool Benchmark => FixturePid > 0;

    private int ReadInt(string key)
    {
        string? raw = Read(key);
        if (raw is null) return 0;
        if (!int.TryParse(raw, out int value) || value < 0)
            throw new ArgumentException(key);
        return value;
    }

    private string? Read(string key)
    {
        int index = Array.IndexOf(args, key);
        return index < 0 ? null : index + 1 < args.Length ? args[index + 1] : throw new ArgumentException(key);
    }
}

internal sealed class SpikeLog : IDisposable
{
    private readonly StreamWriter writer;

    internal static string DirectoryPath => Path.Combine(Environment.GetFolderPath(
        Environment.SpecialFolder.LocalApplicationData), "AdaptiveWM", "debug", "winui-stage");

    internal SpikeLog()
    {
        Directory.CreateDirectory(DirectoryPath);
        writer = new StreamWriter(Path.Combine(DirectoryPath, $"run-{Environment.ProcessId}.tsv")) { AutoFlush = true };
    }

    internal void Write(string name, params object[] values) => At(Stopwatch.GetTimestamp(), name, values);

    internal void At(long ticks, string name, params object[] values)
    {
        string payload = string.Join("\t", values.Select(value => Convert.ToString(value,
            System.Globalization.CultureInfo.InvariantCulture)?.ReplaceLineEndings(" ").Replace('\t', ' ')));
        lock (writer)
            writer.WriteLine($"{ticks}\t{name}\t{payload}\t{DateTimeOffset.Now:O}");
    }

    public void Dispose() => writer.Dispose();
}
