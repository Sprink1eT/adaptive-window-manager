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
    static void Keys(int preset=-1) {
        for(int group=0;group<2;group++){
            for(int action=0;action<3;action++){
                uint mods=group==0?3u:7u, key=(uint)((group==0?55:74)+action);
                bool free=RegisterHotKey(Z,555,mods,key);
                if(free)Need(UnregisterHotKey(Z,555),"release-probe-key");
                else Need(Marshal.GetLastWin32Error()==1409,"hotkey-error");
                Need(free==(group!=preset||action==0),"hotkey-state");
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
    static void Start() {
        Wait("already-running",()=>!Instance()&&Process.GetProcessesByName("AdaptiveWM").Length==0,3500);
        Keys();
        panel=page=Z;
        app=Launch(target,"--smart-tray");
        Wait("panel",()=>!app.HasExited&&(panel=One("AdaptiveWM.SmartTray"))!=Z&&Instance()&&GetDlgItem(panel,208)!=Z,12000);
        Wait("tray-icon",IconPresent);
        Wait("registered",()=>Label(208)=="收起到托盘"&&Label(8)=="已暂停"&&Label(4).Contains("已关闭"));
        Need(Owned(panel),"panel-owner");
    }
    // 向已核实的产品菜单投递选项，和通知区图标的实测分开记录。
    static void Menu(string name) {
        Post(panel,0x800b,1,0x205);
        Pick(name,false);
    }
    static void Pick(string name,bool undo) {
        H m=Z;Wait("popup",()=> (m=One("#32768"))!=Z);
        H menu=Send(m,0x1e1);int count=GetMenuItemCount(menu);
        Need(count>0&&count<30&&(!undo||count==1),"menu-count");
        int pos=-1;
        for(int i=0;i<count;i++){
            var b=new StringBuilder(170);GetMenuString(menu,(uint)i,b,b.Capacity,0x400);
            if(b.ToString().Equals(name,StringComparison.OrdinalIgnoreCase)){Need(pos<0,"ambiguous-item");pos=i;}
        }
        Need(pos>=0&&(GetMenuState(menu,(uint)pos,0x400)&3)==0,"item-missing");
        Need(Send(m,0x1e1)==menu,"snapshot");Send(m,0x1e5,pos);
        Need((GetMenuState(menu,(uint)pos,0x400)&0x80)!=0&&Send(m,0x1e1)==menu,"selection");
        if(undo)Need(Web()==page&&Owned(page)&&GetForegroundWindow()==page,"undo-foreground");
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
        // 字母区是 aria-pressed 预设。只切换未选中的预设，绝不为一次动作派发两次。
        if(name=="字母区"&&canToggle){
            var preset=(TogglePattern)toggle;
            Need(preset.Current.ToggleState==ToggleState.Off,"letter-preset-not-off");
            preset.Toggle();
        }else{
            Need(canInvoke,"no-invoke");
            ((InvokePattern)invoke).Invoke();
        }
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

    [DllImport(user)] static extern H GetForegroundWindow();
    [DllImport(user)] static extern H GetFocus();
    [DllImport(user)] static extern bool GetWindowRect(H w,out Box b);
    [DllImport(user)] static extern bool GetWindowPlacement(H w,ref Placement b);
    [DllImport(user)] static extern bool GetGUIThreadInfo(int tid,ref Gui g);
    [DllImport(user)] static extern uint GetDpiForWindow(H w);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(H w,int tag,out Box b,int size);
    [StructLayout(LayoutKind.Sequential)] struct Placement { public int size,flags,show,minX,minY,maxX,maxY;public Box normal; }
    [StructLayout(LayoutKind.Sequential)] struct Gui { public int size,flags; public H active,focus,capture,menu,move,caret;public Box caretBox; }
    struct State { public Box outer,visible;public int show; }
    const string Name="AwmProbeA.exe";
    static string knownClass;
    static State initial;
    static Box goal;
    static string Four(Box r) {return String.Join(",",new int[]{r.x,r.y,r.r-r.x,r.b-r.y});}

    sealed class Blank : Form {
        readonly TextBox editor=new TextBox{Dock=DockStyle.Fill,Multiline=true};
        bool armed;
        int samples,errors;
        public int Result(){return errors==0?0:1;}
        public Blank(){
            Text="";Width=486;Height=360;StartPosition=FormStartPosition.Manual;Left=22;Top=48;
            Controls.Add(editor);
            Shown+=(o,e)=>{Activate();editor.Focus();armed=true;};
            FormClosed+=(o,e)=>Console.WriteLine("TRAY-CHECK local-resize-while-active samples="+samples+" focus_mismatch="+errors);
        }
        protected override void WndProc(ref Message msg){
            base.WndProc(ref msg);
            if(armed&&msg.Msg==5&&GetForegroundWindow()==Handle){
                samples++;if(GetFocus()!=editor.Handle)errors++;
            }
        }
    }
    class Editor {
        Process proc;
        H h,edit;
        public Editor(bool calibrate){
            proc=Launch(Path.Combine(run,Name),"blank");
            Wait("unique-editor",()=> (h=Windows(proc.Id,Z).SingleOrDefault(x=>Class(x).StartsWith("WindowsForms10.Window")&&IsWindowVisible(x)))!=Z);
            var cls=Class(h);
            Need(System.Text.RegularExpressions.Regex.IsMatch(cls,@"^[a-zA-Z0-9._-]+$"),"unexpected-class");
            if(calibrate)knownClass=cls;
            Need(cls==knownClass&&Process.GetProcessesByName("AwmProbeA").Single().Id==proc.Id,"unknown-target");
            Wait("edit-control",()=> (edit=Windows(proc.Id,h).SingleOrDefault(x=>Class(x).StartsWith("WindowsForms10.EDIT",StringComparison.OrdinalIgnoreCase)))!=Z);
            Wait("initial-focus",Focused,1600);
        }
        public bool Focused(){
            int pid;int tid=GetWindowThreadProcessId(h,out pid);
            var g=new Gui{size=Marshal.SizeOf(typeof(Gui))};
            Need(!proc.HasExited&&pid==proc.Id&&tid!=0&&Pid(edit)==pid&&GetGUIThreadInfo(tid,ref g),"edit-identity");
            return GetForegroundWindow()==h&&g.active==h&&g.focus==edit;
        }
        public State ReadState(){
            var s=new State();var p=new Placement{size=Marshal.SizeOf(typeof(Placement))};
            Need(!proc.HasExited&&Pid(h)==proc.Id&&Class(h)==knownClass&&IsWindowVisible(h)&&GetWindowRect(h,out s.outer)
                &&DwmGetWindowAttribute(h,9,out s.visible,16)==0&&GetWindowPlacement(h,ref p)&&p.show==1,"geometry");
            s.show=p.show;
            return s;
        }
        public void Close(){
            Need(!proc.HasExited&&Pid(h)==proc.Id&&PostMessage(h,16,Z,Z)&&proc.WaitForExit(3000)&&proc.ExitCode==0&&Pid(h)==0,"editor-exit");
        }
        public string Seed(){
            Thread.Sleep(200);initial=ReadState();
            var screen=Screen.FromHandle(h);
            var area=screen.WorkingArea;
            var work=new Box{x=area.X,y=area.Y,r=area.Right,b=area.Bottom};
            var dpi=GetDpiForWindow(h);
            Need(dpi==96&&!screen.DeviceName.Contains(" "),"display");
            var start=new ProcessStartInfo(Path.Combine(root,"goal.exe"),screen.DeviceName+" "+dpi+" "+(Four(work)+","+Four(initial.visible)).Replace(',',' ')){
                UseShellExecute=false,WorkingDirectory=run,RedirectStandardOutput=true,CreateNoWindow=true};
            var helper=Process.Start(start);children.Add(helper);
            Need(helper.WaitForExit(2500)&&helper.ExitCode==0,"reference-goal");
            var a=helper.StandardOutput.ReadToEnd().Trim().Split(' ');
            Need(a.Length==6&&a[0].StartsWith("app_")&&a[1].StartsWith("mon_"),"opaque-keys");
            int w=Int32.Parse(a[4]),height=Int32.Parse(a[5]);
            goal=new Box{x=Int32.Parse(a[2]),y=Int32.Parse(a[3])};goal.r=goal.x+w;goal.b=goal.y+height;
            Need(w>0&&height>0&&!initial.visible.Equals(goal)&&initial.Equals(ReadState()),"baseline");
            return "[{\"key\":\""+a[0]+"\",\"name\":\""+Name.ToLowerInvariant()+"\",\"class\":\""+knownClass+"\",\"enabled\":true,\"size\":["+w+","+height+"],\"monitor\":\""+a[1]+"\",\"area\":["+Four(work)+"],\"dpi\":"+dpi+"}]";
        }
        public void Observe(){
            Need(initial.Equals(ReadState()),"missed-before");
            int samples=0;State after=new State();var sw=Stopwatch.StartNew();
            do {
                Need(Focused(),"edit-focus-lost");
                samples++;after=ReadState();
                if(goal.Equals(after.visible))break;
                Thread.Sleep(10);
            } while(sw.ElapsedMilliseconds<6500);
            Console.WriteLine("TRAY-CHECK adjustment samples="+samples+" goal="+goal.Equals(after.visible)+" outer_changed="+!initial.outer.Equals(after.outer)+" show_normal="+(after.show==1)+" listed="+(Label(8)=="仅应用列表")+" receipt="+Label(7).Contains("已调整"));
            Need(samples>1&&goal.Equals(after.visible)&&!initial.outer.Equals(after.outer)&&initial.show==after.show,"adjust-unverified");
            for(int i=0;i<20;i++){Need(Focused()&&after.Equals(ReadState()),"unstable-adjust");Thread.Sleep(40);}
            Pass("exact visible goal; outer changed; showCmd=normal. Foreground editor and child focus held in samples="+(samples+20));
        }
        public void Undo(){
            Menu("打开适窗");Page("已调整窗口");
            E action=null;
            Wait("home-receipt",()=> (action=Find("核对并撤销…",true))!=null&&action.Current.IsEnabled);
            if(!Until(()=>GetForegroundWindow()==page,850)){
                action.SetFocus();Wait("focused-home",()=>GetForegroundWindow()==page);
            }
            Click("核对并撤销…");
            Pick("撤销上次自动调整    "+Name,true);
            Wait("restore",()=>{Need(GetForegroundWindow()==page,"stole-focus");return initial.Equals(ReadState());});
            See("已恢复原样");
            for(int j=0;j<20;j++){Need(GetForegroundWindow()==page&&initial.Equals(ReadState()),"unstable-restore");Thread.Sleep(40);}
            Need(Find("核对并撤销…",true)==null,"replay");
            Pass("management undo restored outer and visible frames plus normal showCmd. Management retained foreground in 20 samples");
        }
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
        phase="probe";
        Need(!Instance()&&Process.GetProcessesByName("AwmProbeA").Length==0,"existing-instance");
        File.Copy(Path.Combine(root,"Check.exe"),Path.Combine(run,Name));
        var calibration=new Editor(true);
        string rule=calibration.Seed();calibration.Close();
        File.WriteAllText(apps,rule);
        const string saved="{\"version\":2,\"trial_disabled\":true,\"add\":\"Ctrl+Alt+8\",\"undo\":\"Ctrl+Alt+9\"}";
        File.WriteAllText(keys,saved);
        phase="start-paused";
        Start();Page("自动适配已暂停");Keys(0);
        phase="list-only";
        Click("恢复自动适配");Answer("恢复列表中已启用应用",1);
        See("仅适配指定应用");Wait("native-listed",()=>Label(8)=="仅应用列表");
        Need(Find("已开启，等待新窗口",false)==null,"global-status");
        Keys(0);
        Need(File.ReadAllText(keys)==saved&&File.ReadAllText(apps)==rule,"before-open");
        Pass("single controlled rule confirmed with trial disabled and global off");
        Thread.Sleep(500);
        phase="open-editor";var a=new Editor(false);
        phase="adjust";a.Observe();
        phase="management-undo";a.Undo();
        phase="pause-and-close";
        Click("暂停自动适配");See("自动适配已暂停");
        Wait("native-paused",()=>Label(8)=="已暂停");
        a.Close();Pass("owned editor closed");
        Exit();
        Need(File.ReadAllText(keys)==saved&&File.ReadAllText(apps)==rule,"unexpected-config-change");
        Need(children.All(p=>p.HasExited)&&!Instance(),"residue");
        return 0;
    }
    [STAThread]
    static int Main(string[] args) {
        Need(Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted"&&Environment.GetEnvironmentVariable("GITHUB_REF")=="refs/heads/codex/674-one-editor","host");
        Need(SetProcessDpiAwarenessContext((H)(-4)),"pmv2");
        if(args.Length==1&&args[0]=="blank"){
            MediumProbe();
            using(var f=new Blank()){
                var timer=new System.Windows.Forms.Timer{Interval=105000};timer.Tick+=(o,e)=>f.Close();timer.Start();
                Application.Run(f);
                return f.Result();
            }
        }
        try {return Run(args);}
        catch(Exception e){
            Console.WriteLine("TRAY-CHECK STOP "+phase+" "+(e.Message.StartsWith("test-")?e.Message:e.GetType().Name)+" "+string.Join(" ",new StackTrace(e).GetFrames().Take(5).Select(f=>f.GetMethod().Name)));return 1;
        } finally {
            foreach(var p in children)try{if(!p.HasExited){p.Kill();p.WaitForExit(2500);}}catch{}
        }
    }
}
