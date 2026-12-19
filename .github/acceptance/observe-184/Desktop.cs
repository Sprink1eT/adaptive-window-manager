using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;

public static class Awm184HostedPlatform
{
    [DllImport("user32.dll")] private static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] private static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll")] private static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] private static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool GetUserObjectInformation(IntPtr handle, int index, StringBuilder name, uint length, out uint needed);

    private static string Name(IntPtr handle)
    {
        var name = new StringBuilder(128);
        uint needed;
        return GetUserObjectInformation(handle, 2, name, (uint)name.Capacity * 2, out needed)
            ? name.ToString() : "";
    }

    public static bool IsInteractiveDesktop()
    {
        IntPtr input = OpenInputDesktop(0, false, 1);
        if (input == IntPtr.Zero) return false;
        bool verified;
        try
        {
            verified = Name(GetProcessWindowStation()) == "WinSta0"
                && Name(GetThreadDesktop(GetCurrentThreadId())) == "Default"
                && Name(input) == "Default";
        }
        finally
        {
            if (!CloseDesktop(input)) throw new InvalidOperationException("desktop_close");
        }
        return verified;
    }
}
