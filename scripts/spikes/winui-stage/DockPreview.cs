using System.Runtime.InteropServices;
using Windows.UI.Composition;
using Windows.UI.Composition.Desktop;

namespace WinUIStage;

internal sealed class DockPreview(DockTokens t, StackWindows windows, SpikeLog log) : IDisposable
{
    [StructLayout(LayoutKind.Sequential)]
    private struct Properties
    {
        internal uint Flags;
        internal Rect Destination, Source;
        internal byte Opacity;
        internal int Visible, ClientOnly;
    }

    [DllImport("dwmapi")] private static extern int DwmRegisterThumbnail(nint dest, nint src, out nint thumb);
    [DllImport("dwmapi")] private static extern int DwmQueryThumbnailSourceSize(nint thumb, out Point size);
    [DllImport("dwmapi")] private static extern int DwmUpdateThumbnailProperties(nint thumb, ref Properties data);
    [DllImport("dwmapi")] private static extern int DwmUnregisterThumbnail(nint thumb);

    private nint hwnd, thumbnail;
    private DesktopWindowTarget? surface;
    private SpriteVisual? accent;
    private CompositionColorBrush? brush;
    private Compositor? compositor;
    private Windows.System.DispatcherQueueController? queue;
    private Intent? current;
    private bool wasPrivate;
    private long since;
    private Rect area;
    private DockSide side, placedSide;

    internal void Update(StackController controller, Rect panel, Rect work, long now, bool enabled, DockSide side)
    {
        this.side = side;
        Intent? next = enabled && controller.Hovered is { } id ? controller.Click(id) : null;
        bool protect = next is { } row && windows[row.Id].Protected;
        if (next != current || protect != wasPrivate || area != panel || side != placedSide)
        {
            Dispose();
            current = next;
            wasPrivate = protect;
            since = now;
            area = panel;
            placedSide = side;
        }
        if (hwnd != 0 || current is not { } item || now - since < t.PreviewDelay) return;
        Target target = windows[item.Id];
        if (!controller.Valid(item) || !target.Verified)
        {
            log.Write("preview", item.Id, "skip stale");
            Dispose();
            return;
        }
        bool live = TryLive(protect, () => Open(target, work));
        if (!live) Icon(target, item.Id, work);
        Native.GetWindowRect(hwnd, out var rect);
        log.Write("preview", item.Id, protect ? "隐私跳过 icon" : live ? "success" : "unavailable icon", rect);
    }

    internal static bool TryLive(bool protect, Func<bool> open) => !protect && open();

    private Rect Place(int width, int height, Rect work)
    {
        // 预览向远离目标窗口的方向展开：右侧吸附时放在面板右侧，其余在面板左侧。
        int left;
        if (side == DockSide.Right)
        {
            left = area.Right + t.PreviewGap;
            if (left + width > work.Right) left = work.Right - width;
            left = Math.Max(work.Left, left);
        }
        else left = Math.Max(work.Left, area.Left - t.PreviewGap - width);
        int top = height >= work.Height ? work.Top : Math.Clamp(area.Top, work.Top, work.Bottom - height);
        return new(left, top, left + width, top + height);
    }

    private bool Open(Target target, Rect work)
    {
        hwnd = Native.CreateWindowEx(Native.Overlay | 8, "STATIC", "Preview", Native.Popup, 0, 0, 1, 1, 0, 0, 0, 0);
        if (!target.Verified || target.Protected ||
            DwmRegisterThumbnail(hwnd, target.Handle, out thumbnail) != 0 ||
            DwmQueryThumbnailSourceSize(thumbnail, out var size) != 0 || size.X <= 0 || size.Y <= 0)
            return false;
        double ratio = Math.Min(t.PreviewWidth / (double)size.X, t.PreviewHeight / (double)size.Y);
        var box = Place((int)Math.Round(size.X * ratio), (int)Math.Round(size.Y * ratio), work);
        var data = new Properties { Flags = 1 | 4 | 8, Destination = new(0, 0, box.Width, box.Height),
            Visible = 1, Opacity = 255 };
        if (!Native.SetLayeredWindowAttributes(hwnd, 0, 255, 2) ||
            !Native.SetWindowPos(hwnd, -1, box.Left, box.Top, box.Width, box.Height, Native.NoActivate) ||
            DwmUpdateThumbnailProperties(thumbnail, ref data) != 0 || target.Protected || !target.Live)
            return false;
        Native.ShowWindow(hwnd, 4);
        // 保留缩略图的原始比例，底部强调线交给合成器独立绘制。
        try
        {
            queue ??= CompositionInterop.EnsureDispatcherQueue();
            compositor ??= new Compositor();
            surface = CompositionInterop.Attach(compositor, hwnd);
            uint rgb = t.Color("accent_default");
            brush = compositor.CreateColorBrush(Windows.UI.Color.FromArgb(255, (byte)(rgb >> 16),
                (byte)(rgb >> 8), (byte)rgb));
            accent = compositor.CreateSpriteVisual();
            accent.Size = new(box.Width, t.Px(2));
            accent.Offset = new(0, box.Height - accent.Size.Y, 0);
            accent.Brush = brush;
            surface.Root = accent;
        }
        catch (Exception) { log.Write("preview-accent", "unavailable"); }
        return true;
    }

    private void Icon(Target target, string id, Rect work)
    {
        Release();
        int side = t.Px(t.SmallH);
        var box = Place(side, side, work);
        hwnd = Native.CreateWindowEx(Native.Overlay | 8, "STATIC", "Badge", Native.Popup, 0, 0, 1, 1, 0, 0, 0, 0);
        using var canvas = new StageSurface(side, side);
        canvas.Clear(t.Color("flyout"));
        int icon = t.Shape("xl");
        canvas.Icon(target.Icon, (side - icon) / 2, (side - icon) / 2, icon, id, t.Color("accent_default"));
        canvas.Finish(t.Shape("md"), 1);
        canvas.Submit(hwnd, box, 255);
        Native.ShowWindow(hwnd, 4);
    }

    private void Release()
    {
        if (surface != null) surface.Root = null;
        accent?.Dispose();
        brush?.Dispose();
        surface?.Dispose();
        accent = null;
        brush = null;
        surface = null;
        if (thumbnail != 0)
        {
            log.Write("release", current!.Value.Id, DwmUnregisterThumbnail(thumbnail));
            thumbnail = 0;
        }
        if (hwnd != 0) Native.DestroyWindow(hwnd);
        hwnd = 0;
    }

    internal void Shutdown()
    {
        Dispose();
        compositor?.Dispose();
        GC.KeepAlive(queue);
    }

    public void Dispose()
    {
        Release();
        current = null;
    }
}
