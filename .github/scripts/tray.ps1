# 仅在外层专门创建并切入的桌面上，给普通空白靶窗和受测主程序各用一个进程。
param([switch]$BlankTarget)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/501-integration' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:AWM_TEST_DESKTOP -cnotmatch '\AAWM495[a-f0-9]{32}\z') { exit 101 }
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Threading;
using System.Text;
using System.Runtime.InteropServices;
public static class Target495 {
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
        if(!Isolated() || WindowClass(p,h)!=panel || (id!=2 && id!=205 && id!=6 && id!=7 && id!=213 && id!=8 && id!=12 && id!=313 && id!=18 && id!=214)) throw Refused();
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
    [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",ExactSpelling=true)] static extern IntPtr Send(IntPtr h,uint msg, IntPtr w, IntPtr l,uint flags,uint ms,out UIntPtr result);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr Style(IntPtr h,int index);
// 全程只给同一私有桌面刚启动的面板送消息，不读任何窗体标题。
    static bool SignalPanel(Process p,IntPtr h,uint id,IntPtr w,IntPtr l) =>
        Isolated() && WindowClass(p,h)==panel && Send(h,id,w,l,0x23,1000,out _)!=IntPtr.Zero;
    static bool StillHome(Process p,IntPtr h) =>
        Isolated() && (Parked(p,h) || (WindowClass(p,h)==panel && Ours(p,GetDlgItem(h,218)) && !Ours(p,GetDlgItem(h,317))));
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
    public static int Quick(Process p,IntPtr h,int kind) { bool offer=true;
        bool home=kind<=1; int item=home?0:kind==3?2:1;
        var label=kind switch {0=>"跳过",1=>"恢复",2=>"开启全局智能适配",3=>"结束本次全局适配",_=>throw Refused()};
        if(kind>1&&!Parked(p,h))return 1216;
        if(!Isolated()||MenuState(p,h)!=0||!StillHome(p,h))return 1201;
        if(blank!=IntPtr.Zero && GetForegroundWindow()==blank && !AllowSetForegroundWindow(p.Id))return 1202;
        if(home){
            if(!VisibleHome(p,h)||!HasExceptions(p,h)||!PostMessageW(h,0x800b,(IntPtr)1,(IntPtr)0x202))return 1221;
            var limit=Stopwatch.StartNew();
            while(GetForegroundWindow()!=h && limit.ElapsedMilliseconds<1600) Thread.Sleep(20);
            if(GetForegroundWindow()!=h||!HasExceptions(p,h)||!Command(p,h,220))return 1222;
        } else if(!PostMessageW(h,0x800b,(IntPtr)1,(IntPtr)0x205))return 1203;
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
        if(menu==IntPtr.Zero||GetMenuItemCount(menu)!=(home?1:kind==2?3:4))return 1206;
        var name=new StringBuilder(512);
        if(GetMenuStringW(menu,(uint)item,name,512,0x400)<=0)return 1207;
        if(!name.ToString().Contains(label) || (kind<=1 && !name.ToString().Contains("pwsh",StringComparison.OrdinalIgnoreCase)))return 1208;
        if(Ready()) {
            if(!Ready()||!offer||IntPtr.Size!=8||!GetMenuItemRect(IntPtr.Zero,menu,(uint)item,out var r))return 1210;
            var pt=new Pt {x=(r.x+r.r)/2,y=(r.y+r.b)/2};
            if(WindowFromPoint(pt)!=popup||!Ready()||!SetCursorPos(pt.x,pt.y))return 1211;
            Thread.Sleep(120);
            if(!Ready()||!GetCursorPos(out var now)||pt.x!=now.x||pt.y!=now.y||
               WindowFromPoint(now)!=popup || !GetMenuItemRect(IntPtr.Zero,menu,(uint)item,out var again) ||
               !again.Equals(r)||!Isolated())return 1212;
            if(SendInput(2,new[]{new Input{flags=2},new Input{flags=4}},Marshal.SizeOf<Input>())!=2)return 1215;
        } else if(!Ready()||!SignalPanel(p,h,0x1f,IntPtr.Zero,IntPtr.Zero))return 1213;
        watch.Restart();
        while(MenuState(p,h)==1 && watch.ElapsedMilliseconds<1600)Thread.Sleep(15);
        return MenuState(p,h)==0 ? 0 : 1214;
    }
    public static void Action(Process p,IntPtr h,int slot) {
        if(!Isolated() || WindowClass(p,h)!=panel || !IsWindowEnabled(h) || slot<1 || slot>3 ||
            GetForegroundWindow()!=blank || !IsWindowVisible(blank) || GetWindowThreadProcessId(blank,out uint pid)!=GetCurrentThreadId()
            || pid!=Environment.ProcessId || !PostMessageW(h,0x312,(IntPtr)slot,(IntPtr)(((0x36+slot)<<16)|3))) throw Refused();
    }
    public static bool Respond(Process p,bool approve) {
        var q=GetForegroundWindow();
        if(!Isolated())throw Refused();
        if(WindowClass(p,q)!=dialog)return false;
        if(!Ours(p,GetDlgItem(q,7))||!Ours(p,GetDlgItem(q,6)) || !Command(p,q,approve?6:7))throw Refused();
        return true;
    }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int x,y,r,b; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h,int id,out Rect r,int size);
    static IntPtr blank;
    public static void Click(Process p,IntPtr h,int id) {
        if((id!=215 && id!=216 && id!=209 && id!=218 && id!=217 && id!=317 && id!=219)
         || WindowClass(p,h)!=panel || !IsWindowEnabled(h) || !Command(p,h,id)) throw Refused();
    }
    public static bool VisibleButton(Process p,IntPtr h,int id) =>
        WindowClass(p,h)==panel && Button(p,h,GetDlgItem(h,id),id);
    public static bool Group(Process p,IntPtr h,string text) => Label(p,h,18).Contains(text);
    public static bool IsState(Process p,IntPtr h,string text) => Label(p,h,8)==text;
    public static bool Result(Process p,IntPtr h,string text) => Label(p,h,7).Contains(text);
    public static bool Detail(Process p,IntPtr h,string text) => Label(p,h,2).Contains(text);
    public static bool Confirmation(Process p,IntPtr h,string text) => Label(p,h,205).Contains(text);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr GetPropW(IntPtr h,string name);
    static bool OwnTarget() => Isolated() && GetForegroundWindow()==blank && IsWindowVisible(blank)
        && GetWindowThreadProcessId(blank,out var pid)==GetCurrentThreadId() && pid==Environment.ProcessId;
    // Only message-only windows tagged by the launched group service, never send global keys.
    public static int Selection(Process p,int key){
        if(!OwnTarget() || p.HasExited || (key!=1 && key!=5)) throw Refused();
        var hwnd=IntPtr.Zero; var recv=IntPtr.Zero; long first=long.MaxValue;
        int count=0;
        for(int n=0;n<128;n++){
            hwnd=FindWindowExW((IntPtr)(-3),hwnd,"STATIC",null);
            if(hwnd==IntPtr.Zero)break;
            if(GetWindowThreadProcessId(hwnd,out uint pid)==0 || pid!=p.Id)continue;
            long serial=GetPropW(hwnd,"AdaptiveWM.Selection.Owner").ToInt64();
            if(serial<=0)continue;
            count++;
            // First owned receiver handles selection. The later one is for cycle hotkeys.
            if(serial<first){first=serial;recv=hwnd;}
        }
        if(count!=2 || recv==IntPtr.Zero || !OwnTarget() || p.HasExited ||
           GetWindowThreadProcessId(recv,out uint owner)==0 || owner!=p.Id ||
           GetPropW(recv,"AdaptiveWM.Selection.Owner").ToInt64()!=first ||
           !PostMessageW(recv,0x312,(IntPtr)key,(IntPtr)(key==1?(0x47<<16)|3:13<<16)))throw Refused();
        return count;
    }
    static IntPtr Surface(Process p,bool hint) {
        if(!Isolated())throw Refused();
        string cls=hint?"AdaptiveWM_SelectionCount":"AdaptiveWM_SelectionGroup";
        var h=FindWindowExW(IntPtr.Zero,IntPtr.Zero,cls,null);
        return WindowClass(p,h)==cls ? h:IntPtr.Zero;
    }
    public static bool Shown(Process p,bool hint) => Surface(p,hint)!=IntPtr.Zero;
    [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr process,uint flags);
    static void Right(Process p,IntPtr h,Pt pt) {
        if(!OwnTarget() || WindowClass(p,h)!="AdaptiveWM_SelectionGroup" || WindowFromPoint(pt)!=h ||
           !SetCursorPos(pt.x,pt.y))throw Refused();
        Thread.Sleep(70);
        if(!OwnTarget()||!GetCursorPos(out var now)||pt.x!=now.x||pt.y!=now.y||
           WindowFromPoint(now)!=h || !Ours(p,h) ||
           SendInput(2,new[]{new Input{flags=8},new Input{flags=16}},Marshal.SizeOf<Input>())!=2)throw Refused();
    }
    public static int Menus(Process p) {
        var h=Surface(p,false);
        if(!OwnTarget() || h==IntPtr.Zero || !GetWindowRect(h,out var r) || r.r-r.x<96 || r.b-r.y!=24 ||
           r.x<0 || r.y<0 || r.b>720 || r.r>1024 || IntPtr.Size!=8)return 1501;
        var pt=new Pt{x=r.x+15*(r.r-r.x)/100,y=(r.y+r.b)/2};
        uint count=0;
        for(int i=0;i<8;i++){
            Right(p,h,pt);
            Thread.Sleep(220);
            const string cls="AdaptiveWM_SelectionGroup";
            var m=FindWindowExW(IntPtr.Zero,IntPtr.Zero,cls,null);
            if(m==h)m=FindWindowExW(IntPtr.Zero,h,cls,null);
            if(!OwnTarget()||m==h||WindowClass(p,m)!=cls||!GetWindowRect(m,out var b))return 1502;
            if(b.r-b.x!=176 || b.b-b.y!=76 || (b.b!=r.y && b.y!=r.b))return 1503;
            var mid=new Pt{x=(b.x+b.r)/2,y=(b.y+b.b)/2};
            if(WindowFromPoint(mid)!=m||!SetCursorPos(mid.x,mid.y))return 1504;
            Thread.Sleep(270);
            if(!OwnTarget()||!Ours(p,m)||WindowFromPoint(mid)!=m||!Ours(p,h) ||
                !GetWindowRect(h,out var t)||!t.Equals(r))return 1505;
            Right(p,h,pt);
            Thread.Sleep(190);
            if(Ours(p,m)||!OwnTarget()||Surface(p,false)!=h)return 1506;
            var used=GetGuiResources(p.Handle,0);
            if(used==0)return 1507;
            if(i==1)count=used;
            if(i==7 && used>count+2)return 1508;
        }
        return 0;
    }
    public static void MoveAcross(Process p,IntPtr h){
        if(!OurPanel(p,h))throw Refused();
        foreach(int id in new[]{218,216,218}){
            var key=GetDlgItem(h,id);
            if(!Button(p,h,key,id))throw Refused();
            foreach(var pos in new[]{0x00040004,-1}){
                if(!Button(p,h,key,id)||Send(key,0x200,IntPtr.Zero,(IntPtr)pos,0x23,900,out _)==IntPtr.Zero)throw Refused();
            }
        }
        if(!SignalPanel(p,h,0x31a,IntPtr.Zero,IntPtr.Zero))throw Refused();
    }
    public static void ChooseFirst(Process p){
        var h=Surface(p,false);
        if(!OwnTarget() || h==IntPtr.Zero || !GetWindowRect(h,out var r) || r.r-r.x<96 || r.b-r.y!=24
          || r.x<0 || r.y<0 || r.b>720 || r.r>1024 || IntPtr.Size!=8) throw Refused();
        var pt=new Pt{x=r.x+15*(r.r-r.x)/100,y=(r.y+r.b)/2};
        if(WindowFromPoint(pt)!=h || !SetCursorPos(pt.x,pt.y))throw Refused();
        Thread.Sleep(90);
        if(!OwnTarget() || !GetCursorPos(out var now) || pt.x!=now.x || pt.y!=now.y ||
           WindowFromPoint(now)!=h || Surface(p,false)!=h || !GetWindowRect(h,out var again) ||
           !again.Equals(r) || !AllowSetForegroundWindow(p.Id))throw Refused();
        if(SendInput(2,new[]{new Input{flags=2},new Input{flags=4}},Marshal.SizeOf<Input>())!=2)throw Refused();
    }
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    static IntPtr parked;
    static bool OurPanel(Process p,IntPtr h) {
        if(!Isolated()||p.HasExited||h==IntPtr.Zero||GetWindowThreadProcessId(h,out uint pid)==0||pid!=p.Id)return false;
        var value=new StringBuilder(128);
        return GetClassNameW(h,value,128)>0 && value.ToString()==panel;
    }
    public static bool Parked(Process p,IntPtr h) => h==parked && OurPanel(p,h) && (!IsWindowVisible(h)||IsIconic(h));
    public static void Hide(Process p,IntPtr h) {
        if(!OurPanel(p,h)||!Button(p,h,GetDlgItem(h,218),218)||!Command(p,h,208)) throw Refused();
        parked=h;
    }
    public static void Unpark(Process p,IntPtr h) {
        if(!Parked(p,h)||!PostMessageW(h,0x800b,(IntPtr)1,(IntPtr)0x202))throw Refused();
    }
    public static bool HasExceptions(Process p,IntPtr h) {
        if(!OurPanel(p,h) || !IsWindowVisible(h) || IsIconic(h))throw Refused();
        // Ours also insists the button be visible, which is exactly the property under test.
        var button=GetDlgItem(h,220);
        if(button==IntPtr.Zero || GetParent(button)!=h || GetWindowThreadProcessId(button,out uint pid)==0 || pid!=p.Id)throw Refused();
        return IsWindowVisible(button);
    }
    public static bool VisibleHome(Process p,IntPtr h) =>
        OurPanel(p,h) && IsWindowVisible(h) && !IsIconic(h) && Button(p,h,GetDlgItem(h,218),218);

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
    public static int[] Frame() {
        Sample();
        if(!Isolated() || GetForegroundWindow()!=blank ||
           DwmGetWindowAttribute(blank,9,out var v,Marshal.SizeOf<Rect>())!=0) throw Refused();
        return new[]{v.x,v.y,v.r-v.x,v.b-v.y,last.x,last.y,last.r-last.x,last.b-last.y};
    }
}
'@
if (![Target495]::Isolated($env:AWM_TEST_DESKTOP)) { exit 102 }
if (!$BlankTarget) {
    if (![Target495]::Medium($true)) { exit 103 }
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
if ([Console]::ReadLine() -cne [string]$PID -or ![Target495]::Medium($false)) { exit 109 }
Add-Type -AssemblyName System.Windows.Forms
if ([Target495]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) -eq [IntPtr]::Zero) { exit 104 }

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
        [Target495]::Begin($blank.Handle)
        $blank.add_LocationChanged([Target495]::Changed)
        $blank.add_SizeChanged([Target495]::Changed)
        [Windows.Forms.Application]::DoEvents()
        if ($blank.Bounds -ne $startBounds -or [Target495]::GetForegroundWindow() -ne $blank.Handle) { throw 'start' }
        return $blank
    } catch { $blank.Dispose(); throw }
}
function Close-Blank {
    $form.remove_LocationChanged([Target495]::Changed)
    $form.remove_SizeChanged([Target495]::Changed)
    $form.Dispose()
    if (!$form.IsDisposed -or $form.IsHandleCreated) { throw 'dispose' }
}
function Start-Info([string]$exe, [string]$root) {
    if (![Target495]::Isolated() -or [Target495]::Running()) { throw 'busy' }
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
        ![Target495]::Isolated() -or [Target495]::GetForegroundWindow() -ne $handle) { throw 'identity' }
    [Target495]::Sample()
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
function Stop-Tray {
    [Target495]::PanelCommand($child,$panel,204,$true)
    if (!$child.WaitForExit(6000) -or $child.ExitCode -ne 0 -or [Target495]::Running()) { throw 'exit' }
    $child.Dispose()
    $script:child=$null
}
function Tray-Choice([int]$kind) {
    [Target495]::Hide($child,$panel)
    Wait-For { [Target495]::Parked($child,$panel) }
    [Threading.Thread]::Sleep(300)
    $rc=[Target495]::Quick($child,$panel,$kind)
    if ($rc) { exit ($rc+1000*$kind) }
}
function Return-Home {
    [Threading.Thread]::Sleep(350)
    if (![Target495]::Parked($child,$panel)) { throw 'unexpected show' }
    [Target495]::Unpark($child,$panel)
    Wait-For { [Target495]::VisibleHome($child,$panel) }
}
function Wait-For([scriptblock]$predicate) {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while ($timer.ElapsedMilliseconds -lt 4200) {
        if (![Target495]::Isolated() -or $child.HasExited) { throw 'isolation' }
        [Windows.Forms.Application]::DoEvents()
        if (& $predicate) { return }
        [Threading.Thread]::Sleep(20)
    }
    throw 'timeout'
}
function Press([int]$id) {
    [Target495]::Click($child,$panel,$id)
    [Threading.Thread]::Sleep(210)
}
function State([string]$label) {
    Wait-For { [Target495]::IsState($child,$panel,$label) }
}
function View([int]$id) {
    Wait-For { [Target495]::VisibleButton($child,$panel,$id) }
}
function Record([int]$i,[int]$changes,[int[]]$expected,[int]$enabled) {
    Wait-Blank 1650
    $frame = [Target495]::Frame()
    $record = (@($i,[Target495]::Changes,0,0,0,0,$enabled)+$frame) -join ' '
    [IO.File]::AppendAllText($env:AWM_TEST_RECEIPT,$record+[Environment]::NewLine)
    if ([Target495]::Changes -ne $changes -or ($frame -join ' ') -cne ($expected -join ' ')) { throw 'frame' }
    if ((Rule-Stamp) -cne 'absent') { throw 'rules' }
}
$stage=110
$child=$form=$null
try {
    $area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    if ($area.X -ne 0 -or $area.Y -ne 0 -or $area.Width -ne 1024 -or $area.Height -ne 720) { throw 'work area' }
    $startBounds=[Drawing.Rectangle]::new(345,182,334,247)
    $small=@(352,182,320,240,345,182,334,247)
    $goal=@(184,111,655,427,177,111,669,434)
    $root=Join-Path $env:LOCALAPPDATA 'case'
    $null=[IO.Directory]::CreateDirectory($root)
    $path=Join-Path $root 'AdaptiveWM/smart-apps-v1.json'
    if ((Rule-Stamp) -cne 'absent') { throw 'dirty' }
    $info=Start-Info $env:AWM_TEST_EXE $root
    $child=[Diagnostics.Process]::Start($info)
    $panel=[Target495]::Panel($child)
    $stage=111
    State '仅手动试调'
    View 218
    if ([Target495]::HasExceptions($child,$panel)) { throw 'scope off' }
    [Target495]::MoveAcross($child,$panel)
    Press 216
    View 206
    Press 209
    View 317
    Press 317
    Press 215
    View 218
    $stage=112
    Tray-Choice 2
    Wait-For { [Target495]::Respond($child,$false) }
    Return-Home
    State '仅手动试调'
    $form=New-Blank
    $handle=$form.Handle
    Record 0 0 $small 0
    $stage=113
    Tray-Choice 2
    Wait-For { [Target495]::Respond($child,$true) }
    Return-Home
    State '智能适配中'
    $form.Activate()
    Record 1 0 $small 1
    Close-Blank
    $stage=114
    $form=New-Blank
    $handle=$form.Handle
    Record 2 1 $goal 1
    if (![Target495]::Result($child,$panel,'已调整')) { throw 'missing result' }
    if (![Target495]::Detail($child,$panel,"左上角左移168像素、上移71像素") -or ![Target495]::Detail($child,$panel,"撤销本窗")) { throw "changed detail" }
    $stage=201
    Wait-For { [Target495]::HasExceptions($child,$panel) }
    $rc=[Target495]::Quick($child,$panel,0)
    if ($rc) {exit $rc}
    Wait-For { [Target495]::Confirmation($child,$panel,'本次运行将跳过') }
    $form.Activate()
    Wait-Blank 300
    $stage=115
    [Target495]::Action($child,$panel,3)
    Record 3 2 $small 1
    if (![Target495]::Result($child,$panel,"已撤销自动调整") -or ![Target495]::Result($child,$panel,"320×240") -or ![Target495]::Detail($child,$panel,"已恢复打开时的位置和大小") -or [Target495]::Detail($child,$panel,"撤销本窗")) { throw "undo detail" }
    Close-Blank
    $stage=202
    $form=New-Blank
    $handle=$form.Handle
    Record 4 0 $small 1
    $stage=203
    $rc=[Target495]::Quick($child,$panel,1)
    if ($rc) {exit (100+$rc)}
    Wait-For { [Target495]::Confirmation($child,$panel,'已恢复') }
    $form.Activate()
    Record 5 0 $small 1
    Close-Blank
    $stage=204
    $form=New-Blank
    $handle=$form.Handle
    Record 6 1 $goal 1
    if (![Target495]::Result($child,$panel,"已调整") -or ![Target495]::Detail($child,$panel,"撤销本窗")) { throw "new result" }
    Close-Blank
    $stage=116
    [Target495]::PanelCommand($child,$panel,202,$false)
    State '已暂停'
    Wait-For { ![Target495]::HasExceptions($child,$panel) }
    $form=New-Blank
    $handle=$form.Handle
    Record 7 0 $small 0
    Close-Blank
    $stage=117
    [Target495]::PanelCommand($child,$panel,202,$true)
    State '智能适配中'
    Wait-For { [Target495]::HasExceptions($child,$panel) }
    Tray-Choice 3
    Return-Home
    State '仅手动试调'
    $form=New-Blank
    $handle=$form.Handle
    Record 8 0 $small 0
    Close-Blank
    $stage=118
    Press 217
    View 219
    Press 219
    Wait-For { [Target495]::Group($child,$panel,"已开启") }
    $stage=119
    $startBounds=[Drawing.Rectangle]::new(500,230,460,400)
    $c=$form=New-Blank
    $handle=$form.Handle
    Wait-Blank 350
    $startBounds=[Drawing.Rectangle]::new(310,160,480,345)
    $b=$form=New-Blank
    $handle=$form.Handle
    Wait-Blank 350
    $startBounds=[Drawing.Rectangle]::new(40,135,464,405)
    $a=$form=New-Blank
    $handle=$form.Handle
    Wait-Blank 620
    $null=[Target495]::Selection($child,1)
    Wait-For { [Target495]::Shown($child,$true) }
    Wait-Blank 350
    $stage=120
    if (![Target495]::Shown($child,$true)) { throw 'first not selected' }
    $form=$b
    $handle=$form.Handle
    $form.Activate()
    [Target495]::Begin($handle)
    Wait-Blank 450
    $stage=125
    if (![Target495]::Shown($child,$true)) { throw 'second not selected' }
    $form=$c
    $handle=$form.Handle
    $form.Activate()
    [Target495]::Begin($handle)
    Wait-Blank 450
    $stage=126
    if (![Target495]::Shown($child,$true)) { throw 'third not selected' }
    $stage=121
    $null=[Target495]::Selection($child,5)
    Wait-Blank 350
    if ([Target495]::Shown($child,$true)) { throw 'still selecting' }
    if (![Target495]::Group($child,$panel,'已开启')) { throw 'stopped' }
    Wait-For { [Target495]::Shown($child,$false) }
    Wait-Blank 480
    $stage=122
    $check=[Target495]::Menus($child)
    if($check){exit $check}
    [Target495]::ChooseFirst($child)
    Wait-For { [Target495]::GetForegroundWindow() -eq $a.Handle }
    $stage=123
    if ($a.Bounds -ne [Drawing.Rectangle]::new(40,135,464,405) -or
        $b.Bounds -ne [Drawing.Rectangle]::new(310,160,480,345) -or
        $c.Bounds -ne [Drawing.Rectangle]::new(500,230,460,400)) { throw 'group resized' }
    Press 219
    Wait-For { ![Target495]::Shown($child,$false) }
    Wait-For { [Target495]::Group($child,$panel,"编组未开启") }
    $a.Dispose();$b.Dispose();$c.Dispose()
    $stage=124
    Press 215
    View 218
    Press 218
    Wait-For { [Target495]::Respond($child,$true) }
    State '智能适配中'
    [Target495]::PanelCommand($child,$panel,202,$false)
    State '已暂停'
    Press 218
    State '仅手动试调'
    Press 218
    Wait-For { [Target495]::Respond($child,$true) }
    State '智能适配中'
    Stop-Tray
    if ((Rule-Stamp) -cne 'absent') { throw 'new rule' }
    $child=[Diagnostics.Process]::Start($info)
    $panel=[Target495]::Panel($child)
    State '仅手动试调'
    Stop-Tray
    exit 0

} catch {
    $site = [Target495]::Where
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
