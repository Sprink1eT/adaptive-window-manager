# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和独立的验证入口各用一个进程。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/364-window-try-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '^AWM364[a-f0-9]{32}$') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Target364 {
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr obj,int index,StringBuilder value,int len,out uint used);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr level);
    static string Name(IntPtr h) {
        var text=new StringBuilder(128);
        return GetUserObjectInformation(h,2,text,256,out _) ? text.ToString() : "";
    }
    public static bool Isolated(string expected) {
        var input=OpenInputDesktop(0,false,1);
        if(input==IntPtr.Zero) return false;
        try { return Name(GetProcessWindowStation())=="WinSta0" && Name(GetThreadDesktop(GetCurrentThreadId()))==expected && Name(input)==expected; }
        finally { CloseDesktop(input); }
    }

    // 托管机可能默认高完整性。仅降低本进程的完整性，不触碰其他进程或修改产品的权限检查。
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr p,uint access,out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token,int kind,IntPtr buf,int size,out int used);
    [DllImport("advapi32.dll")] static extern bool SetTokenInformation(IntPtr token,int kind,IntPtr buf,int size);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthority(IntPtr sid,uint index);
    public static bool Medium() {
        const int level=25, medium=8192, high=12288;
        if(!OpenProcessToken(GetCurrentProcess(),0x88,out var token)) return false;
        var label=Marshal.AllocHGlobal(128);
        try {
            if(!GetTokenInformation(token,level,label,128,out int size)) return false;
            var rid=GetSidSubAuthority(Marshal.ReadIntPtr(label),0);
            if(Marshal.ReadInt32(rid)==medium) return true;
            if(Marshal.ReadInt32(rid)!=high) return false;
            Marshal.WriteInt32(rid,medium);
            return SetTokenInformation(token,level,label,size) && GetTokenInformation(token,level,label,128,out _)
                && Marshal.ReadInt32(GetSidSubAuthority(Marshal.ReadIntPtr(label),0))==medium;
        } finally { Marshal.FreeHGlobal(label); CloseHandle(token); }
    }
}
'@
if (![Target364]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (![Target364]::Medium()) { exit 103 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target364]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }
$form = [Windows.Forms.Form]::new()
$child = $null
try {
    $form.StartPosition = 'Manual'
    $form.FormBorderStyle = 'Sizable'
    $form.Bounds = [Drawing.Rectangle]::new(70, 70, 360, 300)
    $form.Show()
    $form.Activate()
    [Windows.Forms.Application]::DoEvents()
    if ([Target364]::GetForegroundWindow() -ne $form.Handle) { exit 105 }
    $info = [Diagnostics.ProcessStartInfo]::new("$env:RUNNER_TEMP/awm-364-build/debug/examples/window_try.exe")
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $info.Environment['AWM_TEST_PID'] = [string]$PID
    $info.Environment['AWM_TEST_HWND'] = [string]$form.Handle.ToInt64()
    $info.Environment['TEMP'] = $info.Environment['TMP'] = $env:LOCALAPPDATA
    $child = [Diagnostics.Process]::Start($info)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!$child.HasExited) {
        if ($timer.Elapsed.TotalSeconds -gt 30) { exit 106 }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(8)
    }
    if ($form.IsDisposed -or [Target364]::GetForegroundWindow() -ne $form.Handle) { exit 107 }
    exit $child.ExitCode
} finally {
    if ($null -ne $child) {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(5000) }
        $child.Dispose()
    }
    $form.Dispose()
}
