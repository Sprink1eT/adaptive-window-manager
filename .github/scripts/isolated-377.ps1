# #377 只在一次性 GitHub Windows VM 上创建临时桌面，不移动、隐藏或关闭系统已有窗口。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/377-smart-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or ![Environment]::UserInteractive -or
    [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { throw 'not_hosted' }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Desktop377 {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct Startup {
        public int size; public string reserved,desktop,title;
        public uint x,y,w,h,cx,cy,fill,flags;
        public ushort show,extra;
        public IntPtr bytes,input,output,error;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Proc { public IntPtr process,thread; public uint pid,tid; }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateDesktopW(string name,IntPtr device,IntPtr mode,uint flags,uint access,IntPtr sa);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint thread);
    [DllImport("user32.dll")] static extern bool SetThreadDesktop(IntPtr h);
    [DllImport("user32.dll")] static extern bool SwitchDesktop(IntPtr h);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr h);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)] static extern bool CreateProcessW(string app,StringBuilder args,IntPtr psa,IntPtr tsa,bool inherit,uint flags,IntPtr env,string cwd,ref Startup info,out Proc p);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr h, out uint code);
    public static uint Run(string shell, string script,string name) {
        IntPtr zero=IntPtr.Zero, original=OpenInputDesktop(0,false,0x101), temp=zero;
        if(original==zero) throw new Exception("input_unavailable");
        Proc p=new Proc(); bool active=false; var threadDesk=GetThreadDesktop(GetCurrentThreadId());
        try {
            temp=CreateDesktopW(name,zero,zero,0,0x143,zero);
            if(temp==zero || !SwitchDesktop(temp)) throw new Exception("isolation_unavailable");
            active=true;
            Startup si=new Startup { size=Marshal.SizeOf<Startup>(),desktop=@"WinSta0\"+name };
            var cmd=new StringBuilder("\""+shell+"\" -STA -NoProfile -NonInteractive -File \""+script+"\"");
            if(!CreateProcessW(shell,cmd,zero,zero,false,0x08000000,zero,null,ref si,out p)) throw new Exception("driver_start");
            uint code;
            if(WaitForSingleObject(p.process,90000)!=0) {
                using(var child=System.Diagnostics.Process.GetProcessById((int)p.pid)) {
                    child.Kill(true);
                    child.WaitForExit(5000);
                }
                throw new Exception("driver_timeout");
            }
            if(!GetExitCodeProcess(p.process,out code)) throw new Exception("driver_status");
            return code;
        } finally {
            if(p.thread!=zero) CloseHandle(p.thread);
            if(p.process!=zero) CloseHandle(p.process);
            bool restored=!active || SwitchDesktop(original);
            if(GetThreadDesktop(GetCurrentThreadId())!=threadDesk) restored=SetThreadDesktop(threadDesk) && restored;
            bool closed=temp==zero || CloseDesktop(temp);
            CloseDesktop(original);
            if(!restored || !closed) throw new Exception("desktop_cleanup");
        }
    }
}
'@
$env:AWM_TEST_DESKTOP = 'AWM377' + [Guid]::NewGuid().ToString('N')
$lockPath = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$lock = [IO.File]::Open($lockPath, 'CreateNew', 'ReadWrite', 'None')
$root = $null
try {
    $root = [IO.Directory]::CreateTempSubdirectory('awm-377-').FullName
    $env:AWM_TEST_RECEIPT = Join-Path $root 'receipt'
    $code = [Desktop377]::Run((Join-Path $PSHOME 'pwsh.exe'), (Join-Path $PSScriptRoot 'smart-tray-377.ps1'), $env:AWM_TEST_DESKTOP)
    if ($code -ne 0) {
        $stage = switch ($code) {
            112 { 'first_instance_or_desktop_lost' }
            113 { 'duplicate_panel' }
            114 { 'duplicate_notice_close_failed' }
            115 { 'duplicate_still_running_after_close' }
            117 { 'duplicate_no_visible_notice' }
            118 { 'duplicate_exit_error' }
            119 { 'duplicate_exited_zero_without_verified_notice' }
            120 {
                $detail = [IO.File]::ReadAllText($env:AWM_TEST_RECEIPT)
                if ($detail -cnotmatch '\A(compile|setup|mixed|panel|duplicate|shutdown)_[a-zA-Z0-9]{1,64}_line_[0-9]{1,5}\z') { throw 'invalid_diagnostic' }
                $detail
            }
            default { 'entry_or_shutdown' }
        }
        throw "isolated_check_failed_${code}_$stage"
    }
    if ([IO.File]::ReadAllText($env:AWM_TEST_RECEIPT).TrimEnd() -cne 'AWM_377_PASS') { throw 'invalid_receipt' }
} finally {
    try {
        if ($null -ne $root) { [IO.Directory]::Delete($root, $true) }
    } finally {
        $lock.Dispose()
        [IO.File]::Delete($lockPath)
    }
}
Write-Host "Mixed arguments rejected (4), visible PMv2 panel, single instance, confirmed exit and mutex release."
Write-Host 'AWM_377_PASS. Desktop restored, temporary files and lock removed.'
