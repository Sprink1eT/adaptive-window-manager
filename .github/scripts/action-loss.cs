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
#fixture,section { height:104px; overflow:clip }
#fixture { container-type:inline-size }
.context { display:none; height:36px }
@container (width <= 600px) { .details .context { display:block } }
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
<div class='context'>Current folder</div><button>Next</button></main></section></div>
<script>
// Scripted CSS width transitions inside the page, never external window resizing.
// The header carries only a rendezvous token while wide. No answer exists until narrow.
const marks=document.querySelector('header'), fixture=document.querySelector('#fixture');
const section=document.querySelector('section');
const buttons=[...section.querySelectorAll('button')], label=section.querySelector('span');
// The narrow view may have a context strip. With the same wide layout it
// can appear or disappear. End with a different sidebar and ordinary wrapping.
const plan=[[7,true,160],[7,true,160],[7,true,160],[7,false,160],[7,false,160],
            [12,false,160],[12,true,160],[12,true,160],[12,true,160],[48,false,216]];
function progress(index,narrow) {
  marks.replaceChildren();
  const [size,details,sidebar]=plan[index];
  fixture.style.width=narrow?'560px':'100%';
  section.querySelector('aside').style.flexBasis=sidebar+'px';
  section.classList.toggle('details',details);
  if(!narrow) label.textContent='W'.repeat(size);
  requestAnimationFrame(()=>requestAnimationFrame(()=>{
    const v=section.getBoundingClientRect();
    if(scrollX || scrollY || devicePixelRatio!==1 || (narrow?v.width!==560:v.width<850)) return;
    const count=buttons.filter(b=>{
      const r=b.getBoundingClientRect();
      return r.width>0 && r.height>0 && r.left>=v.left && r.right<=v.right &&
             r.top>=v.top && r.bottom<=v.bottom;
    }).length;
    if(count<1 || (!narrow && count!==2)) return;
    const code=3*index+(narrow?1+2-count:0);
    for(let i=0;i<2;i++) {
      const marker=document.createElement('input');
      marker.type='checkbox';
      marker.style.cssText='top:'+(8+20*i)+'px;left:'+(8+18*(i?31-code:code))+'px';
      marks.append(marker);
    }
    if(!narrow || index+1<plan.length)
      setTimeout(()=>progress(index+(narrow?1:0),!narrow),!narrow && index===0?14000:2900);
  }));
}
document.fonts.ready.then(()=>progress(0,false));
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
            Check(n>=0 && n<=31 && Math.Abs(r.Left-bounds.Left-8-18*n)<=2);
            double y=r.Top-bounds.Top;
            if (Math.Abs(y-8)<=2) { Check(code<0); code=n; }
            else { Check(Math.Abs(y-28)<=2 && sentinel<0); sentinel=n; }
        }
        // Markers can both disappear between Ready and this read during a transition.
        if (code<0 && sentinel<0) return -1;
        Check(code>=0 && sentinel>=0 && code+sentinel==31);
        return code;
    }

    static Box Bounds(A page) {
        Box v=Box.Intersect(page.Current.BoundingRectangle,new Box(frame.l,frame.t,frame.r-frame.l,frame.b-frame.t));
        Check(!v.IsEmpty && v.Width>850 && v.Height>240);
        return v;
    }
    // One cached group query, using roles and rectangles only. A missing or
    // ambiguous label rectangle is unknown, never interpreted as spare space.
    static int Predict(A group,Box region,out string key,out Box reference) {
        key=null;
        reference=Box.Empty;
        var request=new CacheRequest { TreeScope=TreeScope.Element };
        request.Add(A.ProcessIdProperty);
        request.Add(A.IsOffscreenProperty);
        request.Add(A.ControlTypeProperty);
        request.Add(A.BoundingRectangleProperty);
        var roles=new OrCondition(new PropertyCondition(A.ControlTypeProperty,ControlType.Button),
                                   new PropertyCondition(A.ControlTypeProperty,ControlType.Text));
        AutomationElementCollection nodes;
        using(request.Activate()) { nodes=group.FindAll(TreeScope.Descendants,roles); }
        if(nodes.Count<3 || nodes.Count>12) return -1;
        int count=0,labels=0;
        Box top=Box.Empty,next=Box.Empty,label=Box.Empty;
        foreach(A node in nodes) {
            Box rect=node.Cached.BoundingRectangle;
            if(node.Cached.ProcessId!=(int)child.pid || rect.IsEmpty || rect.Width<=0 || rect.Height<=0 ||
                !object.Equals(node.GetCachedPropertyValue(A.IsOffscreenProperty,true),false)) return -1;
            if(node.Cached.ControlType!=ControlType.Button) continue;
            if(!region.Contains(rect)) return -1;
            if(count++==0) top=rect; else next=rect;
        }
        if(count!=2 || top.Bottom>next.Top || top.Left<=next.Left ||
            Math.Abs(top.Right-region.Right)>2 || Math.Abs(next.Width-top.Width)>2)
            return -1;
        foreach(A node in nodes) {
            if(node.Cached.ControlType!=ControlType.Text) continue;
            Box r=node.Cached.BoundingRectangle;
            if(Math.Abs(r.Left-next.Left)>3 || r.Right>top.Left || r.Top>=top.Bottom ||
                r.Bottom<=top.Top || !region.Contains(r)) continue;
            label=r;
            labels++;
        }
        if(labels!=1) return -1;
        double gap=top.Left-label.Right, shrink=region.Width-560;
        double room=region.Bottom-next.Bottom;
        if(Math.Abs(gap-shrink)<=2 || Math.Abs(room-top.Height)<=2) return -1;
        // This run fixes document, DPI, work area and target width. Key only on
        // observed wide geometry. No scenario index, event count, class or oracle.
        reference=next;
        key=region.ToString()+"|"+top+"|"+next+"|"+label;
        return gap<shrink && room<top.Height ? 1:0;
    }

    static void Verify(H h,Rect work) {
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)) &&
            GetDpiForWindow(h)==96 && Work(h).Equals(work));
    }
    static int WaitMarker(H h,int stage,bool narrow) {
        phase="marker";
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<(stage==0 && narrow?18000:6000)) {
            Thread.Sleep(200);
            try {
                A doc=Ready(h);
                if (doc!=null) {
                    int code=Oracle(doc,Bounds(doc));
                    if (code<0) continue;
                    int step=(code/3)*2+(code%3==0?0:1);
                    int target=stage*2+(narrow?1:0);
                    if(step==target) return code;
                    Check(step<target);
                }
            } catch (ElementNotAvailableException) {}
        }
        throw new Exception();
    }
    // The stable wrapper contains only the three controls and fixture content.
    // Oracle markers are outside this group.
    static A Scope(A page) {
        phase="scope";
        Check(page!=null);
        Box v=Bounds(page);
        A found=null;
        foreach(A g in page.FindAll(TreeScope.Descendants,Visible(ControlType.Group))) {
            Box r=g.Current.BoundingRectangle;
            if (r.IsEmpty || Math.Abs(r.Top-v.Top-48)>2 || Math.Abs(r.Height-104)>2 ||
                    Math.Abs(r.Left-v.Left)>2 || r.Width<850) continue;
            Check(found==null && g.FindAll(TreeScope.Descendants,Visible(ControlType.Button)).Count==2 &&
                g.FindAll(TreeScope.Descendants,Visible(ControlType.Hyperlink)).Count==1 &&
                g.FindAll(TreeScope.Descendants,Visible(ControlType.CheckBox)).Count==0);
            found=g;
        }
        Check(found!=null);
        return found;
    }

    // One additional UIA query after the page narrows. Never train from the
    // marker. Missing, partial, or ambiguous geometry cannot prove preservation.
    static int ObserveNarrow(A group,Box area,Box reference) {
        var request=new CacheRequest { TreeScope=TreeScope.Element };
        request.Add(A.ProcessIdProperty);
        request.Add(A.BoundingRectangleProperty);
        request.Add(A.IsOffscreenProperty);
        AutomationElementCollection buttons;
        using(request.Activate()) {
            buttons=group.FindAll(TreeScope.Descendants,
                new PropertyCondition(A.ControlTypeProperty,ControlType.Button));
        }
        if(buttons.Count!=2) return -1;
        int complete=0;
        foreach(A node in buttons) {
            Box r=node.Cached.BoundingRectangle;
            if(node.Cached.ProcessId!=(int)child.pid || r.IsEmpty || r.Width<=0 || r.Height<=0)
                return -1;
            // A provider may return the clipped rectangle of the bottom button.
            if(!area.Contains(r) || r.Height<reference.Height-2 || r.Width<reference.Width-2)
                continue;
            if(!object.Equals(node.GetCachedPropertyValue(A.IsOffscreenProperty,true),false)) return -1;
            complete++;
        }
        return complete==2?0:complete==1?1:-1;
    }

    sealed class Memory {
        int prior=-1, streak;
        bool conflict;
        public bool Veto { get { return !conflict && streak>=2 && prior==1; } }
        public bool Conflict { get { return conflict; } }
        public int Streak { get { return streak; } }
        public void Observe(int seen) {
            if(seen<0) { streak=0; return; }
            if(prior>=0 && prior!=seen) conflict=true;
            prior=seen;
            if(!conflict) streak++;
        }
    }

    static void Compare(H h,Rect work) {
        var history=new System.Collections.Generic.Dictionary<string,Memory>();
        int extra=0;
        for(int i=0;i<10;i++) {
            int start=WaitMarker(h,i,false);
            Thread.Sleep(420);
            Verify(h,work);
            A page=Ready(h);
            A group=Scope(page);
            Box region=group.Current.BoundingRectangle;
            string key=null;
            Box reference=Box.Empty;
            int baseline;
            phase="query";
            var clock=Stopwatch.StartNew();
            try { baseline=Predict(group,region,out key,out reference); }
            catch(ElementNotAvailableException) { baseline=-1; }
            catch(InvalidOperationException) { baseline=-1; }
            long us=clock.ElapsedTicks*1000000/Stopwatch.Frequency;
            Memory item=null;
            if(key==null) history.Clear();
            else if(!history.TryGetValue(key,out item)) history.Add(key,item=new Memory());
            // No memory may erase an existing warning or turn an unknown into approval.
            int forecast=baseline==0 && item!=null && item.Veto ? 1:baseline;
            Console.WriteLine("VIEW665 predict="+i+" baseline="+baseline+" history="+forecast+
                " prior="+(item==null?-1:item.Streak)+" conflict="+(item!=null && item.Conflict?1:0)+
                " query_us="+us);
            Check(group.Current.BoundingRectangle==region && Oracle(page,Bounds(page))==start);

            int end=WaitMarker(h,i,true);
            Thread.Sleep(420);
            Verify(h,work);
            page=Ready(h);
            Check(page!=null);
            Box narrow=group.Current.BoundingRectangle;
            Check(Math.Abs(narrow.Width-560)<=2 && narrow.Top==region.Top && narrow.Height==region.Height);
            phase="observe";
            int seen=-1;
            long cost=0;
            if(baseline==0 && item!=null && !item.Conflict) {
                extra++;
                clock.Restart();
                try { seen=ObserveNarrow(group,narrow,reference); }
                catch(ElementNotAvailableException) {}
                catch(InvalidOperationException) {}
                cost=clock.ElapsedTicks*1000000/Stopwatch.Frequency;
                item.Observe(seen);
            }
            Check(group.Current.BoundingRectangle==narrow && Oracle(page,Bounds(page))==end);
            Verify(h,work);
            Console.WriteLine("VIEW665 reveal="+i+" actual_loss="+(end%3-1)+" observed="+seen+
                " extra_us="+cost);
        }
        Console.WriteLine("VIEW665 queries=10 extra_queries="+extra+" dpi=96");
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
        try { Compare(h,work); }
        catch { unknown=phase; }
        phase="close";
        Check(Own(h) && PostMessageW(h,0x10,H.Zero,H.Zero));
        phase="cleanup";
        for (int i=0;i<40;i++) {
            Stats stat;
            Check(QueryInformationJobObject(job,1,out stat,48,H.Zero));
            if (stat.active==0) {
                if (unknown!=null) {
                    Console.WriteLine("VIEW665 exits=1");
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
            Console.WriteLine("VIEW665 exits=1");
            return 0;
        } catch {
            Console.WriteLine("VIEW665 unknown_at="+phase);
            return 1;
        }
    }
}
