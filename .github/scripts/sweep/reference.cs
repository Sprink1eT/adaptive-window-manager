// Independent ground truth. This program has no access to the probe and vice versa.
// The host reads numeric values only after the probe and its private Job have exited.
using System;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Threading;
using System.Runtime.InteropServices;
class Reference {
    [StructLayout(LayoutKind.Sequential)] struct R { public int l,t,r,b; }
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr h,out R r);
    [STAThread] static void Main(){
        var w=new Window { Width=956,Height=620,Left=18,Top=14,WindowStartupLocation=WindowStartupLocation.Manual };
        var panel=new Canvas(); w.Content=panel;
        var bar=new Slider{Height=32};
        var fold=new Expander{Header="A",Width=230,Content=new TextBlock{Text="B",Height=30}};
        var hide=new CheckBox{Width=140,Height=26,Content="C"};
        var move=new Button{Width=94,Height=30,Content="D"};
        var fixedItem=new RadioButton{Width=122,Height=24,Content="E"};
        var all=new FrameworkElement[]{bar,fold,hide,move,fixedItem};
        int[] ys={14,57,135,176,222};
        for(int i=0;i<all.Length;i++){panel.Children.Add(all[i]);Canvas.SetLeft(all[i],24);Canvas.SetTop(all[i],ys[i]);}
        var timer=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(135)};
        timer.Tick+=delegate{
            timer.Stop();
            R rect;
            if(!GetWindowRect(new WindowInteropHelper(w).Handle,out rect))return;
            File.AppendAllText("truth.dat",String.Format("ORACLE {0} {1} {2} {3} {4} {5} {6} {7}\n",
                rect.r-rect.l,rect.b-rect.t,(int)Math.Round(bar.ActualWidth),fold.IsExpanded?1:0,
                hide.IsVisible?1:0,(int)Math.Round(Canvas.GetLeft(move)),(int)move.ActualWidth,(int)fixedItem.ActualWidth));
        };
        Action layout=delegate{
            bar.Width=Math.Max(100,panel.ActualWidth-95);
            fold.IsExpanded=w.ActualWidth>=748;
            hide.Visibility=w.ActualWidth>=585?Visibility.Visible:Visibility.Hidden;
            Canvas.SetLeft(move,Math.Max(20,panel.ActualWidth-146));
            timer.Stop();timer.Start();
        };
        w.SizeChanged+=delegate{layout();};w.Loaded+=delegate{layout();};
        new Application().Run(w);
    }
}
