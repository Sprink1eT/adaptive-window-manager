using System.Text.Json;

namespace WinUIStage;

internal sealed class DockTokens(JsonElement root, uint dpi)
{
    private static int N(JsonElement item, string key) => item.GetProperty(key).GetInt32();
    private readonly JsonElement type = root.GetProperty("color_typography_from_tokens_py");
    private readonly JsonElement panel = root.GetProperty("geometry").GetProperty("expanded_panel");
    internal readonly double Scale = dpi / (double)N(root.GetProperty("conventions"), "logical_dpi");
    internal int Px(double value) => (int)Math.Floor(value * Scale + .5);
    internal int Width => Px(N(panel, "width_logical"));
    internal int Row => N(panel, "row_height_logical");
    internal int Pad => N(panel, "padding_logical");
    internal readonly int SmallW = N(root.GetProperty("collapsed"), "width_logical");
    internal readonly int SmallH = N(root.GetProperty("collapsed"), "height_logical");
    internal readonly int Delay = N(root.GetProperty("collapsed"), "idle_ms");
    internal readonly double Idle = root.GetProperty("collapsed").GetProperty("idle_opacity").GetDouble();
    internal readonly int Expand = N(root.GetProperty("expanded"), "expand_ms");
    internal readonly int Leave = N(root.GetProperty("expanded"), "collapse_after_leave_ms");
    internal readonly int Stagger = N(root.GetProperty("expanded"), "icon_stagger_ms");
    internal readonly int Cap = N(root.GetProperty("expanded"), "icon_stagger_cap_ms");
    internal int PreviewGap => Px(N(root.GetProperty("geometry").GetProperty("preview"), "gap_to_panel_logical"));
    internal int PreviewWidth => Px(N(root.GetProperty("preview"), "max_width_logical"));
    internal int PreviewHeight => Px(N(root.GetProperty("preview"), "max_height_logical"));
    internal int PreviewDelay => N(root.GetProperty("preview"), "delay_ms");
    internal readonly int Notch = N(root.GetProperty("wheel"), "step_delta");
    internal readonly double[] Speeds = root.GetProperty("speed_tiers").EnumerateArray()
        .Select(t => t.GetProperty("scale").GetDouble()).ToArray();
    internal int Size(string name) => Px(N(type.GetProperty("type").GetProperty(name), "size"));
    internal int Shape(string name) => Px(N(type.GetProperty("shape"), name));
    internal uint Color(string name) => Convert.ToUInt32((name == "accent_default" ? type :
        type.GetProperty("palette_dark")).GetProperty(name).GetString()![1..], 16);

    // 亮色补自同源 wm.ui.tokens.LIGHT。
    internal const uint Paper = 0xfff9f9f9, Ink = 0xe4000000, LightHover = 0x09000000;
    internal static uint Mix(uint bg, uint fg, double? alpha = null)
    {
        double t = alpha ?? (fg >> 24) / 255d;
        uint Channel(int shift) => (uint)((bg >> shift & 255) * (1 - t) + (fg >> shift & 255) * t) << shift;
        return Channel(16) | Channel(8) | Channel(0);
    }
}
