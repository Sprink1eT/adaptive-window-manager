// 只在 GitHub 托管的临时交互桌面运行。只定位对应进程的窗口，输出不包含名称或几何。
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Management;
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
    delegate bool Visit(H w, H l);
    [StructLayout(LayoutKind.Sequential)] struct Box { public int x, y, r, b; }
    [StructLayout(LayoutKind.Sequential)] struct Icon { public int size; public H window; public uint id; public Guid guid; }
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref Icon id, out Box r);
    [DllImport(user)] static extern bool EnumWindows(Visit v,H p);
    [DllImport(user)] static extern bool EnumChildWindows(H w,Visit v,H p);
    [DllImport(user)] static extern int GetWindowThreadProcessId(H w,out int pid);
    [DllImport(user)] static extern H GetDlgItem(H w,int id);
    [DllImport(user)] static extern bool IsWindowVisible(H w);
    [DllImport(user)] static extern bool IsWindowEnabled(H w);
    [DllImport(user)] static extern bool IsIconic(H w);
    [DllImport(user,SetLastError=true)] static extern bool RegisterHotKey(H w,int id,uint mods,uint vk);
    [DllImport(user)] static extern bool UnregisterHotKey(H w,int id);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern int GetClassName(H w,StringBuilder s,int n);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern H SendMessageTimeout(H w,uint msg,H p,StringBuilder s,uint flags,uint ms,out H r);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern H SendMessageTimeout(H w,uint msg,H p,H l,uint flags,uint ms,out H r);
    [DllImport(user)] static extern bool PostMessage(H w,uint msg,H p,H l);
    [DllImport(user)] static extern int GetMenuItemCount(H h);
    [DllImport(user,CharSet=CharSet.Unicode)] static extern int GetMenuString(H h,uint pos,StringBuilder s,int n,uint f);
    [DllImport(user)] static extern uint GetMenuState(H h,uint pos,uint f);
    [DllImport(user)] static extern bool SetProcessDpiAwarenessContext(H mode);

    static void Need(bool ok,string tag) { if(!ok) throw new InvalidOperationException("test-"+tag); }
    static void Pass(string tag) { Console.WriteLine("TRAY-CHECK PASS "+tag); }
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
    static void Start() {
        Wait("already-running",()=>!Instance()&&Process.GetProcessesByName("AdaptiveWM").Length==0,3500);
        KeysFree();
        panel=page=Z;
        app=Launch(target,"--smart-tray");
        Wait("panel",()=>!app.HasExited&&(panel=One("AdaptiveWM.SmartTray"))!=Z&&Instance()&&GetDlgItem(panel,208)!=Z,12000);
        Wait("tray-icon",IconPresent);
        Wait("keys",()=>Label(4).Contains("F6")&&Label(4).Contains("F8"));
        Wait("registered",()=>Label(208)=="收起到托盘"&&Label(8)!=""&&Label(8)!="正在读取");
        Need(Owned(panel),"panel-owner");
    }
    // 向已核实的产品菜单投递选项，和通知区图标的实测分开记录。
    static void Menu(string name) {
        Post(panel,0x800b,1,0x205);
        H m=Z;Wait("popup",()=> (m=One("#32768"))!=Z);
        H menu=Send(m,0x1e1);int count=GetMenuItemCount(menu);
        Need(count>0&&count<30,"menu-count");
        int pos=-1;
        for(int i=0;i<count;i++){
            var b=new StringBuilder(170);GetMenuString(menu,(uint)i,b,b.Capacity,0x400);
            if(b.ToString().Equals(name,StringComparison.OrdinalIgnoreCase)){Need(pos<0,"ambiguous-item");pos=i;}
        }
        Need(pos>=0&&(GetMenuState(menu,(uint)pos,0x400)&3)==0,"item-missing");
        Need(Send(m,0x1e1)==menu,"snapshot");Send(m,0x1e5,pos);
        Need((GetMenuState(menu,(uint)pos,0x400)&0x80)!=0&&Send(m,0x1e1)==menu,"selection");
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

    // 只统计命令行包含本轮唯一隔离配置目录的 WebView2，不读取或输出命令行。
    // 未携带目录的子进程不算入，0 只表示未观察到可归属的实例。
    static int ProfileWorkers() {
        string id=Path.GetFileName(root);
        Guid g;Need(id.StartsWith("tray-")&&Guid.TryParseExact(id.Substring(5),"D",out g),"profile-id");
        string query="SELECT ProcessId FROM Win32_Process WHERE Name='msedgewebview2.exe' AND CommandLine LIKE '%"+id+"%'";
        using(var search=new ManagementObjectSearcher(query))
        using(var found=search.Get()) return found.Count;
    }
    static void Active(bool open) {
        Need(Instance()&&Owned(panel)&&IconPresent()&&!IsWindowVisible(panel)&&Label(8)=="智能适配中","tray-active");
        Need(open?Owned(page)&&Web()==page&&!IsIconic(page):!Owned(page)&&Web()==Z,"page-state");
    }
    static void Idle(string state,bool open) {
        phase=state;
        Thread.Sleep(3000);
        Active(open);
        int before=ProfileWorkers();
        app.Refresh();
        long ws=app.WorkingSet64, priv=app.PrivateMemorySize64;
        var cpu=app.TotalProcessorTime;
        var time=Stopwatch.StartNew();
        Thread.Sleep(8000);
        app.Refresh();
        var used=app.TotalProcessorTime-cpu;
        long elapsed=time.ElapsedMilliseconds, ws2=app.WorkingSet64, priv2=app.PrivateMemorySize64;
        int after=ProfileWorkers();
        Active(open);
        Console.WriteLine("TRAY-IDLE "+state+" elapsed_ms="+elapsed+" host_cpu_us="+(used.Ticks/10)+
            " host_private_KiB="+(priv/1024)+"->"+(priv2/1024)+" host_ws_KiB="+(ws/1024)+"->"+(ws2/1024)+
            " isolated_webview_count="+before+"->"+after);
        Need(!open||(before>0&&after>0),"webview-attribution");
    }
    static int Run(string[] args) {
        root=Path.GetFullPath(args[0]);target=Path.GetFullPath(args[1]);run=Path.Combine(root,args[2]);
        Need(Environment.UserInteractive&&Process.GetCurrentProcess().SessionId>0&&
             Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted"&&!Directory.Exists(run),"host");
        Directory.CreateDirectory(run);
        foreach(string name in new[]{"temp","wv","roaming",@"local\AdaptiveWM"})Directory.CreateDirectory(Path.Combine(run,name));
        File.WriteAllText(Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json"),
            "[\"Ctrl+Alt+Shift+F6\",\"Ctrl+Alt+Shift+F7\",\"Ctrl+Alt+Shift+F8\"]");
        phase="start";
        Start();Page("自动适配未开启");
        phase="once";
        Click("仅本次开启");Answer("本次运行中，为所有符合条件",1);
        See("已开启，等待新窗口");See("全局适配 · 仅本次");
        Wait("native-active",()=>Label(8)=="智能适配中");
        Pass("one-session consent and matching host + page");
        Idle("open",true);
        phase="close";
        Post(page,16);Wait("closed",()=>!Owned(page)&&Web()==Z);
        Idle("closed",false);
        phase="reopen";
        Menu("打开适窗");Page("已开启，等待新窗口");See("全局适配 · 仅本次");
        Pass("reopened from tray callback with consent retained");
        Idle("reopened",true);
        phase="pause-resume";
        Click("暂停自动适配");See("自动适配已暂停");Wait("pause",()=>Label(8)=="已暂停");
        Click("恢复自动适配");Answer("恢复对所有合格新窗口",1);
        See("已开启，等待新窗口");See("全局适配 · 仅本次");Wait("resume",()=>Label(8)=="智能适配中");
        Pass("pause and confirmed resume");
        phase="exit";Exit();
        return 0;
    }
    [STAThread]
    static int Main(string[] args) {
        Need(SetProcessDpiAwarenessContext((H)(-4)),"pmv2");
        try {return Run(args);}
        catch(Exception e){
            Console.WriteLine("TRAY-CHECK STOP "+phase+" "+(e.Message.StartsWith("test-")?e.Message:e.GetType().Name)+" "+string.Join(" ",new StackTrace(e).GetFrames().Take(5).Select(f=>f.GetMethod().Name)));return 1;
        } finally {
            foreach(var p in children)try{if(!p.HasExited){p.Kill();p.WaitForExit(2500);}}catch{}
        }
    }
}
