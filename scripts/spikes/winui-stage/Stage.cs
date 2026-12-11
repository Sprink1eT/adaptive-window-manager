using System.ComponentModel;
using System.Diagnostics;
using Microsoft.UI.Dispatching;

namespace WinUIStage;

internal sealed class Stage(DispatcherQueue queue, SpikeLog log, int particles) : IDisposable
{
    private nint window;
    private StageSurface? surface;
    private readonly StageDrawing drawing = new(particles);
    private readonly List<double> frames = new(2048);
    private Rect screen, target;
    private long started, received, previousFrame;
    private TimeSpan cpuStarted;
    private int playback;
    private bool running, simple;
    private double speed;

    internal void Warm(Rect bounds)
    {
        if (window == 0)
        {
            window = Native.CreateWindowEx(Native.Overlay, "STATIC", "WinUI 制图舞台", Native.Popup,
                bounds.Left, bounds.Top, bounds.Width, bounds.Height, 0, 0, 0, 0);
            if (window == 0) throw new Win32Exception();
        }
        if (surface is { } existing && existing.Width == bounds.Width && existing.Height == bounds.Height) return;
        surface?.Dispose();
        surface = new StageSurface(bounds.Width, bounds.Height);
        surface.Clear(0);
        // 预分配并提交一次隐藏表面，正式播放时沿用 HWND 和 DIB。
        surface.Submit(window, bounds, 0);
    }

    internal void Start(Rect bounds, Rect destination, long hotkey, int style, double rate)
    {
        if (running) Stop(false);
        Warm(bounds);
        screen = bounds;
        target = new(destination.Left - bounds.Left, destination.Top - bounds.Top,
            destination.Right - bounds.Left, destination.Bottom - bounds.Top);
        received = hotkey;
        started = Stopwatch.GetTimestamp();
        using var process = Process.GetCurrentProcess();
        cpuStarted = process.TotalProcessorTime;
        previousFrame = 0;
        frames.Clear();
        simple = style == 1;
        speed = rate;
        running = true;
        Native.SetWindowPos(window, -1, 0, 0, 0, 0, Native.NoMove | Native.NoSize | Native.NoActivate);
        log.Write("stage-start", window, screen.Width, screen.Height, particles);
        Frame(++playback);
    }

    private void Frame(int run)
    {
        // 重新触发时清掉上一段排队的回调，避免同一窗口同时跑两条时间轴。
        if (!running || run != playback) return;
        double t = Stopwatch.GetElapsedTime(started).TotalSeconds * speed;
        if (t >= StageDrawing.Duration) { Stop(true); return; }
        try
        {
            drawing.Draw(surface!, Math.Max(.016, t), target, simple);
            surface!.Submit(window, screen, StageDrawing.Opacity(t));
            if (previousFrame == 0)
            {
                Native.ShowWindow(window, 4);
                if (!Native.IsWindowVisible(window)) throw new InvalidOperationException("ShowWindow");
            }
            if (Native.DwmFlush() != 0) throw new InvalidOperationException("DwmFlush");
            long presented = Stopwatch.GetTimestamp();
            if (previousFrame == 0) log.At(presented, "stage-first", received, window);
            else frames.Add(Stopwatch.GetElapsedTime(previousFrame, presented).TotalMilliseconds);
            previousFrame = presented;
            queue.TryEnqueue(DispatcherQueuePriority.Low, () => Frame(run));
        }
        catch (Exception error)
        {
            log.Write("stage-error", error);
            Stop(false);
        }
    }

    private void Stop(bool complete)
    {
        running = false;
        Native.ShowWindow(window, 0);
        using var process = Process.GetCurrentProcess();
        double cpu = (process.TotalProcessorTime - cpuStarted).TotalSeconds /
            Stopwatch.GetElapsedTime(started).TotalSeconds * 100;
        string intervals = string.Join(",", frames.Select(ms =>
            ms.ToString("F4", System.Globalization.CultureInfo.InvariantCulture)));
        log.Write("stage-end", complete, cpu, intervals, Native.GetForegroundWindow());
    }

    public void Dispose()
    {
        if (running) Stop(false);
        surface?.Dispose();
        if (window != 0) Native.DestroyWindow(window);
    }
}
