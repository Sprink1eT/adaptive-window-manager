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
            System.Windows.Automation.Condition c=new PropertyCondition(E.NameProperty,name);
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
    const string Area=@"Software\AWMVerification_640";
    const string RunKey=Area+@"\Run";
    const string Approved=Area+@"\State";
    const string Name="AdaptiveWM";
    const string Login="--smart-tray-login";
    static string Value() {
        using(var k=Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKey))return k==null?null:(string)k.GetValue(Name,null,Microsoft.Win32.RegistryValueOptions.DoNotExpandEnvironmentNames);
    }
    static void TestData(string sub,object v) {
        Need(sub==RunKey||sub==Approved,"test-subkey");
        using(var k=Microsoft.Win32.Registry.CurrentUser.CreateSubKey(sub)) {
            if (v==null) k.DeleteValue(Name,false);
            else k.SetValue(Name,v);
        }
    }
    static void Dismiss(bool accept) {
        var h=Dialog("登录 Windows 时启动适窗");
        int id=GetDlgItem(h,6)!=Z?(accept?6:7):(accept?1:2);
        Native(h,id);
        Wait("prompt-gone",()=>!Owned(h)||!IsWindowVisible(h));
    }
    [DllImport(user,EntryPoint="GetWindowLongW")] static extern uint Styles(H h,int index);
    [DllImport(user)] static extern bool GetClientRect(H h,out Box r);
    [DllImport(user)] static extern bool GetLayeredWindowAttributes(H h,out uint key,out byte alpha,out uint flags);
    static bool taoSeen;
    static bool uncertain;
    static void Quiet(int pid) {
        Need(Pid(GetForegroundWindow())!=pid,"focus-owned");
        foreach(var h in Windows(pid,Z).Where(IsWindowVisible)){
            Box r;
            Need(Class(h)=="Tao Thread Event Target","unexpected-visible-ui");
            Box client;
            bool outside=GetWindowRect(h,out r);
            bool inside=GetClientRect(h,out client);
            const uint mask=0x08000000|0x00080000|0x00000080|0x00000020;
            Need((Styles(h,-20)&mask)==mask,"tao-not-nonactivating");
            uint key,flags;
            byte alpha;
            bool known=GetLayeredWindowAttributes(h,out key,out alpha,out flags);
            if(!taoSeen)Console.WriteLine("TRAY-CHECK Tao target verified layered nonactivating tool transparent; outer="+(outside?(r.r-r.x)+"x"+(r.b-r.y):"unknown")+" client="+(inside?(client.r-client.x)+"x"+(client.b-client.y):"unknown")+" alpha="+((known&&(flags&2)!=0)?alpha.ToString():"unknown"));
            if(!outside||!inside||(r.r>r.x&&r.b>r.y))uncertain=true;
            taoSeen=true;
        }
    }
    static void Refuse(string args) {
        var proc=new ProcessStartInfo(target,args){UseShellExecute=false,WorkingDirectory=run};
        proc.EnvironmentVariables["LOCALAPPDATA"]=Path.Combine(run,"local");
        proc.EnvironmentVariables["APPDATA"]=Path.Combine(run,"roaming");
        proc.EnvironmentVariables["WEBVIEW2_USER_DATA_FOLDER"]=Path.Combine(run,"wv");
        var duplicate=Process.Start(proc);children.Add(duplicate);
        Wait("refused",()=>{
            if(duplicate.HasExited)return true;
            Quiet(duplicate.Id);
            return false;
        },7000);
        Need(duplicate.HasExited,"ignored");
    }
    static void Resident() {
        Wait("resident",()=>!app.HasExited&&(panel=One("AdaptiveWM.SmartTray"))!=Z&&Instance()&&IconPresent(),11500);
        Need(!IsWindowVisible(panel)&&Web()==Z,"background");Quiet(app.Id);
    }
    static void OpenSettings() {
        Page("自动适配未开启");Click("快捷键");See("当前组合已生效。");See("无需先添加应用");Pass("v2 keys read before login settings");Click("设置");See("登录时启动适窗");
    }
    static void ClosePage(){
        Post(page,16);
        Wait("close-page",()=>!Owned(page)&&Web()==Z);
        Need(Instance()&&IconPresent()&&!IsWindowVisible(panel),"still-resident");
    }
    static void OpenHome() { Post(panel,0x800b,1,0x202);OpenSettings(); }
    static int Exercise(string[] args) {
        Need(Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted"&&Environment.GetEnvironmentVariable("GITHUB_REPOSITORY")=="Sprink1eT/adaptive-window-manager","runner");
        Need(SetProcessDpiAwarenessContext((H)(-4)),"pmv2");
        root=Path.GetFullPath(args[0]);target=Path.GetFullPath(args[1]);run=Path.Combine(root,"temp-profile");
        Need(!Directory.Exists(run)&&!Instance()&&Value()==null,"clean-start");
        foreach(string s in new[]{"temp","wv","roaming",@"local\AdaptiveWM"})Directory.CreateDirectory(Path.Combine(run,s));
        File.WriteAllText(Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json"),
            "[\"Ctrl+Alt+Shift+F6\",\"Ctrl+Alt+Shift+F7\",\"Ctrl+Alt+Shift+F8\"]");
        phase="unarmed";Refuse(Login);Refuse(Login+" --smart-tray");KeysFree();Need(!Instance(),"no-session");
        Pass("unarmed and mixed invocation did not stay");
        phase="first";Start();OpenSettings();
        const string enable="开启登录启动…",disable="关闭登录启动…";
        phase="cancel";Click(enable);Dismiss(false);Wait("cancel-ready",()=>Find(enable,true)!=null&&Find(enable,true).Current.IsEnabled);
        Need(Value()==null,"cancel-write");Pass("cancel unchanged");
        phase="turn-on";Click(enable);Dismiss(true);
        var expected="\""+target+"\" "+Login;
        Wait("enable-readback",()=>Value()==expected);
        See("已设置");Need(Find(disable,true)!=null,"enabled-ui");Pass("exact isolated value and settings");
        ClosePage();Pass("close page, tray still resident");Exit();
        phase="disabled-by-system";TestData(Approved,new byte[]{3,0,0,0,0,0,0,0,0,0,0,0});Refuse(Login);
        Need(Value()==expected&&!Instance(),"disabled-untouched");TestData(Approved,null);
        Pass("system-disabled simulation");
        phase="quiet-launch";
        var prior=GetForegroundWindow();
        panel=page=Z;
        app=Launch(target,Login);
        Resident();
        taoSeen=false;
        for(int k=0;k<25;k++){
            Need(!app.HasExited,"exited");Quiet(app.Id);
            Thread.Sleep(40);
        }
        Need(prior==GetForegroundWindow(),"foreground-changed");
        Pass("resident; no foreground change sampled; no visible settings, panel or dialog");
        phase="duplicate";Refuse(Login);Resident();Pass("duplicate exited and first instance remained");
        phase="reopen";OpenHome();See("已设置");ClosePage();OpenHome();See("已设置");
        Pass("reopen twice from tray with automatic fitting still off");
        phase="conflict";Click(disable);Dialog("登录 Windows 时启动适窗");
        string other="\""+target+"\" --autostart";
        TestData(RunKey,other);Dismiss(true);Thread.Sleep(550);Need(Value()==other,"did-not-protect-existing");
        ClosePage();OpenHome();
        See("已有旧版或其他启动项");Need(Find(enable,true)==null&&Find(disable,true)==null,"other-install-write");Pass("changed item preserved");
        ClosePage();Exit();Refuse(Login);Need(Value()==other,"legacy-overwritten");
        phase="turn-off";TestData(RunKey,expected);Start();OpenSettings();Click(disable);Dismiss(true);
        Wait("removed",()=>Value()==null);See("未设置");Need(IconPresent()&&Instance(),"stopped-early");Pass("off readback without exiting");
        Exit();Refuse(Login);KeysFree();
        if(uncertain) { Skip("Tao system window has bounds or bounds unavailable; physical visibility unverified");return 2; }
        return 0;
    }
    [STAThread]
    static int Main(string[] args) {
        try{return Exercise(args);}
        catch(Exception ex){Console.WriteLine("TRAY-CHECK STOP "+phase+" "+(ex.Message.StartsWith("test-")?ex.Message:ex.GetType().Name));return 1;}
        finally{foreach(var p in children)try{if(!p.HasExited){p.Kill();p.WaitForExit(2400);}}catch{}}
    }
}
