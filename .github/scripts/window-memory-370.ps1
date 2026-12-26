# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和独立的验证入口各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/370-smart-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '^AWM370[a-f0-9]{32}$') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Target370 {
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
if (![Target370]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target370]::Medium($true)) { exit 103 }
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
        if (!$target.WaitForExit(60000)) { exit 108 }
        exit $target.ExitCode
    } finally {
        if (!$target.HasExited) { $target.Kill($true); $null = $target.WaitForExit(5000) }
        $target.Dispose()
    }
}
if ([Console]::ReadLine() -cne [string]$PID -or ![Target370]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target370]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }
function New-BlankWindow([Drawing.Rectangle]$bounds) {
    $form = [Windows.Forms.Form]::new()
    $form.StartPosition = 'Manual'
    $form.FormBorderStyle = 'Sizable'
    $form.Bounds = $bounds
    $form.Show()
    $form.Activate()
    [Windows.Forms.Application]::DoEvents()
    return $form
}
$child = $a = $b = $c = $null
try {
    $a = New-BlankWindow ([Drawing.Rectangle]::new(160, 145, 360, 300))
    $originalA = $a.Bounds
    if ([Target370]::GetForegroundWindow() -ne $a.Handle) { exit 105 }
    $info = [Diagnostics.ProcessStartInfo]::new("$env:RUNNER_TEMP/awm-370-build/debug/examples/window_memory.exe")
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $info.Environment['AWM_TEST_PID'] = [string]$PID
    $info.Environment['AWM_TEST_HWND'] = [string]$a.Handle.ToInt64()
    $info.Environment['TEMP'] = $info.Environment['TMP'] = $env:LOCALAPPDATA
    $signal = Join-Path $env:LOCALAPPDATA 'create-b'
    $ready = Join-Path $env:LOCALAPPDATA 'b-ready'
    $paused = Join-Path $env:LOCALAPPDATA 'create-c'
    $pausedReady = Join-Path $env:LOCALAPPDATA 'c-ready'
    $manual = Join-Path $env:LOCALAPPDATA 'manual-c'
    $child = [Diagnostics.Process]::Start($info)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!$child.HasExited) {
        if ($timer.Elapsed.TotalSeconds -gt 30) { exit 106 }
        [Windows.Forms.Application]::DoEvents()
        if ($a.IsDisposed -or $a.Bounds -ne $originalA) { exit 110 }
        # 三个自建窗起点完全相同，照搬 A 的布局不能产生任何改善。
        if ($null -eq $b -and $timer.ElapsedMilliseconds -ge 1500 -and [IO.File]::Exists($signal)) {
            if ([Target370]::GetForegroundWindow() -ne $a.Handle) { exit 111 }
            $b = New-BlankWindow $originalA
            $originalB = $b.Bounds
            if ([Target370]::GetForegroundWindow() -ne $b.Handle -or $a.Handle -eq $b.Handle -or $originalA -ne $originalB) { exit 112 }
            [IO.File]::WriteAllText("$ready.tmp", [string]$b.Handle.ToInt64())
            [IO.File]::Move("$ready.tmp", $ready)
        }
        if ($null -eq $c -and [IO.File]::Exists($paused)) {
            if ($null -eq $b -or $b.IsDisposed -or $b.Bounds -ne $originalB -or [Target370]::GetForegroundWindow() -ne $b.Handle) { exit 113 }
            $c = New-BlankWindow $originalA
            if ($c.Bounds -ne $originalA -or [Target370]::GetForegroundWindow() -ne $c.Handle) { exit 114 }
            [IO.File]::WriteAllText("$pausedReady.tmp", [string]$c.Handle.ToInt64())
            [IO.File]::Move("$pausedReady.tmp", $pausedReady)
        }
        if ($null -ne $c -and ($c.IsDisposed -or $b.IsDisposed -or $b.Bounds -ne $originalB -or
            ($c.Bounds -ne $originalA -and ![IO.File]::Exists($manual)))) { exit 115 }
        [Threading.Thread]::Sleep(8)
    }
    if ($child.ExitCode -ne 0) { exit $child.ExitCode }
    [Windows.Forms.Application]::DoEvents()
    if ($a.IsDisposed -or $a.Bounds -ne $originalA -or $null -eq $b -or $b.IsDisposed -or
        $b.Bounds -ne $originalB -or $null -eq $c -or $c.IsDisposed -or $c.Bounds -ne $originalA -or
        [Target370]::GetForegroundWindow() -ne $c.Handle) { exit 107 }
    exit 0
} finally {
    if ($null -ne $child) {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(5000) }
        $child.Dispose()
    }
    if ($null -ne $c) { $c.Dispose() }
    if ($null -ne $b) { $b.Dispose() }
    if ($null -ne $a) { $a.Dispose() }
}
