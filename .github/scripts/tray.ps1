# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和受测主程序各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/433-window-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM433[a-f0-9]{32}\z') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Threading;
using System.Text;
using System.Runtime.InteropServices;
public static class Target433 {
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

    // 只比对自建正式面板已知的STATIC，不取标题、列表、确认框或其他窗口文字。
    [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr h,uint msg,IntPtr w,[Out] StringBuilder text,uint flags,uint ms,out UIntPtr count);
    static string Label(Process p,IntPtr h,int id) {
        if(!Isolated() || WindowClass(p,h)!=panel || (id!=2 && id!=205 && id!=6 && id!=7)) throw new Exception();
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
            if(Label(p,h,205)==status && Latest(p,h)==0 &&
               Ours(p,GetDlgItem(h,202)) && IsWindowEnabled(GetDlgItem(h,202))==(state!=0)) return;
            Thread.Sleep(35);
        }
        throw new Exception();
    }
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",ExactSpelling=true)] static extern IntPtr Send(IntPtr h,uint msg, IntPtr w, IntPtr l,uint flags,uint ms,out UIntPtr result);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr Style(IntPtr h,int index);
    public static void Guard(Process p,IntPtr h,int id,bool enable) {
        if(id!=210 && id!=211)throw new Exception();
        var button=GetDlgItem(h,id);
        bool Ready() => WindowClass(p,h)==panel && Button(p,h,button,id);
        bool Check(int expected) => Ready() && Send(button,0xf0,IntPtr.Zero,IntPtr.Zero,0x23,800,out var value)!=IntPtr.Zero && (int)value.ToUInt64()==expected;
        if(!Check(0)) throw new Exception();
        if(enable && (!Ready() || Send(button,0xf5,IntPtr.Zero,IntPtr.Zero,0x23,800,out _)==IntPtr.Zero || !Check(1))) throw new Exception();
    }

    // 只向刚启动的本程序面板投递确定的操作消息。没有发送键鼠，无法证明真实键盘能送达。
    public static void Action(Process p,IntPtr h,int slot) {
        if(!Isolated() || WindowClass(p,h)!=panel || !IsWindowEnabled(h) || slot<1 || slot>3 ||
            GetForegroundWindow()!=blank || !IsWindowVisible(blank) || GetWindowThreadProcessId(blank,out uint pid)!=GetCurrentThreadId()
            || pid!=Environment.ProcessId || !PostMessageW(h,0x312,(IntPtr)slot,(IntPtr)(((0x36+slot)<<16)|3))) throw new Exception();
    }
    public static bool Approve(Process p) {
        var q=GetForegroundWindow();
        if(WindowClass(p,q)!=dialog) return false;
        if(!Ours(p,GetDlgItem(q,7)) || !Command(p,q,6)) throw new Exception();
        return true;
    }
    public static int Latest(Process p,IntPtr h) {
        string name=Label(p,h,6),summary=Label(p,h,7),compare=Label(p,h,2);
        if(name=="" && summary=="尚无自动开窗结果" && !compare.Contains("×")) return 0;
        if(!name.Contains("pwsh",StringComparison.OrdinalIgnoreCase)) return 7;
        if(summary.Contains("本次试调") && compare.Contains("783×686")) {
            if(summary.Contains("已按下限重算并调整") && summary.Contains("783×686")) return 3;
            if(summary.Contains("未调整")&&summary.Contains("建议782×687与认可尺寸不同")) return 4;
            if(summary.Contains("未调整")&&summary.Contains("建议737×682与认可尺寸不同")) return 6;
            return 8;
        }
        if(compare.Contains("220×695")&&summary.Contains("未调整"))return 5;
        if(!compare.Contains("980×695")||!compare.Contains("737×590")||!compare.Contains("737×682")||!compare.Contains("不执行"))return 7;
        if(summary.Contains("尺寸下限")&&summary.Contains("未调整"))return 1;
        if(summary.Contains("已调整")&&summary.Contains("737×590"))return 2;
        return 9;
    }
    public static bool Option(Process p,IntPtr h) {
        return WindowClass(p,h)==panel && Button(p,h,GetDlgItem(h,212),212);
    }
    public static void BeginChoice(Process p,IntPtr h) {
        if(!Option(p,h) || !Command(p,h,212))throw new Exception();
    }
    public static bool Respond(Process p,bool approve) {
        var q=GetForegroundWindow();
        if(!Isolated())throw new Exception();
        if(WindowClass(p,q)!=dialog)return false;
        if(!Ours(p,GetDlgItem(q,7))||!Ours(p,GetDlgItem(q,6)) || !Command(p,q,approve?6:7))throw new Exception();
        return true;
    }
    public static int Receipt(Process p,IntPtr h) {
        var s=Label(p,h,205);
        if(s.StartsWith("已启用本次试调方案"))return 1;
        if(s.StartsWith("已恢复原授权"))return 2;
        if(s.Contains("取消") || s.Contains("未启用本次试调"))return 3;
        return 0;
    }
    public static int State(Process p,IntPtr h) {
        string s=Label(p,h,205);
        if(s.StartsWith("主动试调·")&&s.Contains("重算")&&s.Contains("已")&&s.Contains("783×686"))return 10;
        if(s.StartsWith("应用已授权。",StringComparison.Ordinal)) return 1;
        if(s.Contains("已调整·",StringComparison.Ordinal)) return 2;
        if(s=="已撤销，恢复到调整前的位置和大小") return 3;
        if(s=="没有明显改善，暂时保留原样") return 4;
        if(s=="建议低于应用的尺寸下限，未调整。") return 5;
        if(s.Contains("无法核实应用的尺寸下限",StringComparison.Ordinal)) return 6;
        if(s.Contains("没有可撤销",StringComparison.Ordinal)) return 7;
        if(s==empty) return 8;
        if(s.Contains("未调整",StringComparison.Ordinal)) return 9;
        return 0;
    }
    // 只验证属于被测进程的一条反馈的样式和几何，不采集像素。
    public static int[] Signal(Process p) {
        if(!Isolated()) throw new Exception();
        const string cls="AdaptiveWM.ManualFeedback";
        var h=FindWindowExW(IntPtr.Zero,IntPtr.Zero,cls,null);
        if(h==IntPtr.Zero) return new int[2];
        if(WindowClass(p,h)!=cls || FindWindowExW(IntPtr.Zero,h,cls,null)!=IntPtr.Zero
            || !GetWindowRect(h,out Rect r) || (Style(h,-20).ToInt64()&0x080800a0)!=0x080800a0) throw new Exception();
        return new[]{r.x,r.y,r.r-r.x,r.b-r.y};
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
if (![Target433]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target433]::Medium($true)) { exit 103 }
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
if ([Console]::ReadLine() -cne [string]$PID -or ![Target433]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target433]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }

