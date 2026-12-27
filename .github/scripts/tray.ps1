# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和受测主程序各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/465-integration' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM465[a-f0-9]{32}\z') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Threading;
using System.Text;
using System.Runtime.InteropServices;
public static class Target465 {
    public static int Where = 0;
    static Exception Refused(string key="",[System.Runtime.CompilerServices.CallerLineNumber] int line=0){
        Where=line+8;return new Exception();
    }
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
        if(h==IntPtr.Zero && p.HasExited)throw Refused();
        if(h==IntPtr.Zero) throw Refused();
        if(!Running()) throw Refused();
        if(!AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(h),(IntPtr)(-4))) throw Refused();
        return h;
    }
    public static void PanelCommand(Process p,IntPtr h,int id,bool confirm) {
        if((id!=202 && id!=204) || WindowClass(p,h)!=panel || !Command(p,h,id)) throw Refused();
        if(!confirm) return;
        var question=WaitWindow(p,dialog,6);
        if(question==IntPtr.Zero || !Ours(p,GetDlgItem(question,7)) || !Command(p,question,6)) throw Refused();
    }

    // 只比对自建正式面板已知的STATIC，不取标题、列表、确认框或其他窗口文字。
    [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr h,uint msg,IntPtr w,[Out] StringBuilder text,uint flags,uint ms,out UIntPtr count);
    static string Label(Process p,IntPtr h,int id) {
        if(!Isolated() || WindowClass(p,h)!=panel || (id!=2 && id!=205 && id!=6 && id!=7 && id!=213 && id!=8 && id!=12 && id!=313 && id!=214)) throw Refused();
        var child=GetDlgItem(h,id);
        bool OursLabel() => WindowClass(p,child).Equals("Static",StringComparison.OrdinalIgnoreCase)
            && GetParent(child)==h && GetDlgItem(h,id)==child;
        var text=new StringBuilder(512);
        if(!OursLabel())throw Refused();
        if(SendMessageTimeoutW(child,0xD,(IntPtr)512,text,0x23,1250,out var count)==IntPtr.Zero) throw Refused();
        if(count.ToUInt64()>=511 || count.ToUInt64()!=(ulong)text.Length) throw Refused();
        if(!OursLabel()) throw Refused();
        return text.ToString().Replace(" ","");
    }
    const string hint="根据工作区、缩放和窗口比例重新判断。没有明显改善时，保持原样。";
    const string empty="切到普通窗口，用试调快捷键先试一次。无需手动调整大小。";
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
        throw Refused();
    }
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",ExactSpelling=true)] static extern IntPtr Send(IntPtr h,uint msg, IntPtr w, IntPtr l,uint flags,uint ms,out UIntPtr result);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr Style(IntPtr h,int index);
// 全程只给同一私有桌面刚启动的面板送消息，不读任何窗体标题。
    static bool SignalPanel(Process p,IntPtr h,uint id,IntPtr w,IntPtr l) =>
        Isolated() && WindowClass(p,h)==panel && Send(h,id,w,l,0x23,1000,out _)!=IntPtr.Zero;
    static bool StillHome(Process p,IntPtr h) =>
        Isolated() && WindowClass(p,h)==panel && Ours(p,GetDlgItem(h,206)) && !Ours(p,GetDlgItem(h,317));
    delegate bool Enumerate(IntPtr hwnd,IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumThreadWindows(uint tid,Enumerate f,IntPtr l);
    static IntPtr OwnedDialog(Process p,IntPtr h) {
        var tid=GetWindowThreadProcessId(h,out uint pid);
        if(!Isolated()||tid==0||pid!=p.Id||!StillHome(p,h))return IntPtr.Zero;
        IntPtr hit=IntPtr.Zero;
        var fg=GetForegroundWindow();
        if(WindowClass(p,fg)==dialog && GetWindowThreadProcessId(fg,out _)==tid)return fg;
        EnumThreadWindows(tid,(q,l)=>{
            if(WindowClass(p,q)!=dialog)return true;
            hit=q;
            return false;
        },IntPtr.Zero);
        return hit;
    }
    public static int CheckProblem(Process p,IntPtr h) {
        if(!StillHome(p,h))return 91;
        // 明确在无缩放边框的自建窗上触发拒绝。无需假设桌面上没有可添加窗口。
        Action(p,h,2);
        var watch=Stopwatch.StartNew();
        IntPtr problem=IntPtr.Zero;
        do {
            if(!Isolated())return 92;
            problem=OwnedDialog(p,h);
            if(problem!=IntPtr.Zero)break;
            Thread.Sleep(25);
        } while(watch.ElapsedMilliseconds<4000);
        if(problem==IntPtr.Zero) {
            if(!StillHome(p,h))return 932;
            if(Label(p,h,205)==empty)return 933;
            return Label(p,h,205).Contains("普通主窗口",StringComparison.Ordinal)?9341:9342;
        }
        string reason=Label(p,h,205);
        if(!reason.Contains("普通主窗口",StringComparison.Ordinal))return 935;
        if(!SignalPanel(p,h,0x312,(IntPtr)1,(IntPtr)((0x37<<16)|3))||
            !Ours(p,problem)||Label(p,h,205)!=reason)return 936;
        var keys=GetDlgItem(h,209);
        if(!Button(p,h,keys,209)||!SignalPanel(p,h,0x111,(IntPtr)209,keys)||!StillHome(p,h))return 94;
        if(!SignalPanel(p,h,0x10,IntPtr.Zero,IntPtr.Zero)||!StillHome(p,h)||!Ours(p,problem))return 95;
        // 不猜系统对话框内部的按钮编号。用系统关闭请求退出，核对只关闭了这一层。
        if(OwnedDialog(p,h)!=problem || !PostMessageW(problem,0x10,IntPtr.Zero,IntPtr.Zero))return 96;
        watch.Restart();
        while(Ours(p,problem) && watch.ElapsedMilliseconds<2500)Thread.Sleep(15);
        return !Ours(p,problem) && StillHome(p,h) && SignalPanel(p,h,0,IntPtr.Zero,IntPtr.Zero) ? 0:97;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Gui { public int cb, flags; public IntPtr active,focus,capture,owner,move,caret; public int x,y,r,b; }
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid,ref Gui gui);
    static int MenuState(Process p,IntPtr h) {
        if(!StillHome(p,h))return -1;
        var tid=GetWindowThreadProcessId(h,out uint pid);
        var g=new Gui {cb=Marshal.SizeOf<Gui>()};
        if(tid==0 || pid!=p.Id || !GetGUIThreadInfo(tid,ref g))return -1;
        return (g.flags & 0x14)!=0 ? (g.owner==h?1:-1) : 0;
    }
    public static int CheckMenu(Process p,IntPtr h) {
        if(MenuState(p,h)!=0 || !Command(p,h,206))return 1011;
        var watch=Stopwatch.StartNew();
        while(MenuState(p,h)!=1 && watch.ElapsedMilliseconds<4000) Thread.Sleep(25);
        if(MenuState(p,h)!=1){
            if(OwnedDialog(p,h)!=IntPtr.Zero)return 1021;
            return MenuState(p,h)<0?1022:1012;
        }
        if(!SignalPanel(p,h,0x10,IntPtr.Zero,IntPtr.Zero)||MenuState(p,h)!=1)return 1013;
        if(!SignalPanel(p,h,0x1f,IntPtr.Zero,IntPtr.Zero))return 1014;
        watch.Restart();
        while(MenuState(p,h)!=0 && watch.ElapsedMilliseconds<3000)Thread.Sleep(25);
        return MenuState(p,h)==0 && SignalPanel(p,h,0,IntPtr.Zero,IntPtr.Zero) ? 0 : 1015;
    }

    // Closed test desktop, only the verified tray owned by the child we just launched.
    // Input is confined to this disposable VM desktop after checking window, process, item and cursor.
    [DllImport("user32.dll")] static extern bool AllowSetForegroundWindow(int pid);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr m);
    [StructLayout(LayoutKind.Sequential)] struct Pt {public int x,y;}
    [DllImport("user32.dll")] static extern bool GetMenuItemRect(IntPtr hwnd,IntPtr menu,uint pos,out Rect r);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x,int y);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Pt pt);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Pt point);
    [DllImport("user32.dll")] static extern uint SendInput(uint n,Input[] inputs,int size);
    [StructLayout(LayoutKind.Sequential,Size=40)] struct Input {
        public uint type; public uint pad;
        public int x,y,data,flags,time;
        public UIntPtr extra;
    }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetMenuStringW(IntPtr m,uint i,StringBuilder s,int size,uint flags);
    public static int Quick(Process p,IntPtr h,bool offer,bool select) => Quick(p,h,offer,select,false);
    public static int Quick(Process p,IntPtr h,bool offer,bool select,bool plain) {
        if(!Isolated()||MenuState(p,h)!=0||!StillHome(p,h))return 1201;
        if(GetForegroundWindow()==blank && !AllowSetForegroundWindow(p.Id))return 1202;
        if(!PostMessageW(h,0x800b,(IntPtr)1,(IntPtr)0x205))return 1203;
        var watch=Stopwatch.StartNew();
        IntPtr popup=IntPtr.Zero;
        while(watch.ElapsedMilliseconds<2800) {
            if(MenuState(p,h)==1) {
                popup=FindWindowExW(IntPtr.Zero,IntPtr.Zero,"#32768",null);
                if(WindowClass(p,popup)=="#32768")break;
            }
            Thread.Sleep(20);
        }
        bool Ready() => MenuState(p,h)==1 && WindowClass(p,popup)=="#32768" &&
            GetWindowThreadProcessId(h,out _)==GetWindowThreadProcessId(popup,out _);
        if(!Ready())return 1204;
        if(Send(popup,0x1e1,IntPtr.Zero,IntPtr.Zero,0x23,600,out var value)==IntPtr.Zero)return 1205;
        var menu=(IntPtr)value.ToUInt64();
        if(menu==IntPtr.Zero||GetMenuItemCount(menu)!=(offer?4:3))return 1206;
        var name=new StringBuilder(512);
        if(GetMenuStringW(menu,1,name,512,0x400)<=0)return 1207;
        if(offer && !(name.ToString().Contains("试调") && name.ToString().Contains(plain?"655":"783") && name.ToString().Contains(plain?"547":"686")))return 1208;
        if(!offer && !name.ToString().Contains("暂停"))return 1209;
        if(select) {
            if(!Ready()||!offer||IntPtr.Size!=8||!GetMenuItemRect(IntPtr.Zero,menu,1,out var r))return 1210;
            var pt=new Pt {x=(r.x+r.r)/2,y=(r.y+r.b)/2};
            if(WindowFromPoint(pt)!=popup||!Ready()||!SetCursorPos(pt.x,pt.y))return 1211;
            Thread.Sleep(120);
            if(!Ready()||!GetCursorPos(out var now)||pt.x!=now.x||pt.y!=now.y||
               WindowFromPoint(now)!=popup || !GetMenuItemRect(IntPtr.Zero,menu,1,out var again) ||
               !again.Equals(r)||!Isolated())return 1212;
            if(SendInput(2,new[]{new Input{flags=2},new Input{flags=4}},Marshal.SizeOf<Input>())!=2)return 1215;
        } else if(!Ready()||!SignalPanel(p,h,0x1f,IntPtr.Zero,IntPtr.Zero))return 1213;
        watch.Restart();
        while(MenuState(p,h)==1 && watch.ElapsedMilliseconds<1600)Thread.Sleep(15);
        return MenuState(p,h)==0 ? 0 : 1214;
    }
    public static void Uncheck(Process p,IntPtr h,int id) {
        if(id!=210&&id!=211)throw Refused();
        var b=GetDlgItem(h,id);
        if(!StillHome(p,h)||!Button(p,h,b,id)||
           Send(b,0xf0,IntPtr.Zero,IntPtr.Zero,0x23,800,out var was)==IntPtr.Zero||
           was.ToUInt64()!=1 || !Button(p,h,b,id) ||
           Send(b,0xf5,IntPtr.Zero,IntPtr.Zero,0x23,800,out _)==IntPtr.Zero) throw Refused();
        Guard(p,h,id,false);
    }
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd, out Rect r);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd,ref Pt p);
    // 只核实同一个已知进程的固定控件，不读任何其他窗口、桌面像素或标题。
    public static void Layout(Process p,IntPtr h,bool editing,bool rows) {
        var pt=new Pt();
        if(!Isolated()||WindowClass(p,h)!=panel||!GetClientRect(h,out var client)||
           !ClientToScreen(h,ref pt)||pt.x<0||pt.y<0||pt.x+client.r>1024||pt.y+client.b>720)
           throw Refused();
        var known=new[]{1,2,3,4,5,6,7,8,9,10,11,12,201,202,203,204,205,206,207,208,209,210,211,212,213,214,300,301,302,303,304,305,306,307,310,311,312,313,314,315,316,317};
        var seen=new System.Collections.Generic.List<Rect>();
        foreach(int id in known) {
            bool expect=id>=300?editing:!editing && (id==9||id==10 ? !rows : id==201||id==203||id==207||id==212||id==213||id==214?rows:true);
            var c=GetDlgItem(h,id);
            if(Ours(p,c)!=expect) throw Refused("visibility");
            if(!expect)continue;
            if(GetParent(c)!=h||!GetWindowRect(c,out var r)||r.x<pt.x||r.y<pt.y||
               r.r>pt.x+client.r||r.b>pt.y+client.b||r.r<=r.x||r.b<=r.y) throw Refused("bounds");
            foreach(var q in seen) if(r.x<q.r&&q.x<r.r&&r.y<q.b&&q.y<r.b)throw Refused("overlap");
            seen.Add(r);
        }
        if(!editing && (!Label(p,h,8).Contains(rows?"已启用":"待添加") || Label(p,h,12)!=(rows?"共1款":"共0款")))throw Refused();
    }
    public static void Preset(Process p,IntPtr h) {
        if(!Isolated()||WindowClass(p,h)!=panel||!Command(p,h,315))throw Refused();
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<3000){
            if(Label(p,h,313).Contains("已填入预设"))return;
            Thread.Sleep(25);
        }
        throw Refused();
    }
    public static void InsetFocus(Process p,IntPtr h) {
        var tid=GetWindowThreadProcessId(h,out uint pid);
        var g=new Gui {cb=Marshal.SizeOf<Gui>()};
        var field=GetDlgItem(h,311);
        if(!Isolated()||tid==0||pid!=p.Id||!Ours(p,field)||GetParent(field)!=h ||
           !GetGUIThreadInfo(tid,ref g)||g.focus==field||!GetWindowRect(field,out var r))throw Refused();
        var origin=new Pt();
        if(!ClientToScreen(h,ref origin))throw Refused();
        int x=(r.r+r.x)/2-origin.x, y=r.y-origin.y-4;
        if(x<0||y<0||x>=1024||y>=720||!SignalPanel(p,h,0x201,(IntPtr)1,(IntPtr)((y<<16)|x))||
           !SignalPanel(p,h,0x202,IntPtr.Zero,(IntPtr)((y<<16)|x))||
           !GetGUIThreadInfo(tid,ref g)||g.focus!=field)throw Refused();
    }
    public static void LongList(Process p,IntPtr h) {
        var timer=Stopwatch.StartNew();
        while(!Ours(p,GetDlgItem(h,214)) && timer.ElapsedMilliseconds<4000)Thread.Sleep(35);
        var list=GetDlgItem(h,201);
        bool Item(int id)=>Button(p,h,GetDlgItem(h,id),id);
        bool Index(uint msg,int value,int expected)=>StillHome(p,h)&&Ours(p,list)&&GetParent(list)==h&&
            Send(list,msg,(IntPtr)value,IntPtr.Zero,0x23,800,out var r)!=IntPtr.Zero && (int)r.ToUInt64()==expected;
        if(!Index(0x18b,0,6)|| !Index(0x188,0,0) || !Item(203) || !Item(207))throw Refused();
        var name=Label(p,h,214);
        if(!name.StartsWith("已选1/6") || !Index(0x197,3,0)||!Index(0x18e,0,3)||
           !Index(0x188,0,0)||Label(p,h,214)!=name||Item(203)||Item(207)||Item(212)||
           !Label(p,h,213).Contains("已滚出列表视野"))throw Refused();
        if(!Index(0x197,0,0)||!Index(0x188,0,0)||Label(p,h,214)!=name||!Item(203)||!Item(207))throw Refused();
    }
    public static void Guard(Process p,IntPtr h,int id,bool enable) {
        if(id!=210 && id!=211)throw Refused();
        var button=GetDlgItem(h,id);
        bool Ready() => WindowClass(p,h)==panel && Button(p,h,button,id);
        bool Check(int expected) => Ready() && Send(button,0xf0,IntPtr.Zero,IntPtr.Zero,0x23,800,out var value)!=IntPtr.Zero && (int)value.ToUInt64()==expected;
        if(!Check(0)) throw Refused();
        if(enable && (!Ready() || Send(button,0xf5,IntPtr.Zero,IntPtr.Zero,0x23,800,out _)==IntPtr.Zero || !Check(1))) throw Refused();
    }

    // 只向刚启动的本程序面板投递确定的操作消息。没有发送键鼠，无法证明真实键盘能送达。
    public static void Action(Process p,IntPtr h,int slot) {
        if(!Isolated() || WindowClass(p,h)!=panel || !IsWindowEnabled(h) || slot<1 || slot>3 ||
            GetForegroundWindow()!=blank || !IsWindowVisible(blank) || GetWindowThreadProcessId(blank,out uint pid)!=GetCurrentThreadId()
            || pid!=Environment.ProcessId || !PostMessageW(h,0x312,(IntPtr)slot,(IntPtr)(((0x36+slot)<<16)|3))) throw Refused();
    }
    public static bool Approve(Process p) {
        var q=GetForegroundWindow();
        if(WindowClass(p,q)!=dialog) return false;
        if(!Ours(p,GetDlgItem(q,7)) || !Command(p,q,6)) throw Refused();
        return true;
    }
    // 只读我们刚创建的面板，检查给用户的下一步与按钮状态同步。
    public static string Hint(Process p,IntPtr h,string fragment,bool enabled) {
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<3200) {
            var note=Label(p,h,213);
            var b=GetDlgItem(h,212);
            if(note.Contains(fragment,StringComparison.Ordinal) && Ours(p,b) && GetParent(b)==h &&
               IsWindowEnabled(b)==enabled && Option(p,h)==enabled &&
               GetWindowRect(b,out var rb) && GetWindowRect(GetDlgItem(h,213),out var rn) &&
               Ours(p,GetDlgItem(h,5)) && GetWindowRect(GetDlgItem(h,5),out var next) &&
               rn.r-rn.x>=590 && rn.b-rn.y>=22 && rb.b<=rn.y && rn.b<next.y) return note;
            Thread.Sleep(25);
        }
        throw Refused();
    }
    public static void Keys(Process p,IntPtr h,bool open) {
        if(WindowClass(p,h)!=panel || !Command(p,h,open?209:317))throw Refused();
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<3000) {
            if(!Isolated()||WindowClass(p,h)!=panel)throw Refused();
            if(Ours(p,GetDlgItem(h,317))==open && Ours(p,GetDlgItem(h,206))!=open
               && Ours(p,GetDlgItem(h,8))!=open && Ours(p,GetDlgItem(h,310))==open)return;
            Thread.Sleep(25);
        }
        throw Refused();
    }
    public static int Latest(Process p,IntPtr h) {
        string name=Label(p,h,6),summary=Label(p,h,7),compare=Label(p,h,2);
        if(name=="" && summary=="尚无自动开窗结果" && !compare.Contains("×")) return 0;
        if(!name.Contains("pwsh",StringComparison.OrdinalIgnoreCase)) return 7;
        if(summary.Contains("保留原样") && compare.Contains("原建议保持原样") && compare.Contains("少改宽高与原建议一致")) {
            if(compare.Contains("499×390")) return 8;
            if(compare.Contains("500×390")) return 10;
        }
        if(summary.Contains("未调整") && compare.Contains("320×240") && compare.Contains("655×427") && compare.Contains("超出授权")) return 12;
        if(summary.Contains("本次试调") && compare.Contains("本次认可655×547")) {
            if(summary.Contains("已调整")&&summary.Contains("655×547")&&compare.Contains("320×240"))return 15;
            if(summary.Contains("未调整")&&summary.Contains("只允许放大")&&compare.Contains("656×250"))return 16;
            if(summary.Contains("未调整")&&summary.Contains("建议737×590与认可尺寸不同")&&compare.Contains("980×695"))return 17;
            return 19;
        }
        if(summary.Contains("本次试调") && compare.Contains("783×686")) {
            if(summary.Contains("已按下限重算并调整") && summary.Contains("783×686")) return 3;
            if(summary.Contains("未调整")&&summary.Contains("建议782×687与认可尺寸不同")) return 4;
            if(summary.Contains("未调整")&&summary.Contains("建议737×682与认可尺寸不同")) return 6;
            return 18;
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
        if(!Option(p,h) || !Command(p,h,212))throw Refused();
    }
    public static bool Respond(Process p,bool approve) {
        var q=GetForegroundWindow();
        if(!Isolated())throw Refused();
        if(WindowClass(p,q)!=dialog)return false;
        if(!Ours(p,GetDlgItem(q,7))||!Ours(p,GetDlgItem(q,6)) || !Command(p,q,approve?6:7))throw Refused();
        return true;
    }
    public static int Receipt(Process p,IntPtr h) {
        var s=Label(p,h,205);
        if(s.StartsWith("已确认刚才的试调"))return 1;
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
        if(s=="主动试调·没有明显改善，暂时保留原样") return 4;
        if(s=="建议低于应用的尺寸下限，未调整。") return 5;
        if(s.Contains("无法核实应用的尺寸下限",StringComparison.Ordinal)) return 6;
        if(s.Contains("没有可撤销",StringComparison.Ordinal)) return 7;
        if(s==empty) return 8;
        if(s.Contains("未调整",StringComparison.Ordinal)) return 9;
        return 0;
    }
    // 只验证属于被测进程的一条反馈的样式和几何，不采集像素。
    public static int[] Signal(Process p) {
        if(!Isolated()) throw Refused();
        const string cls="AdaptiveWM.ManualFeedback";
        var h=FindWindowExW(IntPtr.Zero,IntPtr.Zero,cls,null);
        if(h==IntPtr.Zero) return new int[2];
        if(WindowClass(p,h)!=cls || FindWindowExW(IntPtr.Zero,h,cls,null)!=IntPtr.Zero
            || !GetWindowRect(h,out Rect r) || (Style(h,-20).ToInt64()&0x080800a0)!=0x080800a0) throw Refused();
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
           !IsWindowVisible(blank) || !GetWindowRect(blank,out var r)) throw Refused();
        return r;
    }
    public static void Sample() {
        var current=Bounds();
        if(!current.Equals(last)) { last=current; Changes++; }
    }
    // 回答适窗的确认框后面板可以在前台。只核对同一个进程、线程和自建空窗，不再派发操作。
    public static int[] ChoiceFrame(Process p,IntPtr h) {
        if(!Isolated()||!StillHome(p,h))throw Refused();
        var fg=GetForegroundWindow();
        if(fg!=blank && fg!=h)throw Refused();
        Sample();
        if(Changes!=1 || DwmGetWindowAttribute(blank,9,out var v,Marshal.SizeOf<Rect>())!=0)throw Refused();
        return new[]{v.x,v.y,v.r-v.x,v.b-v.y,last.x,last.y,last.r-last.x,last.b-last.y};
    }
    public static int[] Frame() {
        Sample();
        if(!Isolated() || GetForegroundWindow()!=blank ||
           DwmGetWindowAttribute(blank,9,out var v,Marshal.SizeOf<Rect>())!=0) throw Refused();
        return new[]{v.x,v.y,v.r-v.x,v.b-v.y,last.x,last.y,last.r-last.x,last.b-last.y};
    }
}
'@
if (![Target465]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target465]::Medium($true)) { exit 103 }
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
if ([Console]::ReadLine() -cne [string]$PID -or ![Target465]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target465]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }

