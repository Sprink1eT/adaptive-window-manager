using System.Runtime.InteropServices;

namespace WinUIStage;

[StructLayout(LayoutKind.Sequential)]
internal record struct Point(int X, int Y);

[StructLayout(LayoutKind.Sequential)]
internal record struct Rect(int Left, int Top, int Right, int Bottom)
{
    internal int Width => Right - Left;
    internal int Height => Bottom - Top;
    public override readonly string ToString() => $"{Left},{Top},{Right},{Bottom}";
}

[StructLayout(LayoutKind.Sequential)]
internal struct Placement
{
    internal uint Length, Flags, ShowCmd;
    internal Point Min, Max;
    internal Rect Normal;
}

[StructLayout(LayoutKind.Sequential)]
internal struct MonitorInfo
{
    internal uint Length;
    internal Rect Screen, Work;
    internal uint Flags;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NotifyIcon
{
    internal uint Size;
    internal nint Window;
    internal uint Id, Flags, Callback;
    internal nint Icon;
    internal fixed char Tip[128];
    internal uint State, StateMask;
    internal fixed char Info[256];
    internal uint Version;
    internal fixed char InfoTitle[64];
    internal uint InfoFlags;
    internal Guid Guid;
    internal nint BalloonIcon;
}

[StructLayout(LayoutKind.Sequential)]
internal struct BitmapInfo
{
    internal uint HeaderSize;
    internal int Width, Height;
    internal ushort Planes, Bits;
    internal uint Compression, Size;
    internal int XPels, YPels;
    internal uint Colors, Important;
}

[StructLayout(LayoutKind.Sequential, Pack = 1)]
internal record struct Blend(byte Operation, byte Flags, byte Alpha, byte Format);

internal static partial class Native
{
    internal const uint Hotkey = 0x0312, Tray = 0x8001, Settings = 0x8002, Exit = 0x8003, CloseSettings = 0x8004;
    internal const uint NoActivate = 0x10, NoZOrder = 0x4, NoSize = 1, NoMove = 2, NoOwnerZOrder = 0x200;
    internal const int Popup = unchecked((int)0x80000000);
    internal const int Overlay = 0x80000 | 0x20 | 0x08000000 | 0x80;
    internal const int CompositionOverlay = 0x00200000 | Overlay | 0x8;
    internal delegate nint WindowProc(nint window, uint message, nuint wParam, nint lParam);

    [DllImport("user32")] internal static extern bool SetProcessDpiAwarenessContext(nint context);
    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    internal static extern nint CreateWindowEx(int ex, string cls, string name, int style, int x, int y,
        int width, int height, nint parent, nint menu, nint instance, nint parameter);
    [DllImport("user32")] internal static extern bool DestroyWindow(nint window);
    [DllImport("user32", EntryPoint = "SetWindowLongPtrW", SetLastError = true)]
    internal static extern nint SetWindowProc(nint window, int index, WindowProc proc);
    [DllImport("user32", EntryPoint = "CallWindowProcW")]
    internal static extern nint CallWindowProc(nint proc, nint window, uint message, nuint wParam, nint lParam);
    [DllImport("user32")] internal static extern bool RegisterHotKey(nint window, int id, uint mods, uint key);
    [DllImport("user32")] internal static extern bool UnregisterHotKey(nint window, int id);
    [DllImport("user32")] internal static extern nint GetForegroundWindow();
    [DllImport("user32")] internal static extern bool SetForegroundWindow(nint window);
    [DllImport("user32")] internal static extern bool AllowSetForegroundWindow(uint pid);
    [DllImport("user32")] internal static extern nint GetShellWindow();
    [DllImport("user32")] internal static extern nint GetDesktopWindow();
    [DllImport("user32")] internal static extern bool IsIconic(nint window);
    [DllImport("user32")] internal static extern bool IsZoomed(nint window);
    [DllImport("user32")] internal static extern bool IsWindowVisible(nint window);
    [DllImport("user32")] internal static extern bool ShowWindow(nint window, int command);
    [DllImport("user32", SetLastError = true)]
    internal static extern bool SetLayeredWindowAttributes(nint window, uint colorKey, byte opacity, uint flags);
    [DllImport("user32", SetLastError = true)]
    internal static extern bool SetWindowPos(nint window, nint after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32")] internal static extern bool GetWindowRect(nint window, out Rect rect);
    [DllImport("user32")] internal static extern bool GetWindowPlacement(nint window, ref Placement placement);
    [DllImport("user32", SetLastError = true)]
    internal static extern bool SetWindowPlacement(nint window, ref Placement placement);
    [DllImport("user32")] internal static extern uint GetWindowThreadProcessId(nint window, out uint pid);
    [DllImport("user32", CharSet = CharSet.Unicode)]
    internal static extern unsafe int GetClassName(nint window, char* chars, int size);
    [DllImport("user32")] internal static extern nint MonitorFromWindow(nint window, uint flags);
    [DllImport("user32")] internal static extern nint MonitorFromPoint(Point point, uint flags);
    [DllImport("user32", EntryPoint = "GetMonitorInfoW")]
    internal static extern bool GetMonitorInfo(nint monitor, ref MonitorInfo info);
    [DllImport("dwmapi")] internal static extern int DwmGetWindowAttribute(nint window, uint attr, out Rect value, int size);
    [DllImport("dwmapi")] internal static extern int DwmFlush();
    [DllImport("user32", EntryPoint = "LoadIconW")] internal static extern nint LoadIcon(nint instance, nint resource);
    [DllImport("shell32", EntryPoint = "Shell_NotifyIconW")]
    internal static extern bool ShellNotifyIcon(uint message, ref NotifyIcon icon);
    [DllImport("user32")] internal static extern bool GetCursorPos(out Point point);
    [DllImport("user32")] internal static extern nint CreatePopupMenu();
    [DllImport("user32", CharSet = CharSet.Unicode)]
    internal static extern bool AppendMenu(nint menu, uint flags, nuint id, string text);
    [DllImport("user32")]
    internal static extern uint TrackPopupMenu(nint menu, uint flags, int x, int y, int reserved, nint owner, nint rect);
    [DllImport("user32")] internal static extern bool DestroyMenu(nint menu);
    [DllImport("user32")] internal static extern bool PostMessage(nint window, uint message, nuint wParam, nint lParam);
    [DllImport("gdi32")] internal static extern nint CreateCompatibleDC(nint dc);
    [DllImport("gdi32")]
    internal static extern nint CreateDIBSection(nint dc, ref BitmapInfo info, uint usage, out nint bits,
        nint section, uint offset);
    [DllImport("gdi32")] internal static extern nint SelectObject(nint dc, nint obj);
    [DllImport("gdi32")] internal static extern bool DeleteObject(nint obj);
    [DllImport("gdi32")] internal static extern bool DeleteDC(nint dc);
    [DllImport("user32", SetLastError = true)]
    internal static extern bool UpdateLayeredWindow(nint window, nint dst, ref Point position, ref Point size,
        nint src, ref Point source, uint colorKey, ref Blend blend, uint flags);

    internal static MonitorInfo Monitor(nint monitor)
    {
        var info = new MonitorInfo { Length = (uint)Marshal.SizeOf<MonitorInfo>() };
        if (!GetMonitorInfo(monitor, ref info))
            throw new InvalidOperationException("GetMonitorInfo");
        return info;
    }

    internal static unsafe string WindowClass(nint window)
    {
        char* text = stackalloc char[256];
        return new string(text, 0, GetClassName(window, text, 256));
    }
}
