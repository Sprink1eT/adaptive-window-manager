# #411 只在一次性 GitHub Windows VM 上创建临时桌面，不移动、隐藏或关闭系统已有窗口。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/411-single-open-acceptance' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or ![Environment]::UserInteractive -or
    [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { throw 'not_hosted' }
if ($env:PRODUCT_SHA -cnotmatch '\A[0-9a-f]{40}\z' -or (git -C product rev-parse HEAD) -cne $env:PRODUCT_SHA -or
    $env:GITHUB_SHA -cnotmatch '\A[0-9a-f]{40}\z' -or (git rev-parse HEAD) -cne $env:GITHUB_SHA -or
    $env:ImageVersion -cnotmatch '\A[0-9]+(\.[0-9]+){1,3}\z') { throw 'source_or_image' }
$env:AWM_TEST_EXE = Join-Path $env:GITHUB_WORKSPACE 'product/app/src-tauri/target/release/AdaptiveWM.exe'
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $env:AWM_TEST_EXE).Hash -cne $env:AWM_TEST_HASH) { throw 'build_changed' }
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Desktop411 {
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
$env:AWM_TEST_DESKTOP = 'AWM411' + [Guid]::NewGuid().ToString('N')
$lockPath = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$lock = [IO.FileStream]::new($lockPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite,
    [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
$timer = [Diagnostics.Stopwatch]::StartNew()
$root = $null
try {
    $root = [IO.Directory]::CreateTempSubdirectory('awm-411-').FullName
    $env:AWM_TEST_RECEIPT = Join-Path $root 'receipt'
    $env:LOCALAPPDATA = $env:APPDATA = $root
    $code = [Desktop411]::Run((Join-Path $PSHOME 'pwsh.exe'), (Join-Path $PSScriptRoot 'open-411.ps1'), $env:AWM_TEST_DESKTOP)
    # 失败时也可保留此前的完整数值行。不得输出控件原文、应用身份或进程标识。
    $geometry = Join-Path $root 'geometry'
    $calibration = if ([IO.File]::Exists($geometry)) { [IO.File]::ReadAllText($geometry) }
    if ($null -ne $calibration -and $calibration -cnotmatch '\A[0-9]{2,3}( -?[0-9]{1,8}){24}\z') { throw 'invalid_geometry' }
    $rows = @(if ([IO.File]::Exists($env:AWM_TEST_RECEIPT)) { [IO.File]::ReadAllLines($env:AWM_TEST_RECEIPT) })
    if ($rows.Count -gt 3) { throw 'too_many_cases' }
    for ($i = 0; $i -lt $rows.Count; $i++) {
        if ($rows[$i] -cnotmatch "\A$i( -?[0-9]{1,8}){19}\z") { throw 'invalid_row' }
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

Write-Host "AWM411 sha=$env:GITHUB_SHA product=$env:PRODUCT_SHA runner=windows-2025 image=$env:ImageVersion"
Write-Host "AWM411 status=$code desktop_restored=1 cleanup=1 lock_ms=$($timer.ElapsedMilliseconds)"
if ($calibration) {
    Write-Host 'AWM411 dpi areaXYWH initial[visible outer] original[visible outer] alternative[visible] units=px'
    Write-Host "AWM411 $calibration"
}
Write-Host 'AWM411 0=empty 1=original-only 2=alternative-only(synthetic,not-UI) case geometry_changes comparison decision before[visible outer] after[visible outer]'
foreach ($row in $rows) { Write-Host "AWM411 $row" }
if ($code -ne 0 -or !$calibration -or $rows.Count -ne 3) { throw "isolated_open_failed_$code" }
Write-Host 'AWM411 smart_tray_exit=3 auth_files_unchanged=3 pause_cleared=2 forms_disposed=4'
