using System.Runtime.InteropServices;

namespace WinUIStage;

// 快速切前台时输入队列重连可能漏投 WM_MOUSEWHEEL。仅在坞内临时接收滚轮，
// 只截获已经成功排入自有窗口的滚轮。其余消息直接传递，不记录桌面输入。
internal sealed class DockWheel(nint hwnd, SpikeLog log) : IDisposable
{
    internal const uint Step = 0x8123;
    private delegate nint MouseProc(int code, nuint message, nint data);
    [DllImport("user32", EntryPoint = "SetWindowsHookExW")]
    private static extern nint Install(int type, MouseProc callback, nint module, uint thread);
    [DllImport("user32")] private static extern bool UnhookWindowsHookEx(nint hook);
    [DllImport("user32")] private static extern nint CallNextHookEx(nint hook, int code, nuint message, nint data);
    private MouseProc? callback;
    private nint hook;
    private bool wanted;

    internal void Listen(bool enabled)
    {
        if (enabled == wanted) return;
        wanted = enabled;
        if (!enabled) { Dispose(); return; }
        callback ??= Wheel;
        hook = Install(14, callback, 0, 0);
        if (hook == 0) log.Write("wheel", "native messages only");
    }

    private unsafe nint Wheel(int code, nuint msg, nint data)
    {
        if (code == 0 && msg == 0x20a && wanted && Native.WindowFromPoint(*(Point*)data) == hwnd &&
            Native.PostMessage(hwnd, Step, *(uint*)(data + 8), 0))
            return 1;
        return CallNextHookEx(hook, code, msg, data);
    }

    public void Dispose()
    {
        wanted = false;
        if (hook != 0 && UnhookWindowsHookEx(hook)) hook = 0;
        GC.KeepAlive(callback);
    }
}
