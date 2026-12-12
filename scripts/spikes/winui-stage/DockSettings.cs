using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace WinUIStage;

internal sealed partial class SettingsWindow
{
    private readonly DockWindow? dock;
    private readonly Grid rootPanel;
    private Border? sample;
    private TextBlock? caption;
    private AppearanceSettings StyleValues => dock!.Appearance;

    private StackPanel AppearanceBody()
    {
        var style = StyleValues;
        var body = new StackPanel { Spacing = 8 };
        var header = Label("叠放切换坞", Tokens.Heading, true);
        body.Children.Add(header);
        caption = Label("", Tokens.Body, true);
        sample = new Border
        {
            Child = caption, Padding = new Thickness(16, 10, 16, 10),
            CornerRadius = new CornerRadius(Tokens.Radius), BorderBrush = Tokens.Border,
            BorderThickness = new Thickness(1)
        };
        body.Children.Add(sample);
        body.Children.Add(Row("材质", Segments("material", ["极简", "云母", "玻璃"], style.Material,
            i => { style.Material = i; ApplyAppearance(); })));
        body.Children.Add(Row("吸附位置", Segments("anchor", ["屏幕边缘", "分组旁"], style.Anchor,
            i => { style.Anchor = i; AnchorStore.Save(i); RefreshSample(); })));
        body.Children.Add(Row("动画速度", Segments("speed", ["快", "适中", "华丽"], style.Speed,
            i => { style.Speed = i; RefreshSample(); })));
        var slider = new Slider { Width = 210, Minimum = 10, Maximum = 100, Value = style.Idle * 100 };
        AutomationProperties.SetName(slider, "闲置不透明度");
        slider.ValueChanged += (_, e) => { style.Idle = e.NewValue / 100; RefreshSample(); };
        body.Children.Add(Row("闲置不透明度", slider));
        body.Children.Add(Toggle("悬停预览", style.Preview, v => style.Preview = v));
        body.Children.Add(Toggle("滚轮切换", style.Wheel, v => style.Wheel = v));
        body.Children.Add(Toggle("浅色模式", style.Light, v => { style.Light = v; ApplyAppearance(); }));
        body.Children.Add(Toggle("减少动态效果", style.Reduced, v => style.Reduced = v));
        return body;
    }

    private Grid Toggle(string name, bool value, Action<bool> update)
    {
        var toggle = new ToggleSwitch { IsOn = value, OffContent = "", OnContent = "", MinWidth = 0 };
        AutomationProperties.SetName(toggle, name);
        toggle.Toggled += (_, _) => { update(toggle.IsOn); RefreshSample(); };
        return Row(name, toggle);
    }

    private void ApplyAppearance()
    {
        var style = StyleValues;
        var root = rootPanel;
        root.RequestedTheme = style.Light ? ElementTheme.Light : ElementTheme.Dark;
        try
        {
            SystemBackdrop = style.Material switch
            {
                1 when Microsoft.UI.Composition.SystemBackdrops.MicaController.IsSupported() => new MicaBackdrop(),
                2 when Microsoft.UI.Composition.SystemBackdrops.DesktopAcrylicController.IsSupported()
                    => new DesktopAcrylicBackdrop(),
                _ => null
            };
        }
        catch (Exception) { SystemBackdrop = null; }
        root.Background = SystemBackdrop is null ? Tokens.Solid(style.Light) : null;
        log.Write("appearance", style.Material, SystemBackdrop is null ? "solid" : "backdrop");
        RefreshSample();
    }

    private void RefreshSample()
    {
        var style = StyleValues;
        string[] materials = ["极简", "云母", "玻璃"];
        string[] speeds = ["快", "适中", "华丽"];
        string[] anchors = ["屏幕边缘", "分组旁"];
        caption!.Text = $"窗口 A    ·    {materials[style.Material]}    ·    {speeds[style.Speed]}    ·    闲置 {style.Idle:P0}    ·    {anchors[style.Anchor]}";
        sample!.Background = style.Material == 0 ? Tokens.Solid(style.Light) : Tokens.Card;
        sample.Opacity = style.Idle;
        log.Write("settings", style.Material, style.Speed, style.Idle, style.Preview, style.Wheel, style.Light, style.Reduced, style.Anchor);
        dock!.Changed();
    }
}