function New-Blank([int]$minHeight = 0, [int]$minWidth = 796, [switch]$Fixed) {
    $blank = [Windows.Forms.Form]::new()
    try {
        $blank.StartPosition = 'Manual'
        $blank.FormBorderStyle = if ($Fixed) { 'FixedSingle' } else { 'Sizable' }
        $blank.Bounds = $startBounds
        if ($minHeight) { $blank.MinimumSize=[Drawing.Size]::new($minWidth, $minHeight) }
        # 与校准窗使用相同进程、窗口类和初始外框。交由系统自然产生 CREATE 和 SHOW。
        $blank.Show()
        $blank.Activate()
        [Target465]::Begin($blank.Handle)
        $blank.add_LocationChanged([Target465]::Changed)
        $blank.add_SizeChanged([Target465]::Changed)
        [Windows.Forms.Application]::DoEvents()
        if ($blank.Bounds -ne $startBounds -or [Target465]::GetForegroundWindow() -ne $blank.Handle) { throw 'start' }
        return $blank
    } catch { $blank.Dispose(); throw }
}
function Close-Blank {
    $form.remove_LocationChanged([Target465]::Changed)
    $form.remove_SizeChanged([Target465]::Changed)
    $form.Dispose()
    if (!$form.IsDisposed -or $form.IsHandleCreated) { throw 'dispose' }
}
function Start-Info([string]$exe, [string]$root) {
    if (![Target465]::Isolated() -or [Target465]::Running()) { throw 'busy' }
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
        ![Target465]::Isolated() -or [Target465]::GetForegroundWindow() -ne $handle) { throw 'identity' }
    [Target465]::Sample()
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
            if ([Target465]::Signal($child).Count -ne 2) { throw 'unexpected notification' }
        }
    }
    $frame = [Target465]::Frame()
    $label = [Target465]::State($child,$panel)
    $s = [Target465]::Signal($child)
    $script:stage++
    $recent = [Target465]::Latest($child,$panel)
    $w = $h = 0
    if ($s.Count -eq 4) { $w = $s[2]; $h = $s[3] }
    $record = (@($i,[Target465]::Changes,$s[0],$s[1],$w,$h,$recent) + $frame) -join ' '
    [IO.File]::AppendAllText($env:AWM_TEST_RECEIPT, $record + [Environment]::NewLine)
    if ($recent -ne $latest) { $script:stage=300+10*$i+$recent; throw 'latest' }
    if ($state -ge 0 -and $label -ne $state) { $script:stage=220+$label; throw 'status' }
    $script:stage++
    if ($frame.Count -ne 8 -or [Target465]::Changes -ne $changes) { throw 'changes' }
    if ($expected.Count -and ($frame -join ' ') -cne ($expected -join ' ')) { throw 'frame' }
    if ($floor -and $form.MinimumSize.Height -ne $floor) { throw 'minimum' }
    $script:stage++
    if ($signal -ne ($s.Count -eq 4)) { throw 'signal' }
    if ($signal) {
        if ($w -lt 72 -or $h -ne 34 -or $s[0] -lt $area.Left -or $s[1] -lt $area.Top -or
            $s[0]+$w -gt $area.Right -or $s[1]+$h -gt $area.Bottom) { throw 'bounds' }
        $script:stage++
        if ([Math]::Abs(2*$s[0]+$w-2*$frame[0]-$frame[2]) -gt 2) { throw 'center' }
        $top = if ($frame[1] -ge $h) { $frame[1]-$h } else { $frame[1] }
        if ([Math]::Abs($s[1]-$top) -gt 1) { throw 'fallback' }
        if ($i -eq 0 -and ($w -gt 110 -or $s[0] -lt 457 -or $s[0]+$w -gt 567)) { throw 'narrow' }
    }
}
function End-Result {
    Wait-Blank 2550
    if ([Target465]::Signal($child).Count -ne 2) { throw 'timeout' }
}
function Stop-Tray {
    [Target465]::PanelCommand($child,$panel,204,$true)
    if (!$child.WaitForExit(6000) -or $child.ExitCode -ne 0 -or [Target465]::Running()) { throw 'exit' }
    $child.Dispose()
    $script:child=$null
}
# 面板的确认框可能成为前台。此时只允许向本次被测程序确认，空窗始终只泵消息和检查自己的外框。
function Wait-Choice([int]$decision) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.ElapsedMilliseconds -lt 5500) {
        if (![Target465]::Isolated()) {throw 'desktop'}
        [Windows.Forms.Application]::DoEvents()
        if ($decision -ne 2) {
            [Target465]::Sample()
            if ([Target465]::Changes -ne 1) { throw 'choice moved' }
        }
        if ([Target465]::Receipt($child,$panel) -eq $decision) { return }
        [Threading.Thread]::Sleep(25)
    }
    throw 'missing receipt'
}
function Confirm-Current([bool]$accept) {
    $rc = [Target465]::Quick($child,$panel,$true,$true,[bool]$script:plain)
    if ($rc) { exit $rc }
    $script:stage++
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (![Target465]::Respond($child,$accept)) {
        if ($timer.ElapsedMilliseconds -gt 4500) { throw 'no_confirm' }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(16)
    }
    $script:stage++
    if ($accept) { Wait-Choice 1 } else { Wait-Choice 3 }
    if ((Rule-Stamp) -cne $stamp) { throw 'disk authorization' }
}

