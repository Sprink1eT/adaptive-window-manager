using System.ComponentModel;
using System.Runtime.InteropServices;

namespace WinUIStage;

internal interface IStageSurface : IDisposable
{
    int Width { get; }
    int Height { get; }
    void Clear(uint color);
    void Fill(int x, int y, int width, int height, uint color);
    void Line(Point from, Point to, int thickness, uint color);
    void Submit(nint window, Rect screen, byte opacity);
}

internal sealed unsafe partial class StageSurface : IStageSurface
{
    private readonly nint dc, bitmap, oldBitmap, bits;
    public int Width { get; }
    public int Height { get; }

    internal StageSurface(int width, int height)
    {
        Width = width;
        Height = height;
        dc = Native.CreateCompatibleDC(0);
        if (dc == 0) throw new Win32Exception();
        var info = new BitmapInfo { HeaderSize = 40, Width = width, Height = -height, Planes = 1, Bits = 32 };
        bitmap = Native.CreateDIBSection(dc, ref info, 0, out bits, 0, 0);
        oldBitmap = bitmap == 0 ? 0 : Native.SelectObject(dc, bitmap);
        if (oldBitmap == 0 || oldBitmap == -1)
        {
            Dispose();
            throw new Win32Exception();
        }
    }

    public void Clear(uint color) => new Span<uint>((void*)bits, Width * Height).Fill(color);

    public void Fill(int x, int y, int width, int height, uint color)
    {
        int left = Math.Max(0, x);
        int right = Math.Min(Width, x + width);
        int bottom = Math.Min(Height, y + height);
        if (right <= left) return;
        for (int row = Math.Max(0, y); row < bottom; row++)
            new Span<uint>((uint*)bits + row * Width + left, right - left).Fill(color);
    }

    public void Line(Point from, Point to, int thickness, uint color)
    {
        int x = from.X, y = from.Y;
        int dx = Math.Abs(to.X - x), dy = -Math.Abs(to.Y - y);
        int sx = x < to.X ? 1 : -1, sy = y < to.Y ? 1 : -1;
        int error = dx + dy;
        while (true)
        {
            Fill(x, y, thickness, thickness, color);
            if (x == to.X && y == to.Y) break;
            int twice = 2 * error;
            if (twice >= dy) { error += dy; x += sx; }
            if (twice <= dx) { error += dx; y += sy; }
        }
    }

    public void Submit(nint window, Rect screen, byte opacity)
    {
        var pos = new Point(screen.Left, screen.Top);
        var size = new Point(Width, Height);
        var src = new Point(0, 0);
        var blend = new Blend(0, 0, opacity, 1);
        if (!Native.UpdateLayeredWindow(window, 0, ref pos, ref size, dc, ref src, 0, ref blend, 2))
            throw new Win32Exception(Marshal.GetLastPInvokeError());
    }

    public void Dispose()
    {
        if (oldBitmap != 0 && oldBitmap != -1) Native.SelectObject(dc, oldBitmap);
        if (bitmap != 0) Native.DeleteObject(bitmap);
        Native.DeleteDC(dc);
    }
}
