// Hosted-only. A shell PID alone cannot prove that a folder belongs to this run.
using System;
using System.Diagnostics;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Automation;
using H = System.IntPtr;
using A = System.Windows.Automation.AutomationElement;
using Box = System.Windows.Rect;

class ShellRegions {
    [DllImport("shell32",CharSet=CharSet.Unicode,ExactSpelling=true)] static extern int SHParseDisplayName(string name,H ctx,out H id,uint flags,H attrs);
    [DllImport("shell32")] static extern int SHGetIDListFromObject([MarshalAs(UnmanagedType.IUnknown)] object o,out H id);
    [DllImport("shell32")] static extern bool ILIsEqual(H a,H b);
    [DllImport("user32")] static extern bool IsWindow(H w);
    [DllImport("user32")] static extern bool IsWindowVisible(H w);
    [DllImport("user32")] static extern H GetShellWindow();
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(H w,out uint pid);
    [DllImport("user32")] static extern bool SetProcessDpiAwarenessContext(H context);
    static dynamic windows,browser;
    static uint pid,tid;
    static H hwnd,folder;
    static string phase;
    static void Check(bool ok) { if(!ok) throw new Exception(); }
    static bool Same(object item) {
        H id;
        if(SHGetIDListFromObject(item,out id)!=0 || id==H.Zero) return false;
        try { return ILIsEqual(folder,id); } finally { Marshal.FreeCoTaskMem(id); }
    }
    static bool IsTarget(dynamic view) { return Same((object)view.Self) || Same((object)view); }
    static bool Own() {
        uint p;
        return (int)windows.Count==1 && hwnd!=H.Zero && (long)browser.HWND==hwnd.ToInt64() &&
            (long)windows.Item(0).HWND==hwnd.ToInt64() && tid!=0 &&
            GetWindowThreadProcessId(hwnd,out p)==tid && pid==p && IsWindowVisible(hwnd) &&
            IsTarget((object)browser.Document.Folder);
    }
    static Condition TypeIs(ControlType t) { return new PropertyCondition(A.ControlTypeProperty,t); }
    [StructLayout(LayoutKind.Sequential)] struct R { public int l,t,r,b; }
    [DllImport("user32")] static extern bool GetWindowRect(H w,out R box);
    [DllImport("user32")] static extern bool IsChild(H owner,H child);
    [DllImport("shell-view.dll",ExactSpelling=true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory|DllImportSearchPath.System32)]
    static extern H ActiveView([MarshalAs(UnmanagedType.IUnknown)] object tab,out uint mode);
    static uint viewMode;

    // Separate reference. A matching rectangle alone does not prove view membership.
    static H VerifiedView(out Box bounds) {
        bounds=Box.Empty;
        try {
            uint mode;
            H h=ActiveView((object)browser,out mode);
            if(h==H.Zero || mode==0 || (viewMode!=0 && mode!=viewMode)) return H.Zero;
            viewMode=mode;
            uint p; R r;
            if(h!=H.Zero && IsChild(hwnd,h) && IsWindowVisible(h) && GetWindowThreadProcessId(h,out p)!=0 &&
               p==pid && GetWindowRect(h,out r) && r.r>r.l && r.b>r.t) {
                bounds=new Box(r.l,r.t,r.r-r.l,r.b-r.t);
                return h;
            }
        } catch {}
        return H.Zero;
    }
    static string InView(A candidate,H view) {
        try {
            H h=new H(candidate.Current.NativeWindowHandle);
            if(h==view || h!=H.Zero && IsChild(view,h)) return "yes";
            var subtree=A.FromHandle(view);
            if(subtree.Current.ProcessId!=(int)pid || subtree.Current.NativeWindowHandle!=view.ToInt32()) return "unknown";
            var matches=subtree.FindAll(TreeScope.Subtree,new PropertyCondition(A.ControlTypeProperty,candidate.Current.ControlType));
            if(matches.Count<=96) {
                foreach(A item in matches) if(Automation.Compare(candidate,item)) return "yes";
                return "no";
            }
        } catch {}
        return "unknown";
    }
    [StructLayout(LayoutKind.Sequential)] struct Frame {
        public R outer,visible,work;
        public uint show,dpi,input,createdLow,createdHigh;
        public H focus;
    }
    [DllImport("shell-view.dll",ExactSpelling=true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory|DllImportSearchPath.System32)]
    static extern uint ReadFrame(H w,uint process,out Frame frame);
    [DllImport("user32")] static extern bool SetWindowPos(H w,H behind,int x,int y,int width,int height,uint flags);
    static H view;
    static Frame Read() {
        Box box; Frame f;
        Check(Own() && view!=H.Zero && VerifiedView(out box)==view);
        uint failure=ReadFrame(hwnd,pid,out f);
        if(failure!=0) {
            Console.WriteLine("SHELL625 frame_guard="+failure);
            throw new Exception();
        }
        return f;
    }
    [StructLayout(LayoutKind.Sequential)] struct Pair { public int x,y; }
    [DllImport("shell-view.dll",ExactSpelling=true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory|DllImportSearchPath.System32)]
    static extern uint LimitCheck(H w,uint pid,int width,int height,int goalWidth,int goalHeight,
        out Pair system,out Pair reported);
    // Only used after confirming the exact display and DWM insets on this image.
    static Frame At(Frame original,int x,int y,int width,int height) {
        original.visible=new R {l=x,t=y,r=x+width,b=y+height};
        original.outer=new R {l=x-7,t=y,r=x+width+7,b=y+height+7};
        return original;
    }
    static void Apply(Frame from,Frame to) {
        R o=to.outer;
        Check(Read().Equals(from));
        // SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER
        Check(SetWindowPos(hwnd,H.Zero,o.l,o.t,o.r-o.l,o.b-o.t,0x214));
    }
    // Each call keeps its own snapshot including show state and focus. Never
    // follow an unexpected frame or overwrite an intervening interaction.
    static void WithFrame(Frame from,Frame to,Action observe) {
        Apply(from,to);
        try {
            Thread.Sleep(450);
            Check(Read().Equals(to));
            observe();
        }
        finally {
            string prior=phase;
            phase="restore_"+prior;
            Apply(to,from);
            Thread.Sleep(450);
            Check(Read().Equals(from));
            phase=prior;
        }
    }

