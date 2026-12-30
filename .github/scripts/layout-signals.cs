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
    [DllImport("user32")] static extern uint GetDpiForWindow(H h);
    [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public int size; public Rect monitor, work; public uint flags; }
    [DllImport("user32")] static extern H MonitorFromWindow(H h,uint flags);
    [DllImport("user32",ExactSpelling=true)] static extern bool GetMonitorInfoW(H monitor,ref MonitorInfo info);
    static Rect Work(H h) {
        var info=new MonitorInfo{size=40};
        Check(GetMonitorInfoW(MonitorFromWindow(h,0),ref info));
        return info.work;
    }
    static bool allSizes=true;
    static string phase;
    static void Check(bool ok) { if (!ok) throw new Exception(); }

    // Four layout policies, identical markup. Only the sheet changes.
    // The two oracle checkboxes encode DOM results, never features.
    const string Page=@"<!doctype html><meta charset=utf-8>
<meta http-equiv=""Content-Security-Policy"" content=""default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'"">
<style>
body { margin:0; font:16px/24px 'Segoe UI',sans-serif }
header { height:48px; position:relative }
input { width:12px; height:12px; margin:0; position:absolute }
section,.row,.chips { display:flex; align-items:flex-start }
aside { flex:0 0 160px }
a { display:block }
main { flex:auto; min-width:0; overflow:hidden }
.chips { flex:auto; min-width:0; line-height:36px }
span { flex:0 1 72px; text-align:center }
button { flex:none; width:120px; height:36px; display:block; font:inherit }
main>button { margin-top:12px }
POLICY
</style>
<header></header><section>
<aside><a href='#'>Folders</a></aside>
<main><div class='row'><div class='chips'>
<span>One</span><span>Two</span><span>3</span><span>4</span><span>5</span><span>6</span>
</div><button>Review</button></div><button>Next</button></main></section>
<script>
function measure() {
  const marks=document.querySelector('header'), doc=document.scrollingElement;
  marks.replaceChildren();
  if (scrollX || scrollY || devicePixelRatio!==1 || doc.scrollWidth>doc.clientWidth) return;
  const box=s=>document.querySelector(s).getBoundingClientRect();
  const wrap=box('span:last-child').top>box('span:first-child').top;
  const cut=box('.row button').right>box('main').right;
  const hidden=box('aside').width===0;
  const code=Number(wrap)+2*Number(cut)+4*Number(hidden);
  for(let i=0;i<2;i++) {
    const marker=document.createElement('input');
    marker.type='checkbox';
    marker.style.cssText='top:'+(8+20*i)+'px;left:'+(8+18*(i?7-code:code))+'px';
    marks.append(marker);
  }
}
const refresh=()=>requestAnimationFrame(()=>requestAnimationFrame(measure));
document.fonts.ready.then(refresh);
addEventListener('resize',refresh);
</script>";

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
        return marks.Count==2 ? pages[0]:null;
    }

    // Bits decoded independently of the layout observations below.
    static int Oracle(A page,Box bounds) {
        int code=-1, sentinel=-1;
        foreach(A marker in page.FindAll(TreeScope.Descendants,Visible(ControlType.CheckBox))) {
            Box r=marker.Current.BoundingRectangle;
            Check(!r.IsEmpty && bounds.Contains(r));
            int n=(int)Math.Round((r.Left-bounds.Left-8)/18);
            Check(n>=0 && n<=7 && Math.Abs(r.Left-bounds.Left-8-18*n)<=2);
            double y=r.Top-bounds.Top;
            if (Math.Abs(y-8)<=2) { Check(code<0); code=n; }
            else { Check(Math.Abs(y-28)<=2 && sentinel<0); sentinel=n; }
        }
        Check(code>=0 && sentinel>=0 && code+sentinel==7);
        return code;
    }

    // The classifier receives only relative geometry and role counts.
    struct Features {
        public int nodes,buttons,links;
        public Box viewport,first,next,side;
        public bool usable;
    }
    static Features Extract(A page,Box bounds) {
        var f=new Features{viewport=new Box(0,0,bounds.Width,bounds.Height)};
        var request=new CacheRequest();
        request.AutomationElementMode=AutomationElementMode.None;
        request.TreeScope=TreeScope.Element;
        request.Add(A.ProcessIdProperty);
        request.Add(A.IsOffscreenProperty);
        request.Add(A.ControlTypeProperty);
        request.Add(A.BoundingRectangleProperty);
        var roles=new OrCondition(new PropertyCondition(A.ControlTypeProperty,ControlType.Button),
                                  new PropertyCondition(A.ControlTypeProperty,ControlType.Hyperlink));
        AutomationElementCollection nodes;
        using (request.Activate()) { nodes=page.FindAll(TreeScope.Descendants,roles); }
        f.nodes=nodes.Count;
        if (nodes.Count<2 || nodes.Count>3) return f;
        foreach(A node in nodes) {
            if (node.Cached.ProcessId!=(int)child.pid ||
                !object.Equals(node.GetCachedPropertyValue(A.IsOffscreenProperty,true),false)) return f;
            Box r=node.Cached.BoundingRectangle;
            if (r.IsEmpty || r.Width<=0 || r.Height<=0) return f;
            r.Offset(-bounds.Left,-bounds.Top);
            if (node.Cached.ControlType==ControlType.Hyperlink) { f.side=r; f.links++; }
            else if (node.Cached.ControlType==ControlType.Button) {
                if (f.buttons++==0) f.first=r;
                else f.next=r;
            } else return f;
        }
        f.usable=f.buttons==2 && f.links<=1 && f.first.Bottom<=f.next.Top &&
            f.viewport.Contains(f.next) && f.viewport.IntersectsWith(f.first) &&
            (f.links==0 || (f.viewport.Contains(f.side) && f.side.Right<=f.next.Left));
        return f;
    }

    // Prespecified geometric signs, not proof of text wrapping or user intent.
    // Shrinkage alone, missing nodes and unchanged height never prove clipping.
    static string Classify(Features wide,Features slim) {
        if (!wide.usable || !slim.usable || wide.links!=1 ||
            wide.viewport.Width<=slim.viewport.Width || wide.viewport.Height!=slim.viewport.Height ||
            !wide.viewport.Contains(wide.first) || wide.first.Top!=slim.first.Top ||
            wide.next.Width!=slim.next.Width || wide.next.Height!=slim.next.Height ||
            wide.first.Height!=slim.first.Height) return "unknown";
        if (slim.first.Right>slim.viewport.Right) return "edge_overflow";
        if (!slim.viewport.Contains(slim.first) || wide.first.Width!=slim.first.Width) return "unknown";
        if (slim.links==0 && slim.next.Left<wide.next.Left && slim.next.Top==wide.next.Top)
            return "fold_sign";
        if (slim.links==1 && wide.side==slim.side && slim.next.Left==wide.next.Left &&
            slim.next.Top>wide.next.Top) return "wrap_sign";
        return "unknown";
    }

    struct Sample { public Features f; public int truth; }
    static Sample Signal(H h,Rect work,out long micros) {
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)));
        A page=Ready(h);
        Check(page!=null);
        phase="viewport";
        var watch=Stopwatch.StartNew();
        Box bounds=Box.Intersect(page.Current.BoundingRectangle,new Box(frame.l,frame.t,frame.r-frame.l,frame.b-frame.t));
        Check(!bounds.IsEmpty && bounds.Width>400 && bounds.Height>120);
        Features f=Extract(page,bounds);
        watch.Stop();
        micros=watch.ElapsedTicks*1000000/Stopwatch.Frequency;
        phase="truth";
        int truth=Oracle(page,bounds);
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)) &&
            GetDpiForWindow(h)==96 && Work(h).Equals(work));
        return new Sample{f=f,truth=truth};
    }
    static string Geometry(string k,Box r) {
        return " "+k+"_x="+(int)r.X+" "+k+"_y="+(int)r.Y+" "+k+"_w="+(int)r.Width+" "+k+"_h="+(int)r.Height;
    }

    static Sample Measure(string mode,H job,int width,int height) {
        phase="window";
        H h=H.Zero;
        var timer=Stopwatch.StartNew();
        while (timer.ElapsedMilliseconds<8500 && h==H.Zero) {
            Thread.Sleep(100);
            h=Locate();
        }
        timer.Stop();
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
        outer=Read(h,false);
        frame=Read(h,true);
        Rect work=Work(h);
        Check(GetDpiForWindow(h)==96 && work.l==0 && work.t==0 && work.r==1024 && work.b==720);
        bool match=outer.r-outer.l==width && outer.b-outer.t==height &&
            frame.r-frame.l==width-14 && frame.b-frame.t==height-7 &&
            frame.l>=work.l && frame.t>=work.t && frame.r<=work.r && frame.b<=work.b;
        Check(match);
        long us1,us2;
        Sample first=Signal(h,work,out us1);
        Thread.Sleep(300);
        Sample second=Signal(h,work,out us2);
        phase="unstable";
        Check(first.Equals(second));
        Features f=first.f;
        Console.WriteLine("LAYOUT630 case="+mode+" stable=1 dpi=96 work_w=1024 work_h=720"+
            " outer_w="+width+" outer_h="+height+" frame_w="+(frame.r-frame.l)+" frame_h="+(frame.b-frame.t)+
            " view_w="+(int)f.viewport.Width+" view_h="+(int)f.viewport.Height+" nodes="+f.nodes+
            " valid="+(f.usable?1:0)+" buttons="+f.buttons+" links="+f.links+Geometry("first",f.first)+
            Geometry("next",f.next)+Geometry("side",f.side)+" query1_us="+us1+" query2_us="+us2+
            " wait_window_ms="+timer.ElapsedMilliseconds+" wait_ready_ms="+setup.ElapsedMilliseconds);
        phase="close";
        Check(Own(h) && PostMessageW(h,0x10,H.Zero,H.Zero));
        phase="cleanup";
        for (int i=0;i<40;i++) {
            Stats stat;
            Check(QueryInformationJobObject(job,1,out stat,48,H.Zero));
            if (stat.active==0) return first;
            Thread.Sleep(125);
        }
        throw new Exception();
    }

    static Sample Run(string exe,string mode,int width,int height,int x,int y,string css) {
        phase="start";
        string root=Directory.CreateDirectory(Path.Combine(Directory.GetCurrentDirectory(),mode)).FullName;
        string file=Path.Combine(root,"layout.html");
        File.WriteAllText(file,Page.Replace("POLICY",css));
        string arguments=@" --no-first-run --no-default-browser-check --disable-background-networking
            --disable-background-mode --disable-default-apps --disable-extensions --disable-component-update
            --disable-sync --disable-domain-reliability --no-pings --disable-quic --metrics-recording-only
            --proxy-server=http://127.0.0.1:9 --host-resolver-rules=""MAP * ~NOTFOUND""
            --window-size=".Replace("\r"," ").Replace("\n"," ")+width+","+height+" --window-position="+(x-7)+","+y;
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
            return Measure(mode,job,width,height);
        } finally {
            if (child.thread!=H.Zero) CloseHandle(child.thread);
            if (child.process!=H.Zero) CloseHandle(child.process);
            CloseHandle(job);
        }
    }

    static void Pair(string exePath,string kind,string css,int bit) {
        Sample wide=Run(exePath,kind+"_wide",960,650,24,24,css);
        Sample slim=Run(exePath,kind+"_slim",580,650,24,24,css);
        string sign=Classify(wide.f,slim.f);
        Console.WriteLine("LAYOUT630 pair="+kind+" sign="+sign+" truth_start="+wide.truth+" truth_end="+slim.truth);
        allSizes &= wide.truth==0 && slim.truth==bit;
    }

    [MTAThread] static int Main(string[] args) {
        phase="dpi";
        try {
            Check(Environment.Is64BitProcess && SetProcessDpiAwarenessContext(new H(-4)));
            Pair(args[0],"wrap",".chips { flex-wrap:wrap }",1);
            Pair(args[0],"clip",".row { min-width:488px }",2);
            Pair(args[0],"fold","@media(max-width:700px) { aside { display:none } }",4);
            Pair(args[0],"stable","",0);
            Console.WriteLine("LAYOUT630 exits=8");
            phase="oracle_mismatch";
            Check(allSizes);
            return 0;
        } catch {
            Console.WriteLine("LAYOUT630 unknown_at="+phase);
            return 1;
        }
    }
}
