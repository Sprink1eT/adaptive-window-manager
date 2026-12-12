using System.Runtime.InteropServices;
using Windows.System;
using Windows.UI.Composition;
using Windows.UI.Composition.Desktop;
using WinRT;

namespace WinUIStage;

internal static unsafe class CompositionInterop
{
    private static readonly Guid DesktopInterop = new("29E691FA-4567-4DCA-B319-D0F207EB6807");

    [StructLayout(LayoutKind.Sequential)]
    private record struct QueueOptions(int Size, int ThreadType, int ApartmentType);

    [DllImport("coremessaging.dll")]
    private static extern int CreateDispatcherQueueController(QueueOptions options, out nint controller);

    internal static DispatcherQueueController? EnsureDispatcherQueue()
    {
        if (DispatcherQueue.GetForCurrentThread() is not null) return null;

        // Windows.UI.Composition 需要 Windows.System 的队列。它与 WinUI 的队列共享同一 Win32 消息循环。
        Marshal.ThrowExceptionForHR(CreateDispatcherQueueController(new QueueOptions(sizeof(QueueOptions), 2, 0), out nint raw));
        try { return MarshalInspectable<DispatcherQueueController>.FromAbi(raw); }
        finally { Marshal.Release(raw); }
    }

    internal static DesktopWindowTarget Attach(Compositor compositor, nint window)
    {
        Guid iid = DesktopInterop;
        nint abi = ((IWinRTObject)compositor).NativeObject.ThisPtr;
        Marshal.ThrowExceptionForHR(Marshal.QueryInterface(abi, in iid, out nint interop));
        try
        {
            // ICompositorDesktopInterop 派生自 IUnknown，第一个槽是 CreateDesktopWindowTarget。
            var attach = (delegate* unmanaged[Stdcall]<nint, nint, int, nint*, int>)(*(nint**)interop)[3];
            nint raw = 0;
            Marshal.ThrowExceptionForHR(attach(interop, window, 1, &raw));
            try { return MarshalInspectable<DesktopWindowTarget>.FromAbi(raw); }
            finally { Marshal.Release(raw); }
        }
        finally
        {
            Marshal.Release(interop);
            GC.KeepAlive(compositor);
        }
    }
}
