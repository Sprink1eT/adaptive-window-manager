using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Markup;

namespace WinUIStage;

public sealed partial class SpikeApp : Application
{
    private readonly Options options;
    private readonly SpikeLog log;
    private readonly SettingsState state = new();
    private readonly WindowArrange? arranger;
    private readonly Native.WindowProc? procedure;
    private readonly nint window, oldProcedure;
    private readonly Stage? stage;
    private readonly SettingsProcess? settingsProcess;
    private NotifyIcon icon;
    private SettingsWindow? settings;
    private DockWindow? dock;
    private bool quitting;

    internal SpikeApp(Options options, SpikeLog log)
    {
        this.options = options;
        this.log = log;
        UnhandledException += (_, args) => log.Write("xaml-error", args.Message, args.Exception);
        InitializeComponent();
        if (options.Dock is { } folder)
        {
            dock = DockDemo.Start(folder, log, Exit);
            dock.Configure = () =>
            {
                log.Write("settings-request");
                EnsureResources();
                log.Write("settings-resources");
                var panel = new SettingsWindow(state, log, Stopwatch.GetTimestamp(), dock);
                dock.Panel(panel);
                DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
            };
            return;
        }
        if (options.SettingsChildOpened is > 0 and var opened)
        {
            state.Load(options.SettingsChildState);
            // Application.Start 的初始化回调还不能访问 XAML 资源字典。
            Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread().TryEnqueue(() => OpenSettings(opened));
            return;
        }
        arranger = new WindowArrange(options, log);
        stage = new Stage(Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread(), log,
            options.Particles, options.GpuStage);
        if (options.SplitSettings) settingsProcess = new SettingsProcess(state, log);
        window = Native.CreateWindowEx(0x80, "STATIC", $"WinUI Stage Host {Environment.ProcessId}", Native.Popup,
            0, 0, 1, 1, 0, 0, 0, 0);
        if (window == 0) throw new Win32Exception();
        procedure = OnMessage;
        oldProcedure = Native.SetWindowProc(window, -4, procedure);
        if (oldProcedure == 0) throw new Win32Exception(Marshal.GetLastPInvokeError());
        if (!Native.RegisterHotKey(window, 1, 0x4003, 0x78) || !Native.RegisterHotKey(window, 2, 0x4003, 0x79))
            throw new InvalidOperationException("RegisterHotKey Ctrl+Alt+F9/F10");
        CreateTray();
        if (!options.ColdStage)
            stage.Warm(Native.Monitor(Native.MonitorFromPoint(new Point(0, 0), 1)).Screen);
        log.Write("ready", window);
    }

    private unsafe void CreateTray()
    {
        icon = new NotifyIcon
        {
            Size = (uint)sizeof(NotifyIcon), Window = window, Id = 1, Flags = 7, Callback = Native.Tray,
            Icon = Native.LoadIcon(0, 32512)
        };
        const string title = "WinUI 3 制图舞台";
        fixed (char* tip = icon.Tip) title.AsSpan().CopyTo(new Span<char>(tip, 128));
        if (!Native.ShellNotifyIcon(0, ref icon)) throw new InvalidOperationException("Shell_NotifyIcon");
        log.Write("tray", window);
    }

    private nint OnMessage(nint hwnd, uint message, nuint wParam, nint lParam)
    {
        long received = Stopwatch.GetTimestamp();
        try
        {
            switch (message)
            {
                case Native.Hotkey:
                    if (wParam == 1) Arrange(received);
                    else if (wParam == 2) arranger!.Undo();
                    break;
                case Native.Tray:
                    if ((int)lParam is 0x205 or 0x7B) Menu();
                    break;
                case Native.Settings when options.Benchmark:
                    if (wParam == 0) OpenSettings(received);
                    else settings?.SetMaterial(wParam == 2);
                    break;
                case Native.CloseSettings when options.Benchmark:
                    settings?.Close();
                    break;
                case Native.Exit when options.Benchmark:
                    Shutdown();
                    break;
                default:
                    return Native.CallWindowProc(oldProcedure, hwnd, message, wParam, lParam);
            }
        }
        catch (Exception error) { log.Write("error", error); }
        return 0;
    }

