// A separate WPF test application. No probe code, no simulated input.
// The two versions differ ONLY in the actual command dispatch table behind a closed menu.
// In both, explicit groups touch, two implicit groups move apart, and a section folds.
using System;
using System.Collections.Generic;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Threading;
using System.Runtime.InteropServices;
class Reference {
    [StructLayout(LayoutKind.Sequential)] struct R { public int l,t,r,b; }
    [DllImport("user32")] static extern bool GetWindowRect(IntPtr h,out R r);
    [DllImport("dwmapi")] static extern int DwmGetWindowAttribute(IntPtr h,int option,out R r,int cb);
    static int N(double n){return (int)Math.Round(n);}
    static StackPanel Strip(){return new StackPanel{Orientation=Orientation.Horizontal};}
    static GroupBox Box(StackPanel strip,int width){
        return new GroupBox{Width=width,Height=62,Content=strip,Padding=new Thickness(0)};
    }
    static void Put(Canvas panel,FrameworkElement child,double x,double y){
        panel.Children.Add(child); Canvas.SetLeft(child,x); Canvas.SetTop(child,y);
    }
    [STAThread] static void Main(string[] args){
        bool route=args.Length==1 && args[0]=="1";
        var w=new Window{Width=956,Height=620,Left=18,Top=14,WindowStartupLocation=WindowStartupLocation.Manual};
        var panel=new Canvas();w.Content=panel;
        var first=Strip();var second=Strip();var detail=Strip();
        var group=Box(first,232);var right=Box(second,160);
        Put(panel,group,8,4);Put(panel,right,240,4);
        var fold=new Expander{Header="Section",Width=200,Content=detail};
        Put(panel,fold,12,140);
        var field=new TextBox{Height=32};Put(panel,field,12,218);
        var buttons=new List<Button>();var actions=new List<Action>();
        var where=new List<int>();
        int[] count={6,4,3,3,2};
        for(int k=0;k<5;k++){
            for(int j=0;j<count[k];j++){
                int id=buttons.Count;
                var b=new Button{Width=34,Height=32,Margin=new Thickness(1),Content=id.ToString()};
                Action action=delegate{field.Tag=id;};
                if(id!=2)b.Click+=delegate{action();};
                if(k==0)first.Children.Add(b);
                if(k==1)second.Children.Add(b);
                if(k==2 || k==3)Put(panel,b,12+36*(id-10),87);
                if(k==4)detail.Children.Add(b);
                buttons.Add(b);actions.Add(action);where.Add(k);
            }
        }
        var menu=new ContextMenu();
        var behind=new List<Action>();
        for(int j=0;j<3;j++){
            var entry=new MenuItem{Header="Item "+j};
            Action target=actions[(route?3:6)+j];
            entry.Click+=delegate{target();};
            menu.Items.Add(entry);behind.Add(target);
        }
        buttons[2].Click+=delegate{menu.PlacementTarget=buttons[2];menu.IsOpen=true;};
        var timer=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(128)};
        timer.Tick+=delegate{
            timer.Stop();R outer,frame;
            var handle=new WindowInteropHelper(w).Handle;
            if(!GetWindowRect(handle,out outer)||DwmGetWindowAttribute(handle,9,out frame,16)!=0)return;
            int width=outer.r-outer.l,height=outer.b-outer.t;
            int direct=0,indirect=0,sub=0;
            for(int j=0;j<6;j++){
                if(buttons[j].IsVisible && buttons[j].IsEnabled)direct++;
                else if(buttons[2].IsVisible && buttons[2].IsEnabled && menu.IsEnabled &&
                        behind.Contains(actions[j]))indirect++;
            }
            for(int j=16;j<18;j++)if(buttons[j].IsVisible)sub++;
            var rows=new List<string>();
            rows.Add(String.Format("ORACLE {0} {1} {2} {3} {4} {5} {6} {7}",
                width,height,direct,indirect,6-direct-indirect,fold.IsExpanded?1:0,sub,N(field.ActualWidth)));
            for(int i=0;i<buttons.Count;i++){
                var b=buttons[i]; if(!b.IsVisible)continue;
                var xy=b.PointToScreen(new Point(0,0));
                rows.Add(String.Format("TAG {0} {1} {2} {3} {4} {5} {6} {7}",
                    width,height,i,where[i],N(xy.X)-frame.l,N(xy.Y)-frame.t,N(b.ActualWidth),N(b.ActualHeight)));
            }
            File.AppendAllLines("truth.dat",rows);
        };
        Action layout=delegate{
            bool wide=w.ActualWidth>=720;
            for(int j=3;j<6;j++)buttons[j].Visibility=wide?Visibility.Visible:Visibility.Collapsed;
            group.Width=wide?232:124;Canvas.SetLeft(right,group.Width+8);
            for(int j=13;j<16;j++)Canvas.SetLeft(buttons[j],12+36*(j-10)+Math.Max(0,956-w.ActualWidth)/3);
            fold.IsExpanded=w.ActualWidth>=600;
            field.Width=Math.Max(70,panel.ActualWidth-32);
            timer.Stop();timer.Start();
        };
        w.SizeChanged+=delegate{layout();};w.Loaded+=delegate{layout();};
        new Application().Run(w);
    }
}