function New-Blank([int]$minHeight = 0, [int]$minWidth = 796) {
    $blank = [Windows.Forms.Form]::new()
    try {
        $blank.StartPosition = 'Manual'
        $blank.FormBorderStyle = 'Sizable'
        $blank.Bounds = $startBounds
        if ($minHeight) { $blank.MinimumSize=[Drawing.Size]::new($minWidth, $minHeight) }
        # 与校准窗使用相同进程、窗口类和初始外框。交由系统自然产生 CREATE 和 SHOW。
        $blank.Show()
        $blank.Activate()
        [Target433]::Begin($blank.Handle)
        $blank.add_LocationChanged([Target433]::Changed)
        $blank.add_SizeChanged([Target433]::Changed)
        [Windows.Forms.Application]::DoEvents()
        if ($blank.Bounds -ne $startBounds -or [Target433]::GetForegroundWindow() -ne $blank.Handle) { throw 'start' }
        return $blank
    } catch { $blank.Dispose(); throw }
}
function Close-Blank {
    $form.remove_LocationChanged([Target433]::Changed)
    $form.remove_SizeChanged([Target433]::Changed)
    $form.Dispose()
    if (!$form.IsDisposed -or $form.IsHandleCreated) { throw 'dispose' }
}
function Start-Info([string]$exe, [string]$root) {
    if (![Target433]::Isolated() -or [Target433]::Running()) { throw 'busy' }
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
        ![Target433]::Isolated() -or [Target433]::GetForegroundWindow() -ne $handle) { throw 'identity' }
    [Target433]::Sample()
    [Threading.Thread]::Sleep(6)
}
function Rule-Stamp {
    if (![IO.File]::Exists($path)) { return 'absent' }
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash + [IO.File]::GetLastWriteTimeUtc($path).Ticks
}

