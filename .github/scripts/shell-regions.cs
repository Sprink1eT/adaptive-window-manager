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
    static extern H ActiveView([MarshalAs(UnmanagedType.IUnknown)] object tab);

    // Separate reference. A matching rectangle alone does not prove view membership.
    static H VerifiedView(out Box bounds) {
        bounds=Box.Empty;
        try {
            H h=ActiveView((object)browser);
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
            Console.WriteLine("SHELL603 frame_guard="+failure);
            throw new Exception();
        }
        return f;
    }
    static bool Resize(Frame from, Frame to) {
        Check(Read().Equals(from));
        // Width only. No movement, activation, owner or z-order changes.
        return SetWindowPos(hwnd,H.Zero,0,0,to.outer.r-to.outer.l,to.outer.b-to.outer.t,0x216);
    }

    // Count provider-reported item rectangles and clickable points independently.
    // Neither measures text truncation, legibility or actual successful clicks.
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
        Check(items.Count==8);
        int full=0,points=0;
        foreach(A item in items) {
            Check(item.Current.ProcessId==(int)pid);
            var r=item.Current.BoundingRectangle;
            var hidden=item.GetCurrentPropertyValue(A.IsOffscreenProperty,true);
            Check(hidden is bool && !r.IsEmpty && r.Width>0 && r.Height>0 && !geometry.Contains(r));
            geometry.Add(r);
            if((bool)hidden) continue;
            if(viewport.Contains(r)) full++;
            System.Windows.Point p;
            if(item.TryGetClickablePoint(out p) && r.Contains(p) && viewport.Contains(p)) points++;
        }
        string result="lists="+nodes.Count+" view_w="+(int)active.Width+" list_w="+(int)viewport.Width+
            " list_h="+(int)viewport.Height+" items=8 full_boxes="+full+" verified_points="+points;
        Check(VerifiedView(out after)==view && active==after);
        return result;
    }
    static bool Match(List<Box> a,List<Box> b) {
        if(a.Count!=b.Count) return false;
        for(int i=0;i<a.Count;i++) if(a[i]!=b[i]) return false;
        return true;
    }
    static string Observe(string stage,Frame frame,out List<Box> boxes) {
        phase=stage;
        Check(Read().Equals(frame));
        string a=Sample(out boxes);
        Thread.Sleep(400);
        List<Box> again;
        string b=Sample(out again);
        Check(Read().Equals(frame) && a==b && Match(boxes,again));
        Console.WriteLine("SHELL603 stage="+stage+" stable=1 outer_w="+(frame.outer.r-frame.outer.l)+
            " visible_w="+(frame.visible.r-frame.visible.l)+" show="+frame.show+" "+a);
        return a;
    }
    static void Compare() {
        phase="baseline";
        Box active;
        view=VerifiedView(out active);
        Frame original=Read(),wide=original;
        R work=original.work,v=original.visible,o=original.outer;
        Check(o.l<=v.l && o.r>=v.r && o.t<=v.t && o.b>=v.b && v.r>v.l && v.b>v.t &&
            v.l>=work.l && v.t>=work.t && v.b<=work.b);
        int extra=Math.Min(224,work.r-o.r-1);
        Check(extra>=32);
        wide.outer.r+=extra;
        wide.visible.r+=extra;
        List<Box> before,during,after;
        string a=Observe("before",original,out before);
        phase="expand";
        Check(Resize(original,wide));
        try {
            Thread.Sleep(450);
            Observe("wide",wide,out during);
        } finally {
            string prior=phase;
            phase="restore";
            Check(Resize(wide,original));
            Thread.Sleep(450);
            Check(Read().Equals(original));
            Console.WriteLine("SHELL603 restored=1 both_frames=matched");
            phase=prior;
        }
        string b=Observe("after",original,out after);
        Check(a==b && Match(before,after));
        Console.WriteLine("SHELL603 baseline_repeated=1");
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
            Console.WriteLine("SHELL603 opening=1");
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
            Console.WriteLine("SHELL603 pidl=matched new_window=1");
            try {
                Compare();
                phase="close";
            } finally {
                Check(Own());
                browser.Quit();
                for(int i=0;i<80 && (IsWindow(hwnd)||(int)windows.Count!=0);i++) Thread.Sleep(100);
                Check(!IsWindow(hwnd) && (int)windows.Count==0);
                Console.WriteLine("SHELL603 closed=1");
            }
            return 0;
        } catch { Console.WriteLine("SHELL603 unknown_at="+phase); return 1; }
        finally { if(folder!=H.Zero) Marshal.FreeCoTaskMem(folder); }
    }
}
