# 只验主程序入口。全新目录没有应用授权，不发送键鼠输入，不读取窗口标题或内容。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/404-isolated-trial-check' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM404[a-f0-9]{32}\z') { exit 101 }

trap { exit 120 }

Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class SmartTray404 {
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr obj,int index,StringBuilder value,int len,out uint used);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent,IntPtr after,string cls,string title);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd,StringBuilder value,int length);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr hwnd,int index);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr hwnd,uint msg,IntPtr w,IntPtr l,uint flags,uint ms,out UIntPtr result);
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
    // 复选框仅用 BM_GETCHECK / BM_SETCHECK 和对应的控件通知，绝不发送鼠标或热键消息。
    const uint getCheck=0xf0, setCheck=0xf1, command=0x111, timeoutFlags=0x23;
    const int option=210;
    static bool State(Process p,IntPtr h,IntPtr button,int expected,bool set=false) {
        bool Ready() => Button(p,h,button,option) && (GetWindowLongW(button,-16) & 15)==3;
        if(set && (!Ready() ||
            SendMessageTimeoutW(button,setCheck,(IntPtr)expected,IntPtr.Zero,timeoutFlags,1000,out _)==IntPtr.Zero ||
            !Ready() || SendMessageTimeoutW(h,command,(IntPtr)option,button,timeoutFlags,1000,out _)==IntPtr.Zero)) return false;
        return Ready() && SendMessageTimeoutW(button,getCheck,IntPtr.Zero,IntPtr.Zero,timeoutFlags,1000,out var state)!=IntPtr.Zero
            && state.ToUInt64()==(ulong)expected && Ready();
    }
    // 退出和确认都有模态消息循环，沿用 #377 的异步命令并等待真实退出。
    static bool Command(Process p,IntPtr h,int id) {
        if(!Isolated() || !Ours(p,h)) return false;
        var button=GetDlgItem(h,id);
        return Button(p,h,button,id) && PostMessageW(h,command,(IntPtr)id,button);
    }
    static int Launch(string exe,bool restart) {
        if(!Isolated() || Running()) return 102;
        var info=new ProcessStartInfo(exe) { UseShellExecute=false, CreateNoWindow=true };
        info.ArgumentList.Add(flag);
        info.Environment["TEMP"]=info.Environment["TMP"]=info.WorkingDirectory=Environment.GetEnvironmentVariable("LOCALAPPDATA");
        using var p=Process.Start(info);
        try {
            var main=WaitWindow(p,panel,option);
            if(main==IntPtr.Zero || !Running()) return 103;
            if(!AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(main),(IntPtr)(-4))) return 104;
            var button=GetDlgItem(main,option);
            if(!State(p,main,button,0)) return restart ? 109 : 105;
            if(!restart) {
                if(!State(p,main,button,1,true)) return 106;
                if(!State(p,main,button,0,true)) return 107;
                if(!State(p,main,button,1,true)) return 108;
            }
            if(!Running() || !Command(p,main,204)) return 110;
            var confirm=WaitWindow(p,dialog,6);
            if(confirm==IntPtr.Zero || !Ours(p,GetDlgItem(confirm,7)) || !Command(p,confirm,6)) return 111;
            if(!p.WaitForExit(8000) || p.ExitCode!=0 || Running()) return 112;
            return 0;
        } finally {
            if(!p.HasExited) {
                p.Kill();
                if(!p.WaitForExit(5000)) throw new Exception("cleanup_failed");
            }
        }
    }
    public static int Check(string exe) {
        int first=Launch(exe,false);
        return first==0 ? Launch(exe,true) : first;
    }
}
'@
$code = [SmartTray404]::Check("$env:RUNNER_TEMP/AdaptiveWM-unsigned/AdaptiveWM.exe")
if ($code -ne 0) { exit $code }
[IO.File]::WriteAllText($env:AWM_TEST_RECEIPT, 'AWM_404_PANEL_PASS')