function Wait-Blank([int] $ms) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.ElapsedMilliseconds -lt $ms) { Pump-Blank }
}
function Check-Result([int]$i,[int]$state,[int]$changes,[int]$floor,[bool]$signal,[int[]]$expected,[int]$latest) {
    $script:stage = 130 + 10*$i
    if ($signal) { Wait-Blank 1300 } else {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while ($timer.ElapsedMilliseconds -lt 1300) {
            Pump-Blank
            if ([Target433]::Signal($child).Count -ne 2) { throw 'unexpected notification' }
        }
    }
    $frame = [Target433]::Frame()
    $label = [Target433]::State($child,$panel)
    $s = [Target433]::Signal($child)
    $script:stage++
    $recent = [Target433]::Latest($child,$panel)
    $w = $h = 0
    if ($s.Count -eq 4) { $w = $s[2]; $h = $s[3] }
    $record = (@($i,[Target433]::Changes,$s[0],$s[1],$w,$h,$recent) + $frame) -join ' '
    [IO.File]::AppendAllText($env:AWM_TEST_RECEIPT, $record + [Environment]::NewLine)
    if ($recent -ne $latest) { $script:stage=300+10*$i+$recent; throw 'latest' }
    if ($state -ge 0 -and $label -ne $state) { $script:stage=220+$label; throw 'status' }
    $script:stage++
    if ($frame.Count -ne 8 -or [Target433]::Changes -ne $changes) { throw 'changes' }
    if ($expected.Count -and ($frame -join ' ') -cne ($expected -join ' ')) { throw 'frame' }
    if ($floor -and $form.MinimumSize.Height -ne $floor) { throw 'minimum' }
    $script:stage++
    if ($signal -ne ($s.Count -eq 4)) { throw 'signal' }
    if ($signal) {
        if ($w -lt 72 -or $h -ne 34 -or $s[0] -lt $area.Left -or $s[1] -lt $area.Top -or
            $s[0]+$w -gt $area.Right -or $s[1]+$h -gt $area.Bottom) { throw 'bounds' }
        $script:stage++
        if ([Math]::Abs(2*$s[0]+$w-2*$frame[0]-$frame[2]) -gt 2) { throw 'center' }
        if ([Math]::Abs($s[1]-$frame[1]) -gt 1) { throw 'fallback' }
        if ($i -eq 0 -and ($w -gt 110 -or $s[0] -lt 457 -or $s[0]+$w -gt 567)) { throw 'narrow' }
    }
}
function End-Result {
    Wait-Blank 2550
    if ([Target433]::Signal($child).Count -ne 2) { throw 'timeout' }
}
function Stop-Tray {
    [Target433]::PanelCommand($child,$panel,204,$true)
    if (!$child.WaitForExit(6000) -or $child.ExitCode -ne 0 -or [Target433]::Running()) { throw 'exit' }
    $child.Dispose()
    $script:child=$null
}
# 面板的确认框可能成为前台。此时只允许向本次被测程序确认，空窗始终只泵消息和检查自己的外框。
function Wait-Choice([int]$decision) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.ElapsedMilliseconds -lt 5500) {
        if (![Target433]::Isolated()) {throw 'desktop'}
        [Windows.Forms.Application]::DoEvents()
        if ($decision -ne 2) {
            [Target433]::Sample()
            if ([Target433]::Changes -ne 1) { throw 'choice moved' }
        }
        if ([Target433]::Receipt($child,$panel) -eq $decision) { return }
        [Threading.Thread]::Sleep(25)
    }
    throw 'missing receipt'
}
function Confirm-Current([bool]$accept) {
    [Target433]::BeginChoice($child,$panel)
    $script:stage++
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (![Target433]::Respond($child,$accept)) {
        if ($timer.ElapsedMilliseconds -gt 4500) { throw 'no_confirm' }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(16)
    }
    $script:stage++
    if ($accept) { Wait-Choice 1 } else { Wait-Choice 3 }
    if ((Rule-Stamp) -cne $stamp) { throw 'disk authorization' }
}

