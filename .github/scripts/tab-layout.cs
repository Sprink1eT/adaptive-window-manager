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

    static bool Own(H h) {
        uint pid;
        return h!=H.Zero && WaitForSingleObject(child.process,0)==258 &&
            GetWindowThreadProcessId(h,out pid)==child.tid && pid==child.pid &&
            IsWindowVisible(h) && GetWindow(h,4)==H.Zero;
    }
    static int threadWindows,candidates,launches;
    static H Locate() {
        H found=H.Zero;
        threadWindows=candidates=0;
        EnumThreadWindows(child.tid,delegate(H h,H data) {
            threadWindows++;
            Rect r;
            if (Own(h) && GetWindowRect(h,out r) && r.r-r.l>400 && r.b-r.t>300) { found=h; candidates++; }
            return true;
        },H.Zero);
        return candidates==1?found:H.Zero;
    }
    static Rect Read(H h,bool dwm) {
        Check(Own(h));
        Rect r;
        Check(dwm?DwmGetWindowAttribute(h,9,out r,16)==0:GetWindowRect(h,out r));
        Check(r.l<r.r && r.t<r.b);
        return r;
    }
    // Same command line except width and tab count. No DOM, control names, values,
    // window titles or images. Blank documents cannot inject an application tab.
    sealed class Row {
        public int count,visible,min=Int32.MaxValue,left=Int32.MaxValue,right,occupied,buttons,gap;
        public int Span { get { return right-left; } }
        public int Reserve(int edge) { return Math.Max(0,edge-right-occupied); }
        public bool Same(Row r) {
            return r!=null && count==r.count && visible==r.visible && min==r.min &&
                left==r.left && right==r.right && occupied==r.occupied && buttons==r.buttons && gap==r.gap;
        }
    }

    static Row Query(H h,Rect f) {
        var root=A.FromHandle(h);
        if(root.Current.ProcessId!=(int)child.pid ||
           root.Current.NativeWindowHandle!=unchecked((int)h.ToInt64())) return null;
        var request=new CacheRequest { TreeScope=TreeScope.Element };
        request.Add(A.ControlTypeProperty);
        request.Add(A.BoundingRectangleProperty);
        request.Add(A.IsOffscreenProperty);
        request.Add(A.ProcessIdProperty);
        AutomationElementCollection controls;
        using(request.Activate()) {
            controls=root.FindAll(TreeScope.Descendants,new AndCondition(
                new PropertyCondition(A.ProcessIdProperty,(int)child.pid),
                new OrCondition(new PropertyCondition(A.ControlTypeProperty,ControlType.TabItem),
                                new PropertyCondition(A.ControlTypeProperty,ControlType.Button))));
        }
        if(controls.Count>150) return null;
        var row=new Row();
        int line=0;
        foreach(A a in controls) {
            if(a.Cached.ProcessId!=(int)child.pid) return null;
            if(a.Cached.ControlType!=ControlType.TabItem) continue;
            row.count++;
            object hidden=a.GetCachedPropertyValue(A.IsOffscreenProperty,true);
            if(!(hidden is bool)) return null;
            if((bool)hidden) continue;
            Box b=a.Cached.BoundingRectangle;
            if(b.IsEmpty || b.Width<1 || b.Height<1 || b.Left<f.l-1 || b.Right>f.r+1 ||
               b.Top<f.t-1 || b.Bottom>f.t+84) return null;
            int y=(int)Math.Round((b.Top+b.Bottom)/2);
            if(row.visible>0 && Math.Abs(line-y)>3) return null;
            line=y;
            row.visible++;
            row.left=Math.Min(row.left,(int)Math.Round(b.Left));
            row.right=Math.Max(row.right,(int)Math.Round(b.Right));
            row.min=Math.Min(row.min,(int)Math.Round(b.Width));
        }
        if(row.visible==0) return null;
        // Count each occupied pixel to the right of the tab strip once, including
        // any browser/system actions exposed on the same horizontal line.
        bool[] used=new bool[f.r-row.right+1];
        foreach(A a in controls) {
            if(a.Cached.ControlType!=ControlType.Button ||
                !object.Equals(a.GetCachedPropertyValue(A.IsOffscreenProperty,true),false)) continue;
            Box b=a.Cached.BoundingRectangle;
            if(b.IsEmpty || b.Top>line || b.Bottom<=line || b.Right<=row.right) continue;
            row.buttons++;
            int end=Math.Min(f.r,(int)Math.Ceiling(b.Right));
            for(int px=Math.Max(row.right,(int)Math.Floor(b.Left));px<end;px++) {
                if(used[px-row.right]) continue;
                used[px-row.right]=true; row.occupied++;
            }
        }
        // Use the same half-open interval [right, f.r) as Reserve; exclude the sentinel.
        int free=0;
        for(int i=0;i<f.r-row.right;i++) {
            free=used[i]?0:free+1;
            row.gap=Math.Max(row.gap,free);
        }
        return row;
    }

    sealed class Observation {
        public Row row;
        public int outer,width,height,edge;
    }

    static Observation Measure(H job,int width,int tabs) {
        phase="window";
        H h=H.Zero;
        var timer=Stopwatch.StartNew();
        int limit=++launches==1?12000:4500;
        while(timer.ElapsedMilliseconds<limit && h==H.Zero) {
            Thread.Sleep(100);
            h=Locate();
        }
        if(!Own(h)) {
            Stats stats;
            long active=QueryInformationJobObject(job,1,out stats,48,H.Zero)?(long)stats.active:-1L;
            Console.WriteLine("VIEW679 locate_failed="+launches+" waited_ms="+timer.ElapsedMilliseconds+
                " process_wait="+WaitForSingleObject(child.process,0)+" job_active="+active+
                " thread_windows="+threadWindows+" candidates="+candidates);
            throw new Exception();
        }
        Observation result=null;
        string failure=null;
        try {
            Thread.Sleep(700);
            phase="frame";
            Rect outer=Read(h,false),frame=Read(h,true),work=Work(h);
            Check(GetDpiForWindow(h)==96 && frame.l>=work.l && frame.t>=work.t &&
                  frame.r<=work.r && frame.b<=work.b);
            phase="measure";
            var setup=Stopwatch.StartNew();
            int attempts=0;
            long totalUs=0,lastUs=0;
            Row stable=null,prev=null;
            while(setup.ElapsedMilliseconds<3000) {
                Check(Own(h));
                Row sample=null;
                var timerQuery=Stopwatch.StartNew();
                try { sample=Query(h,frame); }
                catch(ElementNotAvailableException) {}
                catch(InvalidOperationException) {}
                catch(COMException) {}
                lastUs=timerQuery.ElapsedTicks*1000000/Stopwatch.Frequency;
                totalUs+=lastUs;
                attempts++;
                if(sample!=null && sample.count==tabs && sample.Same(prev)) { stable=sample;break; }
                prev=sample;
                Thread.Sleep(240);
            }
            Check(Locate()==h && outer.Equals(Read(h,false)) && frame.Equals(Read(h,true)));
            result=new Observation { row=stable,outer=outer.r-outer.l,width=frame.r-frame.l,
                                     height=frame.b-frame.t,edge=frame.r };
            Console.WriteLine("VIEW679 width="+width+" outer="+result.outer+" dwm="+result.width+
                " height="+result.height+" dpi=96 tabs="+tabs+" exposed="+(prev==null?-1:prev.count)+
                " stable="+(stable==null?0:1)+" visible="+(stable==null?-1:stable.visible)+
                " min_px="+(stable==null?-1:stable.min)+" span_px="+(stable==null?-1:stable.Span)+
                " total_gap_px="+(stable==null?-1:stable.Reserve(frame.r))+
                " max_gap_px="+(stable==null?-1:stable.gap)+
                " buttons_right="+(stable==null?-1:stable.buttons)+
                " occupied_right_px="+(stable==null?-1:stable.occupied)+
                " attempts="+attempts+" query_us="+lastUs+" sum_query_us="+totalUs);
        } catch { failure=phase; }
        phase="close";
        Check(Own(h) && PostMessageW(h,0x10,H.Zero,H.Zero));
        phase="cleanup";
        for(int i=0;i<40;i++) {
            Stats stat;
            Check(QueryInformationJobObject(job,1,out stat,48,H.Zero));
            if(stat.active==0) {
                if(failure!=null) { phase=failure; throw new Exception(); }
                return result;
            }
            Thread.Sleep(125);
        }
        throw new Exception();
    }

    static Observation Run(string exe,int width,int tabs) {
        phase="start";
        const int x=24,y=24,height=650;
        string root=Directory.CreateDirectory(Path.Combine(Directory.GetCurrentDirectory(),tabs+"-"+width)).FullName;
        string arguments=@" --no-first-run --no-default-browser-check --disable-background-networking
            --disable-background-mode --disable-default-apps --disable-extensions --disable-component-update
            --disable-sync --disable-domain-reliability --no-pings --disable-quic --metrics-recording-only
            --proxy-server=http://127.0.0.1:9 --host-resolver-rules=""MAP * ~NOTFOUND""
            --window-size=".Replace("\r"," ").Replace("\n"," ")+width+","+height+" --window-position="+(x-7)+","+y;
        var cmd=new StringBuilder("\""+exe+"\""+arguments+" --user-data-dir=\""+Path.Combine(root,"profile")+"\"");
        for(int i=0;i<tabs;i++) cmd.Append(" about:blank");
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
            return Measure(job,width,tabs);
        } finally {
            if (child.thread!=H.Zero) CloseHandle(child.thread);
            if (child.process!=H.Zero) CloseHandle(child.process);
            CloseHandle(job);
        }
    }

    // Fixed before any target launch. A quarter less visible width is a geometry
    // proxy, NOT a preference threshold. A control hidden offscreen also counts.
    static readonly string[] Models={"total","gap","zero","dual"};
    sealed class Test {
        public int tabs,width,delta,hold;
        public Observation wide;
        public int[] loss={-1,-1,-1,-1}, shrink={-1,-1,-1,-1};
    }
    sealed class Score {
        int valid,miss,falseAlarm,correct,unknown,pixels,totalError;
        public void Add(int expected,int actual,int error) {
            if(expected<0 || actual<0) unknown++;
            else {
                valid++;
                if(expected==actual) correct++;
                else if(actual==1) miss++;
                else falseAlarm++;
            }
            if(error>=0) { pixels++; totalError+=error; }
        }
        public void Show(string group,string model) {
            Console.WriteLine("VIEW679 group="+group+" model="+model+" valid="+valid+" correct="+correct+
                " missed="+miss+" false_alarm="+falseAlarm+" unknown="+unknown+
                " valid_spans="+pixels+" sum_abs_error_px="+totalError);
        }
    }

    static void Compare(string exe) {
        var tests=new System.Collections.Generic.List<Test>();
        foreach(int tabs in new int[]{2,3,6}) {
            Observation wide=Run(exe,960,tabs), second=Run(exe,912,tabs);
            Row row=wide.row;
            int reserve=-1,gap=-1,sync=-1;
            if(row!=null && row.visible==tabs && row.Span>0 && wide.outer==960) {
                reserve=row.Reserve(wide.edge);
                gap=row.gap;
                if(second.row!=null && second.row.visible==tabs && second.row.Span>0 &&
                   second.height==wide.height && second.outer==912 && wide.width-second.width==48)
                    sync=row.Span-second.row.Span==48?1:0;
            }
            foreach(int width in new int[]{792,744,592}) {
                int delta=960-width;
                var t=new Test { tabs=tabs,width=width,delta=delta,wide=wide,hold=tabs==6?1:0 };
                if(reserve>=0) {
                    t.shrink[0]=Math.Max(0,delta-reserve);
                    t.shrink[1]=Math.Max(0,delta-gap);
                    t.shrink[2]=delta;
                    // Missing secondary geometry invalidates only the dual prediction.
                    if(sync>=0) t.shrink[3]=sync==1?delta:t.shrink[1];
                    for(int m=0;m<Models.Length;m++)
                        if(t.shrink[m]>=0) t.loss[m]=t.shrink[m]*4>=row.Span?1:0;
                }
                string report="VIEW679 predict="+tests.Count+" tabs="+tabs+" target="+width+" hold="+t.hold+
                    " reserve_px="+reserve+" max_gap_px="+gap+" sync="+sync;
                for(int m=0;m<Models.Length;m++)
                    report+=" "+Models[m]+"_rule="+t.loss[m]+" "+Models[m]+"_shrink_px="+t.shrink[m];
                Console.WriteLine(report);
                tests.Add(t);
            }
        }
        var scores=new Score[2,Models.Length];
        for(int g=0;g<2;g++) for(int m=0;m<Models.Length;m++) scores[g,m]=new Score();
        // Reveal identical target widths across densities, including the held-out group.
        foreach(int i in new int[]{0,3,6,1,4,7,2,5,8}) {
            Test t=tests[i];
            Observation after=Run(exe,t.width,t.tabs);
            Row row=after.row;
            bool match=after.height==t.wide.height && t.wide.width-after.width==t.delta &&
                       t.wide.outer-after.outer==t.delta;
            int loss=-1,hidden=-1,compressed=-1;
            if(match && t.loss[1]>=0 && row!=null) {
                hidden=t.tabs-row.visible;
                compressed=row.min*4<=t.wide.row.min*3?1:0;
                loss=(hidden>0 || compressed==1)?1:0;
            }
            string report="VIEW679 reveal="+i+" match="+(match?1:0)+" hidden="+hidden+
                " compressed="+compressed+" loss="+loss;
            // A missing tab is a loss, but its old span is no longer comparable.
            int shrink=0;
            if(hidden==0) {
                shrink=t.wide.row.Span-row.Span;
                report+=" min_drop_px="+(t.wide.row.min-row.min)+" shrink_px="+shrink;
            }
            for(int m=0;m<Models.Length;m++) {
                int error=hidden==0 && t.shrink[m]>=0?Math.Abs(t.shrink[m]-shrink):-1;
                report+=" "+Models[m]+"_abs_px="+error;
                scores[t.hold,m].Add(t.loss[m],loss,error);
            }
            Console.WriteLine(report);
        }
        for(int g=0;g<2;g++) for(int m=0;m<Models.Length;m++)
            scores[g,m].Show(g==0?"initial":"held",Models[m]);
    }

    [MTAThread] static int Main(string[] args) {
        phase="dpi";
        try {
            Check(Environment.Is64BitProcess && SetProcessDpiAwarenessContext(new H(-4)));
            Compare(args[0]);
            Console.WriteLine("VIEW679 exits=1");
            return 0;
        } catch {
            Console.WriteLine("VIEW679 unknown_at="+phase);
            return 1;
        }
    }
}
