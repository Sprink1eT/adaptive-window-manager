# 只验主程序入口。全新目录没有应用授权，不发送键鼠输入，不读取窗口标题或内容。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/377-smart-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM377[a-f0-9]{32}\z') { exit 101 }

# 错误回执只传递固定阶段、异常类型和脚本行号。
trap {
    $phase = if ('SmartTray377' -as [type]) { [SmartTray377]::Phase } else { 'compile' }
    $kind = $_.Exception.GetBaseException().GetType().Name
    $line = $_.InvocationInfo.ScriptLineNumber
    [IO.File]::WriteAllText($env:AWM_TEST_RECEIPT, "${phase}_${kind}_line_$line")
    exit 120
}

Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class SmartTray377 {
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr obj,int index,StringBuilder value,int len,out uint used);
    public static string Phase="setup";
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent,IntPtr after,string cls,string title);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd,StringBuilder value,int length);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool AreDpiAwarenessContextsEqual(IntPtr a,IntPtr b);

    const string panel="AdaptiveWM.SmartTray", dialog="#32770", flag="--smart-tray";
    static string Name(IntPtr h) {
        var text=new StringBuilder(128);
        return GetUserObjectInformation(h,2,text,256,out _) ? text.ToString() : "";
    }
    static bool Isolated() {
        var expected=Environment.GetEnvironmentVariable("AWM_TEST_DESKTOP");
        var input=OpenInputDesktop(0,false,1);
        if(input==IntPtr.Zero) return false;
        try { return Name(GetProcessWindowStation())=="WinSta0" && Name(GetThreadDesktop(GetCurrentThreadId()))==expected && Name(input)==expected; }
        finally { CloseDesktop(input); }
    }
    static bool Running() {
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
            // 首窗沿用已验证的类名；退出确认框由产品用 MB_SETFOREGROUND 打开。
            var h=cls==panel ? FindWindowExW(IntPtr.Zero,IntPtr.Zero,panel,null) : GetForegroundWindow();
            if(WindowClass(p,h)==cls && Ours(p,GetDlgItem(h,control))) return h;
            Thread.Sleep(40);
        }
        return IntPtr.Zero;
    }
    static int CheckDuplicate(Process first,IntPtr main,Process second) {
        var timer=Stopwatch.StartNew();
        while(!second.HasExited && timer.ElapsedMilliseconds<10000) {
            if(!Isolated() || !Ours(first,main) || !Running()) return 112;
            second.Refresh();
            var h=second.MainWindowHandle;
            var cls=WindowClass(second,h);
            if(cls==panel) return 113;
            if(cls==dialog) {
                if(FindWindowExW(IntPtr.Zero,IntPtr.Zero,panel,null)!=main ||
                   FindWindowExW(IntPtr.Zero,main,panel,null)!=IntPtr.Zero) return 113;
                // 只给第二进程的系统提示发 WM_CLOSE，不依赖 MB_OK 按钮编号。
                if(!Isolated() || WindowClass(second,h)!=dialog ||
                   !PostMessageW(h,0x10,IntPtr.Zero,IntPtr.Zero)) return 114;
                if(!second.WaitForExit(5000)) return 115;
                return second.ExitCode==0 ? 0 : 118;
            }
            Thread.Sleep(40);
        }
        if(!second.HasExited) return 117;
        return second.ExitCode==0 ? 119 : 118;
    }
    // 只向核实过的自建窗口发 WM_COMMAND，走真实退出与确认流程。
    static bool Command(Process p,IntPtr h,int id) {
        var button=GetDlgItem(h,id);
        return Isolated() && Ours(p,h) && Ours(p,button) && PostMessageW(h,0x111,(IntPtr)id,button);
    }
    static Process Start(string exe,params string[] args) {
        if(!Isolated()) throw new Exception("wrong_desktop");
        var info=new ProcessStartInfo(exe) { UseShellExecute=false, CreateNoWindow=true };
        foreach(var arg in args) info.ArgumentList.Add(arg);
        info.Environment["TEMP"]=info.Environment["TMP"]=info.WorkingDirectory=Environment.GetEnvironmentVariable("LOCALAPPDATA");
        return Process.Start(info);
    }
    static void Cleanup(Process p) {
        if(p.HasExited) return;
        p.Kill();
        if(!p.WaitForExit(5000)) throw new Exception("cleanup_failed");
    }
    public static int Check(string exe) {
        if(!Isolated() || Running()) return 102;
        Phase="mixed";
        var invalid=new[] {
            new[]{flag,"--autostart"}, new[]{"--acceptance-demo",flag},
            new[]{flag,"--selection-check"}, new[]{flag,flag}
        };
        foreach(var mix in invalid) {
            using var bad=Start(exe,mix);
            try { if(!bad.WaitForExit(4000) || bad.ExitCode!=1 || Running()) return 103; }
            finally { Cleanup(bad); }
        }
        if(System.IO.Directory.Exists(System.IO.Path.Combine(Environment.GetEnvironmentVariable("LOCALAPPDATA"),"AdaptiveWM"))) return 111;
        Phase="panel";
        using var first=Start(exe,flag);
        try {
            var main=WaitWindow(first,panel,201);
            if(main==IntPtr.Zero || !Running() || !Ours(first,GetDlgItem(main,206))) return 104;
            if(!AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(main),(IntPtr)(-4))) return 105;
            Phase="duplicate";
            using var second=Start(exe,flag);
            try {
                int result=CheckDuplicate(first,main,second);
                if(result!=0) return result;
            } finally { Cleanup(second); }
            Phase="shutdown";
            if(!Running() || !Command(first,main,204)) return 108;
            var confirm=WaitWindow(first,dialog,6);
            if(confirm==IntPtr.Zero || !Ours(first,GetDlgItem(confirm,7)) || !Command(first,confirm,6)) return 109;
            if(!first.WaitForExit(8000) || first.ExitCode!=0 || Running()) return 110;
            return 0;
        } finally { Cleanup(first); }
    }
}
'@
$env:LOCALAPPDATA = $env:APPDATA = Split-Path $env:AWM_TEST_RECEIPT -Parent
$code = [SmartTray377]::Check("$env:RUNNER_TEMP/AdaptiveWM-unsigned/AdaptiveWM.exe")
if ($code -ne 0) { exit $code }
[IO.File]::WriteAllText($env:AWM_TEST_RECEIPT, 'AWM_377_PASS')
