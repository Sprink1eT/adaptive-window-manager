// Only the generated, verified blank on the disposable hosted desktop receives tagged input.
// A key queued in WM_WINDOWPOSCHANGING need not be dispatched until *after* WM_WINDOWPOSCHANGED.
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;
using H = System.IntPtr;

public class Oracle {
    public int sent, received, changes, queuedInside, deliveredInside, lost;
    public bool pending, invalid, outOfOrder;
    public void Receive(int index, bool matched) {
        if(!matched || index!=received || index>=sent)outOfOrder=invalid=true;
        received++;
        if(pending)deliveredInside++;
    }
    public int Result(int moves,int expected) {
        if(lost!=0)return -1;
        if(outOfOrder)return -2;
        if(invalid)return -3;
        if(pending||changes!=moves)return -4;
        if(queuedInside!=4*moves)return -5;
        if(sent!=expected||received!=expected)return -6;
        return 1+deliveredInside;
    }
    public static void Check() {
        var o=new Oracle{sent=4,queuedInside=4,changes=1};
        for(int i=0;i<3;i++)o.Receive(i,true);
        if(o.Result(1,4)!=-6)throw new Exception("missing");
        o.Receive(3,true);
        if(o.Result(1,4)!=1||o.Result(0,4)!=-4)throw new Exception("count");
        o.lost=1;if(o.Result(1,4)!=-1)throw new Exception("focus");
        o.lost=0;o.queuedInside=0;if(o.Result(1,4)!=-5)throw new Exception("outside");
        o.queuedInside=4;o.invalid=true;if(o.Result(1,4)!=-3)throw new Exception("identity");
        o=new Oracle{sent=2};o.Receive(1,true);o.Receive(0,true);
        if(o.Result(0,2)!=-2)throw new Exception("order");
        Console.WriteLine("TRAY-CHECK PASS offline oracle count + focus + timing + identity + order");
    }
}

static partial class Check {
    const int Pulse=0x8321,Audit=0x8322,InputTag=0x715000;
    [DllImport(user)] static extern H GetFocus();
    [DllImport(user)] static extern H GetMessageExtraInfo();
    [StructLayout(LayoutKind.Sequential)] struct Position {
        public H hwnd,after;
        public int x,y,cx,cy,flags;
    }
    [StructLayout(LayoutKind.Sequential)] struct Placement {
        public int length,flags,showCmd;
        public Pt min,max;
        public Box normal;
    }
    [StructLayout(LayoutKind.Sequential)] struct Gui {
        public int size,flags;
        public H active,focus,capture,menu,move,caret;
        public Box rect;
    }
    [DllImport(user)] static extern bool GetWindowPlacement(H h,ref Placement w);
    [DllImport(user)] static extern bool GetGUIThreadInfo(int thread,ref Gui g);

