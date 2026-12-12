namespace WinUIStage;

internal sealed class DockView(DockTokens t, StackController controller, AppearanceSettings style, StackWindows windows)
{
    private readonly StackGroup group = controller.Group;
    private int Pad => t.Px(t.Pad);
    private uint Accent => t.Color("accent_default");

    internal Rect Bounds(Rect work, double progress)
    {
        int width = (int)Math.Round(t.Px(t.SmallW) * (1 - progress) + t.Width * progress);
        int full = t.Px(2 * t.Pad + group.Members.Count * t.Row);
        int height = (int)Math.Round(t.Px(t.SmallH) * (1 - progress) + full * progress);
        int top = work.Top + work.Height / 2 - height / 2;
        return new(work.Right - width, top, work.Right, top + height);
    }

    internal string? RowAt(int y)
    {
        for (int i = 0; i < group.Members.Count; ++i)
            if (y >= t.Px(t.Pad + i * t.Row) && y < t.Px(t.Pad + (i + 1) * t.Row)) return group.Members[i];
        return null;
    }

    internal void Draw(nint hwnd, Rect box, double openness, double alpha)
    {
        using var canvas = new StageSurface(box.Width, box.Height);
        int radius = (int)Math.Round((1 - openness) * t.Px(t.SmallW) / 2 + openness * t.Shape("lg"));
        uint fill = style.Light ? DockTokens.Paper : t.Color("flyout");
        uint text = style.Light ? DockTokens.Ink : t.Color("text");
        // 分层位图不能直接取系统背板。实材质由设置窗口显示，坞使用同色系底色。
        if (style.Material != 0) fill = DockTokens.Mix(fill, Accent, style.Material == 1 ? .06 : .14);
        canvas.Clear(DockTokens.Mix(fill, text, .18));
        canvas.Round(1, 1, box.Width - 2, box.Height - 2, radius - 1, fill);
        if (openness > 0)
            for (int i = 0; i < group.Members.Count; ++i)
                DrawRow(canvas, i, fill, text, openness);
        if (openness < .5)
        {
            string id = group.Current ?? group.Members[0];
            int icon = t.Shape("xl");
            int top = (box.Height - t.Px(t.SmallH)) / 2;
            int start = box.Width - t.Px(t.SmallW);
            canvas.Icon(windows[id].Icon, start + (t.Px(t.SmallW) - icon) / 2, top + Pad, icon, id, Accent);
            canvas.Text(group.Members.Count.ToString(), new(start, top + Pad + icon, box.Width, box.Height - top - Pad / 2),
                t.Size("caption"), text, true, true);
        }

        if (openness < .5) canvas.FadeBadge(box.Width - t.Px(t.SmallW), fill, openness);
        canvas.Finish(radius, alpha);
        canvas.Submit(hwnd, box, 255);
    }

    private void DrawRow(StageSurface canvas, int i, uint fill, uint text, double openness)
    {
        var id = group.Members[i];
        bool active = group.Current == id;
        int top = t.Px(t.Pad + i * t.Row);
        int center = t.Px(t.Pad + i * t.Row + t.Row / 2);
        int icon = t.Shape("xl");
        int edge = canvas.Width - Pad;
        if (openness < .5) edge -= t.Px(t.SmallW);
        var bg = active ? DockTokens.Mix(fill, Accent, .24) : fill;
        if (controller.Hovered == id)
            bg = DockTokens.Mix(bg, style.Light ? DockTokens.LightHover : t.Color("subtle_hover"));
        canvas.Round(Pad, top, edge - Pad, t.Px(t.Row), t.Shape("sm"), bg);
        if (active) canvas.Round(Pad, center - Pad, t.Shape("xs"), Pad * 2, Pad, Accent);
        double delay = Math.Min(t.Cap, t.Stagger * i) / (double)t.Expand;
        double at = Math.Clamp((openness - delay) / (1 - delay), 0, 1);
        int x = Pad + t.Shape("md") + (int)((1 - at) * icon);
        if (x + icon > edge || center + icon / 2 > canvas.Height - Pad) return;
        canvas.Icon(windows[id].Icon, x, center - icon / 2, icon, id, Accent);
        canvas.Text($"窗口 {id}", new(x + icon + t.Shape("md"), top, edge, top + t.Px(t.Row)),
            t.Size("body"), text, false, active);
        if ((active || windows[id].Protected) && edge > t.Width - 3 * Pad)
            canvas.Text(windows[id].Protected ? "受保护" : "当前", new(edge - 6 * Pad, top, edge, top + t.Px(t.Row)),
                t.Size("caption"), DockTokens.Mix(bg, text, .72), true);
    }
}
