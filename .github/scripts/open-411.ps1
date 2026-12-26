# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和受测主程序各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/411-single-open-acceptance' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM411[a-f0-9]{32}\z') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Threading;
using System.Text;
using System.Runtime.InteropServices;
public static class Target411 {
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
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent,IntPtr after,string cls,string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd,StringBuilder value,int length);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool AreDpiAwarenessContextsEqual(IntPtr a,IntPtr b);
    const string panel="AdaptiveWM.SmartTray", dialog="#32770";
    public static bool Running() {
        if(!Mutex.TryOpenExisting(@"Local\AdaptiveWindowManager_SingleInstance",out var mutex)) return false;
        mutex.Dispose();
        return true;
    }
    static bool Ours(Process p,IntPtr h) {
        return h!=IntPtr.Zero && GetWindowThreadProcessId(h,out uint pid)!=0 && pid==p.Id && !p.HasExited && IsWindowVisible(h);
    }
    // 系统可能有同类的隐藏对话框。只在核对自建进程后取类名，不读标题。
    static string WindowClass(Process p,IntPtr h) {
        if(!Ours(p,h)) return "";
        var value=new StringBuilder(256);
        return GetClassNameW(h,value,value.Capacity)>0 ? value.ToString() : "";
    }
    static IntPtr WaitWindow(Process p,string cls,int control) {
        var timer=Stopwatch.StartNew();
        while(!p.HasExited && timer.ElapsedMilliseconds<6000) {
            if(!Isolated()) break;
            // 首窗沿用已验证的类名；退出确认框由产品用 MB_SETFOREGROUND 打开。
            var h=cls==panel ? FindWindowExW(IntPtr.Zero,IntPtr.Zero,panel,null) : GetForegroundWindow();
            if(WindowClass(p,h)==cls && Ours(p,GetDlgItem(h,control))) return h;
            Thread.Sleep(40);
        }
        return IntPtr.Zero;
    }
    static bool Button(Process p,IntPtr h,IntPtr button,int id) {
        return Isolated() && Ours(p,h) && WindowClass(p,button).Equals("Button",StringComparison.OrdinalIgnoreCase)
            && GetParent(button)==h && GetDlgItem(h,id)==button && IsWindowEnabled(button);
    }
    // 恢复和退出都有模态消息循环，沿用 #377 的异步命令并等待真实退出。
    static bool Command(Process p,IntPtr h,int id) {
        if(!Isolated() || !Ours(p,h)) return false;
        var button=GetDlgItem(h,id);
        return Button(p,h,button,id) && PostMessageW(h,0x111,(IntPtr)id,button);
    }
    public static bool Isolated() => Isolated(Environment.GetEnvironmentVariable("AWM_TEST_DESKTOP"));
    public static IntPtr Panel(Process p) {
        var h=WaitWindow(p,panel,205);
        if(h==IntPtr.Zero || !Running() || !AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(h),(IntPtr)(-4))) throw new Exception();
        return h;
    }
    public static void PanelCommand(Process p,IntPtr h,int id,bool confirm) {
        if((id!=202 && id!=204) || WindowClass(p,h)!=panel || !Command(p,h,id)) throw new Exception();
        if(!confirm) return;
        var question=WaitWindow(p,dialog,6);
        if(question==IntPtr.Zero || !Ours(p,GetDlgItem(question,7)) || !Command(p,question,6)) throw new Exception();
    }

    // 只比对自建正式面板已知的两个 STATIC，不取标题、列表、确认框或其他窗口文字。
    [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr h,uint msg,IntPtr w,[Out] StringBuilder text,uint flags,uint ms,out UIntPtr count);
    static string Label(Process p,IntPtr h,int id) {
        if(!Isolated() || WindowClass(p,h)!=panel || (id!=2 && id!=205)) throw new Exception();
        var child=GetDlgItem(h,id);
        bool OursLabel() => WindowClass(p,child).Equals("Static",StringComparison.OrdinalIgnoreCase)
            && GetParent(child)==h && GetDlgItem(h,id)==child;
        var text=new StringBuilder(512);
        if(!OursLabel() || SendMessageTimeoutW(child,0xD,(IntPtr)512,text,0x23,300,out var count)==IntPtr.Zero
            || count.ToUInt64()>=511 || count.ToUInt64()!=(ulong)text.Length || !OursLabel()) throw new Exception();
        return text.ToString().Replace(" ","");
    }
    const string hint="根据工作区、缩放和窗口比例重新判断。没有明显改善时，保持原样。";
    const string empty="点击「添加应用」，选择一款正在使用的软件。无需手动调整大小。";
    const string paused="自动适配已暂停。恢复后只处理启用的应用，已打开的窗口保持不动。";
    const string ready="正在为1款应用待命。只处理新打开的普通前台窗口。";
    public static void WaitState(Process p,IntPtr h,int state) {
        var status=state==0 ? empty : state==1 ? paused : ready;
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<4000) {
            if(Label(p,h,205)==status && Label(p,h,2)==hint &&
               Ours(p,GetDlgItem(h,202)) && IsWindowEnabled(GetDlgItem(h,202))==(state!=0)) return;
            Thread.Sleep(35);
        }
        throw new Exception();
    }
    public static int[] Result(Process p,IntPtr h,int[] g) => Classify(Label(p,h,2),Label(p,h,205),g);
    // 0 无授权，1 原建议获准且已调整，2 仅少改尺寸获准且拒绝调整。其他一律失败。
    static int[] Classify(string detail,string status,int[] g) {
        string Size(int pos) => g[pos]+"×"+g[pos+1];
        string initial=Size(7), original=Size(15), alternative=Size(23);
        bool Matches(string first,string second) => detail=="最近对照·起始"+initial+"原建议"+original+
            "（"+first+"）\r\n少改宽高"+alternative+"（"+second+"）·仅对照，不执行";
        int comparison=detail==hint ? 0 : Matches("符合授权","超出授权") ? 1 : Matches("超出授权","符合授权") ? 2 : 3;
        int decision=status==empty ? 0 : status.EndsWith("已调整·"+initial+"→"+original,StringComparison.Ordinal) ? 1 :
            status.StartsWith("未调整。建议"+original+"，与已认可的"+alternative+"不同。",StringComparison.Ordinal) ? 2 :
            status==ready ? 3 : status=="窗口或输入状态变化，未确认调整。" ? 4 :
            status.StartsWith("无法核实最终位置",StringComparison.Ordinal) ? 5 :
            status.StartsWith("尚未确认最终位置",StringComparison.Ordinal) ? 6 :
            status.StartsWith("应用只接受了部分调整",StringComparison.Ordinal) ? 7 : 9;
        return new[]{comparison,decision};
    }

    [StructLayout(LayoutKind.Sequential)] struct Rect { public int x,y,r,b; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h,int id,out Rect r,int size);
    static IntPtr blank;
    static Rect last;
    public static int Changes { get; private set; }
    // 对宿主 Move / Resize 回调与消息泵采样去重。仅计外框实际变化，不推断 API 调用次数。
    public static readonly EventHandler Changed=(sender,args)=>Sample();
    public static void Begin(IntPtr h) {
        blank=h;
        Changes=0;
        last=Bounds();
    }
    static Rect Bounds() {
        if(GetWindowThreadProcessId(blank,out var pid)!=GetCurrentThreadId() || pid!=Environment.ProcessId ||
           !IsWindowVisible(blank) || !GetWindowRect(blank,out var r)) throw new Exception();
        return r;
    }
    public static void Sample() {
        var current=Bounds();
        if(!current.Equals(last)) { last=current; Changes++; }
    }
    public static int[] Frame() {
        Sample();
        if(!Isolated() || GetForegroundWindow()!=blank ||
           DwmGetWindowAttribute(blank,9,out var v,Marshal.SizeOf<Rect>())!=0) throw new Exception();
        return new[]{v.x,v.y,v.r-v.x,v.b-v.y,last.x,last.y,last.r-last.x,last.b-last.y};
    }
}
'@
if (![Target411]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target411]::Medium($true)) { exit 103 }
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
        if (!$target.WaitForExit(75000)) { exit 108 }
        exit $target.ExitCode
    } finally {
        if (!$target.HasExited) { $target.Kill($true); $null = $target.WaitForExit(5000) }
        $target.Dispose()
    }
}
if ([Console]::ReadLine() -cne [string]$PID -or ![Target411]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target411]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }

