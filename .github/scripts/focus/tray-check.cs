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
        do { if(test()) return true;Thread.Sleep(60); } while(t.ElapsedMilliseconds<ms && clock.Elapsed.TotalSeconds<88);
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
    // 不发按键。只有 1409 表示注册冲突，其他错误不能当作键位被占用。
    static void Keys(int held=0) {
        for(int group=0;group<2;group++){
            for(int action=0;action<3;action++){
                uint mods=group==0?3u:7u, key=(uint)((group==0?55:74)+action);
                bool free=RegisterHotKey(Z,555,mods,key);
                if(free)Need(UnregisterHotKey(Z,555),"release-probe-key");
                else Need(Marshal.GetLastWin32Error()==1409,"hotkey-error");
                Need(free==(group!=0||(held & (1<<action))==0),"hotkey-state");
            }
        }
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
    static void Start(bool off) {
        Wait("already-running",()=>!Instance()&&Process.GetProcessesByName("AdaptiveWM").Length==0,3500);
        Keys();
        panel=page=Z;
        app=Launch(target,"--smart-tray");
        Wait("panel",()=>!app.HasExited&&(panel=One("AdaptiveWM.SmartTray"))!=Z&&Instance()&&GetDlgItem(panel,208)!=Z,12000);
        Wait("tray-icon",IconPresent);
        Wait("registered",()=>Label(208)=="收起到托盘"&&Label(8)=="已暂停"&&Label(4).Contains(off?"已关闭":"Ctrl+Alt+7"));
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
            if(b.ToString()==name){Need(pos<0,"ambiguous-item");pos=i;}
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
            if(button&&x!=null&&x.Current.IsOffscreen){
                object scroll;
                if(x.TryGetCurrentPattern(ScrollItemPattern.Pattern,out scroll))((ScrollItemPattern)scroll).ScrollIntoView();
            }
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
        object invoke,toggle;
        bool canInvoke=item.TryGetCurrentPattern(InvokePattern.Pattern,out invoke);
        bool canToggle=item.TryGetCurrentPattern(TogglePattern.Pattern,out toggle);
        Console.WriteLine("TRAY-CHECK UIA "+phase+" invoke="+canInvoke+" toggle="+canToggle);
        // 数字行是 aria-pressed 预设。只切换未选中的预设，绝不为一次动作派发两次。
        if(name=="数字行"&&canToggle){
            var preset=(TogglePattern)toggle;
            Need(preset.Current.ToggleState==ToggleState.Off,"number-preset-not-off");
            preset.Toggle();
        }else{
            Need(canInvoke,"no-invoke");
            ((InvokePattern)invoke).Invoke();
        }
    }
    // 唯一受控页面中的原生 select。只对试调下拉框所属选项操作，不查桌面其它窗口。
    static void Trial(bool enable) {
        Need(Web()==page&&Owned(page),"page-owner");
        var web=E.FromHandle(page);
        Need(web.Current.ProcessId==app.Id,"web-owner");
        var name=new PropertyCondition(E.NameProperty,"试调快捷键");
        E combo=null;
        Wait("selector",()=> (combo=web.FindFirst(TreeScope.Descendants,name))!=null&&combo.Current.IsEnabled);
        object expanded;
        bool canExpand=combo.TryGetCurrentPattern(ExpandCollapsePattern.Pattern,out expanded);
        Console.WriteLine("TRAY-CHECK UIA selector expand="+canExpand+" combo="+(combo.Current.ControlType==ControlType.ComboBox));
        if(canExpand&&((ExpandCollapsePattern)expanded).Current.ExpandCollapseState==ExpandCollapseState.Collapsed)
            ((ExpandCollapsePattern)expanded).Expand();
        E option=null;
        var choice=new PropertyCondition(E.NameProperty,enable?"开启":"关闭");
        Wait("option",()=>{
            Application.DoEvents();
            Need(Web()==page&&Owned(page),"selector-owner");
            combo=web.FindFirst(TreeScope.Descendants,name);
            if(combo==null||!combo.Current.IsEnabled)return false;
            var items=combo.FindAll(TreeScope.Descendants,choice);
            // 部分 WebView2 将 select 弹出的列表放在同页另一分支。须唯一且确实是选项。
            if(items.Count==0&&canExpand)items=web.FindAll(TreeScope.Descendants,new AndCondition(choice,
                new OrCondition(new PropertyCondition(E.ControlTypeProperty,ControlType.ListItem),
                                new PropertyCondition(E.ControlTypeProperty,ControlType.MenuItem))));
            if(items.Count!=1)return false;
            option=items[0];
            return option.Current.IsEnabled;
        });
        object select,invoke;
        bool canSelect=option.TryGetCurrentPattern(SelectionItemPattern.Pattern,out select);
        bool canInvoke=option.TryGetCurrentPattern(InvokePattern.Pattern,out invoke);
        Console.WriteLine("TRAY-CHECK UIA option selection="+canSelect+" invoke="+canInvoke);
        if(canSelect){
            var action=(SelectionItemPattern)select;
            Need(!action.Current.IsSelected,"choice-already-selected");
            action.Select();
        }else{
            Need(canInvoke,"option-no-op");
            ((InvokePattern)invoke).Invoke();
        }
        See("更改尚未保存。");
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
        Wait("cleanup",()=>!IconPresent()&&!Instance()&&Pid(panel)==0&&Pid(page)==0);
        Keys();Pass("clean-exit + icon + mutex + test keys");Thread.Sleep(600);
    }

    static int Run(string[] args) {
        root=Path.GetFullPath(args[0]);target=Path.GetFullPath(args[1]);run=Path.Combine(root,args[2]);
        Need(Environment.UserInteractive&&Process.GetCurrentProcess().SessionId>0&&
             Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted"&&Environment.GetEnvironmentVariable("GITHUB_REPOSITORY")=="Sprink1eT/adaptive-window-manager"&&!Directory.Exists(run),"host");
        Directory.CreateDirectory(run);
        foreach(string name in new[]{"temp","wv","roaming",@"local\AdaptiveWM"})Directory.CreateDirectory(Path.Combine(run,name));
        var profile=Path.Combine(run,@"local\AdaptiveWM");
        var keys=Path.Combine(profile,"tray-hotkeys-v1.json");
        var apps=Path.Combine(profile,"smart-apps-v1.json");
        const string rule="[{\"key\":\"app_00000000000000000000000000000001\",\"name\":\"Blank670.exe\",\"class\":\"OneOnly670\",\"enabled\":true,\"size\":[780,530],\"monitor\":\"mon_0000000000000000\",\"area\":[0,0,1920,1040],\"dpi\":96}]";
        File.WriteAllText(apps,rule);
        const string initial="[\"Ctrl+Alt+7\",\"Ctrl+Alt+8\",\"Ctrl+Alt+9\"]";
        const string saved="{\"version\":2,\"trial_disabled\":true,\"add\":\"Ctrl+Alt+8\",\"undo\":\"Ctrl+Alt+9\"}";
        File.WriteAllText(keys,initial);
        phase="all-three";
        Start(false);Page("自动适配已暂停");Keys(7);
        Click("快捷键");See("当前组合已生效。");See("无需先添加应用");
        Pass("all three number keys held, paused, management shows trial enabled");
        phase="disable-draft";
        Trial(false);See("当前 Ctrl+Alt+7");Keys(7);
        Need(File.ReadAllText(keys)==initial&&Label(8)=="已暂停","changed-before-save");
        Pass("off draft changed neither three registrations nor storage");
        phase="disable-save";
        Click("保存更改");See("已保存，试调快捷键已关闭。");See("不影响自动适配");
        Keys(6);
        Need(File.ReadAllText(keys)==saved&&Label(8)=="已暂停"&&Label(4).Contains("已关闭"),"saved-paused");
        Pass("Tauri turned trial off, only add/undo held, stored disabled, still paused");
        Exit();

        phase="restart";
        Start(true);Page("自动适配已暂停");Keys(6);
        Click("快捷键");See("当前组合已生效。");See("不影响自动适配");
        Need(File.ReadAllText(keys)==saved&&File.ReadAllText(apps)==rule,"restart-profile");
        Pass("restart confirmed off in Tauri and native, only add/undo held");
        phase="occupy";
        Need(RegisterHotKey(Z,556,3,55),"reserve-trial");
        try {
            Pass("harness exclusively took disabled trial combo");
            phase="enable-draft";
            Trial(true);
            Click("数字行");
            phase="enable-rejected";
            Click("保存并启用");See("组合被占用或系统拒绝，未更改。");
            Need(File.ReadAllText(keys)==saved&&Label(8)=="已暂停"&&Label(4).Contains("已关闭"),"rollback");
            Pass("re-enable rejected while occupied, still paused and storage unchanged");
        }finally{Need(UnregisterHotKey(Z,556),"release-reservation");}
        Keys(6);
        Click("取消更改");See("不影响自动适配");
        Pass("conflict cleared, trial free again, only add/undo held");
        Exit();
        Need(File.ReadAllText(keys)==saved&&File.ReadAllText(apps)==rule,"unexpected-config-change");
        Need(children.All(p=>p.HasExited)&&!Instance(),"residue");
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
