# 读取进程只向本次启动的空窗宿主发一条系统消息。整组不激活、不拖动、不调整窗口。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/409-native-minimum' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM409[a-f0-9]{32}\z') { exit 101 }
trap {
    if ('Minimum409' -as [type]) { exit ([Minimum409]::Stage) }
    exit 102
}
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public static class Minimum409 {
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int x,y,r,b; }
    [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public int size; public Rect screen,work; public int flags; }
    [StructLayout(LayoutKind.Sequential)] struct Placement { public int size,flags,show,a,b,c,d; public Rect normal; }
    [StructLayout(LayoutKind.Sequential)] struct MinMax { public int reservedX,reservedY,maxW,maxH,x,y,minW,minH,trackW,trackH; }

    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr h,int kind,StringBuilder value,int len,out uint used);
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr p,uint access,out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token,int kind,IntPtr buf,int size,out int used);
    [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthority(IntPtr sid,uint index);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr level);
    [DllImport("user32.dll")] static extern IntPtr GetThreadDpiAwarenessContext();
    [DllImport("user32.dll")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr h);
    [DllImport("user32.dll")] static extern bool AreDpiAwarenessContextsEqual(IntPtr a,IntPtr b);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int mode);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetWindowPlacement(IntPtr h,ref Placement info);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h,int id,out Rect r,int size);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h,int flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfoW(IntPtr monitor,ref MonitorInfo info);
    [DllImport("user32.dll")] static extern int GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] static extern int GetSystemMetricsForDpi(int index,int dpi);
    [DllImport("user32.dll",SetLastError=true)] static extern IntPtr SendMessageTimeoutW(IntPtr h,uint msg,IntPtr w,[In,Out] ref MinMax data,uint flags,uint ms,out IntPtr result);

    public static int Stage=103;
    static string Name(IntPtr h) {
        var text=new StringBuilder(128);
        return GetUserObjectInformation(h,2,text,256,out _) ? text.ToString() : "";
    }
    public static bool Isolated() {
        var expected=Environment.GetEnvironmentVariable("AWM_TEST_DESKTOP");
        var input=OpenInputDesktop(0,false,1);
        if(input==IntPtr.Zero) return false;
        try { return Name(GetProcessWindowStation())=="WinSta0" && Name(GetThreadDesktop(GetCurrentThreadId()))==expected
            && Name(input)==expected && AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(),(IntPtr)(-4)); }
        finally { CloseDesktop(input); }
    }
    // 两端只查自己的完整性级别，同一令牌启动，不调整权限。
    public static int Integrity() {
        if(!OpenProcessToken(GetCurrentProcess(),8,out var token)) throw new Exception();
        var label=Marshal.AllocHGlobal(128);
        try {
            if(!GetTokenInformation(token,25,label,128,out _)) throw new Exception();
            return Marshal.ReadInt32(GetSidSubAuthority(Marshal.ReadIntPtr(label),0));
        } finally { Marshal.FreeHGlobal(label); CloseHandle(token); }
    }
    public static Task<string> Ack() => Task.Run(() => Console.ReadLine());
    static long[] Read(Process p,int count) {
        var line=p.StandardOutput.ReadLineAsync();
        if(!line.Wait(10000) || line.Result==null) throw new Exception();
        var fields=line.Result.Split(' ').Select(long.Parse).ToArray();
        if(fields.Length!=count) throw new Exception();
        return fields;
    }

    static int[] Snapshot(IntPtr h) {
        var m=new MonitorInfo { size=Marshal.SizeOf<MonitorInfo>() };
        var p=new Placement { size=Marshal.SizeOf<Placement>() };
        int dpi=GetDpiForWindow(h);
        if(dpi<=0 || !GetMonitorInfoW(MonitorFromWindow(h,0),ref m) ||
            !GetWindowPlacement(h,ref p) || p.show!=1 || !GetWindowRect(h,out var o) ||
            DwmGetWindowAttribute(h,9,out var v,Marshal.SizeOf<Rect>())!=0) throw new Exception();
        var a=m.work;
        if(v.r<=v.x || v.b<=v.y || o.x<a.x || o.y<a.y || o.r>a.r || o.b>a.b ||
           v.x<o.x || v.y<o.y || v.r>o.r || v.b>o.b) throw new Exception();
        return new[] {dpi,p.show,a.x,a.y,a.r-a.x,a.b-a.y,o.x,o.y,o.r-o.x,o.b-o.y,v.x,v.y,v.r-v.x,v.b-v.y};
    }

    public static string[] Measure(Process host) {
        var fg=GetForegroundWindow();
        var rows=new string[2];
        int[] baseline=null;
        int systemW=0,systemH=0;
        bool control=false;
        int integrity=Integrity();
        host.StandardInput.WriteLine(host.Id);
        for(int i=0;i<2;i++) {
            Stage=110+10*i;
            var ready=Read(host,5);
            if(ready[0]!=i || ready[1]!=integrity || ready[2]<=0) throw new Exception();
            var h=(IntPtr)ready[3];
            void Verify() {
                long age=Environment.TickCount64-ready[4];
                if(age<0 || age>2500 || !Isolated() || host.HasExited || h==IntPtr.Zero ||
                   GetWindowThreadProcessId(h,out uint pid)!=ready[2] || pid!=host.Id || !IsWindowVisible(h) ||
                   !AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(h),(IntPtr)(-4)) ||
                   GetForegroundWindow()!=fg) throw new Exception();
            }
            Stage++; Verify();
            Stage++; var before=Snapshot(h);
            if(i==0) baseline=before;
            if(!baseline.SequenceEqual(before)) throw new Exception();
            int Metric(int id) => GetSystemMetricsForDpi(id,before[0]);
            int sw=Metric(34), sh=Metric(35); // SM_CXMINTRACK / SM_CYMINTRACK
            if(sw<=0 || sh<=0) throw new Exception();
            if(i==0) { systemW=sw; systemH=sh; }
            if(systemW!=sw || systemH!=sh) throw new Exception();
            var data=new MinMax { minW=sw,minH=sh,trackW=Metric(59),trackH=Metric(60),maxW=Metric(61),maxH=Metric(62) };

            // WM_GETMINMAXINFO 是主动、跨进程的系统消息。失败或超时都不使用返回结构。
            Stage++; Verify();
            var timer=Stopwatch.StartNew();
            var sent=SendMessageTimeoutW(h,0x24,IntPtr.Zero,ref data,0x23,250,out var result);
            timer.Stop();
            if(sent==IntPtr.Zero || timer.Elapsed.TotalMilliseconds>250) {
                int error=Marshal.GetLastPInvokeError();
                Stage=150+5*i+(sent!=IntPtr.Zero ? 3 : error==5 ? 1 : error==1460 ? 2 : 0);
                throw new Exception();
            }
            Stage++; Verify();
            Thread.Sleep(80);
            Verify();
            var after=Snapshot(h);
            if(!before.SequenceEqual(after)) throw new Exception();
            // 查询完才通知宿主 UI 线程回报自己的属性，设置值不参与消息初始化。
            Stage++; host.StandardInput.WriteLine(i);
            var proof=Read(host,7);
            if(proof[0]!=i || !before.Skip(6).Take(4).Select(n=>(long)n).SequenceEqual(proof.Skip(3))) throw new Exception();
            int mask=(data.minW!=sw ? 1 : 0) | (data.minH!=sh ? 2 : 0);
            // 对照窗若也改变了传入的系统值，第二次结果仍保留为未核实。
            if(i==0) control=mask==0 && result==IntPtr.Zero && proof[1]==0 && proof[2]==0;
            bool match=i==1 && control && mask==3 && result==IntPtr.Zero && data.minW>sw && data.minH>sh &&
                data.minW==proof[1] && data.minH==proof[2];
            var head=new long[] {i,proof[1],proof[2],sw,sh,data.minW,data.minH,result==IntPtr.Zero?1:0,mask,
                match?1:0,(long)timer.Elapsed.TotalMicroseconds};
            rows[i]=string.Join(" ",head.Concat(before.Concat(after).Select(n=>(long)n)));
        }
        Stage=130;
        if(!host.WaitForExit(5000) || host.ExitCode!=0 || !Isolated() || GetForegroundWindow()!=fg) throw new Exception();
        return rows;
    }
}
'@
if ($BlankTarget) { Add-Type -AssemblyName System.Windows.Forms }
if ([Minimum409]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero -or
    ![Minimum409]::Isolated()) { exit 104 }