function New-Blank {
    $blank = [Windows.Forms.Form]::new()
    try {
        $blank.StartPosition = 'Manual'
        $blank.FormBorderStyle = 'Sizable'
        $blank.Bounds = $startBounds
        # 与校准窗使用相同进程、窗口类和初始外框。交由系统自然产生 CREATE 和 SHOW。
        $blank.Show()
        $blank.Activate()
        [Target411]::Begin($blank.Handle)
        $blank.add_LocationChanged([Target411]::Changed)
        $blank.add_SizeChanged([Target411]::Changed)
        [Windows.Forms.Application]::DoEvents()
        if ($blank.Bounds -ne $startBounds -or [Target411]::GetForegroundWindow() -ne $blank.Handle) { throw 'start' }
        return $blank
    } catch { $blank.Dispose(); throw }
}
function Close-Blank {
    $form.remove_LocationChanged([Target411]::Changed)
    $form.remove_SizeChanged([Target411]::Changed)
    $form.Dispose()
    if (!$form.IsDisposed -or $form.IsHandleCreated) { throw 'dispose' }
}
function Start-Info([string]$exe, [string]$root) {
    if (![Target411]::Isolated() -or [Target411]::Running()) { throw 'busy' }
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $info.WorkingDirectory = $root
    foreach ($name in 'TEMP','TMP','LOCALAPPDATA','APPDATA') { $info.Environment[$name] = $root }
    return $info
}
function Pump-Blank {
    [Windows.Forms.Application]::DoEvents()
    if ($form.IsDisposed -or !$form.IsHandleCreated -or $form.Handle -ne $handle -or
        ![Target411]::Isolated() -or [Target411]::GetForegroundWindow() -ne $handle) { throw 'identity' }
    [Target411]::Sample()
    [Threading.Thread]::Sleep(6)
}
function Rule-Stamp {
    if (![IO.File]::Exists($path)) { return 'absent' }
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash + [IO.File]::GetLastWriteTimeUtc($path).Ticks
}

