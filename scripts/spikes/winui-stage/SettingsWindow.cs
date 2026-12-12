using System.Runtime.InteropServices;
using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Graphics;
using WinRT;

namespace WinUIStage;

internal sealed class SettingsState
{
    internal int Style = 2, Speed = 1;
    internal bool Acrylic;
    internal readonly bool[] Switches = [true, true, false];
    internal double Rate => Speed switch { 0 => 1.5, 2 => .8, _ => 1 };

    internal string Encode() => $"{Style}{Speed}{Bit(Acrylic)}{string.Concat(Switches.Select(Bit))}";

    internal void Load(string? text)
    {
        if (text is not { Length: 6 } || text[0] is < '0' or > '2' || text[1] is < '0' or > '2') return;
        Style = text[0] - '0';
        Speed = text[1] - '0';
        Acrylic = text[2] == '1';
        for (int i = 0; i < Switches.Length; i++) Switches[i] = text[i + 3] == '1';
    }

    private static char Bit(bool value) => value ? '1' : '0';
}

internal sealed partial class SettingsWindow : Window
{
    private readonly SettingsState state;
    private readonly SpikeLog log;
    private readonly long opened;
    private RadioButton? acrylicButton, micaButton;
    internal nint Hwnd { get; }

    internal SettingsWindow(SettingsState state, SpikeLog log, long opened, DockWindow? dock = null)
    {
        this.state = state;
        this.dock = dock;
        this.log = log;
        this.opened = opened;
        Title = dock == null ? "WinUI 3 · 设置" : "外观设置";
        Hwnd = WinRT.Interop.WindowNative.GetWindowHandle(this);
        // AOT 下基类投影未必可以强转为实际的运行时类型。保留创建时的具体对象。
        var presenter = dock == null ? (OverlappedPresenter)AppWindow.Presenter : OverlappedPresenter.Create();
        if (dock != null) AppWindow.SetPresenter(presenter);
        presenter.SetBorderAndTitleBar(false, false);
        presenter.IsResizable = false;
        SetRoundedCorners();
        Content = rootPanel = Build();
        uint dpi = GetDpiForWindow(Hwnd);
        AppWindow.Resize(new SizeInt32(Tokens.Width * (int)dpi / 96, (dock == null ? Tokens.Height : Tokens.DockHeight) * (int)dpi / 96));
        if (dock == null) Material(state.Acrylic);
        else ApplyAppearance();
        Closed += (_, _) => CompositionTarget.Rendered -= Rendered;
        CompositionTarget.Rendered += Rendered;
    }

    private void Material(bool acrylic)
    {
        state.Acrylic = acrylic;
        SystemBackdrop = acrylic ? new DesktopAcrylicBackdrop() : new MicaBackdrop();
        log.Write("material", acrylic ? "Acrylic" : "Mica", Hwnd);
    }

    internal void SetMaterial(bool acrylic)
    {
        var option = acrylic ? acrylicButton : micaButton;
        if (option is not null) option.IsChecked = true;
    }

    private Grid Build()
    {
        var root = new Grid { RequestedTheme = ElementTheme.Dark };
        root.RowDefinitions.Add(new() { Height = GridLength.Auto });
        root.RowDefinitions.Add(new() { Height = new GridLength(1, GridUnitType.Star) });
        root.Children.Add(TitleBar());
        var scroll = new ScrollViewer
        {
            Padding = new Thickness(Tokens.Padding, 6, Tokens.Padding, Tokens.Padding),
            Content = dock == null ? Body() : AppearanceBody()
        };
        Grid.SetRow(scroll, 1);
        root.Children.Add(scroll);
        return root;
    }

    private Grid TitleBar()
    {
        var bar = new Grid { Height = 44 };
        bar.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
        bar.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        var label = Label("设置", Tokens.Title, true);
        label.Margin = new Thickness(Tokens.Padding, 0, 0, 0);
        label.VerticalAlignment = VerticalAlignment.Center;
        bar.Children.Add(label);
        var button = new Button
        {
            Content = new FontIcon { Glyph = "\uE8BB", FontSize = Tokens.Title },
            Width = 44, Height = 36, Margin = new Thickness(0, 0, 6, 0)
        };
        AutomationProperties.SetName(button, "关闭窗口");
        button.Click += (_, _) => Close();
        Grid.SetColumn(button, 1);
        bar.Children.Add(button);
        bar.SizeChanged += (_, _) =>
        {
            double scale = bar.XamlRoot?.RasterizationScale ?? 1;
            var source = InputNonClientPointerSource.GetForWindowId(AppWindow.Id);
            source.SetRegionRects(NonClientRegionKind.Caption, [
                new RectInt32(0, 0, Math.Max(0, (int)((bar.ActualWidth - 52) * scale)), (int)(bar.ActualHeight * scale))
            ]);
        };
        return bar;
    }

