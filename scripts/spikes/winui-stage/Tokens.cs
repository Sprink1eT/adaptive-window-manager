using Microsoft.UI;
using Microsoft.UI.Xaml.Media;

namespace WinUIStage;

internal static class Tokens
{
    internal static SolidColorBrush Solid(bool light) => new(light
        ? ColorHelper.FromArgb(255, 243, 243, 243) : ColorHelper.FromArgb(255, 32, 32, 32));
    internal const uint IconText = 0xffffffff;
    internal const double Title = 14, Heading = 25, Body = 14, MutedSize = 13;
    internal const int DockHeight = 496, Width = 624, Height = 497, Padding = 24, Radius = 16;
    internal static SolidColorBrush Border => new(ColorHelper.FromArgb(45, 240, 242, 247));
    internal static SolidColorBrush Card => new(ColorHelper.FromArgb(26, 226, 229, 236));
    internal static SolidColorBrush Muted => new(ColorHelper.FromArgb(255, 182, 186, 194));
    internal static readonly uint Mat = Ink(22, 30, 40, 64);
    internal static readonly uint Grid = Ink(149, 182, 205, 84);
    internal static readonly uint Tool = Ink(150, 169, 192, 176);
    internal static readonly uint Line = Ink(229, 239, 249, 220);

    internal static uint Ink(int r, int g, int b, int a) => (uint)
        ((a << 24) | (r * a / 255 << 16) | (g * a / 255 << 8) | b * a / 255);
}
