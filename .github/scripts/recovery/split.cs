// Controlled WinForms host, native multiline Edit, and a second competing region.
// Opening size and all data/control/style choices are identical across cases.
// The private allocation function is the only varying input. It is not sent to Rust.
using System;
using System.Text;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;

sealed class Split : Form {
    [StructLayout(LayoutKind.Sequential)] struct Rect {public int L,T,R,B;}
    [DllImport("kernel32.dll")] static extern ulong GetTickCount64();
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]
    static extern IntPtr CreateWindowExW(int ex,string cls,string txt,int flags,
        int x,int y,int w,int h,IntPtr owner,IntPtr menu,IntPtr instance,IntPtr param);
    [DllImport("user32.dll")] static extern bool MoveWindow(IntPtr window,int x,int y,int w,int h,bool redraw);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr control,out Rect r);
    [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr window,int msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll",EntryPoint="SendMessageW")] static extern IntPtr FormatRect(IntPtr window,int msg,IntPtr w,out Rect r);
    readonly string file=Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"truth.dat");
    readonly TreeView list=new TreeView();
    readonly int mode;
    readonly Timer timer=new Timer { Interval=67 };
    IntPtr edit;
    Size origin;
    const int Rows=18,Cols=91;
    readonly Font fixedFont = new Font("Consolas",14f,GraphicsUnit.Pixel);
    Split(string[] args){
        mode=int.Parse(args[2]);
        StartPosition=FormStartPosition.Manual;
        Location=new Point(14,14);
        Size=new Size(int.Parse(args[0]),int.Parse(args[1]));
        for(int i=0;i<14;i++)list.Nodes.Add("Item");
        Controls.Add(list);
    }
    void Write(string label,params int[] data){
        File.AppendAllText(file,label+" "+GetTickCount64()+" "+Width+" "+Height+" "+ClientSize.Width+" "+
            ClientSize.Height+" "+string.Join(" ",data)+"\n");
    }
    protected override void OnLoad(EventArgs e){
        base.OnLoad(e);
        origin=ClientSize;
        var text=new StringBuilder();
        for(int i=0;i<Rows;i++){
            if(i!=0)text.Append("\r\n");
            text.Append('x',Cols);
        }
        // Real system Edit, ES_MULTILINE, ES_AUTOHSCROLL, ES_AUTOVSCROLL and both bars.
        edit=CreateWindowExW(0x200,"EDIT",text.ToString(),0x503100c4,0,0,100,80,Handle,
             new IntPtr(601),IntPtr.Zero,IntPtr.Zero);
        if(edit==IntPtr.Zero)throw new InvalidOperationException();
        SendMessageW(edit,0x30,fixedFont.ToHfont(),new IntPtr(1));
        Fit(); SizeChanged+=(s,a)=>Fit();
        Shown+=(s,a)=>{Write("PROOF",1);Record();timer.Tick+=(z,b)=>Record();timer.Start();};
    }
    void Fit(){
        int dx=Math.Max(0,ClientSize.Width-origin.Width),dy=Math.Max(0,ClientSize.Height-origin.Height);
        int w=origin.Width + (mode==3 ? 0 : mode==4 ? dx/2 : dx);
        int h=122+(mode==1?0:mode==2?dy/3:dy);
        int top=ClientSize.Height-h;
        list.SetBounds(0,0,ClientSize.Width,top-2);
        list.Visible=!(mode==5 && dx>=150);
        if(!MoveWindow(edit,0,top,w,h,true))throw new InvalidOperationException();
    }
    Point Position(int row,int column){
        var pos=SendMessageW(edit,0xd6,new IntPtr(row*(Cols+2)+column),IntPtr.Zero).ToInt64();
        return new Point((short)(pos&65535),(short)((pos>>16)&65535));
    }
    void Record(){
        Rect f,r;
        FormatRect(edit,0xb2,IntPtr.Zero,out f);
        if(!GetClientRect(edit,out r))return;
        Point a=Position(0,0),b=Position(0,1),c=Position(1,0),last=Position(Rows-1,Cols-1);
        int step=b.X-a.X,pitch=c.Y-a.Y;
        if(step<=0||pitch<=0||last.X-a.X!=step*(Cols-1)||last.Y-a.Y!=pitch*(Rows-1)){
            Write("PROOF",2);return;
        }
        int mx=Math.Min(r.R,f.R),my=Math.Min(r.B,f.B);
        int col=Math.Min(Cols,Math.Max(0,(mx-a.X)/step)),row=Math.Min(Rows,Math.Max(0,(my-a.Y)/pitch));
        Write("ORACLE",r.R,r.B,mx-a.X,my-a.Y,step,pitch,Cols,Rows,col,row,
              list.Visible?1:0,list.Width,list.Height,(last.X+step<=mx&&last.Y+pitch<=my)?1:0);
    }
    [STAThread] static void Main(string[] args){
        if(!SetProcessDpiAwarenessContext(new IntPtr(-4)))return;
        Application.EnableVisualStyles();
        Application.Run(new Split(args));
    }
}