if (!$BlankTarget) {
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $PSHOME 'pwsh.exe'))
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    foreach ($arg in '-STA','-NoProfile','-NonInteractive','-File',$PSCommandPath,'-BlankTarget') {
        $start.ArgumentList.Add($arg)
    }
    $target = [Diagnostics.Process]::Start($start)
    try {
        $rows = [Minimum409]::Measure($target)
        [IO.File]::WriteAllLines($env:AWM_TEST_RECEIPT, $rows)
    } catch {
        if ($target.HasExited -and $target.ExitCode -in (140..149)) { exit $target.ExitCode }
        exit ([Minimum409]::Stage)
    } finally {
        if (!$target.HasExited) {
            $target.StandardInput.Close()
            if (!$target.WaitForExit(3000)) { $target.Kill(); $null = $target.WaitForExit(5000) }
        }
        $target.Dispose()
    }
    exit 0
}

# 宿主只在创建 HWND 前设置标准 Form 属性，保留框架原来的消息处理。
[Minimum409]::Stage = 140
if ([Console]::ReadLine() -cne [string]$PID) { exit 141 }
$fg = [Minimum409]::GetForegroundWindow()
$integrity = [Minimum409]::Integrity()
$area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$bounds = [Drawing.Rectangle]::new(
    $area.X + [int]($area.Width * 0.02), $area.Y + [int]($area.Height * 0.025),
    [int]($area.Width * 0.96), [int]($area.Height * 0.95))
