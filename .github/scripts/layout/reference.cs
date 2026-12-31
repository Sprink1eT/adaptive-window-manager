// Independent WPF test application only. The observer never opens truth.dat.
// Compile against the installed desktop framework, no packages or connectivity.
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Threading;
class Reference {
 [StructLayout(LayoutKind.Sequential)] struct R { public int l,t,r,b; }
 [DllImport("user32")] static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("dwmapi")] static extern int DwmGetWindowAttribute(IntPtr h,int option,out R r,int cb);
 static int N(double n){return (int)Math.Round(n);}
 static Button Cell(int i,int w){return new Button{Width=w,Height=28,Content=i.ToString(),Margin=new Thickness(1)};}
 [STAThread] static void Main(string[] args){
   int scenario=int.Parse(args[0]);
   var win=new Window{Width=956,Height=620,Left=18,Top=14,WindowStartupLocation=WindowStartupLocation.Manual};
   var panel=new DockPanel{Margin=new Thickness(6)};
   win.Content=panel;
   var toolbar=new ToolBar{Height=44,HorizontalAlignment=HorizontalAlignment.Stretch};
   ToolBarTray.SetIsLocked(toolbar,true);
   DockPanel.SetDock(toolbar,Dock.Top);panel.Children.Add(toolbar);
   var wrap=new WrapPanel{Orientation=Orientation.Horizontal};
   DockPanel.SetDock(wrap,Dock.Top);panel.Children.Add(wrap);
   var clip=new StackPanel{Orientation=Orientation.Horizontal,Height=35,ClipToBounds=true};
   DockPanel.SetDock(clip,Dock.Top);panel.Children.Add(clip);
   var side=new Expander{Width=180,Header="Pane",IsExpanded=true,VerticalAlignment=VerticalAlignment.Top};
   DockPanel.SetDock(side,Dock.Left);panel.Children.Add(side);
   var strip=new StackPanel();
   side.Content=strip;
   var field=new TextBox{AcceptsReturn=true,Margin=new Thickness(4),IsReadOnly=true};
   panel.Children.Add(field);
   var bars=new List<Button>();var wraps=new List<Button>();var clips=new List<Button>();
   for(int i=0;i<14;i++){
      var b=Cell(i,54);
      bars.Add(b);ToolBar.SetOverflowMode(b,OverflowMode.AsNeeded);toolbar.Items.Add(b);
   }
   for(int i=0;i<10;i++){var b=Cell(i,86);wrap.Children.Add(b);wraps.Add(b);}
   for(int i=0;i<11;i++){var b=Cell(i,75);clip.Children.Add(b);clips.Add(b);}
   for(int i=0;i<3;i++)strip.Children.Add(Cell(i,122));
   var timer=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(142)};
   timer.Tick+=delegate{
      timer.Stop();
      R outer,frame;
      var handle=new WindowInteropHelper(win).Handle;
      if(!GetWindowRect(handle,out outer)||DwmGetWindowAttribute(handle,9,out frame,16)!=0)return;
      int f=0,over=0,inBar=0,clipped=0,hidden=0;
      var lines=new HashSet<int>();
      var rows=new List<string>();
      var all=new List<List<Button>>{bars,wraps,clips};
      for(int k=0;k<3;k++){
         for(int j=0;j<all[k].Count;j++){
            var b=all[k][j];
            bool more=k==0 && ToolBar.GetIsOverflowItem(b);
            if(more)over++;
            if(!b.IsVisible || more)continue;
            var pt=b.PointToScreen(new Point(0,0));
            int x=N(pt.X)-frame.l,y=N(pt.Y)-frame.t;
            int w=N(b.ActualWidth),h=N(b.ActualHeight);
            if(k==0)inBar++;
            if(k==1)lines.Add(y);
            if(k==2){
               double start=b.TranslatePoint(new Point(0,0),clip).X;
               double limit=clip.Clip.Bounds.Width;
               if(start>=limit)hidden++;
               else if(start+b.ActualWidth>limit)clipped++;
               else f++;
            }
            if(outer.r-outer.l==956 && outer.b-outer.t==620){
               rows.Add(String.Format("LABEL {0} {1} {2} {3} {4} {5}",k,j,x,y,w,h));
            }
         }
      }
      int mode=side.Visibility!=Visibility.Visible?0:side.IsExpanded?2:1;
      rows.Add(String.Format("ORACLE {0} {1} {2} {3} {4} {5} {6} {7} {8} {9} {10} {11} {12} {13} {14}",
          frame.r-frame.l,frame.b-frame.t,N(panel.ActualWidth),N(panel.ActualHeight),
          mode,side.IsExpanded?1:0,strip.IsVisible?1:0,inBar,over,lines.Count,
          f,clipped,hidden,N(field.ActualWidth),N(field.ActualHeight)));
      File.AppendAllLines("truth.dat",rows);
   };
   bool late=false;
   Action adapt=delegate{
      var w=panel.ActualWidth; var h=panel.ActualHeight;
      // A physical child can be larger than its arranged slot. Set an explicit
      // clipping rectangle with its own measured edge as the oracle.
      var limit=Math.Max(0,Math.Floor(w-(scenario==3 && w<850?143:22)));
      // This fixture changes its clip without changing the window or element bounds.
      if(scenario==4 && late){
         var last=clips[clips.Count-1];
         var end=last.TranslatePoint(new Point(0,0),clip).X+last.ActualWidth;
         limit=Math.Min(limit,Math.Max(0,end-2));
      }
      clip.Clip=new System.Windows.Media.RectangleGeometry(new Rect(0,0,limit,35));
      bool early=scenario==0;
      bool cross=scenario==2;
      bool open=w>=(early?755:558) && (!cross || h>=407);
      // Different thresholds for losing and recovering the expanded panel.
      if(scenario==4)open=w>=(side.IsExpanded?755:850);
      bool shown=w>=(early?545:394) && (!cross || h>=325);
      side.IsExpanded=open;side.Visibility=shown?Visibility.Visible:Visibility.Collapsed;
      side.Width=open?180:46;
      timer.Stop();timer.Start();
   };
   panel.SizeChanged+=delegate{adapt();};win.Loaded+=delegate{adapt();};
   if(scenario==4){
      var delayed=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(6000)};
      delayed.Tick+=delegate{delayed.Stop();late=true;adapt();};
      win.Loaded+=delegate{delayed.Start();};
   }
   new Application().Run(win);
 }
}
