# Only a disposable GitHub-hosted Windows desktop. Never examine Explorer or external windows.
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    !$env:RUNNER_TEMP -or ![Environment]::UserInteractive) { throw 'Hosted Windows desktop required' }
$source = @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Automation;
using System.Windows.Forms;
using H = System.IntPtr;
using A = System.Windows.Automation.AutomationElement;
using Box = System.Windows.Rect;

class Field {
    [StructLayout(LayoutKind.Sequential)] struct R { public int l,t,r,b; }
    [DllImport("user32")] static extern H GetLastActivePopup(H w);
    [DllImport("user32")] static extern H GetWindow(H w, uint cmd);
    [DllImport("user32")] static extern uint GetClassLongW(H w,int index);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(H w, out uint process);
    [DllImport("user32")] static extern bool IsWindowVisible(H w);
    [DllImport("user32")] static extern bool GetWindowRect(H w, out R box);
    [DllImport("user32")] static extern bool SetWindowPos(H w,H z,int x,int y,int cx,int cy,uint flags);
    [DllImport("user32")] static extern bool PostMessageW(H w,uint m,H a,H b);
    [DllImport("user32")] static extern bool SetProcessDpiAwarenessContext(H context);
    static H owner;
    static uint pid,tid;
    static bool finished;
    static bool Own(H h) {
        uint p;
        return h!=H.Zero && h!=owner && GetWindowThreadProcessId(h,out p)==tid && p==pid &&
            GetWindow(h,4)==owner && (GetClassLongW(h,-32)&0xffff)==0x8002 && IsWindowVisible(h);
    }
    static Condition Kind(ControlType type) { return new PropertyCondition(A.ControlTypeProperty,type); }
    static string Measure(H h) {
        try {
            A root=A.FromHandle(h);
            if (!Own(h) || root.Current.ProcessId!=(int)pid || root.Current.NativeWindowHandle!=unchecked((int)h.ToInt64()))
                return "uia=unknown";
            Box bounds=root.Current.BoundingRectangle;
            var filter=new AndCondition(new PropertyCondition(A.ProcessIdProperty,(int)pid),
                new PropertyCondition(A.IsOffscreenProperty,false),
                new OrCondition(Kind(ControlType.List),Kind(ControlType.Table),Kind(ControlType.DataGrid),
                                Kind(ControlType.HeaderItem),Kind(ControlType.Tree)));
            var nodes=root.FindAll(TreeScope.Descendants,filter);
            if (bounds.IsEmpty || nodes.Count>96) return "uia=unknown";
            int lists=0, trees=0, headers=0;
            A list=null;
            Box clip=Box.Empty;
            foreach (A node in nodes) {
                var info=node.Current;
                if (info.ProcessId!=(int)pid || info.IsOffscreen) continue;
                Box visible=Box.Intersect(info.BoundingRectangle,bounds);
                if (visible.IsEmpty || visible.Width<1 || visible.Height<1) continue;
                if (info.ControlType==ControlType.HeaderItem) { headers++; continue; }
                if (visible.Width<90 || visible.Height<60) continue;
                if (info.ControlType==ControlType.Tree) { trees++; continue; }
                lists++; list=node; clip=visible;
            }
            string report="uia=ok trees="+trees+" lists="+lists+" header_boxes="+headers;
            if (lists!=1) return report+" viewport=unknown";
            report+=" viewport_w="+(int)clip.Width+" viewport_h="+(int)clip.Height;
            try {
                object pattern;
                if (list.TryGetCurrentPattern(ScrollPattern.Pattern,out pattern)) {
                    var scroll=((ScrollPattern)pattern).Current;
                    return report+" hscroll="+(scroll.HorizontallyScrollable?1:0)+" vscroll="+(scroll.VerticallyScrollable?1:0);
                }
            } catch {}
            return report+" scroll=unknown";
        } catch { return "uia=unknown"; }
    }
    static R Read(H h) {
        R box;
        if (!Own(h) || !GetWindowRect(h,out box) || box.r<=box.l || box.b<=box.t) throw new Exception();
        return box;
    }
    static void Sample(H h,string phase) {
        R before=Read(h);
        string signal=Measure(h);
        if (!before.Equals(Read(h))) throw new Exception();
        Console.WriteLine("FIELD68 dialog=open_file phase="+phase+" w="+(before.r-before.l)+" h="+(before.b-before.t)+" "+signal);
    }
    static void Probe() {
        H h=H.Zero;
        try {
            for(int n=0;n<100 && !Own(h);n++) { Thread.Sleep(80); h=GetLastActivePopup(owner); }
            if (!Own(h)) return;
            Thread.Sleep(800);
            R box=Read(h);
            Sample(h,"default");
            var work=Screen.FromHandle(h).WorkingArea;
            int w=box.r-box.l, height=box.b-box.t, wide=Math.Min(w+320,work.Width-16);
            if (wide<w+48) {
                Console.WriteLine("FIELD68 dialog=open_file phase=wide viewport=unknown reason=no_room");
            } else {
                int x=Math.Max(work.Left,Math.Min(box.l,work.Right-wide));
                if (!box.Equals(Read(h)) || !SetWindowPos(h,H.Zero,x,box.t,wide,height,0x214)) return;
                Thread.Sleep(550);
                R after=Read(h);
                if (after.r-after.l<w+48 || after.b-after.t!=height) return;
                Sample(h,"wide");
                if (!after.Equals(Read(h)) || !SetWindowPos(h,H.Zero,box.l,box.t,w,height,0x214)) return;
                Thread.Sleep(120);
                if (!box.Equals(Read(h))) return;
            }
            finished=true;
        } catch {} finally { if (Own(h)) PostMessageW(h,0x10,H.Zero,H.Zero); }
    }
    [STAThread] static int Main() {
        try {
            SetProcessDpiAwarenessContext(new H(-4));
            Application.EnableVisualStyles();
            using (var form=new Form())
            using (var dialog=new OpenFileDialog()) {
                form.Show();
                owner=form.Handle;
                tid=GetWindowThreadProcessId(owner,out pid);
                if (tid==0 || pid!=System.Diagnostics.Process.GetCurrentProcess().Id) return 2;
                dialog.AutoUpgradeEnabled=true;
                dialog.RestoreDirectory=true;
                dialog.InitialDirectory=Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"empty");
                Directory.SetCurrentDirectory(dialog.InitialDirectory);
                var worker=new Thread(Probe);
                worker.IsBackground=true;
                worker.SetApartmentState(ApartmentState.MTA);
                worker.Start();
                var result=dialog.ShowDialog(form);
                return result==DialogResult.Cancel && worker.Join(2000) && finished ? 0 : 3;
            }
        } catch { return 4; }
    }
}
'@
function Invoke-LocalField([string]$program, [string[]]$options, [int]$limit) {
    $info = [Diagnostics.ProcessStartInfo]::new($program)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.WorkingDirectory = $dir
    foreach ($item in $options) { $info.ArgumentList.Add($item) }
    $child = [Diagnostics.Process]::Start($info)
    try {
        $text = $child.StandardOutput.ReadToEndAsync()
        $null = $child.StandardError.ReadToEndAsync()
        if (!$child.WaitForExit($limit) -or $child.ExitCode -or !$text.Wait(2000)) { throw 'Field process failed' }
        foreach ($line in $text.Result.Split([char]10)) {
            if ($line.Trim() -cmatch '^FIELD68 dialog=open_file [a-z0-9_ =]+$') { $line.Trim() }
        }
    } finally {
        if (!$child.HasExited) { $child.Kill(); $null = $child.WaitForExit(3000) }
        $child.Dispose()
    }
}
$dir = Join-Path $env:RUNNER_TEMP ('field68-' + [guid]::NewGuid())
$fw = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$guard = $null
$created = $false
$ok = $false
try {
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,'DeleteOnClose')
    $null = New-Item -ItemType Directory -Path $dir
    $created = $true
    $null = New-Item -ItemType Directory -Path (Join-Path $dir 'empty')
    [IO.File]::WriteAllText((Join-Path $dir 'field.cs'),$source)
    $build = @('/nologo','/platform:x64','/target:exe','/out:field.exe','/r:System.Windows.Forms.dll','/r:System.Drawing.dll',
        "/r:$fw\WPF\UIAutomationClient.dll","/r:$fw\WPF\UIAutomationTypes.dll","/r:$fw\WPF\WindowsBase.dll",'field.cs')
    Invoke-LocalField "$fw\csc.exe" $build 25000
    $lines = @(Invoke-LocalField -program (Join-Path $dir 'field.exe') -options @() -limit 65000)
    $ok = $lines.Count -eq 2
} catch { $ok = $false }
finally {
    try { if ($created) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction Stop } }
    catch { $ok = $false }
    finally { if ($guard) { $guard.Dispose() } }
}
if (!$ok) { Write-Output 'FIELD68 result=unknown'; exit 1 }
$lines
Write-Output 'FIELD68 cleanup=ok'
