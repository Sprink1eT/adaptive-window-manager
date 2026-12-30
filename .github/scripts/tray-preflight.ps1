$ErrorActionPreference = 'Stop'

# 沿用 #250 的交互桌面判据，只读窗口站、线程桌面与输入桌面名称。
function Test-InteractiveDesktop {
    if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or -not [Environment]::UserInteractive -or
        [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { return $false }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class AcceptanceDesktop {
    [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll")] public static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool GetUserObjectInformation(
        IntPtr obj, int index, StringBuilder value, int len, out uint used);
    public static string Name(IntPtr handle) {
        var text = new StringBuilder(128);
        uint used;
        return GetUserObjectInformation(handle, 2, text, 256, out used) ? text.ToString() : "";
    }
}
'@
    $desktop = [AcceptanceDesktop]::OpenInputDesktop(0, $false, 1)
    if ($desktop -eq [IntPtr]::Zero) { return $false }
    try {
        $threadDesktop = [AcceptanceDesktop]::GetThreadDesktop([AcceptanceDesktop]::GetCurrentThreadId())
        return [AcceptanceDesktop]::Name([AcceptanceDesktop]::GetProcessWindowStation()) -ceq 'WinSta0' -and
            [AcceptanceDesktop]::Name($threadDesktop) -ceq 'Default' -and
            [AcceptanceDesktop]::Name($desktop) -ceq 'Default'
    } finally {
        $null = [AcceptanceDesktop]::CloseDesktop($desktop)
    }
}

if (-not (Test-InteractiveDesktop)) { throw 'UNTESTED: no interactive desktop' }
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class TrayHost {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  public static extern IntPtr FindWindow(string type, string title);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string type, string title);
}
'@
$shell = [TrayHost]::FindWindow('Shell_TrayWnd',$null)
$tray = $shell -ne 0 -and [TrayHost]::FindWindowEx($shell,0,'TrayNotifyWnd',$null) -ne 0
$wv = Test-Path "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe"
Write-Output "interactive=PASS explorer=$($shell -ne 0) notification_area=$tray webview2_machine=$wv"
if (!$tray -or !$wv) { throw 'UNTESTED: shell or WebView2 unavailable' }