    private void Arrange(long received)
    {
        var moved = arranger!.Apply(received);
        if (moved is { } result && state.Style != 0 && (options.Benchmark || !state.Switches[0] || new Windows.UI.ViewManagement.UISettings().AnimationsEnabled))
            stage!.Start(result.Screen, result.Target, received, state.Style, state.Rate);
    }

    private void Menu()
    {
        var menu = Native.CreatePopupMenu();
        uint choice;
        try
        {
            Native.AppendMenu(menu, 0, 1, "设置");
            Native.AppendMenu(menu, 0, 2, "退出");
            Native.GetCursorPos(out var cursor);
            Native.SetForegroundWindow(window);
            choice = Native.TrackPopupMenu(menu, 0x102, cursor.X, cursor.Y, 0, window, 0);
            Native.PostMessage(window, 0, 0, 0);
        }
        finally { Native.DestroyMenu(menu); }

        if (choice == 1) OpenSettings(Stopwatch.GetTimestamp());
        else if (choice == 2) Shutdown();
    }

    private void EnsureResources()
    {
        if (Resources.ContainsKey("SegmentStyle")) return;
        Resources.MergedDictionaries.Add(new Microsoft.UI.Xaml.Controls.XamlControlsResources());
        Resources.Add("SegmentStyle", XamlReader.Load(SegmentMarkup));
    }

    private void OpenSettings(long received)
    {
        if (settingsProcess is not null)
        {
            settingsProcess.Open(received);
            return;
        }
        if (settings is null)
        {
            EnsureResources();
            var panel = new SettingsWindow(state, log, received);
            panel.Closed += (_, _) => SettingsClosed(panel);
            settings = panel;
        }
        settings.Activate();
        if (options.SettingsChildOpened == 0) DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;
    }

    private void SettingsClosed(SettingsWindow panel)
    {
        settings = null;
        log.Write("settings-closed", panel.Hwnd);
        if (options.SettingsChildOpened == 0) return;
        SettingsProcess.SaveChildState(state);
    }

    private void Shutdown()
    {
        if (quitting) return;
        quitting = true;
        settings?.Close();
        settingsProcess?.Dispose();
        // 撤销未确认的测试排布，恢复退出前仍可访问的窗口。
        while (arranger!.Undo()) { }
        stage!.Dispose();
        Native.UnregisterHotKey(window, 1);
        Native.UnregisterHotKey(window, 2);
        Native.ShellNotifyIcon(2, ref icon);
        Native.DestroyWindow(window);
        Exit();
    }

    private const string SegmentMarkup = """
        <Style xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
               xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" TargetType="RadioButton">
          <Setter Property="MinWidth" Value="0"/>
          <Setter Property="Padding" Value="12,6"/>
          <Setter Property="Template">
            <Setter.Value>
              <ControlTemplate TargetType="RadioButton">
                <Grid>
                  <VisualStateManager.VisualStateGroups>
                    <VisualStateGroup x:Name="CheckStates">
                      <VisualState x:Name="Unchecked"/>
                      <VisualState x:Name="Checked">
                        <VisualState.Setters>
                          <Setter Target="Segment.Background" Value="{ThemeResource ControlFillColorSecondaryBrush}"/>
                          <Setter Target="Segment.BorderBrush" Value="{ThemeResource ControlStrokeColorDefaultBrush}"/>
                        </VisualState.Setters>
                      </VisualState>
                    </VisualStateGroup>
                    <VisualStateGroup x:Name="CommonStates">
                      <VisualState x:Name="Normal"/>
                      <VisualState x:Name="PointerOver">
                        <VisualState.Setters>
                          <Setter Target="Segment.Opacity" Value="0.8"/>
                        </VisualState.Setters>
                      </VisualState>
                      <VisualState x:Name="Pressed">
                        <VisualState.Setters>
                          <Setter Target="Segment.Opacity" Value="0.66"/>
                        </VisualState.Setters>
                      </VisualState>
                    </VisualStateGroup>
                  </VisualStateManager.VisualStateGroups>
                  <Border x:Name="Segment" CornerRadius="12" BorderThickness="1"
                          Padding="{TemplateBinding Padding}">
                    <ContentPresenter Content="{TemplateBinding Content}"
                                      HorizontalAlignment="Center" VerticalAlignment="Center"/>
                  </Border>
                </Grid>
              </ControlTemplate>
            </Setter.Value>
          </Setter>
        </Style>
        """;
}
