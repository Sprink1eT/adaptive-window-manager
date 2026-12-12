using Microsoft.UI.Dispatching;

namespace WinUIStage;

internal sealed partial class DockWindow
{
    private readonly DockTokens t;
    private readonly StackController controller;
    private readonly AppearanceSettings style;
    private readonly StackWindows windows;
    private readonly DockView view;
    private readonly DockPreview preview;
    private readonly DockWheel wheel;
    private SettingsWindow? settings;
    internal Action? Configure;
    internal AppearanceSettings Appearance => style;
    internal void Changed() { last = null; Update(); }
    internal void Panel(SettingsWindow window)
    {
        settings = window;
        window.Closed += (_, _) => { log.Write("settings-closed"); settings = null; };
        window.Activate();
        var size = window.AppWindow.Size;
        Native.SetWindowPos(window.Hwnd, -1, Math.Max(work.Left, work.Right - t.Width - t.Px(32) - size.Width),
            work.Top + (work.Height - size.Height) / 2, 0, 0, Native.NoSize | Native.NoActivate);
    }
    private readonly SpikeLog log;
    private readonly Action exit;
    private readonly Native.WindowProc procedure;
    private readonly nint hwnd, previous;
    private readonly DispatcherQueueTimer timer;
    private readonly Rect work = Native.Monitor(Native.MonitorFromPoint(default, 1)).Work;
    private long tick = Environment.TickCount64, idle = Environment.TickCount64;
    private readonly Windows.UI.ViewManagement.UISettings system = new();
    private bool wasInside;
    private double progress, opacity = 1;
    private Rect bounds;
    private (Rect, int, string?, double)? last;

    internal DockWindow(DockTokens tokens, StackController controller, AppearanceSettings style,
        StackWindows windows, SpikeLog log, Action exit)
    {
        (t, this.controller, this.style, this.windows, this.log, this.exit) =
            (tokens, controller, style, windows, log, exit);
        view = new(t, controller, style, windows);
        preview = new(t, windows, log);
        hwnd = Native.CreateWindowEx((Native.Overlay & ~0x20) | 8, "STATIC", "StackDock", Native.Popup | 0x100,
            0, 0, 1, 1, 0, 0, 0, 0);
        wheel = new(hwnd, log);
        procedure = Handle;
        previous = Native.SetWindowProc(hwnd, -4, procedure);
        if (previous == 0) throw new InvalidOperationException("dock subclass");
        timer = DispatcherQueue.GetForCurrentThread().CreateTimer();
        timer.Interval = TimeSpan.FromMilliseconds(10);
        timer.Tick += (_, _) => Update();
        Update();
        Native.ShowWindow(hwnd, 4);
        timer.Start();
        log.Write("dock-ready", bounds, t.Scale);
    }

    private nint Handle(nint window, uint msg, nuint wp, nint lp)
    {
        switch (msg)
        {
            case 0x21: return 3; // WM_MOUSEACTIVATE
            case 0x200: Update(); return 0;
            case DockWheel.Step:
            case 0x20a:
            case 0x201:
                int shown = last?.Item2 ?? -1;
                windows.Refresh();
                if (shown != controller.Group.Version && msg == 0x201) return 0;
                if (!Native.GetCursorPos(out Point p) || Native.WindowFromPoint(p) != hwnd) return 0;
                var id = progress == 1 ? view.RowAt(p.Y - bounds.Top) : null;
                var next = msg != 0x201 ? controller.Wheel((short)(wp >> 16)) :
                    id != null ? controller.Click(id) : null;
                if (next != null) preview.Dispose();
                windows.Activate(next);
                return 0;
            case 0x205:
                if (settings is not null) settings.Activate();
                else DispatcherQueue.GetForCurrentThread().TryEnqueue(() =>
                {
                    try { if (settings == null) Configure?.Invoke(); }
                    catch (Exception error) { log.Write("settings-error", error); }
                });
                return 0;
            case 0x10:
                settings?.Close();
                wheel.Dispose();
                preview.Shutdown();
                timer.Stop();
                Native.DestroyWindow(hwnd);
                log.Write("dock-exit");
                exit();
                return 0;
        }
        return Native.CallWindowProc(previous, window, msg, wp, lp);
    }

    private void Update()
    {
        long now = Environment.TickCount64;
        windows.Refresh();
        var group = controller.Group;
        if (group.Members.Count < 2)
        {
            wheel.Dispose();
            preview.Dispose();
            Native.ShowWindow(hwnd, 0);
            if (group.Members.Count == 0) Native.PostMessage(hwnd, 0x10, 0, 0);
            return;
        }
        bool inside = Native.GetCursorPos(out Point p) && Native.WindowFromPoint(p) == hwnd;
        wheel.Listen(inside && style.Wheel);
        if (inside != wasInside) log.Write("hover", inside, p.X, p.Y);
        string? row = inside && progress == 1 ? view.RowAt(p.Y - bounds.Top) : null;
        controller.Hover(inside, row, now);
        if (inside)
        {
            if (progress == 0 && !wasInside) tick = now;
            idle = now;
        }
        wasInside = inside;
        double dt = style.Reduced || !system.AnimationsEnabled ? 1 : (now - tick) / (t.Expand * t.Speeds[style.Speed]);
        tick = now;
        bool expand = inside || now - controller.Left < t.Leave;
        progress = Math.Clamp(progress + (expand ? dt : -dt), 0, 1);
        double target = now - idle > t.Delay ? style.Idle : 1;
        opacity += Math.Clamp(target - opacity, -dt, dt);
        double eased = progress * progress * (3 - 2 * progress);
        bounds = view.Bounds(work, eased);
        var interval = TimeSpan.FromMilliseconds(!inside && progress == 0 && opacity == target ? 100 : 10);
        if (timer.Interval != interval)
        {
            timer.Interval = interval;
            if (timer.IsRunning) timer.Start();
        }
        var badge = view.Bounds(work, 0);
        bool onBadge = p.X >= badge.Left && p.Y >= badge.Top && p.Y < badge.Bottom;
        preview.Update(controller, bounds, work, now, style.Preview && !onBadge);
        var frame = (bounds, group.Version, row, opacity);
        if (last == frame) return;
        view.Draw(hwnd, bounds, eased, opacity);
        last = frame;
        if (progress is 0 or 1) log.Write("frame", group.Current ?? "-", bounds, opacity, row ?? "-");
    }
}
