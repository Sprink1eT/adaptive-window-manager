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

    // Identical local list at every size. No text or accessible names are queried.
    // A full row includes its wrapping title, action, border and padding.
    const string Page=@"<!doctype html><meta charset=utf-8>
<meta http-equiv=""Content-Security-Policy"" content=""default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'"">
<style>
body { margin:0; font:16px/24px 'Segoe UI', sans-serif }
header { height:48px; position:relative }
ol { margin:0; padding:0; list-style:none }
li { display:flex; gap:16px; align-items:center; padding:12px 16px; border-bottom:1px solid silver }
button { flex:none; padding:4px 12px; font:inherit }
input { width:12px; height:12px; margin:0; position:absolute }
</style>
<header></header>
<ol></ol>
<script>
const tasks = [
  'Review the draft calendar and confirm the time for the weekly planning meeting',
  'Compare notes from the last workshop',
  'Check the updated floor plan against the room reservations for Friday afternoon',
  'Send the project summary to the design team for feedback before the next review',
  'Order new notebooks',
  'Verify that the export includes the dates and owners for all active work items',
  'Pick a venue for the team lunch',
  'Review the onboarding checklist and update links for everyone joining next month',
  'Confirm the new delivery dates with the supplier',
  'Read the minutes from the budget meeting',
  'Confirm access to the shared workspace for visiting colleagues',
  'Archive the finished reports'
];
const list=document.querySelector('ol'), marks=document.querySelector('header');
for (const title of tasks) {
  const row=document.createElement('li'), button=document.createElement('button');
  button.textContent='Review';
  row.append(title,button);
  list.append(row);
}
function measure() {
  marks.replaceChildren();
  const doc=document.scrollingElement;
  if (scrollX || scrollY || devicePixelRatio!==1 || doc.scrollWidth>doc.clientWidth) return;
  const full = e => {
    const r=e.getBoundingClientRect();
    return r.width>0 && r.height>0 && r.left>=0 && r.top>=0 &&
           r.right<=doc.clientWidth && r.bottom<=doc.clientHeight;
  };
  // End each count with a gap and a sentinel to detect missing edge markers.
  // Absolute placement in the reserved header cannot change list wrapping.
  for (const [selector, top] of [['li',8], ['button',28]]) {
    const count=Array.from(list.querySelectorAll(selector)).filter(full).length;
    for(let i=0;i<=count+1;i++) {
      if(i===count) continue;
      const marker=document.createElement('input');
      marker.type='checkbox';
      marker.style.cssText='top:'+top+'px;left:'+(8+18*i)+'px';
      marks.append(marker);
    }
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
        return marks.Count>=2 && marks.Count<=26 ? pages[0]:null;
    }

    // Independent UIA check. Incomplete providers do not count as zero.
    static int ButtonCount(A page,Box viewport) {
        try {
            var items=page.FindAll(TreeScope.Descendants,new PropertyCondition(A.ControlTypeProperty,ControlType.Button));
            if (items.Count!=12) return -1;
            int count=0;
            foreach(A item in items) {
                if (item.Current.ProcessId!=(int)child.pid) return -1;
                object hidden=item.GetCurrentPropertyValue(A.IsOffscreenProperty,true);
                if (!(hidden is bool)) return -1;
                if ((bool)hidden) continue;
                var r=item.Current.BoundingRectangle;
                if (r.IsEmpty || r.Width<=0 || r.Height<=0) return -1;
                if (viewport.Contains(r)) count++;
            }
            return count;
        } catch { return -1; }
    }

    static string Signal(H h,Rect work) {
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)));
        A page=Ready(h);
        Check(page!=null);
        phase="viewport";
        var bounds=Box.Intersect(page.Current.BoundingRectangle,new Box(frame.l,frame.t,frame.r-frame.l,frame.b-frame.t));
        Check(!bounds.IsEmpty && bounds.Width>400 && bounds.Height>120);
        phase="counts";
        int rows=0,buttons=0;
        bool rowEnd=false,buttonEnd=false;
        foreach(A marker in page.FindAll(TreeScope.Descendants,Visible(ControlType.CheckBox))) {
            var box=marker.Current.BoundingRectangle;
            Check(!box.IsEmpty && bounds.Contains(box));
            double top=box.Top-bounds.Top;
            bool row=Math.Abs(top-8)<=2;
            Check(row || Math.Abs(top-28)<=2);
            Check(!(row ? rowEnd : buttonEnd));
            double offset=box.Left-bounds.Left-8-18*(row ? rows : buttons);
            if (Math.Abs(offset-18)<=2) {
                if (row) rowEnd=true; else buttonEnd=true;
            } else {
                Check(Math.Abs(offset)<=2);
                if (row) rows++; else buttons++;
            }
        }
        Check(rowEnd && buttonEnd && rows<=buttons && buttons<=12);
        int uia=ButtonCount(page,bounds);
        phase="frame";
        Check(h==Locate() && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)) &&
            GetDpiForWindow(h)==96 && Work(h).Equals(work));
        return " view_w="+(int)bounds.Width+" view_h="+(int)bounds.Height+
            " full_rows="+rows+" full_actions="+buttons+" uia_actions="+(uia<0?"unknown":uia.ToString());
    }

    static void Measure(string mode,H job,int width,int height) {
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
        outer=Read(h,false);
        frame=Read(h,true);
        Rect work=Work(h);
        Check(GetDpiForWindow(h)==96 && work.l==0 && work.t==0 && work.r==1024 && work.b==720);
        bool match=outer.r-outer.l==width && outer.b-outer.t==height &&
            frame.r-frame.l==width-14 && frame.b-frame.t==height-7 &&
            frame.l>=work.l && frame.t>=work.t && frame.r<=work.r && frame.b<=work.b;
        allSizes &= match;
        string first=Signal(h,work);
        Thread.Sleep(300);
        string second=Signal(h,work);
        phase="unstable";
        Check(first==second);
        Console.WriteLine("LAYOUT617 case="+mode+" stable=1 dpi=96 work_w=1024 work_h=720"+
            " outer_x="+outer.l+" outer_y="+outer.t+" outer_w="+(outer.r-outer.l)+" outer_h="+(outer.b-outer.t)+
            " frame_x="+frame.l+" frame_y="+frame.t+" frame_w="+(frame.r-frame.l)+" frame_h="+(frame.b-frame.t)+
            " size_match="+(match?1:0)+first);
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

    static void Run(string exe,string mode,int width,int height,int x,int y) {
        phase="start";
        string root=Directory.CreateDirectory(Path.Combine(Directory.GetCurrentDirectory(),mode)).FullName;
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
            Measure(mode,job,width,height);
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
            Run(args[0],"small_start",480,360,24,24);
            Run(args[0],"small_goal",580,399,109,46);
            Run(args[0],"wide_start",960,650,24,24);
            Run(args[0],"wide_goal",795,650,121,29);
            Console.WriteLine("LAYOUT617 exits=4");
            phase="size_mismatch";
            Check(allSizes);
            return 0;
        } catch {
            Console.WriteLine("LAYOUT617 unknown_at="+phase);
            return 1;
        }
    }
}
