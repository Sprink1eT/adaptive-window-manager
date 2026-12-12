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
    private (DockSide, Rect, Rect, Rect, string?, Rect?)? lastPlace;
    private string? placeTargetId;
    private Rect? placeTargetRect;
    private bool rectsErrorLogged;
    private static string RectsPath => Path.Combine(Environment.GetFolderPath(
        Environment.SpecialFolder.LocalApplicationData), "AdaptiveWM", "debug", "dock-rects.json");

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
            ClearRects();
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
        var place = Place(group);
        bounds = view.Bounds(place, eased);
        // 分组旁模式下目标移动要尽快发现，空闲轮询收紧到 50 ms；屏幕边缘模式保持原 100 ms。
        var interval = TimeSpan.FromMilliseconds(!inside && progress == 0 && opacity == target
            ? (style.Anchor == 1 ? 50 : 100) : 10);
        if (timer.Interval != interval)
        {
            timer.Interval = interval;
            if (timer.IsRunning) timer.Start();
        }
        var badge = place.Capsule;
        bool onBadge = p.X >= badge.Left && p.Y >= badge.Top && p.Y < badge.Bottom;
        preview.Update(controller, bounds, work, now, style.Preview && !onBadge, place.Side);
        WriteRects(place);
        var frame = (bounds, group.Version, row, opacity);
        if (last == frame) return;
        view.Draw(hwnd, bounds, eased, opacity, place.Side);
        last = frame;
        if (progress is 0 or 1) log.Write("frame", group.Current ?? "-", bounds, opacity, row ?? "-");
    }

    // 跟随不用单独的事件钩子：现有计时器本来就每帧刷新前台成员，分组旁时多读一次目标可见边框，
    // 变化才重绘，拖动中自然连续跟随；空闲间隔 50 ms，远低于 300 ms 上限。
    private DockPlacementResult Place(StackGroup group)
    {
        (placeTargetId, placeTargetRect, string? unavailable) = TargetInfo(group);
        return DockPlacement.Compute(new DockPlaceInput(
            style.Anchor, placeTargetRect, unavailable, work, group.Members.Count,
            t.Px(t.SmallW), t.Px(t.SmallH), t.Width, t.Px(2 * t.Pad + group.Members.Count * t.Row),
            t.PreviewWidth, t.PreviewHeight, t.PreviewGap, t.PreviewGap));
    }

    private (string?, Rect?, string?) TargetInfo(StackGroup group)
    {
        var id = group.Current;
        if (id is null) return (null, null, "无目标");
        var target = windows[id];
        if (!target.Live) return (id, null, "拿不到目标矩形");
        if (Native.IsIconic(target.Handle)) return (id, null, "目标已最小化");
        if (Native.IsZoomed(target.Handle)) return (id, null, "目标已最大化");
        if (Native.DwmGetWindowAttribute(target.Handle, 9, out Rect rect,
                System.Runtime.InteropServices.Marshal.SizeOf<Rect>()) != 0)
            return (id, null, "拿不到目标矩形");
        var screen = Native.Monitor(Native.MonitorFromWindow(target.Handle, 2)).Screen;
        if (rect == screen) return (id, null, "目标全屏");
        return (id, rect, null);
    }

    private void WriteRects(DockPlacementResult place)
    {
        var key = (place.Side, place.Capsule, place.Panel, place.Preview, placeTargetId, placeTargetRect);
        if (key == lastPlace) return;
        static string R(Rect r) => $"[{r.Left},{r.Top},{r.Right},{r.Bottom}]";
        string json = $"{{\"pid\":{Environment.ProcessId},\"capsule\":{R(place.Capsule)},\"panel\":{R(place.Panel)},\"preview\":{R(place.Preview)}}}";
        try
        {
            string dir = Path.GetDirectoryName(RectsPath)!;
            Directory.CreateDirectory(dir);
            string tmp = Path.Combine(dir, $"dock-rects.json.tmp-{Environment.ProcessId}");
            File.WriteAllText(tmp, json);
            // driver 高频读 dock-rects.json 时 Move 可能撞共享冲突，重试几次；仍失败则不记 key，下个 tick 自动重试。
            for (int attempt = 0; ; attempt++)
            {
                try { File.Move(tmp, RectsPath, true); break; }
                catch (Exception) when (attempt < 3) { Thread.Sleep(5); }
            }
        }
        catch (Exception error)
        {
            if (!rectsErrorLogged)
            {
                rectsErrorLogged = true;
                log.Write("dock-rects-error", error);
            }
            return;
        }
        lastPlace = key;
        string sideText = place.Side switch { DockSide.Right => "右", DockSide.Left => "左", _ => "屏幕边缘" };
        log.Write("dock-place", placeTargetId ?? "-", placeTargetRect?.ToString() ?? "-", sideText,
            place.Reason, place.Capsule, place.Panel, place.Preview);
    }

    private void ClearRects()
    {
        if (lastPlace is null) return;
        lastPlace = null;
        try { File.Delete(RectsPath); }
        catch (Exception) { }
        log.Write("dock-rects-clear");
    }
}
