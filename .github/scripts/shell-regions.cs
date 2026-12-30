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
    static H view;
    static Frame Read() {
        Box box; Frame f;
        Check(Own() && view!=H.Zero && VerifiedView(out box)==view);
        uint failure=ReadFrame(hwnd,pid,out f);
        if(failure!=0) {
            Console.WriteLine("SHELL613 frame_guard="+failure);
            throw new Exception();
        }
        return f;
    }
    // Count only provider-reported item rectangles in this verified view.
    // This does not establish text legibility or full file name visibility.
    static string Sample(out List<Box> geometry) {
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
        int full=0;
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
        }
        // Virtualized items may be absent. These are observed lower bounds.
        Check(full>=2);
        rows.Sort((a,b)=>a.Top.CompareTo(b.Top));
        for(int i=1;i<rows.Count;i++) Check(rows[i].Top>rows[i-1].Top && rows[i].Left==rows[0].Left);
        geometry.AddRange(rows);
        string result="source_count=32 mode="+viewMode+" view_w="+(int)active.Width+" list_w="+(int)viewport.Width+
            " list_h="+(int)viewport.Height+" visible_rows="+rows.Count+
            " full_boxes="+full;
        Check(VerifiedView(out after)==view && active==after);
        return result;
    }
    static bool Match(List<Box> a,List<Box> b) {
        if(a.Count!=b.Count) return false;
        for(int i=0;i<a.Count;i++) if(a[i]!=b[i]) return false;
        return true;
    }
    static string Bounds(string key,R rect) {
        return " "+key+"_x="+rect.l+" "+key+"_y="+rect.t+
            " "+key+"_w="+checked(rect.r-rect.l)+" "+key+"_h="+checked(rect.b-rect.t);
    }
    static void Observe() {
        phase="baseline";
        Box active;
        view=VerifiedView(out active);
        Frame frame=Read();
        R work=frame.work,v=frame.visible,o=frame.outer;
        Check(viewMode==4 && frame.dpi>=48 && frame.dpi<=768 &&
            o.l<=v.l && o.r>=v.r && o.t<=v.t && o.b>=v.b && v.r>v.l && v.b>v.t &&
            v.l>=work.l && v.t>=work.t && v.r<=work.r && v.b<=work.b);
        List<Box> first,again;
        string a=Sample(out first);
        Thread.Sleep(400);
        phase="confirm";
        string b=Sample(out again);
        // Compare the two sets of item bounds, then recheck DPI, placement,
        // work area, process creation time, focus and last input together.
        Check(Read().Equals(frame) && a==b && Match(first,again));
        Console.WriteLine("SHELL613 stable=1 dpi="+frame.dpi+" show="+frame.show+
            Bounds("outer",o)+Bounds("visible",v)+Bounds("work",work)+" "+a);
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
            Console.WriteLine("SHELL613 opening=1");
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
            Console.WriteLine("SHELL613 pidl=matched new_window=1");
            try {
                Observe();
                phase="close";
            } finally {
                Check(Own());
                browser.Quit();
                for(int i=0;i<80 && (IsWindow(hwnd)||(int)windows.Count!=0);i++) Thread.Sleep(100);
                Check(!IsWindow(hwnd) && (int)windows.Count==0);
                Console.WriteLine("SHELL613 closed=1");
            }
            return 0;
        } catch { Console.WriteLine("SHELL613 unknown_at="+phase); return 1; }
        finally { if(folder!=H.Zero) Marshal.FreeCoTaskMem(folder); }
    }
}
