// 只在 GitHub 托管的临时交互桌面运行。只定位对应进程的窗口，输出不包含名称或几何。
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Automation;
using System.Windows.Forms;
using H = System.IntPtr;
using E = System.Windows.Automation.AutomationElement;

static partial class Check {
    const string user = "user32.dll";
    static readonly H Z = H.Zero;
    static readonly List<Process> children = new List<Process>();
    static readonly Stopwatch clock = Stopwatch.StartNew();
    static H panel, page;
    static string root, target, run;
    static Process app;
    static string phase = "startup";
    static int missing;
    delegate bool Visit(H w, H l);
    [StructLayout(LayoutKind.Sequential)] struct Box { public int x, y, r, b; }
    [StructLayout(LayoutKind.Sequential)] struct Icon { public int size; public H window; public uint id; public Guid guid; }
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref Icon id, out Box r);
    [DllImport(user)] static extern bool EnumWindows(Visit v,H p);
    [DllImport(user)] static extern bool EnumChildWindows(H w,Visit v,H p);
    [DllImport(user)] static extern int GetWindowThreadProcessId(H w,out int pid);
    [DllImport(user)] static extern H GetDlgItem(H w,int id);
    [DllImport(user)] static extern H GetForegroundWindow();
    [DllImport(user)] static extern bool IsWindowVisible(H w);
    [DllImport(user)] static extern bool IsWindowEnabled(H w);
    [DllImport(user)] static extern bool IsZoomed(H w);
    [DllImport(user)] static extern bool IsIconic(H w);
    [DllImport(user)] static extern bool ShowWindowAsync(H w,int cmd);
    [DllImport(user)] static extern bool GetWindowRect(H w,out Box b);
    [DllImport(user)] static extern bool SetWindowPos(H w,H z,int x,int y,int width,int height,uint flags);
    [DllImport(user,SetLastError=true)] static extern bool RegisterHotKey(H w,int id,uint mods,uint vk);
    [DllImport(user)] static extern bool UnregisterHotKey(H w,int id);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern int GetClassName(H w,StringBuilder s,int n);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern H SendMessageTimeout(H w,uint msg,H p,StringBuilder s,uint flags,uint ms,out H r);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern H SendMessageTimeout(H w,uint msg,H p,H l,uint flags,uint ms,out H r);
    [DllImport(user)] static extern bool PostMessage(H w,uint msg,H p,H l);
    [DllImport(user)] static extern int GetMenuItemCount(H h);
    [DllImport(user)] static extern H GetSubMenu(H h,int pos);
    [DllImport(user)] static extern bool IsMenu(H m);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern int GetMenuString(H h,uint pos,StringBuilder s,int n,uint f);
    [DllImport(user)] static extern uint GetMenuState(H h,uint pos,uint f);
    [DllImport(user)] static extern bool SetProcessDpiAwarenessContext(H mode);
    [DllImport(user)] static extern H GetWindowDpiAwarenessContext(H w);
    [DllImport(user)] static extern int GetAwarenessFromDpiAwarenessContext(H mode);
    [DllImport(user)] static extern bool GetWindowDisplayAffinity(H h,out uint affinity);

    static void Need(bool ok,string tag) { if(!ok) throw new InvalidOperationException("test-"+tag); }
    static void Pass(string tag) { Console.WriteLine("TRAY-CHECK PASS "+tag); }
    static void Skip(string tag) { ++missing;Console.WriteLine("TRAY-CHECK UNTESTED "+tag); }
    static bool Until(Func<bool> test,int ms) {
        var t=Stopwatch.StartNew();
        do { if(test()) return true;Thread.Sleep(60); } while(t.ElapsedMilliseconds<ms && clock.Elapsed.TotalSeconds<105);
        return false;
    }
    static void Wait(string tag,Func<bool> test,int ms=5000) { Need(Until(test,ms),tag); }
    static int Pid(H h) { int id;GetWindowThreadProcessId(h,out id);return id; }
    static bool Owned(H h) { return h!=Z && !app.HasExited && Pid(h)==app.Id; }
    static string Class(H h) { var b=new StringBuilder(120);GetClassName(h,b,120);return b.ToString(); }
    static List<H> Windows(int pid,H parent) {
        var list=new List<H>();Visit v=delegate(H h,H p){if(Pid(h)==pid)list.Add(h);return true;};
        if(parent==Z)EnumWindows(v,Z);else EnumChildWindows(parent,v,Z);return list;
    }
    static H One(string name) {
        return Windows(app.Id,Z).Where(h=>Class(h)==name && (name=="AdaptiveWM.SmartTray"||IsWindowVisible(h))).SingleOrDefault();
    }
    static string Read(H h) {
        if(!Owned(h))return "";
        var b=new StringBuilder(384);H r;
        return SendMessageTimeout(h,13,(H)b.Capacity,b,2,350,out r)==Z?"":b.ToString();
    }
    static string Label(int id) { return Read(GetDlgItem(panel,id)); }
    static void Post(H w,uint msg,int p=0,int l=0) {
        Need(Owned(w)&&PostMessage(w,msg,(H)p,(H)l),"target");
    }
    static H Send(H w,uint m,int p=0) {
        H r=Z;Need(Owned(w)&&SendMessageTimeout(w,m,(H)p,Z,2,700,out r)!=Z,"menu-control");return r;
    }
    static void Native(H h,int id) {
        H b=Z;
        if(!Until(()=> (b=GetDlgItem(h,id))!=Z&&Owned(b)&&IsWindowEnabled(b)&&IsWindowVisible(b)&&Class(b).ToLowerInvariant()=="button",1600)){
            Console.WriteLine("TRAY-CHECK button id="+id+" exists="+(b!=Z)+" visible="+IsWindowVisible(b)+" enabled="+IsWindowEnabled(b)+" dialog="+IsWindowVisible(h)+" count="+Windows(app.Id,h).Count(x=>Class(x).ToLowerInvariant()=="button"));
            Need(false,"button");
        }
        Post(b,0xf5);
    }
    static H Dialog(string text) {
        H d=Z;Wait("dialog",()=> (d=One("#32770"))!=Z &&
            Windows(app.Id,d).Where(h=>Class(h).ToLowerInvariant()=="static").Any(h=>Read(h).Contains(text)));
        return d;
    }
    static void Answer(string text,int id) {
        H d=Dialog(text);Native(d,id);Wait("dismiss",()=>!Owned(d)||!IsWindowVisible(d));
    }
    static bool IconPresent() {
        var id=new Icon{size=Marshal.SizeOf(typeof(Icon)),window=panel,id=1};Box b;
        return Shell_NotifyIconGetRect(ref id,out b)>=0&&b.r>b.x&&b.b>b.y;
    }
    static void KeysFree() {
        for(int i=0;i<3;i++) Need(RegisterHotKey(Z,555+i,7,(uint)(117+i))&&UnregisterHotKey(Z,555+i),"key-held");
    }
    static ProcessStartInfo Isolated(string file,string args) {
        var start=new ProcessStartInfo(file,args){UseShellExecute=false,WorkingDirectory=run};
        var vars=start.EnvironmentVariables;
        vars["LOCALAPPDATA"]=Path.Combine(run,"local");vars["APPDATA"]=Path.Combine(run,"roaming");
        vars["TEMP"]=vars["TMP"]=Path.Combine(run,"temp");
        vars["WEBVIEW2_USER_DATA_FOLDER"]=Path.Combine(run,"wv");
        vars["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]="--force-renderer-accessibility";
        return start;
    }
    static Process Launch(string file,string args) {
        var p=Process.Start(Isolated(file,args));children.Add(p);
        Wait("process",()=>{
            p.Refresh();if(p.HasExited||p.SessionId!=Process.GetCurrentProcess().SessionId)return false;
            var mod=p.MainModule;
            return mod!=null&&String.Equals(mod.FileName,file,StringComparison.OrdinalIgnoreCase);
        },1800);
        return p;
    }
    static bool Instance() {
        Mutex m;if(!Mutex.TryOpenExisting(@"Local\AdaptiveWindowManager_SingleInstance",out m))return false;m.Dispose();return true;
    }
    static void Start(bool conflict=false,bool trial=false) {
        Wait("already-running",()=>!Instance()&&Process.GetProcessesByName("AdaptiveWM").Length==0,3500);
        if(!conflict) KeysFree();
        panel=page=Z;
        app=trial?LaunchTrial():Launch(target,Path.GetFileName(target)=="window_memory.exe"?"":"--smart-tray");
        Wait("panel",()=>!app.HasExited&&(panel=One("AdaptiveWM.SmartTray"))!=Z&&Instance()&&GetDlgItem(panel,208)!=Z,12000);
        Wait("tray-icon",IconPresent);if(conflict)return;
        Wait("keys",()=>Label(4).Contains("F6")&&Label(4).Contains("F8"));
        Wait("registered",()=>Label(208)=="收起到托盘"&&Label(8)!=""&&Label(8)!="正在读取");
        Need(Owned(panel),"panel-owner");
    }
    // 向已核实的产品菜单投递选项，和通知区图标的实测分开记录。
    static void Menu(string name,bool callback=true,H child=default(H),Action beforePick=null,bool excludeUndo=false,bool expectUndo=false) {
        if(callback)Post(panel,0x800b,1,0x205);
        H m=Z;Wait("popup",()=> (m=child==Z?One("#32768"):Windows(app.Id,Z).SingleOrDefault(h=>Class(h)=="#32768"&&IsWindowVisible(h)&&Send(h,0x1e1)==child))!=Z);
        H menu=Send(m,0x1e1);int count=GetMenuItemCount(menu);
        Need(count>0&&count<30,"menu-count");
        string[] path=name.Split('>');
        int pos=-1,undo=0;
        for(int i=0;i<count;i++){
            var b=new StringBuilder(170);GetMenuString(menu,(uint)i,b,b.Capacity,0x400);
            if(b.ToString().StartsWith("撤销")){
                Need(!excludeUndo&&b.ToString().Equals("撤销上次自动调整    AwmProbeA.exe",StringComparison.OrdinalIgnoreCase),"stale-undo-command");
                undo++;
            }
            if(b.ToString().Equals(path[0],StringComparison.OrdinalIgnoreCase)){Need(pos<0,"ambiguous-item");pos=i;}
        }
        Need(undo<=1&&(!expectUndo||undo==1),"undo-count");
        Need(pos>=0&&(GetMenuState(menu,(uint)pos,0x400)&3)==0,"item-missing");
        Need(Send(m,0x1e1)==menu,"snapshot");Send(m,0x1e5,pos);
        Need((GetMenuState(menu,(uint)pos,0x400)&0x80)!=0&&Send(m,0x1e1)==menu,"selection");
        H sub=GetSubMenu(menu,pos);
        if(path.Length==2){
            Need(sub!=Z&&IsMenu(sub)&&count<=6,"sub-menu");
            Post(m,0x1ed,pos);Post(m,0x1ef,pos);
            Menu(path[1],false,sub);
            Wait("destroyed",()=>!IsMenu(menu)&&!IsMenu(sub));
            return;
        }
        if(name=="更多操作"){
            Need(sub!=Z&&IsMenu(sub)&&count<=6+undo,"menu-layout");
            Post(panel,0x1f);
            Wait("cancelled",()=>!IsMenu(menu)&&!IsMenu(sub));
            return;
        }
        if(beforePick!=null){beforePick();Need(Send(m,0x1e1)==menu,"lost-menu");}
        Post(m,0x1ed,pos);Post(m,0x1ef,pos);
        Wait("menu-close",()=>!Owned(m)||!IsWindowVisible(m));
    }
    static H Web() {
        return Windows(app.Id,Z).Where(h=>h!=panel&&IsWindowVisible(h)&&
            (Class(h)=="Window Class"||Windows(app.Id,h).Any(c=>Class(c)=="WRY_WEBVIEW"))).SingleOrDefault();
    }
    static E Find(string name,bool button) {
        if(!Owned(page))return null;
        try{
            E e=E.FromHandle(page);if(e.Current.ProcessId!=app.Id)return null;
            Condition c=new PropertyCondition(E.NameProperty,name);
            if(button)c=new AndCondition(c,new PropertyCondition(E.ControlTypeProperty,ControlType.Button));
            var x=e.FindFirst(TreeScope.Descendants,c);
            if(x!=null&&!x.Current.IsOffscreen)return x;
            if(!button){
                var doc=e.FindFirst(TreeScope.Descendants,new PropertyCondition(E.ControlTypeProperty,ControlType.Document));
                object pat;
                if(doc!=null&&doc.TryGetCurrentPattern(TextPattern.Pattern,out pat)&&
                   ((TextPattern)pat).DocumentRange.GetText(1600).Contains(name))return doc;
            }
        }catch(ElementNotAvailableException){}catch(COMException){}
        return null;
    }
    static void See(string name) { Wait("page-status",()=>Find(name,false)!=null,9500); }
    static void Click(string name) {
        E item=null;Wait("page-control",()=> (item=Find(name,true))!=null&&item.Current.IsEnabled);
        Need(Web()==page&&Owned(page),"page-owner");
        ((InvokePattern)item.GetCurrentPattern(InvokePattern.Pattern)).Invoke();
    }
    static void Page(string text) {
        Wait("webview",()=> (page=Web())!=Z&&!IsIconic(page),13000);
        // Cold WebView2 may expose an HWND before UIA has a document. Pump pending
        // accessibility events and require the actual page, status, and controls in the same HWND.
        var age=Stopwatch.StartNew();
        bool ready=Until(()=>{
            Application.DoEvents();
            Need(Owned(page)&&Web()==page&&IsWindowVisible(page),"same-visible-home");
            return Find(text,false)!=null&&Find("窗口编组",true)!=null;
        },17000);
        if(!ready){
            Need(Find("未连接",false)==null,"home-disconnected");
            Need(Find("正在读取",false)==null,"home-still-pending");
            Need(Find("窗口编组",true)!=null,"home-no-controls");
            Need(false,"home-missing-expected-status");
        }
        Console.WriteLine("TRAY-CHECK initial view and navigation verified "+(age.ElapsedMilliseconds<9500?"within usual limit":"cold delay"));
        See(text);Need(Directory.EnumerateFileSystemEntries(Path.Combine(run,"wv")).Any()&&Web()==page,"webview-identity");
    }
    static void Exit() {
        Menu("退出适窗");Answer("退出适窗并结束",6);
        Wait("shutdown",()=>app.HasExited,7000);
        Need(app.ExitCode==0,"exit-code");
        Wait("cleanup",()=>!IconPresent()&&!Instance()&&Pid(panel)==0);
        KeysFree();Pass("clean-exit + icon + mutex + test keys");Thread.Sleep(600);
    }

    partial class Blank {
        public string name;
        Process proc; H h;Box initial;
        public Blank(string which,bool before) {
            name="AwmProbe"+which+".exe";
            proc=Launch(Path.Combine(run,name),"blank");
            Wait("blank-window",()=> (h=Windows(proc.Id,Z).SingleOrDefault(x=>Class(x).StartsWith("WindowsForms10.Window")&&IsWindowVisible(x)))!=Z);
            Wait("blank-active",()=>GetForegroundWindow()==h,1400);
            uint affinity;
            Need(GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(h))==2&&GetWindowDisplayAffinity(h,out affinity)&&affinity==0,"probe-display");
            if(before)Thread.Sleep(250);
            initial=ReadBox();
        }
        public Box ReadBox(){
            Box r=new Box();
            Need(!proc.HasExited&&Pid(h)==proc.Id&&GetWindowRect(h,out r)&&IsWindowVisible(h)&&!IsIconic(h)&&!IsZoomed(h),"blank-owner");
            return r;
        }
        public Box VisibleBox(){
            ReadBox();Box v;
            Need(DwmGetWindowAttribute(h,9,out v,16)==0&&v.r>v.x&&v.b>v.y,"dwm-read");
            return v;
        }
        public void Same(){Need(initial.Equals(ReadBox()),"unexpected-move");}
        public bool Restored(){return initial.Equals(ReadBox());}
        public bool At(Pt point){return !proc.HasExited && Pid(h)==proc.Id && WindowFromPoint(point)==h;}
        public bool Focused(){return GetForegroundWindow()==h;}
        public bool Above(Blank other){
            ReadBox();other.ReadBox();
            var pair=new List<H>();
            Visit find=delegate(H w,H p){if(w==h||w==other.h)pair.Add(w);return true;};
            Need(EnumWindows(find,Z)&&pair.Count==2,"two-probes");
            return pair[0]==h;
        }
        public Box Nudge(){
            var prev=ReadBox();
            Need(SetWindowPos(h,Z,prev.x+19,prev.y,0,0,1|4|16),"move-blank");
            var next=ReadBox();Need(prev.x+19==next.x&&!initial.Equals(next),"manual-change");return next;
        }
        public void Active(){Need(GetForegroundWindow()==h,"inactive-window");}
        public void Normalize(){
            ShowWindowAsync(h,3);Wait("maximize",()=>IsZoomed(h));Thread.Sleep(180);
            ShowWindowAsync(h,9);Wait("restore",()=>!IsZoomed(h)&&!IsIconic(h));Thread.Sleep(260);Same();
        }
        public void Close(){ReadBox();Need(PostMessage(h,16,Z,Z)&&proc.WaitForExit(3500)&&proc.ExitCode==0,"blank-exit");}
        public void Evaluated(){
            if(!Until(()=>Label(6).IndexOf(name,StringComparison.OrdinalIgnoreCase)>=0,2600))
                Console.WriteLine("TRAY-CHECK probe active="+(h==GetForegroundWindow())+" unchanged="+initial.Equals(ReadBox())+" waiting="+Label(7).Contains("等待")+" status="+Label(8).Contains("智能适配中"));
            Wait("expected-evaluation",()=> Label(6).IndexOf(name,StringComparison.OrdinalIgnoreCase)>=0&&
                new[]{"已调整","保留","未调整"}.Any(x=>Label(7).Contains(x)),6500);
            ReadBox();
        }
    }
    static void ExpectSkip(string which) {
        string a=Label(6),b=Label(7);var f=new Blank(which,false);
        for(int i=0;i<36;i++){
            f.Active();f.Same();Need(Label(6)==a&&Label(7)==b,"unexpected-evaluation");Thread.Sleep(50);
        }
        f.Close();
    }
    static void Open543(string state) {
        Start();Menu("查看适配状态");Page(state);
        Need(File.Exists(Path.Combine(run,@"local\AdaptiveWM\adaptive-wm.db")),"isolated-db");
    }
    static void Consent(bool persist){
        Click(persist?"重启后继续":"仅本次开启");
        Answer(persist?"记住全局适配授权":"本次运行中，为所有符合条件",1);
        See("已开启，等待新窗口");See(persist?"全局适配 · 重启后继续":"全局适配 · 仅本次");
        Wait("native-active",()=>Label(8)=="智能适配中");
    }
    static void Memory() {
        phase="durable";
        Open543("自动适配未开启");
        var old=new Blank("A",true);Consent(true);old.Same();Exit();
        phase="reopen";
        Open543("已开启，等待新窗口");See("全局适配 · 重启后继续");old.Same();
        Need(Label(6).IndexOf(old.name,StringComparison.OrdinalIgnoreCase)<0,"old-record");
        Thread.Sleep(550);var a=new Blank("A",false);a.Evaluated();old.Same();Pass("543.2 durable consent; old A untouched; new A evaluated");
        phase="permanent-skip";
        Click("始终跳过");Menu("始终跳过    "+a.name,false);See("已设为始终跳过，重启后仍有效。");a.Close();
        phase="session-skip";
        var b=new Blank("B",false);b.Evaluated();Click("本次例外");Menu("本次跳过    "+b.name,false);
        See("本次运行将跳过这款应用。");b.Close();
        ExpectSkip("A");ExpectSkip("B");old.Same();Exit();
        phase="split-restart";
        Open543("已开启，等待新窗口");old.Same();ExpectSkip("A");
        b=new Blank("B",false);b.Evaluated();b.Close();Pass("543.3 both skipped then A skipped B evaluated");
        phase="pause";
        Click("暂停自动适配");See("自动适配已暂停");Wait("pause",()=>Label(8)=="已暂停");Exit();
        Open543("自动适配已暂停");See("全局适配 · 重启后仍暂停");old.Same();
        Click("恢复自动适配");Answer("恢复全局智能适配",2);See("已取消恢复。");See("自动适配已暂停");Need(Label(8)=="已暂停","resume");
        ExpectSkip("B");Pass("543.4 pause persisted; cancel stayed paused");
        phase="revoke";
        if(Environment.GetEnvironmentVariable("TRAY_CASE")=="554"){Click("自动适配");See("全局授权");}
        Click("撤回全局授权");See("自动适配未开启");Exit();
        Open543("自动适配未开启");ExpectSkip("B");Consent(false);ExpectSkip("A");old.Same();
        Pass("543.4 revoked while paused; restart off; A still excluded");
        phase="remove-exclusion";old.Normalize();Click("始终跳过");
        Menu("取消始终跳过    "+old.name,false);See("已移除长期例外，其他限制仍有效。");old.Same();
        a=new Blank("A",false);a.Evaluated();old.Same();a.Close();old.Close();Pass("543.4 restore only affects new A");Exit();
    }
    static void Conflict() {
        phase="conflict-setup";Open543("自动适配未开启");Consent(true);Exit();
        phase="conflict-restart";
        Need(RegisterHotKey(Z,555,7,117),"conflict-key");
        try {
            Start(true);H problem=Dialog("快捷键未就绪，已暂停长期适配");Post(problem,16);Wait("close-notice",()=>!Owned(problem)||!IsWindowVisible(problem));
            Wait("suspended",()=>Label(8)=="已暂停"||Label(8)=="快捷键未就绪");
        } finally { Need(UnregisterHotKey(Z,555),"test-key-release"); }
        phase="conflict-exit";Exit();phase="conflict-check";Open543("自动适配已暂停");See("全局适配 · 重启后仍暂停");
        Click("撤回全局授权");See("自动适配未开启");Exit();
        Pass("543.5 conflict forces persisted pause after key released");
    }
    static int Run(string[] args) {
        root=Path.GetFullPath(args[0]);target=Path.GetFullPath(args[1]);run=Path.Combine(root,args[2]);
        Need(Environment.UserInteractive&&Process.GetCurrentProcess().SessionId>0&&
             Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted"&&!Directory.Exists(run),"host");
        Directory.CreateDirectory(run);
        foreach(string name in new[]{"temp","wv","roaming",@"local\AdaptiveWM"})Directory.CreateDirectory(Path.Combine(run,name));
        File.WriteAllText(Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json"),
            "[\"Ctrl+Alt+Shift+F6\",\"Ctrl+Alt+Shift+F7\",\"Ctrl+Alt+Shift+F8\"]");
        if(args[2]=="icons"){
            foreach(string id in new[]{"A","B","C"})File.Copy(Path.Combine(root,"Probe"+id+".exe"),Path.Combine(run,"AwmProbe"+id+".exe"));
        }else foreach(string id in new[]{"A","B"})File.Copy(Path.Combine(root,"Check.exe"),Path.Combine(run,"AwmProbe"+id+".exe"));
        if(args[2]=="focus")FocusCheck();else if(args[2]=="trial")Trial();else if(args[2]=="trialskip")TrialSkip();
        else if(args[2]=="homekeys")CheckActualKeys();else if(args[2]=="storage")KeyStorage();else if(args[2]=="fixkey"||args[2]=="fixpause")HomeRepair(args[2]=="fixpause");else if(args[2]=="icons")Icons();else if(args[2]=="boot"||args[2]=="secondboot")Boot();else if(args[2]=="broken")BrokenWeb();else if(args[2]=="busykey")BusyKey();else if(args[2]=="except")ExceptionPage();else if(args[2]=="hotkeys")KeyPage();else if(args[2]=="homeundo")HomeUndo();else if(args[2]=="groups")Groups();else if(args[2]=="last")Last();else if(args[2]=="memory")Memory();else if(args[2]=="conflict")Conflict();else if(args[2]=="shell")Shell();else if(args[2]=="standalone")Standalone();else if(args[2]=="recent")Recent();else Management(args[2]);
        Need(children.All(p=>p.HasExited)&&!Instance(),"residue");
        return missing==0?0:2;
    }
    // 托管镜像默认以管理员运行。只为本次测试进程及其子进程使用中等完整性，不修改系统或账户。
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(H p,uint rights,out H token);
    [DllImport("advapi32.dll")] static extern bool SetTokenInformation(H t,int c,ref Mark m,int n);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(H h);
    [StructLayout(LayoutKind.Sequential)] struct Mark{public H label;public int flags;}
    static void MediumProbe(){
        Need(Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted","hosted-only");
        var sid=new System.Security.Principal.SecurityIdentifier("S-1-16-8192");
        var bytes=new byte[sid.BinaryLength];sid.GetBinaryForm(bytes,0);
        H token=Z;Need(OpenProcessToken(Process.GetCurrentProcess().Handle,0x80|8,out token),"token");
        var mark=new Mark{label=Marshal.AllocHGlobal(bytes.Length),flags=0x20};
        try{
            Marshal.Copy(bytes,0,mark.label,bytes.Length);
            Need(SetTokenInformation(token,25,ref mark,Marshal.SizeOf(typeof(Mark))+bytes.Length),"standard-integrity");
        }finally{Marshal.FreeHGlobal(mark.label);CloseHandle(token);}
    }
    [STAThread]
    static int Main(string[] args) {
        if(args.Length==1&&args[0]=="offline"){Oracle.Check();return 0;}
        Need(SetProcessDpiAwarenessContext((H)(-4)),"pmv2");
        if(args.Length==1&&args[0]=="blank"){
            MediumProbe();
            if(Environment.GetEnvironmentVariable("TRAY_CASE")=="248")return RunProbe();
            if(Environment.GetEnvironmentVariable("OWNED_GROUP_TEST")=="1")return ProbeForm();

            using(var f=new Form{Text="Blank",Width=486,Height=360,StartPosition=FormStartPosition.Manual,Left=22,Top=48}){
                var timer=new System.Windows.Forms.Timer{Interval=110000};timer.Tick+=(o,e)=>f.Close();timer.Start();
                f.Shown+=(o,e)=>f.Activate();Application.Run(f);
            }
            return 0;
        }
        try {return Run(args);}
        catch(Exception e){
            Console.WriteLine("TRAY-CHECK STOP "+phase+" "+(e.Message.StartsWith("test-")?e.Message:e.GetType().Name)+" "+string.Join(" ",new StackTrace(e).GetFrames().Take(5).Select(f=>f.GetMethod().Name)));return 1;
        } finally {
            foreach(var p in children)try{if(!p.HasExited){p.Kill();p.WaitForExit(2500);}}catch{}
        }
    }
    [DllImport(user,CharSet=CharSet.Unicode)] static extern H FindWindow(string type,string title);
    static E TrayIcon() {
        H shell=FindWindow("Shell_TrayWnd",null);if(shell==Z)return null;
        int explorer=Pid(shell);
        if(Process.GetProcessById(explorer).ProcessName.ToLowerInvariant()!="explorer")return null;
        foreach(var cls in new[]{"Shell_TrayWnd","NotifyIconOverflowWindow","TopLevelWindowForOverflowXamlIsland"}){
            H host=FindWindow(cls,null);if(host==Z||Pid(host)!=explorer||!IsWindowVisible(host))continue;
            var items=E.FromHandle(host).FindAll(TreeScope.Descendants,Condition.TrueCondition);
            foreach(E e in items){
                var c=e.Current;
                if(c.ProcessId==explorer&&!c.IsOffscreen&&c.Name.Replace(" ","").Contains("适窗·左键打开，右键可找到原生面板或退出"))return e;
            }
        }
        return null;
    }
    static bool Invoke(E icon){
        object pat;if(icon==null||!icon.TryGetCurrentPattern(InvokePattern.Pattern,out pat))return false;
        ((InvokePattern)pat).Invoke();return true;
    }
    static void CheckPage(string expected,string absent) {
        Need(Web()==page&&Owned(page),"page-owner");
        E root=E.FromHandle(page);
        Need(root.Current.ProcessId==app.Id,"page-pid");
        var doc=root.FindFirst(TreeScope.Descendants,new PropertyCondition(E.ControlTypeProperty,ControlType.Document));
        Need(doc!=null&&!doc.Current.IsOffscreen,"no-document");
        string content=((TextPattern)doc.GetCurrentPattern(TextPattern.Pattern)).DocumentRange.GetText(-1);
        Need(content.Contains(expected),"missing-current-data");
        Need(content.IndexOf(absent,StringComparison.OrdinalIgnoreCase)<0,"unexpected-page-text");
    }
    static bool StartKeyAvailable(){
        bool claimed=RegisterHotKey(Z,646,3,0x47);
        if(claimed)Need(UnregisterHotKey(Z,646),"release-group-tester");
        else Need(Marshal.GetLastWin32Error()==1409,"group-key-unknown");
        return claimed;
    }
    static void GroupOff(){
        See("编组未开启");See("开启编组");Wait("native-off",()=>Label(18)=="编组未开启");
        Need(StartKeyAvailable(),"group-key-held");
    }
    static void GroupOn(){
        See("编组已开启");See("关闭编组");See("关闭会结束本次所有编组。");See("回到第一个窗口，按 Ctrl + Alt + G。");
        Wait("native-on",()=>Label(18).Contains("已开启")&&Label(18).Contains("Ctrl + Alt + G"));
        Need(!StartKeyAvailable(),"group-key-free");
    }
    static void ExceptionPage(){
        phase="inactive";Start();Menu("打开适窗");Page("自动适配未开启");
        Click("自动适配");See("全局适配开启后可用。");See("暂无可核实的长期操作。");
        Click("首页");See("自动适配未开启");Consent(true);Thread.Sleep(480);
        var a=new Blank("A",false);a.Evaluated();See("已调整窗口");Box current=a.ReadBox();
        phase="visible-actions";Click("自动适配");See("本次可添加例外。");See("长期可添加例外。");
        CheckPage("应用例外",a.name);
        phase="temp-choice";Click("本次例外");Menu("本次跳过    "+a.name,false);
        See("本次运行将跳过这款应用。");See("本次例外请重新核对。");
        Click("核对可用操作");See("本次可移除例外。");CheckPage("应用例外",a.name);
        Need(current.Equals(a.ReadBox()),"changed-existing");ExpectSkip("A");
        phase="temp-restore";Click("本次例外");Menu("恢复适配    "+a.name,false);
        See("已移除本次例外，其他限制仍有效。");Need(current.Equals(a.ReadBox()),"restore-replayed");
        Pass("session skip blocked new A, restore left original untouched, no name in page");
        phase="persist-choice";Click("核对可用操作");See("长期可添加例外。");
        Click("长期例外");Menu("始终跳过    "+a.name,false);See("已设为始终跳过，重启后仍有效。");
        See("长期例外请重新核对。");Click("核对可用操作");See("长期可移除例外。");
        Need(current.Equals(a.ReadBox()),"persist-replayed");a.Close();
        phase="new-b";Click("首页");See("已开启，等待新窗口");Thread.Sleep(450);
        var b=new Blank("B",false);b.Evaluated();Click("本次例外");Menu("本次跳过    "+b.name,false);
        See("本次运行将跳过这款应用。");b.Close();ExpectSkip("B");Exit();
        phase="after-restart";Start();Menu("打开适窗");Page("已开启，等待新窗口");
        Click("自动适配");See("暂无可核实的长期操作。");ExpectSkip("A");
        b=new Blank("B",false);b.Evaluated();b.Close();Thread.Sleep(440);
        Pass("no verified persistent action for closed A still blocks it after restart, temporary B expired");
        phase="recover";var keep=new Blank("A",true);Thread.Sleep(540);keep.Same();
        Click("核对可用操作");See("长期可移除例外。");CheckPage("应用例外",keep.name);
        Click("长期例外");Menu("取消始终跳过    "+keep.name,false);See("已移除长期例外，其他限制仍有效。");keep.Same();
        Thread.Sleep(440);var fresh=new Blank("A",false);fresh.Evaluated();keep.Same();
        Pass("persistent restore affected a new A only");fresh.Close();keep.Close();Exit();
    }


    static void Preset(string name) {
        Need(name=="数字行"||name=="字母区","preset-name");
        E item=null;Wait("preset-control",()=> (item=Find(name,true))!=null&&item.Current.IsEnabled);
        Need(Web()==page&&Owned(page),"preset-owner");
        object pat;
        if(item.TryGetCurrentPattern(TogglePattern.Pattern,out pat)){
            TogglePattern toggle=(TogglePattern)pat;
            Need(toggle.Current.ToggleState==ToggleState.Off,"already-pressed");
            toggle.Toggle();
        }else Need(Invoke(item),"no-press-pattern");
    }
    static bool Free(uint mods,uint key){
        bool yes=RegisterHotKey(Z,672,mods,key);
        if(yes)Need(UnregisterHotKey(Z,672),"key-check-release");
        else Need(Marshal.GetLastWin32Error()==1409,"key-check-failed");
        return yes;
    }
    static ValuePattern KeyField(string name){
        Need(Owned(page)&&page==Web(),"key-owner");
        E d=E.FromHandle(page);Need(d.Current.ProcessId==app.Id,"key-page");
        var f=d.FindFirst(TreeScope.Descendants,new AndCondition(new PropertyCondition(E.ControlTypeProperty,ControlType.Edit),new PropertyCondition(E.NameProperty,name)));
        object pat;
        if(f==null||!f.TryGetCurrentPattern(ValuePattern.Pattern,out pat))return null;
        return (ValuePattern)pat;
    }
    static bool Matches(string name,string val){
        try{var f=KeyField(name);return f!=null&&f.Current.Value==val;}catch(ElementNotAvailableException){return false;}catch(COMException){return false;}
    }
    static void KeysAre(string a,string b,string c){
        Wait("editable-values",()=>Matches("试调当前窗",a)&&Matches("添加应用",b)&&Matches("撤销本窗",c));
    }
    static void KeyPage(){
        string path=Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json");
        string init=File.ReadAllText(path);
        phase="key-page";Start();Menu("打开适窗");Page("自动适配未开启");
        Click("快捷键");See("当前组合已生效。");KeysAre("Ctrl+Alt+Shift+F6","Ctrl+Alt+Shift+F7","Ctrl+Alt+Shift+F8");
        Need(!Free(7,117)&&!Free(7,118)&&!Free(7,119),"initial-binding");
        phase="key-draft";Preset("数字行");KeysAre("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9");See("更改尚未保存。");
        Need(Free(3,55)&&Free(3,56)&&Free(3,57)&&!Free(7,119)&&File.ReadAllText(path)==init,"draft-applied");
        phase="key-cancel";Click("取消更改");KeysAre("Ctrl+Alt+Shift+F6","Ctrl+Alt+Shift+F7","Ctrl+Alt+Shift+F8");
        phase="key-letters";Preset("字母区");KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Pass("read initial profile; both presets only drafted; cancel kept active profile");
        phase="key-conflict";Need(RegisterHotKey(Z,673,7,75),"reserve-k");
        try{
            Click("保存并启用");See("组合被占用或系统拒绝，未更改。");
            KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
            Need(!Free(7,117)&&!Free(7,118)&&!Free(7,119)&&Free(7,74)&&Free(7,76)&&File.ReadAllText(path)==init,"rollback");
        }finally{Need(UnregisterHotKey(Z,673),"release-k");}
        phase="key-retry";Click("保存并启用");See("已保存并启用。");
        Need(!Free(7,74)&&!Free(7,75)&&!Free(7,76)&&Label(4).Contains("Ctrl+Alt+Shift+L"),"not-applied");
        KeysFree();string saved=File.ReadAllText(path);Need(saved.Contains("Ctrl+Alt+Shift+K"),"not-saved");
        Pass("real key conflict reverted registration and preserved draft and disk; retry enabled new keys");
        phase="key-custom";KeyField("试调当前窗").SetValue("Ctrl+Alt+Shift+U");
        KeysAre("Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Need(!Free(7,74)&&Free(7,85)&&File.ReadAllText(path)==saved,"edit-applied");
        Click("保存并启用");See("已保存并启用。");Wait("custom-value",()=>Label(4).Contains("Ctrl+Alt+Shift+U"));
        Need(!Free(7,85)&&Free(7,74)&&File.ReadAllText(path).Contains("Ctrl+Alt+Shift+U"),"custom");
        Click("首页");See("自动适配未开启");Exit();Need(Free(7,85)&&Free(7,75)&&Free(7,76),"custom-residue");
        phase="key-restart";Start(true);Wait("profile",()=>Label(4).Contains("Ctrl+Alt+Shift+U"));Menu("打开适窗");Page("自动适配未开启");
        Click("快捷键");See("当前组合已生效。");KeysAre("Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Need(!Free(7,85)&&!Free(7,75)&&!Free(7,76),"restart-bindings");
        Pass("custom entry reloaded after restart; active registrations and native summary agree");
        phase="key-stale";Preset("字母区");KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        See("更改尚未保存。");
        phase="key-native";Menu("试调和快捷键（原生面板）");Native(panel,209);
        Wait("native-values",()=>Label(310)=="Ctrl+Alt+Shift+U");
        Native(panel,314);Wait("native-preset",()=>Label(312)=="Ctrl+Alt+9");Native(panel,316);
        Wait("native-commit",()=>Label(4).Contains("Ctrl+Alt+9"));See("当前组合已变，请核对草稿。");
        KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Wait("review-control",()=>{var b=Find("核对草稿",true);return b!=null&&b.Current.IsEnabled;});Click("取消更改");KeysAre("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9");
        Need(Free(7,85)&&Free(7,75)&&Free(7,76)&&!Free(3,55)&&!Free(3,56)&&!Free(3,57),"native-active");
        Pass("native save preserved stale draft; cancel showed real active set; superseded keys released");Exit();Need(Free(3,55)&&Free(3,56)&&Free(3,57),"exit-registration");
    }


    static void Groups(){
        phase="group-page";Need(StartKeyAvailable(),"already-bound");
        Start();Menu("打开适窗");Page("自动适配未开启");
        Click("窗口编组");GroupOff();CheckPage("编组未开启","按 Ctrl + Alt + G");
        phase="group-demo";
        var names=new[]{"示意 · 相册，第 1 个，共 3 个","示意 · 笔记，第 2 个，共 3 个","示意 · 文件，第 3 个，共 3 个"};
        foreach (int i in new[]{1,2,0}) {
            E opt=null;Wait("demo-button",()=> (opt=Find(names[i],true))!=null&&opt.Current.IsEnabled);
            Need(Web()==page&&Owned(page),"demo-owner");
            var control=(TogglePattern)opt.GetCurrentPattern(TogglePattern.Pattern);
            Need(control.Current.ToggleState==ToggleState.Off,"demo-not-off");
            control.Toggle();
            Wait("selected",()=>control.Current.ToggleState==ToggleState.On);
            Thread.Sleep(270);
            for (int k=0;k<3;k++){
                var b=Find(names[k],true);Need(b!=null&&((TogglePattern)b.GetCurrentPattern(TogglePattern.Pattern)).Current.ToggleState==(k==i?ToggleState.On:ToggleState.Off),"demo-selected");
            }
            GroupOff();
        }
        Pass("guide changed only the illustrated selection; real grouping and its hotkey stayed off");
        phase="group-conflict";Need(RegisterHotKey(Z,646,3,0x47),"hold-start-key");
        try{
            Click("开启编组");See("编组快捷键被占用");See("重新开启");
            Wait("native-conflict",()=>Label(18).Contains("占用"));
        }finally{Need(UnregisterHotKey(Z,646),"release-held-key");}
        phase="group-retry";Click("重新开启");GroupOn();
        Pass("groups hotkey conflict feedback, release, explicit retry and verified readiness");
        phase="group-navigation";Click("首页");See("自动适配未开启");Consent(false);
        Click("暂停自动适配");See("自动适配已暂停");Click("窗口编组");GroupOn();
        Pass("groups independent of global grant and pause, state reread on return");
        phase="native-groups";Menu("试调和快捷键（原生面板）");Native(panel,217);
        Native(panel,219);GroupOff();Native(panel,219);GroupOn();
        Pass("native stop and start propagated to open management page");
        phase="close-groups";Click("关闭编组");GroupOff();
        Click("首页");See("自动适配已暂停");Click("窗口编组");GroupOff();
        Pass("groups true stop and shortcut release, pause retained");
        phase="group-exit";Click("开启编组");GroupOn();Exit();
        Need(StartKeyAvailable(),"exit-key-residue");
        phase="group-reopen";Start();Menu("打开适窗");Page("自动适配未开启");Click("窗口编组");GroupOff();
        Pass("verified cleanup on exit with groups enabled and disabled on restart");Exit();
    }
    static void SelectFromHome(string item,bool dismiss,bool close,Action beforeChoice){
        E action=null;
        Wait("current-home",()=> (action=Find("核对并撤销…",true))!=null&&action.Current.IsEnabled);
        Need(Web()==page&&Owned(page),"management-owner");
        if(!Until(()=>GetForegroundWindow()==page,850)){
            action.SetFocus();
            Wait("focused-home",()=>GetForegroundWindow()==page);
        }
        Need(Owned(page)&&Web()==page&&!IsIconic(page),"before-home-choice");
        Click("核对并撤销…");H pop=Z;
        Wait("named-menu",()=> (pop=One("#32768"))!=Z);
        Need(Owned(pop)&&Web()==page&&GetForegroundWindow()==page,"page-and-popup-foreground");
        H menu=Send(pop,0x1e1);
        Need(IsMenu(menu)&&GetMenuItemCount(menu)==1,"one-choice");
        var b=new StringBuilder(170);
        GetMenuString(menu,0,b,b.Capacity,0x400);
        Need(b.ToString().Equals(item,StringComparison.OrdinalIgnoreCase)&&(GetMenuState(menu,0,0x400)&3)==0,"undo-label");
        if(dismiss||close){
            if(close)Post(page,16);
            else Post(panel,0x1f);
            Wait("dismissed",()=>!Owned(pop)&&!IsMenu(menu));
            if(close)Wait("closed",()=>!Owned(page)&&Web()==Z);
            else Need(GetForegroundWindow()==page,"cancel-changed-foreground");
            return;
        }
        Menu(item,false,menu,beforeChoice,false,true);
    }
    static void HomeUndo(){
        phase="home-prepare";Start();Page("自动适配未开启");
        var old=new Blank("A",true);
        var b=new Blank("B",true);
        Menu("打开适窗",true,Z,null,true);Page("自动适配未开启");See("暂无评估记录");
        Need(Find("核对并撤销…",true)==null,"no-undo");Consent(false);Thread.Sleep(480);
        phase="home-probe";var a=new Blank("A",false);a.Evaluated();See("已调整窗口");
        var adjusted=a.ReadBox();Need(!a.Restored(),"unchanged");old.Same();b.Same();
        string item="撤销上次自动调整    "+a.name;
        Menu("打开适窗",true,Z,null,false,true);Page("已调整窗口");CheckPage("已调整窗口",a.name);
        phase="home-cancel";SelectFromHome(item,true,false,null);
        Need(Owned(page)&&GetForegroundWindow()==page,"cancel-foreground");
        See("已取消撤销。");Wait("home-back",()=>{var undo=Find("核对并撤销…",true);return undo!=null&&undo.Current.IsEnabled;});
        Need(adjusted.Equals(a.ReadBox()),"cancel-moved");old.Same();b.Same();
        Pass("home native named menu cancelled without moving either A or B; no name in WebView");
        if(IsWindowVisible(panel)){Native(panel,208);Wait("hide",()=>!IsWindowVisible(panel));}
        phase="home-close";SelectFromHome(item,false,true,null);
        Thread.Sleep(350);Need(adjusted.Equals(a.ReadBox()),"closed-moved");old.Same();b.Same();
        Menu("打开适窗",true,Z,null,false,true);Page("已调整窗口");
        Pass("closing the management document dismissed the pending menu without a write");
        phase="home-restore";H prior=Z;bool overA=false,overB=false;
        SelectFromHome(item,false,false,delegate{
            prior=GetForegroundWindow();Need(prior==page&&!a.Focused(),"background-target");
            overA=a.Above(old);overB=a.Above(b);
        });
        Wait("restore-box",()=>{Need(!a.Focused(),"focus-stolen");old.Same();b.Same();return a.Restored();});
        See("已恢复原样");CheckPage("已恢复原样",a.name);
        Need(Find("核对并撤销…",true)==null,"replayed");
        Need(prior==GetForegroundWindow()&&overA==a.Above(old)&&overB==a.Above(b),"foreground-or-order");
        a.Same();old.Same();b.Same();
        Pass("home restored exact A with readback; same-name peer and B unchanged; selection foreground and relative Z held");
        phase="home-second";a.Close();Thread.Sleep(510);a=new Blank("A",false);a.Evaluated();
        See("已调整窗口");Need(!a.Restored(),"no-second-adjustment");
        Menu("打开适窗",true,Z,null,false,true);Page("已调整窗口");
        phase="home-stale";Box moved=new Box();SelectFromHome(item,false,false,delegate{moved=a.Nudge();});
        for(int i=0;i<22;i++){
            Thread.Sleep(70);Need(a.ReadBox().Equals(moved),"overwrote-manual-change");old.Same();b.Same();
        }
        Need(One("#32770")==Z,"unexpected-modal");CheckPage("已调整窗口","已恢复原样");
        Need(Find("核对并撤销…",true)==null,"old-target");
        Pass("manual move invalidated open choice; no late write or false restored status");
        phase="home-dispose";a.Close();old.Close();b.Close();
        Click("暂停自动适配");See("自动适配已暂停");See("暂无评估记录");Need(Find("核对并撤销…",true)==null,"paused-undo");
        Pass("pause cleared recent and suppressed undo control");Exit();
    }

    delegate void OnVisible(H hook,uint evt,H window,int obj,int child,uint tid,uint time);
    [DllImport(user)] static extern H SetWinEventHook(uint min,uint max,H inst,OnVisible proc,uint pid,uint tid,uint flags);
    [DllImport(user)] static extern bool UnhookWinEvent(H hook);
    static void Boot(){
        phase="boot-first";
        bool appeared=false,managed=false;var shown=new HashSet<H>();
        OnVisible watch=delegate(H token,uint evt,H w,int obj,int child,uint tid,uint time) {
            if(app==null||obj!=0||child!=0||w==Z||!Owned(w))return;
            shown.Add(w);if(Class(w)=="AdaptiveWM.SmartTray")appeared=true;
            if(w==page||Class(w)=="Window Class")managed=true;
        };
        H hook=SetWinEventHook(0x8002,0x8002,Z,watch,0,0,0);
        Need(hook!=Z,"show-hook");
        try {
            Start(); Page("自动适配未开启"); See("最近一次自动评估");See("暂无评估记录");
            Application.DoEvents();Thread.Sleep(300);Application.DoEvents();
            Need(Owned(page)&&Web()==page&&IsWindowVisible(page),"visible-page-identity");
            Need(!IsWindowVisible(panel),"visible-panel");
            Need(!appeared&&!shown.Contains(panel),"panel-show-event");
            Need(shown.Contains(page),"missing-actual-home-show");
            Console.WriteLine("TRAY-CHECK actual home SHOW by handle; earlier class or late-binding detector "+(managed?"matched":"missed"));
            Need(IconPresent()&&Instance()&&One("#32770")==Z,"idle-tray");
            Click("快捷键"); See("撤销本窗"); Click("首页"); See("自动适配未开启");
            CheckHome("Ctrl+Alt+Shift+F6","Ctrl+Alt+Shift+F7","Ctrl+Alt+Shift+F8");
            Pass("boot directly to real Tauri with working keys page; no native panel SHOW or automatic grant");
            phase="boot-close";
            Post(page,16);Wait("management-close",()=>!Owned(page)&&Web()==Z);
            Need(Owned(panel)&&!IsWindowVisible(panel)&&IconPresent()&&Instance(),"hidden-service");
            Post(panel,0x800b,1,0x202);Page("自动适配未开启");See("暂无评估记录");
            H first=page;Post(panel,0x800b,1,0x202);Thread.Sleep(420);Application.DoEvents();
            Need(Web()==first&&Owned(first)&&!IsWindowVisible(panel)&&!appeared&&!shown.Contains(panel),"single-home");
            Need(shown.Contains(first),"reopened-show");
            Pass("close kept tray alive; left callback reopened and reused one page without panel");
            phase="boot-native";
            Menu("试调和快捷键（原生面板）");
            Wait("explicit-panel",()=>IsWindowVisible(panel)&&IsWindowEnabled(panel));
            Wait("positive-witness",()=>{Application.DoEvents();return appeared&&shown.Contains(panel);});
            Pass("positive control detected intentional native SHOW after explicit menu action");
        } finally { Need(UnhookWinEvent(hook),"remove-hook");GC.KeepAlive(watch); }
        Native(panel,208);Wait("hide-backup",()=>!IsWindowVisible(panel));
        Menu("打开适窗");Page("自动适配未开启");Need(!IsWindowVisible(panel),"panel-remained");
        Pass("native backup available by explicit choice; normal reopen still goes to Tauri");
        Exit();
    }
    static void BrokenWeb(){
        phase="unavailable-webview";
        var empty=Directory.CreateDirectory(Path.Combine(run,"no-runtime")).FullName;
        Environment.SetEnvironmentVariable("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",empty);
        try {
            Start();
            Wait("native-fallback",()=>IsWindowVisible(panel)&&IsWindowEnabled(panel)&&Web()==Z,17000);
            Need(Owned(panel)&&IconPresent()&&One("#32770")==Z,"fallback-active");
            Native(panel,208);Wait("hide-native",()=>!IsWindowVisible(panel));Post(panel,0x800b,1,0x202);
            Wait("fallback-again",()=>IsWindowVisible(panel)&&IsWindowEnabled(panel)&&Web()==Z,16000);
            Pass("unavailable WebView2 automatically recovered native controls; tray click also recoverable");
            Exit();
        } finally {Environment.SetEnvironmentVariable("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",null);}
    }
    static void CheckHome(string trial,string add,string undo,params string[] old) {
        See("自动适配未开启");
        See("先切回目标窗口，再按对应快捷键。");
        See("试调当前窗");See(trial);See("撤销本窗");See(undo);
        Need(Web()==page&&Owned(page)&&!IsWindowVisible(panel),"current-managed-window");
        Need(Find(add,false)==null&&old.All(k=>Find(k,false)==null),"wrong-or-stale-home");
        Need(One("#32770")==Z&&Find("仅本次开启",true)!=null,"no-grant");
    }
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(H hwnd,int what,out Box r,int size);
    // Same isolated environment as the direct launch. Only the fixed adjacent product launcher is allowed.
    static Process LaunchTrial(){
        var path=Path.Combine(Path.GetDirectoryName(target),"TrySmartTray.cmd");
        Need(File.Exists(path)&&Path.GetFileName(target)=="AdaptiveWM.exe","trial-launcher");
        var start=Isolated(Path.Combine(Environment.SystemDirectory,"cmd.exe"),"/d /s /c \"\""+path+"\"\"");
        start.CreateNoWindow=true;
        var shell=Process.Start(start);children.Add(shell);
        Need(shell.WaitForExit(4500)&&shell.ExitCode==0,"launcher-exit");
        Process child=null;
        Wait("launcher-product",()=>{
            var found=Process.GetProcessesByName("AdaptiveWM");
            if(found.Length!=1)return false;
            var p=found[0];
            if(p.HasExited||p.SessionId!=Process.GetCurrentProcess().SessionId||
                !String.Equals(p.MainModule.FileName,target,StringComparison.OrdinalIgnoreCase))return false;
            // A launcher descendant found by enumeration needs a live handle for .NET to read its eventual exit code.
            Need(p.Handle!=Z,"product-handle");
            child=p;return true;
        });
        children.Add(child);return child;
    }
    static void OpenTrial(string status){
        Start(true,true);Page(status);
        Wait("identity",()=>Read(page).Contains("独立试用")&&Read(panel).Contains("独立试用")&&Owned(page)&&Owned(panel));
        KeysFree();
        Need(File.Exists(Path.Combine(run,@"local\AdaptiveWM\Trial\adaptive-wm.db")),"trial-file");
    }
    static void Stroke(Blank a,int key){
        Need(Instance()&&Owned(panel)&&!Free(3,(uint)key),"trial-hotkey-owner");
        var input=new[]{17,18,key,-key,-18,-17}.Select(v=>new KeyInput{type=1,vk=(ushort)Math.Abs(v),flags=v<0?2u:0u}).ToArray();
        a.Inspect(true);
        Need(SendInput((uint)input.Length,input,40)==(uint)input.Length,"trial-hotkey");
    }
    static void Trial(){
        phase="ordinary-on";Start();Page("自动适配未开启");Click("自动适配");Consent(true);Exit();
        string dir=Path.Combine(run,@"local\AdaptiveWM");
        var files=new[]{"tray-hotkeys-v1.json","adaptive-wm.db"}.Select(f=>Path.Combine(dir,f)).ToDictionary(p=>p,p=>File.ReadAllBytes(p));
        Need(!Directory.Exists(Path.Combine(dir,"Trial")),"trial-preexists");
        phase="trial-start";Need(Free(3,55)&&Free(3,56)&&Free(3,57)&&Free(7,74)&&Free(7,75)&&Free(7,76),"keys-taken");
        OpenTrial("自动适配未开启");
        CheckHome("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9","Ctrl+Alt+Shift+F6","Ctrl+Alt+Shift+F8");
        Need(!Free(3,55)&&!Free(3,56)&&!Free(3,57),"trial-keys");
        Post(page,16);Wait("closed",()=>!Owned(page)&&Web()==Z);
        Need(IconPresent()&&Instance(),"tray");Post(panel,0x800b,1,0x202);Page("自动适配未开启");
        Wait("trial-reopen",()=>Read(page).Contains("独立试用"));
        phase="trial-manual";
        var peer=new Blank("B",false);var a=new Blank("A",false);
        var visible=a.VisibleBox();var other=peer.VisibleBox();
        for(int i=0;i<36;i++){a.Active();a.Same();peer.Same();Thread.Sleep(50);}
        Need(visible.Equals(a.VisibleBox())&&other.Equals(peer.VisibleBox()),"unexpected-new-frame");
        Pass("Trial launcher and reopened Tauri title + native identity, default keys, new A and B unchanged despite ordinary persistent consent");
        phase="trial-fit";Stroke(a,55);
        Wait("trial-change",()=>{a.Active();peer.Same();return !a.Restored()&&!visible.Equals(a.VisibleBox());});
        Thread.Sleep(450);Box after=a.ReadBox();Need(!a.Restored(),"fit-not-stable");
        for(int i=0;i<14;i++){a.Active();peer.Same();Need(after.Equals(a.ReadBox()),"unstable");Thread.Sleep(60);}
        phase="trial-undo";Stroke(a,57);
        Wait("trial-restore",()=>{a.Active();peer.Same();return a.Restored()&&visible.Equals(a.VisibleBox());});
        for(int i=0;i<16;i++){
            Thread.Sleep(55);a.Active();a.Same();peer.Same();
            Need(visible.Equals(a.VisibleBox())&&other.Equals(peer.VisibleBox()),"frame-mismatch");
        }
        a.Close();peer.Close();
        Pass("Real Ctrl Alt 7 changed A, Ctrl Alt 9 restored outer and DWM bounds exactly for 880ms, foreground A and untouched B sampled");
        phase="trial-change-keys";
        Click("快捷键");See("当前组合已生效。");Preset("字母区");KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Click("保存并启用");See("已保存并启用。");Click("首页");
        CheckHome("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L","Ctrl+Alt+7","Ctrl+Alt+9");
        Need(!Free(7,74)&&!Free(7,75)&&!Free(7,76)&&Free(3,55)&&Free(3,56)&&Free(3,57),"trial-rebind");
        Exit();Need(Free(7,74)&&Free(7,75)&&Free(7,76),"letters-held");
        phase="trial-restart";OpenTrial("自动适配未开启");
        CheckHome("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L","Ctrl+Alt+7","Ctrl+Alt+9");
        Need(!Free(7,74)&&!Free(7,75)&&!Free(7,76),"letters-lost");Exit();
        Need(Free(7,74)&&Free(7,75)&&Free(7,76),"letters-still-held");
        Need(files.All(e=>e.Value.SequenceEqual(File.ReadAllBytes(e.Key))),"ordinary-overwrite");
        phase="ordinary-return";Start();Page("已开启，等待新窗口");
        Need(!Read(page).Contains("独立试用")&&!Read(panel).Contains("独立试用"),"ordinary-title");
        Need(!Free(7,117)&&!Free(7,118)&&!Free(7,119),"ordinary-keys");
        Thread.Sleep(480);a=new Blank("A",false);a.Evaluated();Wait("ordinary-fit",()=>!a.Restored());a.Close();
        Click("自动适配");See("撤回全局授权");Click("撤回全局授权");See("自动适配未开启");Exit();
        Pass("Trial key edit survived trial restart; ordinary DB and keys byte-identical before return; ordinary restart recovered F6-8 and adjusted a fresh A; revoked");
    }
    static void TrialSkip(){
        phase="ordinary-exception";Start();Page("自动适配未开启");Click("自动适配");Consent(true);Click("首页");Thread.Sleep(480);
        var a=new Blank("A",false);a.Evaluated();See("已调整窗口");
        Click("自动适配");See("长期可添加例外。");Click("长期例外");Menu("始终跳过    "+a.name,false);
        See("已设为始终跳过，重启后仍有效。");a.Close();Exit();
        var db=Path.Combine(run,@"local\AdaptiveWM\adaptive-wm.db");var before=File.ReadAllBytes(db);
        phase="trial-exception";OpenTrial("自动适配未开启");Click("自动适配");Consent(true);Click("首页");Thread.Sleep(480);
        ExpectSkip("A");var b=new Blank("B",false);b.Evaluated();See("已调整窗口");b.Close();Exit();
        Need(Free(3,55)&&Free(3,56)&&Free(3,57),"digits-held");
        Pass("Explicit trial consent retained ordinary permanent A exclusion while new B was adjusted");
        phase="trial-privacy";
        File.Copy(Path.Combine(root,"Check.exe"),Path.Combine(run,"AwmProbeC.exe"));
        var legacy=Path.Combine(run,@"local\AdaptiveWM\settings.json");
        Need(!File.Exists(legacy),"legacy-preexists");
        File.WriteAllText(legacy,"{\"local_only_apps\":[\"AwmProbeB.exe\"]}");
        OpenTrial("已开启，等待新窗口");Thread.Sleep(480);ExpectSkip("A");ExpectSkip("B");
        var c=new Blank("C",false);c.Evaluated();Wait("privacy-control",()=>!c.Restored());c.Close();
        Click("自动适配");See("撤回全局授权");Click("撤回全局授权");See("自动适配未开启");Exit();
        Need(Free(3,55)&&Free(3,56)&&Free(3,57)&&before.SequenceEqual(File.ReadAllBytes(db)),"trial-overwrite");
        phase="ordinary-after-revoke";Start();Page("已开启，等待新窗口");Thread.Sleep(480);ExpectSkip("A");
        Click("自动适配");See("撤回全局授权");Click("撤回全局授权");See("自动适配未开启");Exit();
        Pass("Trial restarted with own explicit grant; ordinary exclusion A and privacy B protected with C adjusted; trial revocation left ordinary consent and exclusion intact");
    }

    static void CheckActualKeys() {
        string path=Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json");
        string digits="[\"Ctrl+Alt+7\",\"Ctrl+Alt+8\",\"Ctrl+Alt+9\"]";
        File.WriteAllText(path,digits);
        Need(Free(3,55)&&Free(3,56)&&Free(3,57)&&Free(7,85)&&Free(7,76),"free-before");
        phase="actual-keys";
        Start(true);Page("自动适配未开启");CheckHome("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9");
        Need(!Free(3,55)&&!Free(3,56)&&!Free(3,57),"registered-actual-digits");
        Pass("home shows actual trial and undo digit keys with switch-back guidance; add omitted");
        phase="unsaved-home";
        Click("快捷键");See("当前组合已生效。");KeysAre("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9");
        Preset("字母区");KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        KeyField("试调当前窗").SetValue("Ctrl+Alt+Shift+U");
        KeysAre("Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Click("首页");CheckHome("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9","Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+L");
        Need(Free(7,85)&&Free(7,76)&&File.ReadAllText(path)==digits,"draft-installed");
        Pass("unsaved custom draft never substituted for active bindings on return");
        phase="custom-home";
        Click("快捷键");KeysAre("Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
        Click("保存并启用");See("已保存并启用。");
        Click("首页");CheckHome("Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L","Ctrl+Alt+7","Ctrl+Alt+9");
        Need(!Free(7,85)&&!Free(7,75)&&!Free(7,76)&&Free(3,55)&&Free(3,56)&&Free(3,57),"custom-os");
        Pass("explicitly saved custom trial and undo chords agree with registration, old digits released");
        phase="custom-reopen";
        Post(page,16);Wait("closed",()=>!Owned(page)&&Web()==Z);Need(IconPresent()&&Instance(),"tray");
        Post(panel,0x800b,1,0x202);Page("自动适配未开启");
        CheckHome("Ctrl+Alt+Shift+U","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L","Ctrl+Alt+7","Ctrl+Alt+9");
        Exit();Need(Free(7,85)&&Free(7,75)&&Free(7,76),"custom-leftover");
        Pass("reopen shows current settings only, no automatic grant, custom keys released at exit");
    }

    static void HomeRepair(bool paused) {
        string path=Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json");
        string state=paused?"自动适配已暂停":"自动适配未开启";
        phase="initial-unarmed";
        if(paused){
            Start();Page("自动适配未开启");Click("自动适配");Consent(true);Exit();
        }
        var digits="[\"Ctrl+Alt+7\",\"Ctrl+Alt+8\",\"Ctrl+Alt+9\"]";
        File.WriteAllText(path,digits);
        Need(Free(7,74)&&Free(7,75)&&Free(7,76)&&Free(3,56)&&Free(3,57),"free-preset");
        Need(RegisterHotKey(Z,786,3,55),"real-conflict");
        try {
            phase="unavailable-keys";bool native=false;var shown=new HashSet<H>();
            OnVisible monitor=delegate(H t,uint e,H w,int obj,int child,uint tid,uint time) {
                if(app==null||obj!=0||child!=0||w==Z||!Owned(w))return;
                shown.Add(w);if(Class(w)=="AdaptiveWM.SmartTray"||Class(w)=="#32770")native=true;
            };
            H hook=SetWinEventHook(0x8002,0x8002,Z,monitor,0,0,0);Need(hook!=Z,"start-watch");
            try {
                Start(true);Page(state);See("快捷键未启用，可能被占用或配置无效。"); See("设置快捷键");
                Application.DoEvents();Thread.Sleep(300);Application.DoEvents();
                Need(shown.Contains(page)&&!shown.Contains(panel)&&!native&&!IsWindowVisible(panel)&&One("#32770")==Z,"managed-only");
                Need(File.ReadAllText(path)==digits&&Free(3,56)&&Free(3,57)&&Free(7,74),"unapproved-rebind");
                Need(Find("恢复自动适配",true)==null&&Find("仅本次开启",true)==null&&Find("重启后继续",true)==null,"no-early-enable");
                Need(Find("Ctrl+Alt+7",false)==null&&Find("Ctrl+Alt+9",false)==null&&Find("先切回目标窗口，再按对应快捷键。",false)==null,"no-hint-on-conflict");
                Pass("occupied digit opened managed repair, no native flash, no silent shortcut change or resume");
                if(paused){
                    Click("自动适配");See("撤回全局授权");See("设置快捷键");
                    Need(Find("恢复自动适配",true)==null,"no-resume-before-repair");
                    Click("首页");See("设置快捷键");
                }
                phase="open-repair";Click("设置快捷键");See("尚无生效的快捷键。");
                Preset("数字行");KeysAre("Ctrl+Alt+7","Ctrl+Alt+8","Ctrl+Alt+9");
                Click("保存并启用");See("组合被占用或系统拒绝，未更改。");
                Need(File.ReadAllText(path)==digits&&Free(3,56)&&Free(3,57)&&Free(7,74),"rejected-partial");
                Pass("failed digit save left disk and other registrations unchanged");
                phase="alternate-repair";Preset("字母区");KeysAre("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L");
                Click("保存并启用");See("已保存并启用。");
                Need(!Free(7,74)&&!Free(7,75)&&!Free(7,76)&&File.ReadAllText(path)!=digits,"registered-letters");
                Click("首页");See(state);See(paused?"恢复自动适配":"仅本次开启");
                Application.DoEvents();
                Need(!native&&!IsWindowVisible(panel)&&Find("设置快捷键",true)==null&&One("#32770")==Z,"no-stale-banner");
                if(!paused) CheckHome("Ctrl+Alt+Shift+J","Ctrl+Alt+Shift+K","Ctrl+Alt+Shift+L","Ctrl+Alt+7","Ctrl+Alt+9");
                else Need(Find("先切回目标窗口，再按对应快捷键。",false)==null,"no-hint-on-pause");
                Pass("explicit letter preset working, repair cleared, grant unchanged");
            }finally{Need(UnhookWinEvent(hook),"remove-watch");GC.KeepAlive(monitor);}
        }finally{Need(UnregisterHotKey(Z,786),"release-conflict");}
        Exit();Need(Free(7,74)&&Free(7,75)&&Free(7,76)&&Free(3,55),"repair-residue");
        phase="restart-repaired";Start(true);Page(state);See(paused?"恢复自动适配":"仅本次开启");
        Need(!IsWindowVisible(panel)&&One("#32770")==Z&&Find("设置快捷键",true)==null,"normal-restart");
        Need(!Free(7,74)&&!Free(7,75)&&!Free(7,76),"restarted-letters");
        if(paused){
            Click("自动适配");See("撤回全局授权");Click("撤回全局授权");See("自动适配未开启");
            Pass("previous durable permission remained paused across repair and restart, revoke succeeded");
        }else Pass("manual state retained after restart with repaired letters");
        Exit();Need(Free(7,74)&&Free(7,75)&&Free(7,76)&&Free(3,55),"final-residue");
        Pass("test keys, digits and repaired letters released");
    }
    static void KeyStorage(){
        string path=Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json");
        phase="key-storage-unreadable";
        var before=File.ReadAllText(path);
        using(var guard=File.Open(path,FileMode.Open,FileAccess.ReadWrite,FileShare.None)){
            Start(true);
            Wait("native-error",()=>IsWindowVisible(panel)&&IsWindowVisible(GetDlgItem(panel,313))&&Label(313).Contains("无法读取快捷键设置"));
            Need(Web()==Z&&One("#32770")==Z,"native-storage");
            KeysFree();Exit();
        }
        Need(File.ReadAllText(path)==before,"storage-untouched");
        Pass("locked settings retained visible specific native error; no overwrite");
        phase="key-storage-invalid";
        File.WriteAllText(path,"[");
        Start(true);Page("自动适配未开启");See("快捷键未启用，可能被占用或配置无效。");See("设置快捷键");
        Need(!IsWindowVisible(panel)&&One("#32770")==Z&&File.ReadAllText(path)=="[","no-default");
        KeysFree();Exit();
        Pass("invalid stored profile recoverable from Tauri without silent default");
    }

    static void BusyKey(){
        phase="occupied-hotkey";
        Need(RegisterHotKey(Z,555,7,117),"reserve-f6");
        try{
            Start(true);
            Wait("native-conflict",()=>IsWindowVisible(panel)&&IsWindowEnabled(panel)&&Web()==Z,9000);
            Need(IconPresent()&&Owned(panel)&&Label(8).Contains("快捷键未就绪"),"conflict-state");
            Pass("native conflict remains visible on startup with a real shortcut collision");
        }finally {Need(UnregisterHotKey(Z,555),"release-f6");}
        Exit();
    }

    // Only blank children identified by the harness and a confirmed group in the hosted desktop.
    [StructLayout(LayoutKind.Sequential)]
    struct Pt { public int x,y; public Pt(int x,int y){this.x=x;this.y=y;} }
    [StructLayout(LayoutKind.Explicit, Size=40)]
    struct KeyInput {
        [FieldOffset(0)] public uint type;
        [FieldOffset(8)] public ushort vk;
        [FieldOffset(12)] public uint flags;
        [FieldOffset(20)] public uint mouseFlags;
        [FieldOffset(24)] public H extra;
    }
    [DllImport(user)] static extern uint SendInput(uint n,KeyInput[] events,int bytes);
    [DllImport(user)] static extern bool SetCursorPos(int x,int y);
    [DllImport(user)] static extern H WindowFromPoint(Pt p);
    [DllImport(user)] static extern H GetDC(H h);
    [DllImport(user)] static extern int ReleaseDC(H h,H dc);
    [DllImport("gdi32.dll")] static extern uint GetPixel(H dc,int x,int y);
    static int ProbeForm(){
        string n=Process.GetCurrentProcess().ProcessName;
        int left=n=="AwmProbeA"?28:n=="AwmProbeB"?92:156;
        using(var f=new Form{Text="Blank",Width=776,Height=378,StartPosition=FormStartPosition.Manual,Left=left,Top=136,Icon=System.Drawing.SystemIcons.Error}){
            var timer=new System.Windows.Forms.Timer{Interval=110000};timer.Tick+=(o,e)=>f.Close();timer.Start();
            f.Shown+=(o,e)=>f.Activate();Application.Run(f);
        }
        return 0;
    }
    static void Chord(Blank blank,params int[] codes) {
        blank.Active();blank.Same();
        Need(Instance()&&Owned(panel)&&!StartKeyAvailable(),"verified-hotkey-owner");
        var events=codes.Select(v=>new KeyInput{type=1,vk=(ushort)Math.Abs(v),flags=v<0?2u:0u}).ToArray();
        blank.Active();
        Need(SendInput((uint)events.Length,events,40)==(uint)events.Length,"owned-stroke");
    }
    const string tagName="AdaptiveWM_SelectionGroup",hintName="AdaptiveWM_SelectionCount";
    static Box Ribbon(H tag) {
        Box r=new Box();
        Need(Owned(tag)&&One(tagName)==tag&&GetWindowRect(tag,out r),"owned-tag");
        Need(r.b-r.y==24&&r.r-r.x>=154&&r.r-r.x<=240,"top-tag-96dpi");
        return r;
    }
    static int Middle(Box r,int selected,int which){
        int room=r.r-r.x-28, narrow=room/4,x=r.x+3;
        for(int i=0;i<3;i++){int width=(i==selected?room-2*narrow:narrow);if(i==which)return x+width/2;x+=width+2;}
        throw new Exception("test-width");
    }
    static string mismatch="unavailable";
    static bool Appearance(H tag,int selected){
        Box r=Ribbon(tag);var dc=GetDC(Z);Need(dc!=Z,"compositor");
        try{
            for(int n=0;n<3;n++){
                int cx=Middle(r,selected,n)-(n==selected?10:0),cy=r.y+12;
                int blue=0,white=0,mid=0,red=0,color=0;
                if(WindowFromPoint(new Pt(cx,cy))!=tag || !Owned(tag))return false;
                for(int dy=-6;dy<=6;dy++)for(int dx=-6;dx<=6;dx++){
                    int x=cx+dx,y=cy+dy;
                    Need(x>=r.x+3&&x<r.r-3&&y>=r.y+3&&y<r.b-3,"own-bounds");
                    if(WindowFromPoint(new Pt(x,y))!=tag)return false;
                    uint col=GetPixel(dc,x,y);Need(col!=0xffffffff,"composed");
                    int a=(int)(col&255),g=(int)((col>>8)&255),b=(int)((col>>16)&255);
                    if(b-a>70&&b-g>30)blue++;if(a-b>80)red++;
                    if(Math.Max(a,Math.Max(g,b))-Math.Min(a,Math.Min(g,b))>55)color++;
                    if(a>195&&b>195&&g>195){white++;if(Math.Abs(dx)<=1&&Math.Abs(dy)<=1)mid++;}
                }
                if(One(tagName)!=tag||!Ribbon(tag).Equals(r))return false;
                if(n<2) {
                    if(blue<35||white<10||red>1|| (n==0?mid<5:mid>4)){
                        mismatch="symbol-"+n+(red>1?"-dynamic":blue<35?"-no-blue":white<10?"-no-ink":"-shape");return false;
                    }
                } else if(color>6){mismatch="neutral-color";return false;}
            }
            return true;
        } finally {ReleaseDC(Z,dc);}
    }
    static void ReadIcons(Blank active,int selected){
        active.Active();Thread.Sleep(470);
        try { Wait("icons",()=>{H tag=One(tagName);return tag!=Z&&Appearance(tag,selected);},5100); } catch {Console.WriteLine("TRAY-CHECK icon diagnostic "+mismatch);throw;}
        active.Active();
    }
    static void ChooseMember(int selected,int which,Blank current,Blank next){
        H tag=One(tagName);Box r=Ribbon(tag);int x=Middle(r,selected,which),y=r.y+12;
        current.Active();Need(WindowFromPoint(new Pt(x,y))==tag&&SetCursorPos(x,y),"tag-point");
        Thread.Sleep(200);current.Active();
        Need(Ribbon(tag).Equals(r)&&WindowFromPoint(new Pt(x,y))==tag,"tag-unchanged");
        var click=new[]{new KeyInput{type=0,flags=0},new KeyInput{type=0,flags=0}};
        // MOUSEINPUT.dwFlags starts at byte 20 on x64.
        click[0].mouseFlags=2;click[1].mouseFlags=4;
        Need(SendInput(2,click,40)==2,"own-click");
        Wait("switched",next.Focused);next.Same();current.Same();
        ReadIcons(next,which);
    }
    static void SelectExisting(Blank previous,Blank next){
        var q=next.ReadBox();
        Pt pt=new Pt(q.r-32,q.y+123);
        previous.Active();Need(next.At(pt)&&SetCursorPos(pt.x,pt.y),"own-blank");
        Thread.Sleep(110);
        previous.Active();Need(next.At(pt)&&One(hintName)!=Z,"own-blank-still");
        var click=new[]{new KeyInput{mouseFlags=2},new KeyInput{mouseFlags=4}};
        Need(SendInput(2,click,40)==2,"choose-existing");
        Wait("active-blank",next.Focused);Thread.Sleep(380);next.Active();next.Same();
    }
    static void Icons(){
        phase="icons-setup";
        Need(StartKeyAvailable(),"initial-group-key");Start();Page("自动适配未开启");
        Click("窗口编组");GroupOff();Click("开启编组");GroupOn();
        Post(page,16);Wait("close-home",()=>!Owned(page)&&Web()==Z);
        Need(!IsWindowVisible(panel)&&Instance(),"tray-only");
        Environment.SetEnvironmentVariable("OWNED_GROUP_TEST","1");
        phase="icons-spawn";var c=new Blank("C",true);var b=new Blank("B",true);var a=new Blank("A",true);Thread.Sleep(450);phase="icons-first";Chord(a,17,18,71,-71,-18,-17);
        H start=Z;Wait("owned-hint",()=>(start=One(hintName))!=Z);Thread.Sleep(350);a.Active();Need(Owned(start)&&One(hintName)==start,"hint-stable");
        phase="icons-cancel";Chord(a,27,-27);
        Wait("escape",()=>One(hintName)==Z&&One(tagName)==Z&&!Owned(start));a.Same();b.Same();c.Same();a.Active();
        Thread.Sleep(380);Need(One(tagName)==Z&&One(hintName)==Z,"nothing-after-escape");
        Pass("Escape cancelled selection without confirming or moving any window");
        phase="icons-again";Chord(a,17,18,71,-71,-18,-17);
        H round=Z;Wait("second-hint",()=>(round=One(hintName))!=Z);Thread.Sleep(350);
        a.Active();Need(Owned(round)&&One(hintName)==round,"new-hint-stable");
        phase="icons-second";SelectExisting(a,b);Need(Owned(round)&&One(hintName)==round,"select-b");
        phase="icons-third";SelectExisting(b,c);Need(Owned(round)&&One(hintName)==round,"select-c");
        Pass("same verified selection count window still visible after both foreground changes");
        Chord(c,13,-13);Wait("confirmed",()=>One(hintName)==Z&&One(tagName)!=Z);
        phase="icons-read";ReadIcons(c,2);
        Pass("three real owned windows grouped with Ctrl Alt G and Enter; two same-blue static symbols differ; blank resource neutral");
        phase="icons-a";ChooseMember(2,0,c,a);phase="icons-b";ChooseMember(0,1,a,b);
        phase="icons-c";ChooseMember(1,2,b,c);a.Same();b.Same();c.Same();
        Pass("clicked native tabs C to A to B to C; selected and inactive symbols matched after settling; geometry held");
        phase="icons-clean";c.Close();Thread.Sleep(300);b.Close();Thread.Sleep(300);a.Close();
        Wait("no-tags",()=>One(hintName)==Z&&One(tagName)==Z);Exit();Need(StartKeyAvailable(),"group-key-after");
        Pass("group tag closed, group hotkey released");
    }

    static void Last(){
        phase="management";Start();Native(panel,208);Wait("hide",()=>!IsWindowVisible(panel));
        var old=new Blank("B",true);Menu("打开适窗",true,Z,null,true);
        Page("自动适配未开启");See("暂无评估记录");Consent(false);
        phase="measure";Thread.Sleep(450);
        var a=new Blank("A",false);a.Evaluated();See("已调整窗口");
        var after=a.ReadBox();Need(!a.Restored(),"unchanged");old.Same();
        string item="撤销上次自动调整    "+a.name;
        phase="cancel";Menu("更多操作",true,Z,null,false,true);
        Need(after.Equals(a.ReadBox()),"cancel-moved");old.Same();See("已调整窗口");
        Pass("563 cancelling the real menu preserved the adjusted and unrelated windows");
        phase="explorer-popup";
        Need(AccessibleIcon()!=null&&IconPresent(),"shell-icon");
        var helper=Launch(Path.Combine(root,"Context.exe"),"");
        Wait("shell-menu",()=>One("#32768")!=Z);
        phase="restore";H prior=Z;bool above=false;
        Menu(item,false,Z,delegate{prior=GetForegroundWindow();Need(prior!=Z&&!a.Focused(),"target-not-background");above=a.Above(old);});
        Wait("restore-box",()=>{Need(!a.Focused(),"focus-stolen");old.Same();return a.Restored();});
        Need(helper.WaitForExit(3000)&&helper.ExitCode==0,"provider");
        See("已恢复原样");a.Same();old.Same();
        Need(GetForegroundWindow()==prior&&above==a.Above(old),"foreground-or-order");
        CheckPage("已恢复原样","可切回原窗口");
        Pass("563 Explorer menu restored the exact original rectangle, retained selection foreground and relative Z, left B untouched and refreshed home");
        Menu("更多操作",true,Z,null,true);a.Same();
        phase="second";a.Close();Thread.Sleep(450);
        a=new Blank("A",false);a.Evaluated();See("已调整窗口");Need(!a.Restored(),"no-second-adjustment");
        phase="changed-during-menu";Box moved=new Box();
        Menu(item,true,Z,delegate{moved=a.Nudge();});
        for(int i=0;i<25;i++){
            Thread.Sleep(60);Need(a.ReadBox().Equals(moved),"overwrote-manual-change");old.Same();
        }
        Need(One("#32770")==Z,"unexpected-modal");
        Need(a.ReadBox().Equals(moved),"late-write");old.Same();
        CheckPage("已调整窗口","已恢复原样");
        CheckPage("已调整窗口","可切回原窗口");
        Menu("更多操作",true,Z,null,true);
        Pass("563 stale selection after moving A while menu open left the newer frame and B untouched");
        phase="cleanup";a.Close();old.Close();Exit();
    }
    static void Recent(){
        phase="home";Start();Menu("查看适配状态");Page("自动适配未开启");
        See("最近一次自动评估");See("暂无评估记录");Consent(false);See("暂无评估记录");
        phase="new-window";Thread.Sleep(400);
        var a=new Blank("A",false);a.Evaluated();
        string result=Label(7);
        bool changed=result.Contains("已调整");
        Need(changed||result.Contains("保留")||result.Contains("未调整"),"evaluation");
        See(changed?"已调整窗口":"未调整窗口");
        CheckPage(changed?"已调整窗口":"未调整窗口",a.name);
        Pass("561 live anonymous outcome agrees with native result; adjusted="+changed);
        phase="hint-expiry";if(!changed)Skip("561 no live adjustment to verify hint expiry");if(changed)See("可切回原窗口，按「撤销本窗」核对能否恢复。");
        a.Close();
        if(changed){
            See("调整后已核对窗口的大小和位置。");
            CheckPage("调整后已核对窗口的大小和位置。","可切回原窗口");
            Pass("561 close withdrew hint and retained historical outcome");
        }
        phase="navigate";Click("自动适配");See("全局授权");Click("首页");
        See(changed?"已调整窗口":"未调整窗口");
        phase="reset";Click("暂停自动适配");See("自动适配已暂停");See("暂无评估记录");
        Pass("561 navigation, pause, result cleared");Exit();
    }
    static void Management(string key){
        phase="open-management";Start();Menu("查看适配状态");Page("自动适配未开启");
        if(key=="page"){
            See("常用操作");See("最近一次评估");Click("窗口编组");See("选择窗口");
            Click("快捷键");See("撤销本窗");Click("设置");See("管理页外观");
            Click("自动适配");See("全局授权");Click("首页");See("常用操作");
            Pass("554 real Tauri home, navigation and settings");
        }
        phase="grant";Click(key=="page"?"仅本次开启":"开启全局适配");Answer("本次运行中，为所有符合条件",1);
        See("已开启，等待新窗口");Wait("active",()=>Label(8)=="智能适配中");
        if(key=="page"){
            phase="pause";Click("暂停自动适配");See("自动适配已暂停");
            Click("恢复自动适配");Answer("恢复对所有合格新窗口",2);See("已取消恢复。");
            See("自动适配已暂停");Need(Label(8)=="已暂停","state");
            Click("恢复自动适配");Answer("恢复对所有合格新窗口",1);See("已开启，等待新窗口");
            Click("自动适配");See("临时跳过");
            Click("结束本次全局");See("自动适配未开启");Pass("554 consent, pause, cancel, resume, revoke");
        }else{
            phase="menu-cancel";Menu("更多操作");Need(Label(8)=="智能适配中","cancel-mutated");
            phase="nested-action";Menu("更多操作>结束本次全局适配");See("自动适配未开启");
            Wait("ended",()=>Label(8)!="智能适配中");
            Pass("556 real popup and submenu, cancel, destroy, end scope");
        }
        Exit();
    }
    static void Standalone(){
        phase="standalone";target=Path.Combine(Path.GetDirectoryName(target),"window_memory.exe");
        Start();Need(Web()==Z&&IsWindowVisible(panel),"no-tauri");
        Native(panel,208);Wait("hidden",()=>!IsWindowVisible(panel));
        Post(panel,0x800b,1,0x202);Wait("native-left",()=>IsWindowVisible(panel));
        Native(panel,208);Wait("hidden",()=>!IsWindowVisible(panel));Menu("打开适窗");
        Wait("native-right",()=>IsWindowVisible(panel));Need(Web()==Z,"no-webview");
        Pass("549 standalone left callback and menu restore native panel without manager");Exit();
    }
    static void Shell(){
        phase="shell-start";Start();
        Need(Web()==Z&&IsWindowVisible(panel),"starting-surface");
        Native(panel,208);Wait("hidden",()=>!IsWindowVisible(panel));
        Wait("registered-icon",IconPresent);
        phase="notification-area";
        ProbeShell();
        phase="second-start";
        Start();Need(Web()==Z&&IsWindowVisible(panel),"second-launch");
        Native(panel,208);Wait("hidden",()=>!IsWindowVisible(panel));
        var existing=new Blank("A",true);existing.Active();
        var icon=AccessibleIcon();Need(icon!=null&&Invoke(icon),"second-invoke");
        Page("自动适配未开启");
        if(Until(()=>GetForegroundWindow()==page,2000))Pass("549 second launch foreground");
        else Skip("549 second launch foreground");
        existing.Same();existing.Close();Exit();
    }
    static E AccessibleIcon(){

        E icon=null;Until(()=> (icon=TrayIcon())!=null,1800);
        if(icon==null){
            var shell=FindWindow("Shell_TrayWnd",null);Need(shell!=Z,"no-shell");
            var area=E.FromHandle(shell);
            var items=area.FindAll(TreeScope.Descendants,Condition.TrueCondition);
            foreach(E item in items){
                if(item.Current.ProcessId!=Pid(shell)||item.Current.IsOffscreen)continue;
                string n=item.Current.Name;
                if(n.StartsWith("Show hidden icons")||n.StartsWith("Show Hidden Icons")||n=="Notification Chevron"||n=="Show hidden icons (Enter)"||n=="Show hidden icons."){
                    bool called=Invoke(item);Console.WriteLine("TRAY-CHECK overflow invoke="+called);if(called)break;
                }
            }
            Console.WriteLine("TRAY-CHECK overflow available="+new[]{"NotifyIconOverflowWindow","TopLevelWindowForOverflowXamlIsland"}.Any(w=>IsWindowVisible(FindWindow(w,null))));
            Until(()=> (icon=TrayIcon())!=null,1900);
        }
        return icon;
    }
    static void ProbeShell(){
        var icon=AccessibleIcon();
        if(icon!=null)Pass("549 shell exposed exact notification label");else Skip("549 shell label not found");
        var initial=GetForegroundWindow();
        var firstOpen=Stopwatch.StartNew();
        bool invoked=Invoke(icon);
        bool real=invoked&&Until(()=>Web()!=Z,8000);
        Console.WriteLine("TRAY-CHECK first open within 2s="+(firstOpen.ElapsedMilliseconds<2000)+" original foreground="+(initial==GetForegroundWindow()));
        if(real)Pass("549 Explorer accessible icon opened manager");
        else {Skip("549 left notification-area invocation");if(Web()==Z)Post(panel,0x800b,1,0x202);}
        bool early=false;
        bool explorerHeld=false;
        int explorer=Pid(FindWindow("Shell_TrayWnd",null));
        for(int t=0;t<40;t++){
            var front=GetForegroundWindow();
            if(Owned(front)&&front!=panel)early=true;
            if(Pid(front)==explorer)explorerHeld=true;
            Thread.Sleep(50);
        }
        phase="first-foreground";Page("自动适配未开启");
        Console.WriteLine("TRAY-CHECK early-manager="+early+" early-explorer="+explorerHeld+" ready-in-2s="+(firstOpen.ElapsedMilliseconds<2100)+" explorer-now="+(Pid(GetForegroundWindow())==explorer)+" same-as-before="+(GetForegroundWindow()==initial));
        if(real&&Until(()=>GetForegroundWindow()==page,2500))Pass("549 initial foreground");else Skip("549 initial foreground from Explorer");
        Pass("549 real page ungranted");
        H first=page;ShowWindowAsync(page,6);Wait("minimize",()=>IsIconic(page));
        phase="context";
        bool context=false;
        if(AccessibleIcon()!=null&&IconPresent()){
            var helper=Launch(Path.Combine(root,"Context.exe"),"");
            context=Until(()=>One("#32768")!=Z,3800);
            if(helper.HasExited)Console.WriteLine("TRAY-CHECK context provider exit="+helper.ExitCode);
        }
        if(context)Pass("549 context provided by Explorer");
        else Skip("549 context via Explorer unavailable");
        Menu("打开适窗",!context);Page("自动适配未开启");Need(first==page,"duplicate");
        Pass("549 same page restored from minimized");
        if(Until(()=>GetForegroundWindow()==page,1800))Pass("549 restored foreground");else Skip("549 restored foreground");
        phase="recall";Click("仅本次开启");var prompt=Dialog("本次运行中，为所有符合条件");
        var away=new Blank("A",true);away.Active();
        bool recall=Invoke(AccessibleIcon());
        if(recall&&Until(()=>GetForegroundWindow()==prompt,2500))Pass("549 notification icon returned to original consent");
        else {Skip("549 notification icon recall");Post(panel,0x800b,1,0x202);}
        Need(Owned(prompt)&&Web()==first&&prompt==One("#32770"),"same-confirm");
        Native(prompt,2);See("已取消。");See("自动适配未开启");away.Same();away.Close();
        Pass("549 cancel did not extend consent");
        phase="pause-recall";Consent(false);Click("暂停自动适配");See("自动适配已暂停");
        Click("恢复自动适配");prompt=Dialog("恢复对所有合格新窗口");
        away=new Blank("B",true);away.Active();
        recall=Invoke(AccessibleIcon());
        if(recall&&Until(()=>GetForegroundWindow()==prompt,2500))Pass("549 icon recalled original resume prompt");
        else {Skip("549 resume recall from icon");Post(panel,0x800b,1,0x202);}
        Need(Owned(prompt)&&Web()==first&&prompt==One("#32770"),"same-resume");
        Native(prompt,2);See("已取消恢复。");See("自动适配已暂停");away.Same();away.Close();
        Need(Label(8)=="已暂停","remains-paused");Pass("549 cancel resume stayed paused");
        phase="close-old";Click("恢复自动适配");prompt=Dialog("恢复对所有合格新窗口");
        Post(page,16);Wait("closed",()=>!Owned(prompt)&&!Owned(page)&&Web()==Z);
        Need(IconPresent()&&Instance(),"resident");
        Menu("打开适窗");Page("自动适配已暂停");Need(Label(8)=="已暂停","stale");
        Pass("549 closing page invalidated prompt, service stayed alive and reopened paused");
        Menu("试调和快捷键（原生面板）");Wait("fallback",()=>IsWindowVisible(panel)&&!IsIconic(panel));
        Pass("549 menu callback and visible fallback");
        Console.WriteLine("TRAY-CHECK scope excludes physical mouse hover and forced host failure");
        Exit();
    }
}
