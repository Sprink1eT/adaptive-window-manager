# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和独立的验证入口各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/404-isolated-trial-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM404[a-f0-9]{32}\z') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Target404 {
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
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

    // 只有启动器可以降低自身完整性。新靶窗进程只读核验出生时已为中完整性。
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr p,uint access,out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token,int kind,IntPtr buf,int size,out int used);
    [DllImport("advapi32.dll")] static extern bool SetTokenInformation(IntPtr token,int kind,IntPtr buf,int size);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthority(IntPtr sid,uint index);
    public static bool Medium(bool launcher) {
        const int level=25, medium=8192, high=12288;
        if(!OpenProcessToken(GetCurrentProcess(),launcher ? 0x88u : 0x08u,out var token)) return false;
        var label=Marshal.AllocHGlobal(128);
        try {
            if(!GetTokenInformation(token,level,label,128,out int size)) return false;
            var rid=GetSidSubAuthority(Marshal.ReadIntPtr(label),0);
            if(Marshal.ReadInt32(rid)==medium) return true;
            if(!launcher || Marshal.ReadInt32(rid)!=high) return false;
            Marshal.WriteInt32(rid,medium);
            return SetTokenInformation(token,level,label,size) && GetTokenInformation(token,level,label,128,out _)
                && Marshal.ReadInt32(GetSidSubAuthority(Marshal.ReadIntPtr(label),0))==medium;
        } finally { Marshal.FreeHGlobal(label); CloseHandle(token); }
    }
}
'@
if (![Target404]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target404]::Medium($true)) { exit 103 }
    # 启动器不创建任何窗口。新进程继承中完整性及私有桌面，仅通过私有管道确认其 PID。
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $PSHOME 'pwsh.exe'))
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    foreach ($arg in '-STA','-NoProfile','-NonInteractive','-File',$PSCommandPath,'-BlankTarget') {
        $start.ArgumentList.Add($arg)
    }
    $target = [Diagnostics.Process]::Start($start)
    try {
        $target.StandardInput.WriteLine([string]$target.Id)
        $target.StandardInput.Close()
        if (!$target.WaitForExit(38000)) { exit 108 }
        exit $target.ExitCode
    } finally {
        if (!$target.HasExited) { $target.Kill($true); $null = $target.WaitForExit(5000) }
        $target.Dispose()
    }
}
if ([Console]::ReadLine() -cne [string]$PID -or ![Target404]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target404]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }
$child = $null
$form = [Windows.Forms.Form]::new()
try {
    $form.StartPosition = 'Manual'
    $form.FormBorderStyle = 'Sizable'
    # 初始外框居中稍偏左。是否真的能区分两种建议由产品代码按实测 DWM 框先验。
    $area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    $form.Bounds = [Drawing.Rectangle]::new(
        $area.X + [int][Math]::Floor($area.Width * 0.32), $area.Y + [int][Math]::Floor($area.Height * 0.08),
        [int][Math]::Floor($area.Width * 0.28), [int][Math]::Floor($area.Height * 0.84))
    $form.Show()
    $form.Activate()
    [Windows.Forms.Application]::DoEvents()
    $original = $form.Bounds
    $handle = $form.Handle
    if (![Target404]::Isolated($env:AWM_TEST_DESKTOP) -or [Target404]::GetForegroundWindow() -ne $handle) { exit 105 }
    $info = [Diagnostics.ProcessStartInfo]::new("$env:RUNNER_TEMP/awm-404-build/debug/examples/window_memory.exe")
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $info.Environment['AWM_TEST_PID'] = [string]$PID
    $info.Environment['AWM_TEST_TID'] = [string][Target404]::GetCurrentThreadId()
    $info.Environment['AWM_TEST_HWND'] = [string]$handle.ToInt64()
    $info.Environment['TEMP'] = $info.Environment['TMP'] = $env:LOCALAPPDATA
    $child = [Diagnostics.Process]::Start($info)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!$child.HasExited) {
        if ($timer.Elapsed.TotalSeconds -gt 30) { exit 106 }
        [Windows.Forms.Application]::DoEvents()
        if ($form.IsDisposed -or !$form.IsHandleCreated -or $form.Handle -ne $handle -or
            ![Target404]::Isolated($env:AWM_TEST_DESKTOP) -or [Target404]::GetForegroundWindow() -ne $handle) { exit 110 }
        [Threading.Thread]::Sleep(8)
    }
    if ($child.ExitCode -ne 0) { exit $child.ExitCode }
    [Windows.Forms.Application]::DoEvents()
    if ($form.IsDisposed -or !$form.IsHandleCreated -or $form.Handle -ne $handle -or $form.Bounds -ne $original -or
        ![Target404]::Isolated($env:AWM_TEST_DESKTOP) -or [Target404]::GetForegroundWindow() -ne $handle) { exit 107 }
    exit 0
} finally {
    if ($null -ne $child) {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(5000) }
        $child.Dispose()
    }
    $form.Dispose()
}