$minimum = [Drawing.Size]::new([int]($area.Width * 0.885), [int]($area.Height * 0.76))
if ($minimum.Width -ge $bounds.Width -or $minimum.Height -ge $bounds.Height) { exit 142 }
foreach ($i in 0,1) {
    if (![Minimum409]::Isolated()) { exit 143 }
    $form = [Windows.Forms.Form]::new()
    try {
        $form.StartPosition = 'Manual'
        $form.FormBorderStyle = 'Sizable'
        $form.Bounds = $bounds
        $expected = $form.MinimumSize
        if ($form.IsHandleCreated) { exit 144 }
        if ($i -eq 1) { $expected = $minimum; $form.MinimumSize = $minimum }
        $handle = $form.Handle
        $null = [Minimum409]::ShowWindow($handle, 4) # SW_SHOWNOACTIVATE
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while ($timer.ElapsedMilliseconds -lt 160) {
            [Windows.Forms.Application]::DoEvents()
            [Threading.Thread]::Sleep(4)
        }
        if ($form.Bounds -ne $bounds -or $form.MinimumSize -ne $expected -or
            [Minimum409]::GetForegroundWindow() -ne $fg) { exit 145 }
        # 句柄、线程及完整性级别只在匿名管道内使用。等待时 UI 线程继续响应系统消息。
        [Console]::WriteLine("$i $integrity $([Minimum409]::GetCurrentThreadId()) $($handle.ToInt64()) $([Environment]::TickCount64)")
        $ack = [Minimum409]::Ack()
        $timer.Restart()
        while (!$ack.IsCompleted) {
            if ($timer.ElapsedMilliseconds -gt 5000 -or [Minimum409]::GetForegroundWindow() -ne $fg) { exit 146 }
            [Windows.Forms.Application]::DoEvents()
            [Threading.Thread]::Sleep(2)
        }
        [Windows.Forms.Application]::DoEvents()
        if ($ack.Result -cne [string]$i -or ![Minimum409]::Isolated() -or [Minimum409]::GetForegroundWindow() -ne $fg -or
            !$form.IsHandleCreated -or $form.Handle -ne $handle -or $form.Bounds -ne $bounds -or
            $form.MinimumSize -ne $expected -or $form.WindowState -ne 'Normal') { exit 147 }
        $m = $form.MinimumSize
        $b = $form.Bounds
        [Console]::WriteLine("$i $($m.Width) $($m.Height) $($b.X) $($b.Y) $($b.Width) $($b.Height)")
    } finally {
        $form.Dispose()
    }
    if (!$form.IsDisposed -or $form.IsHandleCreated -or [Minimum409]::GetForegroundWindow() -ne $fg) { exit 148 }
}