    // Count provider-reported item rectangles and clickable points independently.
    // Neither measures text truncation, legibility or actual successful clicks.
    struct Counts { public int vertical,full,points; }
    static string Sample(out List<Box> geometry,out Counts counts) {
        Box active,after;
        Check(VerifiedView(out active)==view);
        var root=A.FromHandle(hwnd);
        Check(root.Current.ProcessId==(int)pid && root.Current.NativeWindowHandle==hwnd.ToInt32());
        var filter=new AndCondition(new PropertyCondition(A.ProcessIdProperty,(int)pid),
            new PropertyCondition(A.IsOffscreenProperty,false),
            new OrCondition(TypeIs(ControlType.List),TypeIs(ControlType.DataGrid),TypeIs(ControlType.Table)));
        var nodes=root.FindAll(TreeScope.Descendants,filter);
        Check(nodes.Count>0 && nodes.Count<=4);
        A target=null;
        foreach(A node in nodes) {
            string member=InView(node,view);
            Check(member!="unknown");
            if(member=="no") continue;
            Check(target==null);
            target=node;
        }
        Check(target!=null);
        var viewport=target.Current.BoundingRectangle;
        Check(!viewport.IsEmpty && viewport.Width>0 && viewport.Height>0 && active.Contains(viewport));
        geometry=new List<Box>{active,viewport};
        var items=target.FindAll(TreeScope.Descendants,new OrCondition(TypeIs(ControlType.ListItem),TypeIs(ControlType.DataItem)));
        Check(items.Count>0 && items.Count<=32);
        var rows=new List<Box>();
        int full=0,vertical=0,points=0;
        foreach(A item in items) {
            Check(item.Current.ProcessId==(int)pid);
            var hidden=item.GetCurrentPropertyValue(A.IsOffscreenProperty,true);
            Check(hidden is bool);
            if((bool)hidden) continue;
            var r=item.Current.BoundingRectangle;
            var clipped=Box.Intersect(viewport,r);
            if(clipped.IsEmpty || clipped.Width<=0 || clipped.Height<=0) continue;
            rows.Add(r);
            if(viewport.Contains(r)) full++;
            if(r.Top>=viewport.Top && r.Bottom<=viewport.Bottom) vertical++;
            System.Windows.Point p;
            if(item.TryGetClickablePoint(out p) && r.Contains(p) && viewport.Contains(p)) points++;
        }
        // Virtualized items may be absent. These are observed lower bounds.
        Check(rows.Count>=2);
        rows.Sort((a,b)=>a.Top.CompareTo(b.Top));
        for(int i=1;i<rows.Count;i++) Check(rows[i].Top>rows[i-1].Top && rows[i].Left==rows[0].Left);
        geometry.AddRange(rows);
        counts=new Counts {vertical=vertical,full=full,points=points};
        string result="source_count=32 mode="+viewMode+" view_w="+(int)active.Width+" list_w="+(int)viewport.Width+
            " list_h="+(int)viewport.Height+" visible_rows="+rows.Count+
            " full_height="+vertical+" full_boxes="+full+" verified_points="+points;
        Check(VerifiedView(out after)==view && active==after);
        return result;
    }
    static bool Match(List<Box> a,List<Box> b) {
        if(a.Count!=b.Count) return false;
        for(int i=0;i<a.Count;i++) if(a[i]!=b[i]) return false;
        return true;
    }
    static string Observe(string stage,Frame frame,out List<Box> boxes,out Counts counts) {
        phase=stage;
        Check(Read().Equals(frame));
        string a=Sample(out boxes,out counts);
        Thread.Sleep(400);
        List<Box> again;
        Counts duplicate;
        string b=Sample(out again,out duplicate);
        Check(Read().Equals(frame) && a==b && Match(boxes,again));
        Console.WriteLine("SHELL625 stage="+stage+" stable=1 show="+frame.show+" dpi="+frame.dpi+
            Bounds("outer",frame.outer)+Bounds("visible",frame.visible)+Bounds("work",frame.work)+" "+a);
        return a;
    }
    static string Bounds(string key,R box) {
        return " "+key+"_x="+box.l+" "+key+"_y="+box.t+" "+key+"_w="+(box.r-box.l)+" "+key+"_h="+(box.b-box.t);
    }
    static int Width(R r) { return r.r-r.l; }
    static int Height(R r) { return r.b-r.t; }
    static int Area(R r) { return Width(r)*Height(r); }