    sealed class Probe : Form {
        readonly string mode;
        readonly Oracle o=new Oracle();
        readonly int owner=Process.GetCurrentProcess().Id;
        readonly System.Windows.Forms.Timer pulse=new System.Windows.Forms.Timer{Interval=75};
        H window;
        Box old;
        bool watching;
        public Probe(string role) {
            mode=role;Text="Blank";Width=486;Height=360;
            StartPosition=FormStartPosition.Manual;Left=22;Top=48;
            pulse.Tick+=(s,e)=>{if(o.sent<32&&!o.invalid)Emit(1);else pulse.Stop();};
        }
        protected override void OnShown(EventArgs e) {
            base.OnShown(e);Activate();Focus();window=Handle;
            watching=true;
            if(!GetWindowRect(window,out old))o.invalid=true;
            if(mode=="typing"){Emit(1);pulse.Start();}
        }
        bool Mine() {
            return !o.invalid && watching && IsHandleCreated && Handle==window && Pid(window)==owner &&
                Visible && WindowState==FormWindowState.Normal && Focused && GetForegroundWindow()==window && GetFocus()==window;
        }
        void Emit(int n) {
            if(!Mine()||mode=="peer"){o.invalid=true;return;}
            var keys=new KeyInput[n*2];
            for(int i=0;i<n;i++){
                var k=new KeyInput{type=1,vk=(ushort)(65+(o.sent+i)%2),extra=(H)(InputTag+o.sent+i)};
                keys[i*2]=k;k.flags=2;keys[i*2+1]=k;
            }
            if(!Mine()||SendInput((uint)keys.Length,keys,40)!=keys.Length){o.invalid=true;return;}
            o.sent+=n;
            if(o.pending)o.queuedInside+=n;
        }
        bool Moving(H ptr) {
            var p=(Position)Marshal.PtrToStructure(ptr,typeof(Position));
            return p.hwnd==window && ((p.flags&2)==0 && (p.x!=old.x||p.y!=old.y) ||
                (p.flags&1)==0 && (p.cx!=old.r-old.x||p.cy!=old.b-old.y));
        }
        protected override void WndProc(ref Message m) {
            if(watching){
                if(m.Msg==16)watching=false;
                if(mode!="peer" && (m.Msg==8 || m.Msg==6 && ((long)m.WParam&65535)==0 || m.Msg==28 && m.WParam==Z)){o.lost++;o.invalid=true;}
                if(m.Msg==Pulse){
                    Emit(3);m.Result=(H)(o.invalid?o.Result(o.changes,o.sent):1);return;
                }
                if(m.Msg==Audit){
                    if(mode!="peer"&&!Mine())o.invalid=true;
                    Console.WriteLine("TRAY-INPUT mode="+mode+" moves="+o.changes+" queuedInside="+o.queuedInside+
                        " dispatchedInside="+o.deliveredInside+" sent="+o.sent+" received="+o.received+
                        " focusLoss="+o.lost+" invalid="+o.invalid+" pending="+o.pending);
                    m.Result=(H)o.Result((int)m.WParam,(int)m.LParam);return;
                }
                if(m.Msg==0x100){
                    long idx=(long)GetMessageExtraInfo()-InputTag;
                    if(idx>=0&&idx<64)o.Receive((int)idx,Mine()&&(int)m.WParam==65+idx%2);
                }
                if(m.Msg==0x46 && Moving(m.LParam)){
                    if(o.pending||mode=="typing"||mode=="peer"||o.sent!=o.received)o.invalid=true;
                    o.pending=true;Emit(4);
                }
                if(m.Msg==0x47){
                    Box now;
                    if(!GetWindowRect(window,out now))o.invalid=true;
                    else if(!now.Equals(old)){
                        if(!o.pending||!Mine())o.invalid=true;
                        o.changes++;o.pending=false;old=now;
                    }
                }
            }
            base.WndProc(ref m);
        }
    }
    static int RunProbe() {
        Need(Environment.GetEnvironmentVariable("RUNNER_ENVIRONMENT")=="github-hosted","hosted");
        string role=Environment.GetEnvironmentVariable("PROBE_ROLE");
        Need(role=="manual"||role=="auto"||role=="typing"||role=="peer","role");
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
        using(var f=new Probe(role))
        using(var timer=new System.Windows.Forms.Timer{Interval=95000}){
            timer.Tick+=(s,e)=>f.Close();timer.Start();Application.Run(f);
        }
        return 0;
    }
    partial class Blank {
        public void Inspect(bool active) {
            ReadBox();
            var w=new Placement{length=Marshal.SizeOf(typeof(Placement))};
            Need(GetWindowPlacement(h,ref w)&&w.showCmd==1,"normal-show");
            if(active){
                int id;int tid=GetWindowThreadProcessId(h,out id);
                var g=new Gui{size=Marshal.SizeOf(typeof(Gui))};
                Need(tid!=0&&id==proc.Id&&GetGUIThreadInfo(tid,ref g)&&g.active==h&&g.focus==h,"keyboard-focus");
                Active();
            }
        }
        public int ProbeMessage(uint msg,int changes=0,int count=0) {
            Inspect(name=="AwmProbeA.exe");
            H result;
            Need(SendMessageTimeout(h,msg,(H)changes,(H)count,2,1200,out result)!=Z,"probe-timeout");
            string[] failures={"not-ready","focus-lost","reordered","identity-or-input","change-count","outside","missing"};
            if((int)result<=0)Need(false,"probe-"+failures[-(int)result]);
            return (int)result-1;
        }
    }
    static Blank CreateProbe(string mode) {
        Environment.SetEnvironmentVariable("PROBE_ROLE",mode);
        try{return new Blank(mode=="peer"?"B":"A",false);}
        finally{Environment.SetEnvironmentVariable("PROBE_ROLE",null);}
    }
    static void FocusCheck() {
        phase="startup";
        File.WriteAllText(Path.Combine(run,@"local\AdaptiveWM\tray-hotkeys-v1.json"),"[\"Ctrl+Alt+7\",\"Ctrl+Alt+8\",\"Ctrl+Alt+9\"]");
        Need(Free(3,55)&&Free(3,56)&&Free(3,57),"free-before");
        Start(true);Page("自动适配未开启");Click("自动适配");
        Need(!Free(3,55)&&!Free(3,56)&&!Free(3,57),"registered");
        var peer=CreateProbe("peer");var other=peer.VisibleBox();
        foreach(string mode in new[]{"manual","auto","typing"}){
            phase=mode+"-start";
            if(mode=="auto"){Consent(false);Thread.Sleep(680);}
            var a=CreateProbe(mode);a.Inspect(true);
            var visible=a.VisibleBox();int samples=0;
            Action observe=()=>{
                a.Inspect(true);peer.Inspect(false);peer.Same();
                Need(other.Equals(peer.VisibleBox()),"peer-frame");samples++;
            };
            Action<int> still=(ms)=>{
                var t=Stopwatch.StartNew();Box rect=a.ReadBox(),frame=a.VisibleBox();
                do{
                    observe();Need(rect.Equals(a.ReadBox())&&frame.Equals(a.VisibleBox()),"unstable");
                    Thread.Sleep(24);
                }while(t.ElapsedMilliseconds<ms);
                observe();Need(rect.Equals(a.ReadBox())&&frame.Equals(a.VisibleBox()),"unstable-end");
            };
            if(mode=="typing"){
                still(5700);a.Same();Need(visible.Equals(a.VisibleBox()),"unexpected-frame");
                a.ProbeMessage(Audit,0,32);
                Console.WriteLine("TRAY-INPUT-PARENT "+mode+" sent=32 ordered=32 moves=0");
                Pass("opened while typing, no geometry change, focus and peer kept samples="+samples);
            }else{
                int count=0,previous=0;
                for(int step=1;step<=2;step++){
                    phase=mode+(step==1?"-adjust":"-undo");
                    if(mode=="manual"||step==2){
                        still(360);a.ProbeMessage(Pulse);count+=3;still(130);
                        a.ProbeMessage(Audit,step-1,count);a.Inspect(true);
                        Stroke(a,step==1?55:57);
                    }
                    Wait("expected-geometry",()=>{
                        observe();return a.Restored()==(step==2)&&visible.Equals(a.VisibleBox())==(step==2);
                    },7200);
                    if(step==1&&mode=="auto")Wait("actual-automatic",()=>{observe();return Label(7).Contains("已调整");});
                    still(850);a.ProbeMessage(Pulse);count+=7;still(160);
                    int current=a.ProbeMessage(Audit,step,count);
                    int inside=current-previous;previous=current;
                    Need(inside>=0&&inside<=4,"delivery-interval");
                    Console.WriteLine("TRAY-INPUT-PARENT "+phase+" before="+(mode=="auto"&&step==1?0:3)+
                        " queuedInside=4 dispatchedInside="+inside+" dispatchedLater="+(4-inside)+
                        " after=3 totalOrdered="+count);
                    Need(a.Restored()==(step==2)&&visible.Equals(a.VisibleBox())==(step==2),"frame-mismatch");
                    Pass(phase+" outer+DWM changed/restored, normal showCmd, focus, ordered input, stable >=850ms samples="+samples);
                }
            }
            peer.ProbeMessage(Audit);a.Close();Thread.Sleep(690);
        }
        peer.ProbeMessage(Audit);peer.Close();Exit();
        Need(Free(3,55)&&Free(3,56)&&Free(3,57),"keys-held");
        Pass("real digit bindings released");
    }
}