function Assert-Hint([string]$part,[bool]$ready=$false) {
    $msg=[Target465]::Hint($child,$panel,$part,$ready)
    $expected = switch -Exact ($part) {
        '选中应用' { '选中应用，查看同类新窗口能否用这次试调。' }
        '试调只放大窗口时' { '试调只放大窗口时，可在这里确认。大小合适就保留原样。' }
        '确认后只放大' { '点「用这次试调…」核对尺寸，确认后只放大同类新窗口。' }
        '本次运行只放大' { '此应用已启用这次试调，本次运行只放大同类新窗口。' }
        '还需勾选「试调时少改宽高」' { '还需勾选「试调时少改宽高」，再试调一次。' }
        '保留原样' { '暂无改过大小的试调可用，窗口合适就保留原样。' }
        '确认后才' { '点「用这次试调…」核对尺寸，确认后才用于同类新窗口。' }
        '已启用这次试调' { '此应用已启用这次试调，仅在本次运行中对同类新窗口生效。' }
        '已暂停' { '自动适配已暂停，恢复后才能为新窗口选择试调结果。' }
        default { throw 'unknown check' }
    }
    if ($msg -cne $expected) { throw 'incomplete hint' }
    $face=[Drawing.Font]::new('Microsoft YaHei UI',14,[Drawing.FontStyle]::Regular,[Drawing.GraphicsUnit]::Pixel)
    try {
        $ink=[Windows.Forms.TextRenderer]::MeasureText($msg,$face)
        if ($ink.Width -gt 590 -or $ink.Height -gt 22) { throw 'text overflow' }
    } finally { $face.Dispose() }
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
    $child = [Diagnostics.Process]::Start($info)
    $stage = 111
    $panel = [Target465]::Panel($child)
    [Target465]::WaitState($child,$panel,0)
    $stage = 90
    $form = New-Blank -Fixed
    $handle = $form.Handle
    Wait-Blank 300
    $rc = [Target465]::CheckProblem($child,$panel)
    if ($rc) { exit $rc }
    Close-Blank
    $stage=98
    [Target465]::Keys($child,$panel,$true)
    [Target465]::Keys($child,$panel,$false)
    $stage=1010
    $form = New-Blank
    $handle = $form.Handle
    Wait-Blank 400
    $rc = [Target465]::CheckMenu($child,$panel)
    if ($rc) { exit $rc }
    Close-Blank
    $stage=1020
    [Target465]::Keys($child,$panel,$true)
    [Target465]::Keys($child,$panel,$false)
    if ((Rule-Stamp) -cne 'absent') { throw 'unexpected permission' }
    Stop-Tray
    # 模拟六条完全停用、无对应程序的记录，独立目录，不创建任何可自动适配的应用。
    $stage = 675
    $only = Join-Path $env:LOCALAPPDATA 'inert'
    $fakeDir=Join-Path $only 'AdaptiveWM'
    $null=[IO.Directory]::CreateDirectory($fakeDir)
    $inert=foreach($n in 1..6) {
        @{key=('app_'+$n.ToString('x32'));name="AWM-Offline-$n.exe";class='InactiveSample';enabled=$false;size=@(602,422);area=@(0,0,1024,720);dpi=96;monitor='mon_0000000000000000'}
    }
    $fakePath=Join-Path $fakeDir 'smart-apps-v1.json'
    [IO.File]::WriteAllText($fakePath,(ConvertTo-Json -InputObject @($inert) -Compress -Depth 5))
    $check=(Get-FileHash -LiteralPath $fakePath).Hash
    $child=[Diagnostics.Process]::Start((Start-Info $env:AWM_TEST_EXE $only))
    $panel=[Target465]::Panel($child)
    $stage = 676
    [Target465]::LongList($child,$panel)
    Stop-Tray
    if ((Get-FileHash -LiteralPath $fakePath).Hash -cne $check) {throw 'inert records changed'}
    # 原始 15 组从全新进程的空状态开始，不将预期中的问题提示当作初始提示。
    $stage = 111
    $child = [Diagnostics.Process]::Start($info)
    $panel = [Target465]::Panel($child)
    [Target465]::WaitState($child,$panel,0)
    $stage = 670
    [Target465]::Layout($child,$panel,$false,$false)
    $stage = 671
    [Target465]::Keys($child,$panel,$true)
    [Target465]::Layout($child,$panel,$true,$false)
    $stage = 672
    [Target465]::Preset($child,$panel)
    [Target465]::InsetFocus($child,$panel)
    [Target465]::Keys($child,$panel,$false)
    [Target465]::Layout($child,$panel,$false,$false)
    if (Test-Path -LiteralPath (Join-Path $root 'AdaptiveWM/tray-hotkeys-v1.json')) { throw 'settings saved' }
    [Target465]::Guard($child,$panel,211,$false)
    [Target465]::Guard($child,$panel,210,$false)
    $stage = 112
    $form = New-Blank
    $handle = $form.Handle
    Wait-Blank 700
    $before = [Target465]::Frame()
    $stage = 113
    if ([Target465]::Changes -or [Target465]::State($child,$panel) -ne 8) { throw 'unsolicited' }
    if (($before -join ' ') -cne '22 12 980 695 15 12 994 702') { throw 'incorrect fixture' }
    $stage = 114
    if ((Rule-Stamp) -cne 'absent') { throw 'authorization' }
    # 从自建空窗进入产品的添加应用确认框，不直接写批准文件。
    [Target465]::Action($child,$panel,2)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (![Target465]::Approve($child)) {
        if ($timer.ElapsedMilliseconds -gt 4000) { throw 'consent' }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(16)
    }
    $stage = 115
    while ([Target465]::State($child,$panel) -ne 1) {
        if ($timer.ElapsedMilliseconds -gt 7000) { throw 'confirmation' }
        [Windows.Forms.Application]::DoEvents()
        [Threading.Thread]::Sleep(25)
    }
    if ([Target465]::Changes -ne 0) { throw 'authorization moved' }
    $stamp = Rule-Stamp
    if ($stamp -ceq 'absent') { throw 'not stored' }
    Close-Blank
    $stage = 116
    [Target465]::Layout($child,$panel,$false,$true)
    Assert-Hint '试调只放大窗口时'
    [Target465]::Guard($child,$panel,211,$true)
    Assert-Hint '还需勾选「试调时少改宽高」'
    [Threading.Thread]::Sleep(1300)
    # 选中原应用。窄窗上方只有 3 像素，内部仅留水平居中 110 像素。
    $stage = 117
    $regular = $startBounds
    $startBounds=[Drawing.Rectangle]::new(395,3,234,702)
    $form = New-Blank 693 160
    $handle = $form.Handle
    Wait-Blank 1350
    if ([Target465]::Changes -or [Target465]::Option($child,$panel)) {throw 'unexpected offer'}
    $stage = 118
    [Target465]::Action($child,$panel,1)
    Check-Result 0 5 0 693 $true @(402,3,220,695,395,3,234,702) 5
    $stage = 135
    End-Result
    Close-Blank
    $startBounds=$regular
    [Threading.Thread]::Sleep(850)
    $stage = 136
    [Target465]::Guard($child,$panel,210,$true)
    Assert-Hint '保留原样'
    [Threading.Thread]::Sleep(1100)
    # 原授权加双选。只有用户主动试调并明确确认后才可能应用重算结果。
    $stage = 137
    $form=New-Blank 693
    $handle=$form.Handle
    Check-Result 1 -1 0 693 $false $before 1
    $stage = 145
    [Target465]::Action($child,$panel,1)
    $revised = @(120,12,783,686,113,12,797,693)
    Check-Result 2 10 1 693 $true $revised 1
    $stage = 155
    End-Result
    $stage = 240
    Assert-Hint '确认后才' $true
    $rc = [Target465]::Quick($child,$panel,$true,$false)
    if ($rc) { exit $rc }
    Assert-Hint '确认后才' $true
    Confirm-Current $false
    Assert-Hint '确认后才' $true
    $stage = 244
    Confirm-Current $true
    Assert-Hint '已启用这次试调' $true
    $stage = 248
    Close-Blank
    [Threading.Thread]::Sleep(1150)
    # 从相同的自然初始外框新开另一扇，按新方案静默调整。撤销不撤回规则。
    $stage = 156
    $form=New-Blank 693
    $handle=$form.Handle
    Check-Result 3 -1 1 693 $false $revised 3
    $stage = 165
    [Target465]::Action($child,$panel,3)
    Check-Result 4 3 2 693 $true $before 3
    Assert-Hint '已启用这次试调' $true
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
    [Target465]::BeginChoice($child,$panel)
    Wait-Choice 2
    Assert-Hint '保留原样'
    [Threading.Thread]::Sleep(1100)
    $stage = 196
    $form=New-Blank
    $handle=$form.Handle
    Check-Result 7 -1 1 0 $false @(143,49,737,590,136,49,751,597) 2
    $stage = 206
    Close-Blank
    # 自建空窗，大小自然出现。和原来一样，面板中这款应用已启用，只允许自动改到 737 × 590。
    # 旧内核在 499 × 390 将建议整档放大。这里用同一位置，逐像素核实新内核的两个结果。
    foreach ($w in 499,500) {
        $i = 8 + ($w-499)*2
        $stage = 410+$i
        $startBounds = [Drawing.Rectangle]::new(255,125,($w+14),397)
        $form = New-Blank
        $handle = $form.Handle
        $initial = @(262,125,$w,390,255,125,($w+14),397)
        Check-Result $i -1 0 0 $false $initial $i
        [Target465]::Action($child,$panel,1)
        Check-Result ($i+1) 4 0 0 $true $initial $i
        Assert-Hint '保留原样'
        End-Result
        Close-Blank
        [Threading.Thread]::Sleep(850)
    }
    # 真正的小窗仍会放大。自动没有获准改到该尺寸，主动试调可以，撤销后不能再确认该样本。
    $stage = 424
    $startBounds = [Drawing.Rectangle]::new(345,182,334,247)
    $form=New-Blank
    $handle=$form.Handle
    $small=@(352,182,320,240,345,182,334,247)
    Check-Result 12 -1 0 0 $false $small 12
    [Target465]::Action($child,$panel,1)
    Check-Result 13 2 1 0 $true @(184,111,655,427,177,111,669,434) 12
    Assert-Hint '确认后才' $true
    End-Result
    [Target465]::Action($child,$panel,3)
    Check-Result 14 3 2 0 $true $small 12
    Assert-Hint '保留原样'
    End-Result
    Close-Blank
    $rc = [Target465]::Quick($child,$panel,$false,$false)
    if ($rc) { exit $rc }
    # 默认两项都关闭。已添加应用的普通试调，先拒绝，再确认。均不得移动当前窗。
    $stage = 605
    [Target465]::Uncheck($child,$panel,210)
    Assert-Hint '还需勾选「试调时少改宽高」'
    [Target465]::Uncheck($child,$panel,211)
    Assert-Hint '试调只放大窗口时'
    $form=New-Blank
    $handle=$form.Handle
    $roomy=@(184,65,655,547,177,65,669,554)
    Check-Result 15 -1 0 0 $false $small 12
    [Target465]::Action($child,$panel,1)
    Check-Result 16 2 1 0 $true $roomy 12
    $stage=620
    End-Result
    Assert-Hint '确认后只放大' $true
    $script:plain=$true
    Confirm-Current $false
    Assert-Hint '确认后只放大' $true
    Confirm-Current $true
    Assert-Hint '本次运行只放大' $true
    [Target465]::Guard($child,$panel,211,$false)
    [Target465]::Guard($child,$panel,210,$false)
    if (([Target465]::ChoiceFrame($child,$panel) -join ' ') -cne ($roomy -join ' ')) { throw 'moved on confirmation' }
    Close-Blank
    [Threading.Thread]::Sleep(650)
    $stage=630
    $form=New-Blank
    $handle=$form.Handle
    Check-Result 17 -1 1 0 $false $roomy 15
    [Target465]::Action($child,$panel,3)
    Check-Result 18 3 2 0 $true $small 15
    Assert-Hint '本次运行只放大' $true
    End-Result
    Close-Blank
    [Threading.Thread]::Sleep(650)
    # 同一宽高的建议，面对新窗却要缩小一轴 1px，不允许写。
    $startBounds = [Drawing.Rectangle]::new(50,66,670,257)
    $form=New-Blank
    $handle=$form.Handle
    Check-Result 19 -1 0 0 $false @(57,66,656,250,50,66,670,257) 16
    Close-Blank
    [Threading.Thread]::Sleep(650)
    # 原授权原本可调到 737×590，用户刚选的临时选择不能落回原授权。
    $startBounds = $regular
    $form=New-Blank
    $handle=$form.Handle
    Check-Result 20 -1 0 0 $false $before 17
    Close-Blank
    $stage=660
    [Target465]::Keys($child,$panel,$true)
    [Target465]::Keys($child,$panel,$false)
    Assert-Hint '本次运行只放大' $true
    $stage = 207
    [Target465]::PanelCommand($child,$panel,202,$false)
    [Target465]::WaitState($child,$panel,1)
    Assert-Hint '已暂停'
    $stage = 202
    Stop-Tray
    if ((Rule-Stamp) -cne $stamp) { throw 'authorization changed' }
    exit 0
} catch {
    $site = [Target465]::Where
    if (!$site) { $site = $_.InvocationInfo.ScriptLineNumber }
    # 只把拒绝位置和检查阶段这两个整数送回。保留原生窗口数据在私有桌面上。
    exit (10000*$site+$stage)
} finally {
    if ($null -ne $child) {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(5000) }
        $child.Dispose()
    }
    if ($null -ne $form -and !$form.IsDisposed) { $form.Dispose() }
}