    // Null means no regular list model, never zero content. Project only under
    // fixed chrome, columns, first-row offset and pitch. No point forecast.
    static Counts? Project(List<Box> boxes,int dx,int dy) {
        if(boxes.Count<5) return null;
        Box clip=boxes[1],first=boxes[2];
        if(first.Top<clip.Top || first.Height<=0 || first.Width<=0) return null;
        double pitch=boxes[3].Top-first.Top;
        if(pitch<first.Height || clip.Width+dx<=0 || clip.Height+dy<=0) return null;
        for(int i=3;i<boxes.Count;i++) {
            Box r=boxes[i];
            if(r.Left!=first.Left || r.Width!=first.Width || r.Height!=first.Height ||
                r.Top-boxes[i-1].Top!=pitch) return null;
        }
        int count=0;
        for(int i=0;i<32;i++) if(first.Bottom+i*pitch<=clip.Bottom+dy) count++;
        if(first.Left>=clip.Right+dx) return null;
        bool fits=first.Left>=clip.Left && first.Right<=clip.Right+dx;
        return new Counts {vertical=count,full=fits ? count : 0,points=-1};
    }
    static Counts? Predict(string name,R source,R goal,List<Box> boxes,Counts original) {
        int dx=Width(goal)-Width(source),dy=Height(goal)-Height(source);
        Counts? natural=Project(boxes,0,0);
        Counts? estimate=natural.HasValue && natural.Value.vertical==original.vertical &&
            natural.Value.full==original.full ? Project(boxes,dx,dy) : null;
        string values=estimate.HasValue ? " vertical="+estimate.Value.vertical+" full="+estimate.Value.full :
            " vertical=unknown full=unknown";
        Console.WriteLine("SHELL625 prediction="+name+Bounds("goal",goal)+values+
            " area_direction="+Math.Sign(Area(goal)-Area(source))+" unchanged_direction=0"+
            " points=unknown reflow=unknown width_change="+(dx==0 ? 0 : 1));
        return estimate;
    }
    static void Trial(string name,Frame original,Frame goal,Counts? forecast,Counts baseline) {
        if(!forecast.HasValue) {
            Console.WriteLine("SHELL625 result="+name+" unknown=model written=0");
            return;
        }
        phase=name+"_limits";
        Check(Read().Equals(original));
        Pair system,minimum;
        uint status=LimitCheck(hwnd,pid,Width(original.outer),Height(original.outer),
            Width(goal.outer),Height(goal.outer),out system,out minimum);
        Check(Read().Equals(original));
        Console.WriteLine("SHELL625 limits="+name+" status="+status+
            " system_w="+system.x+" system_h="+system.y+" reported_w="+minimum.x+" reported_h="+minimum.y);
        if(status!=0) {
            Console.WriteLine("SHELL625 result="+name+" unknown=limits written=0");
            return;
        }
        phase=name+"_apply";
        WithFrame(original,goal,delegate {
            List<Box> boxes;
            Counts actual;
            Observe(name+"_goal",goal,out boxes,out actual);
            Counts f=forecast.Value;
            int predicted=Math.Sign(f.full-baseline.full),measured=Math.Sign(actual.full-baseline.full);
            Console.WriteLine("SHELL625 result="+name+" predicted_direction="+predicted+" actual_direction="+measured+
                " full_error="+(f.full-actual.full)+" vertical_error="+(f.vertical-actual.vertical)+
                " observed_point_delta="+(actual.points-baseline.points)+
                " false_full_gain="+(predicted>0 && measured<=0 ? 1 : 0));
        });
    }
    static void Compare() {
        phase="baseline";
        Box active;
        view=VerifiedView(out active);
        Frame original=Read();
        R work=original.work,v=original.visible;
        Check(viewMode==4 && original.dpi==96 && work.l==0 && work.t==0 && work.r==1024 && work.b==720 &&
            v.l>=7 && v.t>=0 && v.r<=1017 && v.b<=713 && v.r>v.l && v.b>v.t &&
            original.Equals(At(original,v.l,v.t,Width(v),Height(v))));
        List<Box> before,again;
        Counts baseline,repeated;
        string natural=Observe("natural",original,out before,out baseline);
        phase="forecast";
        string[] names={"tall","narrow","short"};
        Frame[] goals={At(original,24,24,Width(v),660),At(original,24,24,600,660),At(original,24,24,700,545)};
        Counts?[] forecasts=new Counts?[3];
        Box first=before[2];
        Console.WriteLine("SHELL625 model=fixed_chrome_columns_pitch first_bottom="+(int)(first.Bottom-before[1].Top)+
            " right_edge="+(int)(first.Right-before[1].Left)+" pitch="+(int)(before[3].Top-first.Top));
        for(int i=0;i<3;i++) {
            Check(goals[i].outer.r<=work.r && goals[i].outer.b<=work.b);
            forecasts[i]=Predict(names[i],v,goals[i].visible,before,baseline);
        }
        Console.WriteLine("SHELL625 seal=3");
        Console.Out.Flush();
        Check(Console.ReadLine()=="logged");
        Check(natural==Observe("confirmed",original,out again,out repeated) && Match(before,again));
        for(int i=0;i<3;i++) {
            Trial(names[i],original,goals[i],forecasts[i],baseline);
            Check(natural==Observe(names[i]+"_back",original,out again,out repeated) && Match(before,again));
        }
        Console.WriteLine("SHELL625 protocol_complete=1 natural_verified=1");
    }
    [STAThread] static int Main() {
        phase="preflight";
        try {
            Check(Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted" &&
                SetProcessDpiAwarenessContext(new H(-4)) && Process.GetCurrentProcess().SessionId!=0 && GetShellWindow()!=H.Zero);
            string dir=System.IO.Path.ChangeExtension(typeof(ShellRegions).Assembly.Location,null);
            dynamic shell=Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application"));
            windows=shell.Windows();
            Check((int)windows.Count==0 && SHParseDisplayName(dir,H.Zero,out folder,0,H.Zero)==0 && folder!=H.Zero);
            phase="pidl";
            Check(IsTarget((object)shell.NameSpace(dir)) && (int)windows.Count==0);
            phase="open";
            Console.WriteLine("SHELL625 opening=1");
            shell.Explore(dir);
            for(int i=0;i<80 && (int)windows.Count==0;i++) Thread.Sleep(100);
            Check((int)windows.Count==1);
            browser=windows.Item(0);
            for(int i=0;i<60 && (bool)browser.Busy;i++) Thread.Sleep(100);
            Thread.Sleep(900);
            phase="identity";
            hwnd=new H((long)browser.HWND);
            tid=GetWindowThreadProcessId(hwnd,out pid);
            Check(Own());
            Console.WriteLine("SHELL625 pidl=matched new_window=1");
            try {
                Compare();
                phase="close";
            } finally {
                Check(Own());
                browser.Quit();
                for(int i=0;i<80 && (IsWindow(hwnd)||(int)windows.Count!=0);i++) Thread.Sleep(100);
                Check(!IsWindow(hwnd) && (int)windows.Count==0);
                Console.WriteLine("SHELL625 closed=1");
            }
            return 0;
        } catch { Console.WriteLine("SHELL625 unknown_at="+phase); return 1; }
        finally { if(folder!=H.Zero) Marshal.FreeCoTaskMem(folder); }
    }
}