$stage = 110
$child = $form = $null
try {
    $area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    if ($area.X -ne 0 -or $area.Y -ne 0 -or $area.Width -ne 1024 -or $area.Height -ne 720) { throw 'different work area' }
    $startBounds = [Drawing.Rectangle]::new(15,12,994,702)
    $root = Join-Path $env:LOCALAPPDATA 'case'
    $null = [IO.Directory]::CreateDirectory($root)
    $path = Join-Path $root 'AdaptiveWM/smart-apps-v1.json'
    if ((Rule-Stamp) -cne 'absent') { throw 'not clean' }
    $info = Start-Info $env:AWM_TEST_EXE $root
    $info.ArgumentList.Add('--smart-tray')
    $child = [Diagnostics.Process]::Start($info)
    $stage = 111
    $panel = [Target433]::Panel($child)
    [Target433]::WaitState($child,$panel,0)
    [Target433]::Guard($child,$panel,211,$false)
    [Target433]::Guard($child,$panel,210,$false)
    $stage = 112
    $form = New-Blank
    $handle = $form.Handle
    Wait-Blank 700
    $before = [Target433]::Frame()
    $stage = 113
    if ([Target433]::Changes -or [Target433]::State($child,$panel) -ne 8) { throw 'unsolicited' }
    if (($before -join ' ') -cne '22 12 980 695 15 12 994 702') { throw 'incorrect fixture' }
    $stage = 114
    if ((Rule-Stamp) -cne 'absent') { throw 'authorization' }
    # 从自建空窗进入产品的添加应用确认框，不直接写批准文件。
    [Target433]::Action($child,$panel,2)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (![Target433]::Approve($child)) {
        if ($timer.ElapsedMilliseconds -gt 4000) { throw 'consent' }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(16)
    }
    $stage = 115
    while ([Target433]::State($child,$panel) -ne 1) {
        if ($timer.ElapsedMilliseconds -gt 7000) { throw 'confirmation' }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(25)
    }
    if ([Target433]::Changes -ne 0) { throw 'authorization moved' }
    $stamp = Rule-Stamp
    if ($stamp -ceq 'absent') { throw 'not stored' }
    Close-Blank
    $stage = 116
    [Target433]::Guard($child,$panel,211,$true)
    [Threading.Thread]::Sleep(1300)
    # 选中原应用。窄窗上方只有 3 像素，内部仅留水平居中 110 像素。
    $stage = 117
    $regular = $startBounds
    $startBounds=[Drawing.Rectangle]::new(395,3,234,702)
    $form = New-Blank 693 160
    $handle = $form.Handle
    Wait-Blank 1350
    if ([Target433]::Changes -or [Target433]::Option($child,$panel)) {throw 'unexpected offer'}
    $stage = 118
    [Target433]::Action($child,$panel,1)
    Check-Result 0 5 0 693 $true @(402,3,220,695,395,3,234,702) 5
    $stage = 135
    End-Result
    Close-Blank
    $startBounds=$regular
    [Threading.Thread]::Sleep(850)
    $stage = 136
    [Target433]::Guard($child,$panel,210,$true)
    [Threading.Thread]::Sleep(1100)
    # 原授权加双选。只有用户主动试调并明确确认后才可能应用重算结果。
    $stage = 137
    $form=New-Blank 693
    $handle=$form.Handle
    Check-Result 1 -1 0 693 $false $before 1
    $stage = 145
    [Target433]::Action($child,$panel,1)
    $revised = @(120,12,783,686,113,12,797,693)
    Check-Result 2 10 1 693 $true $revised 1
    $stage = 155
    End-Result
    $stage = 240
    Confirm-Current $false
    $stage = 244
    Confirm-Current $true
    $stage = 248
    Close-Blank
    [Threading.Thread]::Sleep(1150)
    # 从相同的自然初始外框新开另一扇，按新方案静默调整。撤销不撤回规则。
    $stage = 156
    $form=New-Blank 693
    $handle=$form.Handle
    Check-Result 3 -1 1 693 $false $revised 3
    $stage = 165
    [Target433]::Action($child,$panel,3)
    Check-Result 4 3 2 693 $true $before 3
    $stage = 175
    End-Result
    Close-Blank
    [Threading.Thread]::Sleep(950)
    # 只有高度下限多一像素。更改后的结果与本次认可不符，不缩也不强塞记忆值。
    $stage = 176
    $form=New-Blank 694
    $handle=$form.Handle
    Check-Result 5 -1 0 694 $false $before 4
    Close-Blank
    [Threading.Thread]::Sleep(950)
    # 现在原授权本来可以执行。新授权若不匹配，仍不能暗中改用原授权。
    $stage=185
    $form=New-Blank
    $handle=$form.Handle
    Check-Result 6 -1 0 0 $false $before 6
    Close-Blank
    [Threading.Thread]::Sleep(950)
    # 用户选择恢复原授权，确认下次自然开窗才恢复原建议。
    $stage=195
    [Target433]::BeginChoice($child,$panel)
    Wait-Choice 2
    [Threading.Thread]::Sleep(1100)
    $stage = 196
    $form=New-Blank
    $handle=$form.Handle
    Check-Result 7 -1 1 0 $false @(143,49,737,590,136,49,751,597) 2
    $stage = 206
    Close-Blank
    $stage = 207
    [Target433]::PanelCommand($child,$panel,202,$false)
    [Target433]::WaitState($child,$panel,1)
    $stage = 202
    Stop-Tray
    if ((Rule-Stamp) -cne $stamp) { throw 'authorization changed' }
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