$stage = 110
$child = $form = $null
try {
    $area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    $startBounds = [Drawing.Rectangle]::new(
        $area.X + [int][Math]::Floor($area.Width * 0.32), $area.Y + [int][Math]::Floor($area.Height * 0.08),
        [int][Math]::Floor($area.Width * 0.28), [int][Math]::Floor($area.Height * 0.84))
    $form = New-Blank
    $handle = $form.Handle
    $info = Start-Info "$env:RUNNER_TEMP/awm-411-build/debug/examples/window_memory.exe" $env:LOCALAPPDATA
    $info.Environment['AWM_TEST_PID'] = [string]$PID
    $info.Environment['AWM_TEST_TID'] = [string][Target411]::GetCurrentThreadId()
    $info.Environment['AWM_TEST_HWND'] = [string]$handle.ToInt64()
    $child = [Diagnostics.Process]::Start($info)
    $stage = 111
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!$child.HasExited) {
        if ($timer.ElapsedMilliseconds -gt 10000) { throw 'calibration' }
        Pump-Blank
    }
    if ($child.ExitCode -ne 0) {
        if ($child.ExitCode -in 10..25) { $stage = $child.ExitCode }
        throw 'helper'
    }
    $child.Dispose()
    $child = $null
    $stage = 112
    [int[]]$g = [IO.File]::ReadAllText("$env:LOCALAPPDATA/geometry").Split(' ')
    $initial = $g[5..12] -join ' '
    $expected = $g[13..20] -join ' '
    if ($g.Count -ne 25 -or ([Target411]::Frame() -join ' ') -cne $initial -or [Target411]::Changes) { throw 'baseline' }
    Close-Blank

    # 0 无授权，1 仅认可原建议，2 仅认可少改尺寸（隔离预置，非现有 UI 可授予）。
    foreach ($i in 0..2) {
        $stage = 120 + 20*$i
        $root = Join-Path $env:LOCALAPPDATA ([string]$i)
        $path = Join-Path $root 'AdaptiveWM/smart-apps-v1.json'
        $stamp = Rule-Stamp
        if (($stamp -ceq 'absent') -ne ($i -eq 0)) { throw 'rules' }
        $info = Start-Info $env:AWM_TEST_EXE $root
        $info.ArgumentList.Add('--smart-tray')
        $child = [Diagnostics.Process]::Start($info)
        $stage++
        $panel = [Target411]::Panel($child)
        $stage++
        [Target411]::WaitState($child,$panel,[int]($i -ne 0))
        if ($i) {
            $stage++
            [Target411]::PanelCommand($child,$panel,202,$true)
            $stage++
            [Target411]::WaitState($child,$panel,2)
        }

        $stage = 125 + 20*$i
        [Threading.Thread]::Sleep(1500)
        if ($child.HasExited -or ![Target411]::Isolated()) { throw 'stopped' }
        $form = New-Blank
        $handle = $form.Handle
        $before = [Target411]::Frame()
        if (($before -join ' ') -cne $initial -or [Target411]::Changes) { throw 'different_start' }
        $stage++
        $timer.Restart()
        while ($timer.ElapsedMilliseconds -lt 2200) { Pump-Blank }
        $after = [Target411]::Frame()
        $changes = [Target411]::Changes
        $stage++
        $result = [Target411]::Result($child,$panel,$g)
        $row = (@($i,$changes) + $result + $before + $after) -join ' '
        [IO.File]::AppendAllText($env:AWM_TEST_RECEIPT, $row + [Environment]::NewLine)
        $stage++
        if ($result[0] -ne $i -or $result[1] -ne $i) { throw 'panel' }
        $stage++
        $wanted = if ($i -eq 1) { $expected } else { $initial }
        if ($changes -ne [int]($i -eq 1) -or ($after -join ' ') -cne $wanted) { throw 'landing' }
        if ($i) {
            $stage++
            [Target411]::PanelCommand($child,$panel,202,$false)
            $stage++
            [Target411]::WaitState($child,$panel,1)
        }
        $stage = 132 + 20*$i
        Pump-Blank
        if (([Target411]::Frame() -join ' ') -cne $wanted -or [Target411]::Changes -ne $changes) { throw 'moved' }
        Close-Blank
        $stage++
        [Target411]::PanelCommand($child,$panel,204,$true)
        $stage++
        if (!$child.WaitForExit(6000) -or $child.ExitCode -ne 0 -or [Target411]::Running()) { throw 'exit' }
        $child.Dispose()
        $child = $null
        $stage++
        if ((Rule-Stamp) -cne $stamp) { throw 'rules_changed' }
    }
    exit 0
} catch {
    exit $stage
} finally {
    if ($null -ne $child) {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(5000) }
        $child.Dispose()
    }
    if ($null -ne $form -and !$form.IsDisposed) { $form.Dispose() }
}
