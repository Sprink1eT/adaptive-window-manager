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

static class Check {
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
    static Process Launch(string file,string args) {
        var start=new ProcessStartInfo(file,args){UseShellExecute=false,WorkingDirectory=run};
        var vars=start.EnvironmentVariables;
        vars["LOCALAPPDATA"]=Path.Combine(run,"local");vars["APPDATA"]=Path.Combine(run,"roaming");
        vars["TEMP"]=vars["TMP"]=Path.Combine(run,"temp");
        vars["WEBVIEW2_USER_DATA_FOLDER"]=Path.Combine(run,"wv");
        vars["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"]="--force-renderer-accessibility";
        var p=Process.Start(start);children.Add(p);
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
    static void Start(bool conflict=false) {
        Wait("already-running",()=>!Instance()&&Process.GetProcessesByName("AdaptiveWM").Length==0,3500);
        if(!conflict) KeysFree();
        panel=page=Z;
        app=Launch(target,Path.GetFileName(target)=="window_memory.exe"?"":"--smart-tray");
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

    class Blank {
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
        public void Same(){Need(initial.Equals(ReadBox()),"unexpected-move");}
        public bool Restored(){return initial.Equals(ReadBox());}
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
    static void Consent(bool persist){
        Click(persist?"重启后继续":"仅本次开启");
        Answer(persist?"记住全局适配授权":"本次运行中，为所有符合条件",1);
        See("已开启，等待新窗口");See(persist?"全局适配 · 重启后继续":"全局适配 · 仅本次");
        Wait("native-active",()=>Label(8)=="智能适配中");
    }
    static int Run(string[] args) {
        root=Path.GetFullPath(args[0]);target=Path.GetFullPath(args[1]);run=Path.Combine(root,args[2]);
        Need(Environment.UserInteractive&&Process.GetCurrentProcess().SessionId>0&&
             Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted"&&Environment.GetEnvironmentVariable("GITHUB_REPOSITORY")=="Sprink1eT/adaptive-window-manager"&&!Directory.Exists(run),"host");
        Directory.CreateDirectory(run);
        foreach(string name in new[]{"temp","wv","roaming",@"local\AdaptiveWM"})Directory.CreateDirectory(Path.Combine(run,name));
        File.WriteAllText(Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json"),
            "[\"Ctrl+Alt+Shift+F6\",\"Ctrl+Alt+Shift+F7\",\"Ctrl+Alt+Shift+F8\"]");
        foreach(string id in new[]{"A","B"})File.Copy(Path.Combine(root,"Check.exe"),Path.Combine(run,"AwmProbe"+id+".exe"));
        HomeUndo();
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
        Need(SetProcessDpiAwarenessContext((H)(-4)),"pmv2");
        if(args.Length==1&&args[0]=="blank"){
            MediumProbe();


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
        phase="home-probe";var a=new Blank("A",false);a.Active();a.Evaluated();See("已调整窗口");a.Active();
        var adjusted=a.ReadBox();Need(!a.Restored(),"unchanged");old.Same();b.Same();
        for(int i=0;i<20;i++){a.Active();Need(adjusted.Equals(a.ReadBox()),"late-move");old.Same();b.Same();Thread.Sleep(40);}
        Pass("automatic fit sampled foreground and stable peers");
        string item="撤销上次自动调整    "+a.name;
        Menu("打开适窗",true,Z,null,false,true);Page("已调整窗口");CheckPage("已调整窗口",a.name);
        phase="home-restore";H prior=Z;bool overA=false,overB=false;
        SelectFromHome(item,false,false,delegate{
            prior=GetForegroundWindow();Need(prior==page&&!a.Focused(),"background-target");
            overA=a.Above(old);overB=a.Above(b);
        });
        Wait("restore-box",()=>{Need(!a.Focused(),"focus-stolen");old.Same();b.Same();return a.Restored();});
        See("已恢复原样");CheckPage("已恢复原样",a.name);
        Need(Find("核对并撤销…",true)==null,"replayed");
        for(int j=0;j<20;j++){Need(GetForegroundWindow()==prior,"foreground-changed");a.Same();old.Same();b.Same();Thread.Sleep(40);}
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
        Exit();
    }
}