    private StackPanel Body()
    {
        var panel = new StackPanel { Spacing = 12 };
        panel.Children.Add(Label("排布动画", Tokens.Heading, true));
        var hint = Label("执行排布时，在屏幕上播放的过渡动画。", Tokens.MutedSize);
        hint.Foreground = Tokens.Muted;
        panel.Children.Add(hint);
        var controls = new StackPanel { Spacing = 8 };
        controls.Children.Add(Row("动画风格", Segments("style", ["关闭", "简洁网格", "制图拟物"],
            state.Style, index => state.Style = index)));
        controls.Children.Add(Row("速度", Segments("speed", ["快速", "适中", "华丽"],
            state.Speed, index => state.Speed = index)));
        panel.Children.Add(Card(controls));
        string[] labels = ["跟随系统动画开关", "性能不足时自动降档", "排布完成后显示提示"];
        var toggles = new StackPanel { Spacing = 3 };
        for (int i = 0; i < labels.Length; i++)
            toggles.Children.Add(SwitchRow(labels[i], i));
        panel.Children.Add(Card(toggles));
        var materials = Segments("material", ["Mica", "Acrylic"], state.Acrylic ? 1 : 0,
            index => Material(index == 1));
        micaButton = (RadioButton)materials.Children[0];
        acrylicButton = (RadioButton)materials.Children[1];
        panel.Children.Add(Row("窗口材质", materials));
        return panel;
    }

    private FrameworkElement SwitchRow(string text, int index)
    {
        var toggle = new ToggleSwitch { IsOn = state.Switches[index], OffContent = "", OnContent = "", MinWidth = 0 };
        AutomationProperties.SetName(toggle, text);
        toggle.Toggled += (_, _) => state.Switches[index] = toggle.IsOn;
        return Row(text, toggle);
    }

    private static StackPanel Segments(string group, string[] values, int active, Action<int> selected)
    {
        var panel = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 4 };
        for (int i = 0; i < values.Length; i++)
        {
            int index = i;
            var segment = new RadioButton
            {
                Style = Application.Current.Resources["SegmentStyle"].As<Style>(),
                GroupName = group, Content = values[i], IsChecked = i == active
            };
            segment.Checked += (_, _) => selected(index);
            panel.Children.Add(segment);
        }
        return panel;
    }

    private static Border Card(UIElement child) => new()
    {
        Background = Tokens.Card, BorderBrush = Tokens.Border, BorderThickness = new Thickness(1),
        CornerRadius = new CornerRadius(Tokens.Radius), Padding = new Thickness(14, 10, 14, 10), Child = child
    };

    private static Grid Row(string label, FrameworkElement control)
    {
        var row = new Grid();
        row.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        var text = Label(label, Tokens.Body);
        text.VerticalAlignment = VerticalAlignment.Center;
        row.Children.Add(text);
        Grid.SetColumn(control, 1);
        row.Children.Add(control);
        return row;
    }

    private static TextBlock Label(string text, double size, bool bold = false) => new()
    {
        Text = text, FontSize = size, FontWeight = bold ? Microsoft.UI.Text.FontWeights.SemiBold : Microsoft.UI.Text.FontWeights.Normal
    };

    private void Rendered(object? sender, RenderedEventArgs e)
    {
        if (!Native.IsWindowVisible(Hwnd)) return;
        CompositionTarget.Rendered -= Rendered;
        log.Write("settings-first", opened, Hwnd);
    }

    private void SetRoundedCorners()
    {
        int round = 2;
        DwmSetWindowAttribute(Hwnd, 33, ref round, sizeof(int));
        int noBorder = unchecked((int)0xFFFFFFFE);
        DwmSetWindowAttribute(Hwnd, 34, ref noBorder, sizeof(int));
    }

    [DllImport("dwmapi")] private static extern int DwmSetWindowAttribute(nint hwnd, uint attr, ref int value, int size);
    [DllImport("user32")] private static extern uint GetDpiForWindow(nint hwnd);
}
