namespace WinUIStage;

internal sealed unsafe partial class StageSurface
{
    internal void Text(string text, Rect box, int size, uint rgb, bool center = false, bool strong = false)
    {
        var font = Native.CreateFont(-size, 0, 0, 0, strong ? 600 : 400, 0, 0, 0, 1, 0, 0, 4, 0, "Microsoft YaHei UI");
        var old = Native.SelectObject(dc, font);
        Native.SetBkMode(dc, 1);
        Native.SetTextColor(dc, (rgb & 255) << 16 | (rgb & 0xff00) | (rgb >> 16 & 255));
        Native.DrawText(dc, text, text.Length, ref box, 0x824 | (center ? 1u : 0));
        Native.SelectObject(dc, old);
        Native.DeleteObject(font);
    }

    internal void Icon(nint icon, int x, int y, int size, string id, uint color)
    {
        if (icon != 0 && Native.DrawIconEx(dc, x, y, icon, size, size, 0, 0, 3)) return;
        Round(x, y, size, size, size / 3, color);
        Text(id, new(x, y, x + size, y + size), size * 2 / 3, Tokens.IconText, true, true);
    }

    internal void Round(int x, int y, int w, int h, int radius, uint color)
    {
        int r = Math.Min(Math.Min(w, h) / 2, radius);
        for (int i = 0; i < h; i++)
        {
            double d = Math.Max(0, r - Math.Min(i, h - 1 - i) - .5);
            int inset = (int)Math.Round(r - Math.Sqrt(r * r - d * d));
            Fill(x + inset, y + i, w - inset * 2, 1, color);
        }
    }

    internal void FadeBadge(int start, uint fill, double progress)
    {
        Native.GdiFlush();
        for (int y = 0; y < Height; y++)
            for (int x = start; x < Width; x++)
            {
                ref uint pixel = ref ((uint*)bits)[y * Width + x];
                pixel = DockTokens.Mix(pixel, fill, Math.Min(1, progress * 2));
            }
    }

    internal void FadeBadgeLeft(int end, uint fill, double progress)
    {
        Native.GdiFlush();
        int limit = Math.Min(end, Width);
        for (int y = 0; y < Height; y++)
            for (int x = 0; x < limit; x++)
            {
                ref uint pixel = ref ((uint*)bits)[y * Width + x];
                pixel = DockTokens.Mix(pixel, fill, Math.Min(1, progress * 2));
            }
    }

    internal void Finish(int radius, double opacity)
    {
        // GDI 字形写入时清掉 alpha。统一恢复内部像素，并把圆角外部归零用于跨进程穿透。
        Native.GdiFlush();
        int r = Math.Min(Math.Min(Width, Height) / 2, radius);
        for (int y = 0; y < Height; y++)
        {
            double dy = Math.Max(0, r - Math.Min(y, Height - 1 - y) - .5);
            for (int x = 0; x < Width; x++)
            {
                double dx = Math.Max(0, r - Math.Min(x, Width - 1 - x) - .5);
                double edge = dx == 0 || dy == 0 ? 1 : Math.Clamp(r + .5 - Math.Sqrt(dx * dx + dy * dy), 0, 1);
                ref uint pixel = ref ((uint*)bits)[y * Width + x];
                pixel = Tokens.Ink((int)(pixel >> 16 & 255), (int)(pixel >> 8 & 255), (int)(pixel & 255),
                    (int)(255 * opacity * edge));
            }
        }
    }
}
