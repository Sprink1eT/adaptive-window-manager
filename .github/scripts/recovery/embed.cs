// Only the controlled host knows the constructed page, never the external estimator.
using System;
using System.IO;
using System.Drawing;
using System.Text.RegularExpressions;
using System.Windows.Forms;
using System.Runtime.InteropServices;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

sealed class Reference : Form {
    [DllImport("kernel32.dll")] static extern ulong GetTickCount64();
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    readonly string folder;
    readonly WebView2 browser;
    readonly string page;
    int reports;

    Reference(string[] args) {
        folder = AppDomain.CurrentDomain.BaseDirectory;
        StartPosition = FormStartPosition.Manual;
        Location = new Point(14, 14);
        Size = new Size(int.Parse(args[0]), int.Parse(args[1]));
        page = File.ReadAllText(Path.Combine(folder, "work.html")).Replace("PLACEHOLDER", int.Parse(args[2]).ToString());
        browser = new WebView2 { Dock = DockStyle.Fill, TabStop=false };
        Controls.Add(browser);
        Shown += LoadPage;
    }

    void Trace(string kind, string fields) {
        if (++reports>2200) return;
        File.AppendAllText(Path.Combine(folder,"truth.dat"), kind+" "+GetTickCount64()+" "+
            Width+" "+Height+" "+ClientSize.Width+" "+ClientSize.Height+" "+fields+"\n");
    }

    async void LoadPage(object sender, EventArgs args) {
        Trace("PROOF","1");
        try {
            var opts=new CoreWebView2EnvironmentOptions();
            opts.AdditionalBrowserArguments = "--disable-background-networking --disable-component-update --disable-default-apps --disable-sync --no-pings --proxy-server=http://127.0.0.1:9 --host-resolver-rules=\"MAP * ~NOTFOUND\"";
            var env=await CoreWebView2Environment.CreateAsync(null, Path.Combine(folder,"profile"),opts);
            Trace("PROOF","3");
            await browser.EnsureCoreWebView2Async(env);
            Trace("PROOF","4");
            browser.CoreWebView2.Settings.IsWebMessageEnabled=true;
            browser.CoreWebView2.Settings.AreDevToolsEnabled=false;
            browser.CoreWebView2.Settings.AreDefaultContextMenusEnabled=false;
            browser.CoreWebView2.NewWindowRequested += (s,e) => { e.Handled=true; };
            // NavigateToString can use a synthetic origin. Restrict outbound
            // requests directly and keep the in-memory document's CSP.
            var web=browser.CoreWebView2;
            web.AddWebResourceRequestedFilter("https://*",CoreWebView2WebResourceContext.All);
            web.AddWebResourceRequestedFilter("http://*",CoreWebView2WebResourceContext.All);
            web.WebResourceRequested += (s,e) => {
                e.Response=env.CreateWebResourceResponse(null,403,"Blocked","");
            };
            web.NavigationStarting += (s,e) => { Trace("PROOF","5"); };
            web.NavigationCompleted += (s,e) => { Trace("PROOF","6 "+(e.IsSuccess?"1":"0")+" "+((int)e.WebErrorStatus)); };
            browser.CoreWebView2.WebMessageReceived += (s,e) => {
                string msg=e.TryGetWebMessageAsString();
                if (Regex.IsMatch(msg,@"\A[0-9]{1,6}( [0-9]{1,6}){13}\z")) Trace("ORACLE",msg); else Trace("PROOF","7");
            };
            browser.NavigateToString(page);
        } catch(Exception e) { Trace("PROOF","2 "+e.HResult); }
    }

    [STAThread] static void Main(string[] args) {
        if (!SetProcessDpiAwarenessContext(new IntPtr(-4))) return;
        Application.EnableVisualStyles();
        Application.Run(new Reference(args));
    }
}
