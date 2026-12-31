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
    static string phase;
    static void Check(bool ok) { if (!ok) throw new Exception(); }

    const string Page=@"<!doctype html><meta charset=utf-8>
<meta http-equiv=""Content-Security-Policy"" content=""default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'"">
<style>
body { margin:0; font:16px/24px 'Segoe UI',sans-serif }
header { height:48px; position:relative }
#fixture { height:176px }
input { width:12px; height:12px; margin:0; position:absolute }
section,.row { display:flex; align-items:flex-start }
aside { flex:0 0 160px }
a { display:block }
main { flex:auto; min-width:0 }
.row { flex-wrap:wrap; justify-content:space-between }
span { font:16px/36px monospace; white-space:nowrap; flex:none }
button { flex:none; width:120px; height:36px; display:block; font:inherit }
main>button { margin-top:12px }
</style>
<header></header>
<div id='fixture' role='group' aria-label='fixture'>
<section><aside><a href='#'>Folders</a></aside><main>
<div class='row'><span>Item</span><button>Review</button></div>
<button>Next</button></main></section></div>
<script>
// Keep rendered control geometry fixed. In-page oracle alone measures a hidden narrow clone.
// Baseline, untouched, longer content on the same nodes, identical rebuild, replacement view.
const marks=document.querySelector('header');
const section=()=>document.querySelector('section');
const controls=()=>[...section().querySelectorAll('a,button')];
const boxes=()=>controls().map(e=>{
  const b=e.getBoundingClientRect();
  return [b.x,b.y,b.width,b.height].join(',');
}).join('|');
const mark=stage=>{
  const clone=section().cloneNode(true);
  clone.setAttribute('aria-hidden','true');
  clone.style.cssText='visibility:hidden;position:absolute;top:0;left:0;width:560px';
  document.body.append(clone);
  const lower=clone.querySelector('button').getBoundingClientRect().top >
              clone.querySelector('span').getBoundingClientRect().top;
  clone.remove();
  const code=2*stage+Number(lower);
  for(let i=0;i<2;i++) {
    const marker=document.createElement('input');
    marker.type='checkbox';
    marker.style.cssText='top:'+(8+20*i)+'px;left:'+(8+18*(i?15-code:code))+'px';
    marks.append(marker);
  }
};
let original;
function progress(stage) {
  marks.replaceChildren();
  const before=controls();
  // Held-out negative: replace seven monospace glyphs by seven different glyphs.
  const width=()=>section().querySelector('span').getBoundingClientRect().width;
  const oldWidth=width();
  if(stage===5) section().querySelector('span').firstChild.data='Another';
  if(stage===2) section().querySelector('span').firstChild.data='W'.repeat(48);
  if(stage===3) section().replaceWith(section().cloneNode(true));
  if(stage===4) {
    const updated=section().cloneNode(true);
    updated.querySelector('span').textContent='Summary';
    updated.querySelector('a').textContent='History';
    updated.querySelector('button').textContent='Print';
    section().replaceWith(updated);
  }
  requestAnimationFrame(()=>requestAnimationFrame(()=>{
    if(stage===0) original=boxes();
    if(boxes()!==original || scrollX || scrollY || devicePixelRatio!==1 ||
       (stage===5 && width()!==oldWidth) ||
       controls().some((e,i)=>(e===before[i])!==(stage<3 || stage===5))) return;
    mark(stage);
    if(stage<5) setTimeout(()=>progress(stage+1),stage===0?14000:3200);
  }));
}
document.fonts.ready.then(()=>progress(0));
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
            Check(n>=0 && n<=15 && Math.Abs(r.Left-bounds.Left-8-18*n)<=2);
            double y=r.Top-bounds.Top;
            if (Math.Abs(y-8)<=2) { Check(code<0); code=n; }
            else { Check(Math.Abs(y-28)<=2 && sentinel<0); sentinel=n; }
        }
        // Markers can both disappear between Ready and this read during a transition.
        if (code<0 && sentinel<0) return -1;
        Check(code>=0 && sentinel>=0 && code+sentinel==15);
        return code;
    }

    // The provider may recycle IDs. Keep opaque arrays only for this comparison, never log them.
    sealed class Snapshot {
        public Box view;
        public Box[] boxes=new Box[3];
        public int[][] ids=new int[3][];
    }
    static bool EqualId(int[] a,int[] b) {
        if (a==null || b==null || a.Length==0 || a.Length!=b.Length) return false;
        for(int i=0;i<a.Length;i++) if(a[i]!=b[i]) return false;
        return true;
    }
    static int Changed(Snapshot a,Snapshot b) {
        if (a.view!=b.view) return -1;
        int n=0;
        for(int i=0;i<3;i++) {
            if (a.boxes[i]!=b.boxes[i] || a.ids[i]==null || b.ids[i]==null) return -1;
            if (!EqualId(a.ids[i],b.ids[i])) n++;
        }
        return n;
    }
    static Box Bounds(A page) {
        Box v=Box.Intersect(page.Current.BoundingRectangle,new Box(frame.l,frame.t,frame.r-frame.l,frame.b-frame.t));
        Check(!v.IsEmpty && v.Width>850 && v.Height>240);
        return v;
    }
    static Snapshot Extract(A page) {
        var f=new Snapshot {view=Bounds(page)};
        var request=new CacheRequest();
        request.TreeScope=TreeScope.Element;
        request.Add(A.ProcessIdProperty);
        request.Add(A.IsOffscreenProperty);
        request.Add(A.ControlTypeProperty);
        request.Add(A.BoundingRectangleProperty);
        var roles=new OrCondition(new PropertyCondition(A.ControlTypeProperty,ControlType.Button),
                                  new PropertyCondition(A.ControlTypeProperty,ControlType.Hyperlink));
        AutomationElementCollection nodes;
        using (request.Activate()) { nodes=page.FindAll(TreeScope.Descendants,roles); }
        Check(nodes.Count==3);
        for(int i=0;i<3;i++) {
            A node=nodes[i];
            Check(node.Cached.ProcessId==(int)child.pid &&
                object.Equals(node.GetCachedPropertyValue(A.IsOffscreenProperty,true),false) &&
                node.Cached.ControlType==(i==0?ControlType.Hyperlink:ControlType.Button));
            Box box=node.Cached.BoundingRectangle;
            Check(!box.IsEmpty && box.Width>0 && box.Height>0 && f.view.Contains(box));
            f.boxes[i]=box;
            int[] id=node.GetRuntimeId();
            Check(id!=null && id.Length>0);
            for(int j=0;j<i;j++) Check(!EqualId(f.ids[j],id));
            f.ids[i]=id;
        }
        Check(f.boxes[0].Right<=f.boxes[1].Left && f.boxes[1].Bottom<=f.boxes[2].Top);
        return f;
    }

    static void Verify(H h,Rect work) {
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)) &&
            GetDpiForWindow(h)==96 && Work(h).Equals(work));
    }
    static int WaitMarker(H h,int stage) {
        phase="marker";
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<(stage==1?18000:6000)) {
            Thread.Sleep(200);
            try {
                A doc=Ready(h);
                if (doc!=null) {
                    int code=Oracle(doc,Bounds(doc));
                    if (code<0) continue;
                    if (code/2==stage) return code;
                    Check(code/2<stage);
                }
            } catch (ElementNotAvailableException) {}
        }
        throw new Exception();
    }
    static Snapshot Sample(H h,Rect work,int code,out long us) {
        Verify(h,work);
        A page=Ready(h);
        Check(page!=null && Oracle(page,Bounds(page))==code);
        phase="query";
        var watch=Stopwatch.StartNew();
        Snapshot f=Extract(page);
        watch.Stop();
        us=watch.ElapsedTicks*1000000/Stopwatch.Frequency;
        phase="truth";
        Check(Oracle(page,f.view)==code);
        Verify(h,work);
        return f;
    }

    // The stable wrapper contains only the three controls and fixture content.
    // Oracle markers and the hidden width clone are siblings, never event sources here.
    static A Scope(A page) {
        phase="scope";
        Check(page!=null);
        Box v=Bounds(page);
        A found=null;
        foreach(A g in page.FindAll(TreeScope.Descendants,Visible(ControlType.Group))) {
            Box r=g.Current.BoundingRectangle;
            if (r.IsEmpty || Math.Abs(r.Top-v.Top-48)>2 || Math.Abs(r.Height-176)>2 ||
                    Math.Abs(r.Left-v.Left)>2 || r.Width<850) continue;
            Check(found==null && g.FindAll(TreeScope.Descendants,Visible(ControlType.Button)).Count==2 &&
                g.FindAll(TreeScope.Descendants,Visible(ControlType.Hyperlink)).Count==1 &&
                g.FindAll(TreeScope.Descendants,Visible(ControlType.CheckBox)).Count==0);
            found=g;
        }
        Check(found!=null);
        return found;
    }

    // No sender properties or event payloads. Arrival counts are callback counts, not DOM edits.
    static readonly object gate=new object();
    static int structures, texts;
    static void Structure(object sender,StructureChangedEventArgs args) { lock(gate) structures++; }
    static void Text(object sender,AutomationEventArgs args) { lock(gate) texts++; }

    static void Compare(H h,Rect work,int[] scopeId) {
        Snapshot prev=null;
        int previousWrap=-1, total=0;
        var slice=Stopwatch.StartNew();
        for(int stage=0;stage<=5;stage++) {
            int code=WaitMarker(h,stage);
            Thread.Sleep(280);
            long us1,us2;
            Snapshot f=Sample(h,work,code,out us1);
            Thread.Sleep(380);
            Snapshot g=Sample(h,work,code,out us2);
            phase="unstable";
            Check(Changed(f,g)==0);
            int wrap=code%2;
            Check(wrap==((stage==2 || stage==3)?1:0));
            A doc=Ready(h);
            Check(EqualId(scopeId,Scope(doc).GetRuntimeId()) && Oracle(doc,Bounds(doc))==code);
            int sc,tc;
            long ms;
            lock(gate) {
                sc=structures; tc=texts; structures=texts=0;
                ms=slice.ElapsedMilliseconds; slice.Restart();
            }
            Console.WriteLine("VIEW647 stage="+stage+" stable=1 nodes=3 dpi=96 view_w="+(int)g.view.Width+
                " view_h="+(int)g.view.Height+" query1_us="+us1+" query2_us="+us2);
            if (prev!=null) {
                // Count arrivals between successive settled samples. Late delivery may cross a boundary.
                int changed=Changed(prev,g);
                Check(changed>=0);
                total+=sc+tc;
                Console.WriteLine("VIEW647 pair="+stage+" geometry_same=1 ids_changed="+changed+
                    " id_flag="+(changed>0?1:0)+" structure="+sc+" text="+tc+" arrival="+(sc+tc>0?1:0)+
                    " interval_ms="+ms+" narrow_wrap_before="+previousWrap+" narrow_wrap_after="+wrap);
            }
            prev=g;
            previousWrap=wrap;
        }
        // All-silent subscriptions give no evidence of delivery. Do not grade absent arrivals as negatives.
        Console.WriteLine("VIEW647 callbacks="+total+" event_rule="+(total==0?"unknown":"observed"));
    }

    static void Listen(H h,Rect work) {
        A scope=Scope(Ready(h));
        int[] id=scope.GetRuntimeId();
        Check(id!=null && id.Length>0);
        phase="subscribe";
        StructureChangedEventHandler structural=Structure;
        AutomationEventHandler textual=Text;
        var elapsed=Stopwatch.StartNew();
        Automation.AddStructureChangedEventHandler(scope,TreeScope.Subtree,structural);
        try {
            Automation.AddAutomationEventHandler(TextPattern.TextChangedEvent,scope,TreeScope.Subtree,textual);
            try {
                Console.WriteLine("VIEW647 subscribe_us="+(elapsed.ElapsedTicks*1000000/Stopwatch.Frequency));
                Compare(h,work,id);
            } finally {
                Automation.RemoveAutomationEventHandler(TextPattern.TextChangedEvent,scope,textual);
            }
        } finally {
            Automation.RemoveStructureChangedEventHandler(scope,structural);
        }
        Console.WriteLine("VIEW647 unsubscribed=1");
    }

    static void Measure(H job,int width,int height) {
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
        string unknown=null;
        try { Listen(h,work); }
        catch { unknown=phase; }
        phase="close";
        Check(Own(h) && PostMessageW(h,0x10,H.Zero,H.Zero));
        phase="cleanup";
        for (int i=0;i<40;i++) {
            Stats stat;
            Check(QueryInformationJobObject(job,1,out stat,48,H.Zero));
            if (stat.active==0) {
                if (unknown!=null) {
                    Console.WriteLine("VIEW647 exits=1");
                    phase=unknown;
                    throw new Exception();
                }
                return;
            }
            Thread.Sleep(125);
        }
        throw new Exception();
    }

    static void Run(string exe,int width,int height,int x,int y) {
        phase="start";
        string root=Directory.CreateDirectory(Path.Combine(Directory.GetCurrentDirectory(),"controlled")).FullName;
        string file=Path.Combine(root,"layout.html");
        File.WriteAllText(file,Page);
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
            Measure(job,width,height);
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
            Run(args[0],960,650,24,24);
            Console.WriteLine("VIEW647 exits=1");
            return 0;
        } catch {
            Console.WriteLine("VIEW647 unknown_at="+phase);
            return 1;
        }
    }
}
