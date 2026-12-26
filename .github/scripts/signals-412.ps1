# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和独立的验证入口各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/412-window-size-evidence' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM412[a-f0-9]{32}\z') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Target412 {
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr obj,int index,StringBuilder value,int len,out uint used);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int code);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr level);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h,int id);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h,StringBuilder name,int count);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h,uint msg,IntPtr w,IntPtr l);
    // 只核对自建程序的第一屏及正常退出，不进入任何个人选窗步骤。
    public static bool CancelPrompt(System.Diagnostics.Process p) {
        var h=GetForegroundWindow();
        bool Ours(IntPtr w) => w!=IntPtr.Zero && GetWindowThreadProcessId(w,out uint pid)!=0 &&
            pid==p.Id && !p.HasExited && IsWindowVisible(w);
        var name=new StringBuilder(64);
        if(!Ours(h) || GetClassNameW(h,name,64)<=0 || name.ToString()!="#32770" ||
            !Ours(GetDlgItem(h,1)) || !Ours(GetDlgItem(h,2)) || h!=GetForegroundWindow()) return false;
        return Ours(h) && PostMessageW(h,0x10,IntPtr.Zero,IntPtr.Zero);
    }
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
if (![Target412]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target412]::Medium($true)) { exit 103 }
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
if ([Console]::ReadLine() -cne [string]$PID -or ![Target412]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target412]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }
$area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
if ($area.Width -lt 960 -or $area.Height -lt 650) { exit 111 }
$local = "$env:RUNNER_TEMP/awm-412-local/AdaptiveWM-WindowCheck.exe"
if ((Get-FileHash -Algorithm SHA256 $local).Hash -cne $env:AWM_TEST_CHECKSUM) { exit 142 }
$start = [Diagnostics.ProcessStartInfo]::new($local)
$start.UseShellExecute = $false
$cancelled = $false
$pilot = [Diagnostics.Process]::Start($start)
try {
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while (!$pilot.HasExited -and $wait.ElapsedMilliseconds -lt 6000) {
        if (![Target412]::Isolated($env:AWM_TEST_DESKTOP)) { exit 143 }
        if ([Target412]::CancelPrompt($pilot)) { $cancelled=$true;break }
        [Threading.Thread]::Sleep(40)
    }
    if (!$cancelled -or !$pilot.WaitForExit(3000) -or $pilot.ExitCode -ne 0) { exit 144 }
} finally {
    if (!$pilot.HasExited) { $pilot.Kill(); $null=$pilot.WaitForExit(3000) }
    $pilot.Dispose()
}
$control = $null
foreach ($case in 0..3) {
$child = $null
$form = [Windows.Forms.Form]::new()
try {
    $form.StartPosition = 'Manual'
    $form.FormBorderStyle = 'Sizable'
    $form.Bounds = [Drawing.Rectangle]::new($area.X + 20, $area.Y + 18, $area.Width - 41, $area.Height - 36)
    # 单轴情况下高度与系统基准相同。使用框架标准 MinimumSize，不改写响应。
    if ($case -eq 1) { $form.MinimumSize = [Drawing.Size]::new(906, [Target412]::GetSystemMetrics(35)) }
    if ($case -eq 2) { $form.MinimumSize = [Drawing.Size]::new(906, 547) }
    if ($case -eq 3) {
        $fake = [IO.Directory]::CreateDirectory((Join-Path $env:LOCALAPPDATA 'AdaptiveWM'))
        [IO.File]::WriteAllText((Join-Path $fake.FullName 'settings.json'), '{"local_only_apps":["pwsh.exe"]}')
    }
    $declared = $form.MinimumSize
    $form.Show()
    $form.Activate()
    [Windows.Forms.Application]::DoEvents()
    $original = $form.Bounds
    $handle = $form.Handle
    if (![Target412]::Isolated($env:AWM_TEST_DESKTOP) -or [Target412]::GetForegroundWindow() -ne $handle) { exit 105 }
    $info = [Diagnostics.ProcessStartInfo]::new("$env:RUNNER_TEMP/awm-412-build/release/examples/hosted_signal.exe")
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $info.Environment['AWM_TEST_CASE'] = [string]$case
    $info.Environment['AWM_TEST_PID'] = [string]$PID
    $info.Environment['AWM_TEST_TID'] = [string][Target412]::GetCurrentThreadId()
    $info.Environment['AWM_TEST_HWND'] = [string]$handle.ToInt64()
    $info.Environment['TEMP'] = $info.Environment['TMP'] = $env:LOCALAPPDATA
    $child = [Diagnostics.Process]::Start($info)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!$child.HasExited) {
        if ($timer.Elapsed.TotalSeconds -gt 30) { exit 106 }
        [Windows.Forms.Application]::DoEvents()
        if ($form.IsDisposed -or !$form.IsHandleCreated -or $form.Handle -ne $handle -or
            ![Target412]::Isolated($env:AWM_TEST_DESKTOP) -or [Target412]::GetForegroundWindow() -ne $handle) { exit 110 }
        [Threading.Thread]::Sleep(8)
    }
    if ($child.ExitCode -ne 0) { exit $child.ExitCode }
    [Windows.Forms.Application]::DoEvents()
    if ($form.IsDisposed -or !$form.IsHandleCreated -or $form.Handle -ne $handle -or $form.Bounds -ne $original -or
        ![Target412]::Isolated($env:AWM_TEST_DESKTOP) -or [Target412]::GetForegroundWindow() -ne $handle) { exit 107 }
    if ($form.MinimumSize -ne $declared -or $form.WindowState -ne 'Normal') { exit 112 }
    $row = $child.StandardOutput.ReadToEnd().Trim()
    if ($case -eq 3) {
        if ($row -cne 'privacy_skipped') { exit 113 }
    } else {
        if ($row -cnotmatch '\A\d{1,6}( \d{1,6}){12}( [01]){2}\z') { exit 114 }
        $v = [int[]]($row -split ' ')
        $base = $v[0..10] -join ' '
        if ($case -eq 0) { $control = $base }
        if ($control -cne $base -or $v[1] -ne $original.Width -or $v[2] -ne $original.Height) { exit 115 }
        if ($case -eq 0) {
            if (!$declared.IsEmpty -or $v[9] -ne $v[11] -or $v[10] -ne $v[12] -or $v[13] -or $v[14]) { exit 116 }
        } elseif ($v[11] -ne $declared.Width -or $v[12] -ne $declared.Height -or
                  $v[11] -le $v[9] -or ($case -eq 1 -and $v[12] -ne $v[10]) -or
                  ($case -eq 2 -and $v[12] -le $v[10])) { exit 117 }
        foreach ($offset in 0..1) {
            $n = 5 + 2 * $offset
            $below = ($v[11] -gt $v[9] -and $v[$n] + $v[1] - $v[3] -lt $v[11]) -or
                     ($v[12] -gt $v[10] -and $v[$n+1] + $v[2] - $v[4] -lt $v[12])
            if ($v[13+$offset] -ne [int]$below) { exit 118 }
        }
    }
    [IO.File]::AppendAllText($env:AWM_TEST_RECEIPT, $row + [Environment]::NewLine)
} finally {
    if ($null -ne $child) {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(5000) }
        $child.Dispose()
    }
    $form.Dispose()
}
if (!$form.IsDisposed -or $form.IsHandleCreated) { exit 119 }
}
exit 0
