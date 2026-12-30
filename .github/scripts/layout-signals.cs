// Temporary hosted experiment. No accessibility switch, DOM protocol, input, resize or desktop scan.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Automation;
using H = System.IntPtr;
using A = System.Windows.Automation.AutomationElement;
using Box = System.Windows.Rect;

class Probe {
    // x64 STARTUPINFO, JOBOBJECT_EXTENDED_LIMIT_INFORMATION and BASIC_ACCOUNTING_INFORMATION.
    [StructLayout(LayoutKind.Sequential, Size=104)] struct Startup { public uint size; }
    [StructLayout(LayoutKind.Sequential)] struct Child { public H process, thread; public uint pid, tid; }
    [StructLayout(LayoutKind.Explicit, Size=144)] struct Limits { [FieldOffset(16)] public uint flags; }
    [StructLayout(LayoutKind.Explicit, Size=48)] struct Stats { [FieldOffset(40)] public uint active; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int l,t,r,b; }
    [DllImport("kernel32")] static extern H CreateJobObjectW(H sa,H name);
    [DllImport("kernel32")] static extern bool SetInformationJobObject(H job,int kind,ref Limits data,uint size);
    [DllImport("kernel32")] static extern bool QueryInformationJobObject(H job,int kind,out Stats data,uint size,H bytes);
    [DllImport("kernel32")] static extern bool AssignProcessToJobObject(H job,H process);
    [DllImport("kernel32")] static extern bool TerminateProcess(H process,uint code);
    [DllImport("kernel32")] static extern bool CloseHandle(H h);
    [DllImport("kernel32")] static extern uint ResumeThread(H h);
    [DllImport("kernel32")] static extern uint WaitForSingleObject(H h,uint ms);
    [DllImport("kernel32", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern bool CreateProcessW(string exe,StringBuilder args,H ps,H ts,bool inherit,uint flags,
        H env,string dir,ref Startup startup,out Child child);
    [DllImport("user32")] static extern bool SetProcessDpiAwarenessContext(H context);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(H h,out uint pid);
    [DllImport("user32")] static extern bool IsWindowVisible(H h);
    [DllImport("user32")] static extern H GetWindow(H h,uint cmd);
    [DllImport("user32")] static extern bool GetWindowRect(H h,out Rect box);
    [DllImport("user32")] static extern bool PostMessageW(H h,uint msg,H a,H b);
    [DllImport("dwmapi")] static extern int DwmGetWindowAttribute(H h,uint attr,out Rect box,uint size);
    delegate bool Visit(H h,H data);
    [DllImport("user32")] static extern bool EnumThreadWindows(uint tid,Visit callback,H data);
    static Child child;
    static Rect outer,frame;
    static int viewW,viewH;
    static string phase;
    static void Check(bool ok) { if (!ok) throw new Exception(); }

    // A pair of checkboxes appears only if the synthetic page's own geometric oracle passes.
    // It stays separate from the measured UIA scroll signal. No content is exported.
    static string Page(string mode) {
        return @"<!doctype html><meta charset=utf-8>
<meta http-equiv=""Content-Security-Policy"" content=""default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'"">
<style>
body { margin:0 }
#area { overflow-x:OVERFLOW }
#row { width:WIDTHpx; display:flex; justify-content:flex-end }
input { position:fixed; top:40px; left:16px }
input + input { left:112px }
</style>
<div id=area><div id=row><button>next</button></div></div>
<input type=checkbox hidden><input type=checkbox hidden>
<script>
requestAnimationFrame(() => requestAnimationFrame(() => {
  const doc = document.scrollingElement;
  const edge = document.querySelector('button').getBoundingClientRect();
  const wide = edge.left > doc.clientWidth;
  const scroll = doc.scrollWidth > doc.clientWidth;
  const clip = getComputedStyle(document.querySelector('#area')).overflowX === 'clip';
  if (doc.clientWidth > 400 && doc.clientWidth < 1800 &&
      (wide ? (clip && !scroll ? 'cut' : (!clip && scroll ? 'wide' : 'invalid'))
            : (!scroll && edge.right <= doc.clientWidth ? 'fit' : 'invalid')) === 'MODE') {
    document.querySelectorAll('input').forEach(c => c.hidden = false);
  }
}));
</script>".Replace("OVERFLOW",mode=="cut"?"clip":"visible")
             .Replace("WIDTH",mode=="fit"?"320":"2100").Replace("MODE",mode);
    }

    static bool Own(H h) {
        uint pid;
        return h!=H.Zero && WaitForSingleObject(child.process,0)==258 &&
            GetWindowThreadProcessId(h,out pid)==child.tid && pid==child.pid &&
            IsWindowVisible(h) && GetWindow(h,4)==H.Zero;
    }
    static H Locate() {
        H found=H.Zero;
        int count=0;
        EnumThreadWindows(child.tid,delegate(H h,H data) {
            Rect r;
            if (Own(h) && GetWindowRect(h,out r) && r.r-r.l>400 && r.b-r.t>300) { found=h; count++; }
            return true;
        },H.Zero);
        return count==1?found:H.Zero;
    }
    static Rect Read(H h,bool dwm) {
        Check(Own(h));
        Rect r;
        Check(dwm?DwmGetWindowAttribute(h,9,out r,16)==0:GetWindowRect(h,out r));
        Check(r.l<r.r && r.t<r.b);
        return r;
    }
    static Condition Visible(ControlType type) {
        return new AndCondition(new PropertyCondition(A.ProcessIdProperty,(int)child.pid),
            new PropertyCondition(A.IsOffscreenProperty,false),new PropertyCondition(A.ControlTypeProperty,type));
    }
    static A Ready(H h) {
        phase="window";
        if (!Own(h)) return null;
        phase="identity";
        A root=A.FromHandle(h);
        if (root.Current.ProcessId!=(int)child.pid ||
            root.Current.NativeWindowHandle!=unchecked((int)h.ToInt64())) return null;
        phase="document";
        var pages=root.FindAll(TreeScope.Descendants,Visible(ControlType.Document));
        if (pages.Count!=1) return null;
        phase="marker";
        var marks=pages[0].FindAll(TreeScope.Descendants,Visible(ControlType.CheckBox));
        if (marks.Count!=2) return null;
        var a=marks[0].Current.BoundingRectangle;
        var b=marks[1].Current.BoundingRectangle;
        return !a.IsEmpty && !b.IsEmpty && Math.Abs(a.Top-b.Top)<2 && Math.Abs(a.Left-b.Left)>60 ? pages[0]:null;
    }

    // Independent observation. The missing or clipped button is precisely the case to keep.
    static string Button(A page,Box view) {
        const string unknown="unknown_offscreen_unknown";
        try {
            var buttons=page.FindAll(TreeScope.Descendants,new PropertyCondition(A.ControlTypeProperty,ControlType.Button));
            if (buttons.Count!=1 || buttons[0].Current.ProcessId!=(int)child.pid) return unknown;
            var box=buttons[0].Current.BoundingRectangle;
            string place=box.IsEmpty || box.Width<=0 || box.Height<=0 ? "unknown" :
                (view.Contains(box)?"inside":"outside");
            object raw=buttons[0].GetCurrentPropertyValue(A.IsOffscreenProperty,true);
            return place+"_offscreen_"+(raw is bool ? ((bool)raw?"yes":"no") : "unknown");
        } catch { return unknown; }
    }

    static string Signal(H h,out string target) {
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)));
        A page=Ready(h);
        Check(page!=null);
        phase="viewport";
        var bounds=Box.Intersect(page.Current.BoundingRectangle,new Box(frame.l,frame.t,frame.r-frame.l,frame.b-frame.t));
        Check(!bounds.IsEmpty && bounds.Width>400 && bounds.Height>120);
        if (viewW==0) viewW=(int)bounds.Width;
        if (viewH==0) viewH=(int)bounds.Height;
        Check(viewW==(int)bounds.Width && viewH==(int)bounds.Height);
        phase="scroll";
        string value="unsupported";
        object p;
        if (page.TryGetCurrentPattern(ScrollPattern.Pattern,out p) && p is ScrollPattern) {
            // UIA defaults a missing boolean to false unless ignoreDefaultValue is requested.
            object raw=page.GetCurrentPropertyValue(ScrollPattern.HorizontallyScrollableProperty,true);
            value=raw is bool ? ((bool)raw?"yes":"no") : "missing";
        }
        target=Button(page,bounds);
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)));
        return value;
    }

    static void Measure(string mode,H job) {
        phase="window";
        H h=H.Zero;
        var timer=Stopwatch.StartNew();
        while (timer.ElapsedMilliseconds<8500 && h==H.Zero) {
            Thread.Sleep(100);
            h=Locate();
        }
        Check(Own(h));
        phase="oracle";
        var setup=Stopwatch.StartNew();
        bool ready=false;
        while (setup.ElapsedMilliseconds<6500 && !ready) {
            Thread.Sleep(250);
            try { ready=Ready(h)!=null; }
            catch (ElementNotAvailableException) {}
        }
        Check(ready);
        setup.Stop();
        phase="frame";
        if (mode=="fit") { outer=Read(h,false); frame=Read(h,true); }
        viewH=0; // A horizontal scrollbar itself may reduce the available height.
        var watch=Stopwatch.StartNew();
        string b1,b2;
        var first=Signal(h,out b1);
        watch.Stop();
        long a=watch.ElapsedMilliseconds;
        Thread.Sleep(300);
        watch.Restart();
        var second=Signal(h,out b2);
        watch.Stop();
        phase="unstable";
        Check(first==second);
        Console.WriteLine("LAYOUT598 case="+mode+" oracle=ok frame_w="+(frame.r-frame.l)+" frame_h="+(frame.b-frame.t)
            +" view_w="+viewW+" view_h="+viewH+" hscroll="+first+" repeat="+second
            +" button="+(b1==b2?b1:"unknown_offscreen_unknown")
            +" setup_ms="+setup.ElapsedMilliseconds+" read_ms="+a+" repeat_ms="+watch.ElapsedMilliseconds);
        phase="close";
        Check(Own(h) && PostMessageW(h,0x10,H.Zero,H.Zero));
        phase="cleanup";
        for (int i=0;i<40;i++) {
            Stats stat;
            Check(QueryInformationJobObject(job,1,out stat,48,H.Zero));
            if (stat.active==0) return;
            Thread.Sleep(125);
        }
        throw new Exception();
    }

    static void Run(string exe,string mode) {
        phase="start";
        string root=Directory.CreateDirectory(Path.Combine(Directory.GetCurrentDirectory(),mode)).FullName;
        string file=Path.Combine(root,"layout.html");
        File.WriteAllText(file,Page(mode));
        string arguments=@" --no-first-run --no-default-browser-check --disable-background-networking
            --disable-background-mode --disable-default-apps --disable-extensions --disable-component-update
            --disable-sync --disable-domain-reliability --no-pings --disable-quic --metrics-recording-only
            --proxy-server=http://127.0.0.1:9 --host-resolver-rules=""MAP * ~NOTFOUND""
            --window-size=920,640 --window-position=35,35".Replace("\r"," ").Replace("\n"," ");
        var cmd=new StringBuilder("\""+exe+"\""+arguments+" --user-data-dir=\""+Path.Combine(root,"profile")+
            "\" --app=\""+new Uri(file).AbsoluteUri+"\"");
        // Suspend before the first instruction. Even on timeout only this fresh tree is terminated.
        var start=new Startup {size=104};
        var limits=new Limits {flags=0x2000};
        H job=CreateJobObjectW(H.Zero,H.Zero);
        Check(job!=H.Zero);
        child=new Child();
        try {
            Check(SetInformationJobObject(job,9,ref limits,144));
            Check(CreateProcessW(exe,cmd,H.Zero,H.Zero,false,4,H.Zero,root,ref start,out child));
            if (!AssignProcessToJobObject(job,child.process)) {
                TerminateProcess(child.process,1);
                throw new Exception();
            }
            Check(ResumeThread(child.thread)==1);
            Measure(mode,job);
        } finally {
            if (child.thread!=H.Zero) CloseHandle(child.thread);
            if (child.process!=H.Zero) CloseHandle(child.process);
            CloseHandle(job);
        }
    }

    [MTAThread] static int Main(string[] args) {
        phase="dpi";
        try {
            Check(Environment.Is64BitProcess && SetProcessDpiAwarenessContext(new H(-4)));
            foreach (var mode in new[]{"fit","wide","cut"}) Run(args[0],mode);
            Console.WriteLine("LAYOUT598 exits=3");
            return 0;
        } catch {
            Console.WriteLine("LAYOUT598 unknown_at="+phase);
            return 1;
        }
    }
}
