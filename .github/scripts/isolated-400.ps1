# #400 只在一次性 GitHub Windows VM 上创建临时桌面，不移动、隐藏或关闭系统已有窗口。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/400-native-width-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or ![Environment]::UserInteractive -or
    [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { throw 'not_hosted' }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Desktop400 {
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
    public static uint Run(string app, string name) {
        IntPtr zero=IntPtr.Zero, original=OpenInputDesktop(0,false,0x101), temp=zero;
        if(original==zero) throw new Exception("input_unavailable");
        Proc p=new Proc(); bool active=false; var threadDesk=GetThreadDesktop(GetCurrentThreadId());
        try {
            temp=CreateDesktopW(name,zero,zero,0,0x143,zero);
            if(temp==zero || !SwitchDesktop(temp)) throw new Exception("isolation_unavailable");
            active=true;
            Startup si=new Startup { size=Marshal.SizeOf<Startup>(),desktop=@"WinSta0\"+name };
            var cmd=new StringBuilder("\""+app+"\" reader");
            if(!CreateProcessW(app,cmd,zero,zero,false,0x08000000,zero,null,ref si,out p)) throw new Exception("driver_start");
            uint code;
            uint wait=WaitForSingleObject(p.process,90000);
            if(wait==258) {
                using(var child=System.Diagnostics.Process.GetProcessById((int)p.pid)) {
                    if(WaitForSingleObject(p.process,0)==258) child.Kill(true);
                    if(!child.WaitForExit(5000)) throw new Exception("driver_stop_timeout");
                }
                throw new Exception("driver_timeout");
            }
            if(wait!=0 || !GetExitCodeProcess(p.process,out code)) throw new Exception("driver_status");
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
$env:AWM_TEST_DESKTOP = 'AWM400' + [Guid]::NewGuid().ToString('N')
$lockPath = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
if ($env:GITHUB_SHA -cnotmatch '\A[a-f0-9]{40}\z' -or
    $env:ImageVersion -cnotmatch '\A[0-9]+(\.[0-9]+){1,3}\z') { throw 'source_or_image' }

# CreateNew 失败直接停止，DeleteOnClose 只释放本次取得的锁。
$lock = [IO.FileStream]::new($lockPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite,
    [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
$timer = [Diagnostics.Stopwatch]::StartNew()
$root = $null
try {
    $root = [IO.Directory]::CreateTempSubdirectory('awm-400-').FullName
    $env:AWM_TEST_RECEIPT = Join-Path $root 'receipt'
    $binary = Join-Path $env:RUNNER_TEMP 'awm-400-build/debug/width-400.exe'
    $code = [Desktop400]::Run($binary, $env:AWM_TEST_DESKTOP)
    if ($code -ne 0) { throw "isolated_check_failed_$code" }
    $rows = [IO.File]::ReadAllLines($env:AWM_TEST_RECEIPT)
    if ($rows.Length -ne 11) { throw 'missing_cases' }
    foreach ($row in $rows) {
        if ($row -cnotmatch '\A[0-9]{1,2}( -?[0-9]{1,8}){18}\z') { throw 'invalid_row' }
    }
} finally {
    try {
        if ($null -ne $root) { [IO.Directory]::Delete($root, $true) }
    } finally {
        $lock.Dispose()
        $timer.Stop()
    }
}
if ([IO.Directory]::Exists($root) -or [IO.File]::Exists($lockPath) -or
    $timer.ElapsedMilliseconds -ge 120000) { throw 'cleanup_or_timeout' }

Write-Host "AWM400 sha=$env:GITHUB_SHA runner=windows-2025 image=$env:ImageVersion"
Write-Host 'AWM400 stage layout outer visible client hscroll min max page pos col0 col1 col2 hostLeft hostRight hostClient hostFits read1_us read2_us'
foreach ($row in $rows) { Write-Host "AWM400 $row" }
Write-Host "AWM400 complete desktop_restored=1 cleanup=1 lock_ms=$($timer.ElapsedMilliseconds)"
