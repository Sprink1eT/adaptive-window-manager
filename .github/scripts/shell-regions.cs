// Hosted-only. A shell PID alone cannot prove that a folder belongs to this run.
using System;
using System.Diagnostics;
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
    static string Sample(out Box bounds,out Box list,out Box tree) {
        Check(Own());
        var root=A.FromHandle(hwnd);
        Check(root.Current.ProcessId==(int)pid && root.Current.NativeWindowHandle==hwnd.ToInt32());
        bounds=root.Current.BoundingRectangle;
        var filter=new AndCondition(new PropertyCondition(A.ProcessIdProperty,(int)pid),
            new PropertyCondition(A.IsOffscreenProperty,false),
            new OrCondition(TypeIs(ControlType.List),TypeIs(ControlType.DataGrid),TypeIs(ControlType.Table),
                            TypeIs(ControlType.Tree),TypeIs(ControlType.HeaderItem)));
        var nodes=root.FindAll(TreeScope.Descendants,filter);
        Check(nodes.Count<=96 && !bounds.IsEmpty);
        int lists=0,trees=0,heads=0;
        list=tree=Box.Empty;
        A candidate=null;
        foreach(A node in nodes) {
            var info=node.Current;
            Check(info.ProcessId==(int)pid && !info.IsOffscreen);
            var box=Box.Intersect(info.BoundingRectangle,bounds);
            if(box.IsEmpty || box.Width<1 || box.Height<1) continue;
            if(info.ControlType==ControlType.HeaderItem) { heads++; continue; }
            if(info.ControlType==ControlType.Tree) { trees++;tree=box;continue; }
            lists++;list=box;candidate=node;
        }
        string report="root_w="+(int)bounds.Width+" root_h="+(int)bounds.Height+
            " lists="+lists+" trees="+trees+" header_boxes="+heads;
        if(lists!=1) return report+" pair=unknown";
        object pattern;
        string scroll="unknown";
        if(candidate.TryGetCurrentPattern(ScrollPattern.Pattern,out pattern) && pattern is ScrollPattern) {
            object value=candidate.GetCurrentPropertyValue(ScrollPattern.HorizontallyScrollableProperty,true);
            if(value is bool) scroll=(bool)value?"yes":"no";
        }
        bool paired=trees==1 && (tree.Right<=list.Left || list.Right<=tree.Left) &&
            Math.Min(tree.Bottom,list.Bottom)-Math.Max(tree.Top,list.Top)>=0.5*Math.Max(tree.Height,list.Height);
        return report+" list_w="+(int)list.Width+" list_h="+(int)list.Height+" hscroll="+scroll+
            (paired?" pair=side_by_side tree_w="+(int)tree.Width+" tree_h="+(int)tree.Height+
                " tree_side="+(tree.Right<=list.Left?"left":"right"):" pair=unknown");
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
            Console.WriteLine("SHELL601 opening=1");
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
            Console.WriteLine("SHELL601 pidl=matched new_window=1");
            try {
                phase="sample";
                Box r,l,t,r2,l2,t2;
                string a=Sample(out r,out l,out t); Check(Own());
                Thread.Sleep(400);
                string b=Sample(out r2,out l2,out t2); Check(Own());
                bool stable=a==b && r==r2 && l==l2 && t==t2;
                Console.WriteLine("SHELL601 "+(stable?"stable=1 "+a:"stable=0 pair=unknown"));
                phase="close";
            } finally {
                Check(Own());
                browser.Quit();
                for(int i=0;i<80 && (IsWindow(hwnd)||(int)windows.Count!=0);i++) Thread.Sleep(100);
                Check(!IsWindow(hwnd) && (int)windows.Count==0);
                Console.WriteLine("SHELL601 closed=1");
            }
            return 0;
        } catch { Console.WriteLine("SHELL601 unknown_at="+phase); return 1; }
        finally { if(folder!=H.Zero) Marshal.FreeCoTaskMem(folder); }
    }
}
