using System.Numerics;
using Windows.UI;
using Windows.UI.Composition;
using Windows.UI.Composition.Core;
using Windows.UI.Composition.Desktop;

namespace WinUIStage;

internal sealed class CompositionStageSurface : IStageSurface
{
    private readonly CompositorController controller = new();
    private readonly DesktopWindowTarget target;
    private readonly ContainerVisual root;
    private readonly ShapeVisual ink;
    private readonly ContainerVisual particleLayer;
    private readonly CompositionPropertySet clock;
    private readonly CompositionColorBrush particleBrush;
    private readonly List<Stroke> strokes = [];
    private readonly List<SpriteVisual> particles = [];
    private int used;

    public int Width { get; }
    public int Height { get; }

    internal CompositionStageSurface(nint window, int width, int height, StageDrawing.Particle[] data)
    {
        Width = width;
        Height = height;
        var compositor = controller.Compositor;
        target = CompositionInterop.Attach(compositor, window);
        root = compositor.CreateContainerVisual();
        ink = compositor.CreateShapeVisual();
        particleLayer = compositor.CreateContainerVisual();
        root.Size = ink.Size = particleLayer.Size = new Vector2(width, height);
        root.Clip = compositor.CreateInsetClip();
        particleLayer.Clip = compositor.CreateInsetClip();
        root.Children.InsertAtTop(ink);
        root.Children.InsertAtTop(particleLayer);
        clock = compositor.CreatePropertySet();
        clock.InsertScalar("Time", 0);
        particleBrush = compositor.CreateColorBrush(Unpack(Tokens.Ink(220, 224, 229, 134)));
        foreach (var p in data) AddParticle(compositor, p);
        target.Root = root;
    }

    public void Clear(uint color)
    {
        used = 0;
        Fill(0, 0, Width, Height, color);
    }

    public void Fill(int x, int y, int width, int height, uint color) =>
        Draw(new Vector2(x, y), new Vector2(Math.Max(0, width), Math.Max(0, height)), 0, color);

    public void Line(Point from, Point to, int thickness, uint color)
    {
        var delta = new Vector2(to.X - from.X, to.Y - from.Y);
        Draw(new Vector2(from.X, from.Y), new Vector2(delta.Length() + 1, thickness),
            MathF.Atan2(delta.Y, delta.X), color);
    }

    internal void SetTime(double t) => clock.InsertScalar("Time", (float)t);

    public void Submit(nint window, Rect screen, byte opacity)
    {
        // 清空上一帧较多的笔画，保留形状和画刷供下一帧复用。
        for (int i = used; i < strokes.Count; i++)
            strokes[i].Set(default, Vector2.Zero, 0, 0);
        root.Opacity = opacity / 255f;
        controller.Commit();
    }

    private void Draw(Vector2 offset, Vector2 size, float angle, uint color)
    {
        if (used == strokes.Count)
        {
            var stroke = new Stroke(controller.Compositor);
            ink.Shapes.Add(stroke.Shape);
            strokes.Add(stroke);
        }
        strokes[used++].Set(offset, size, angle, color);
    }

    private void AddParticle(Compositor compositor, StageDrawing.Particle p)
    {
        var sprite = compositor.CreateSpriteVisual();
        sprite.Size = new Vector2(MathF.Sqrt(p.Length * p.Length + p.Length * p.Length / 9f) + 1, 1);
        sprite.RotationAngle = -MathF.Atan(1f / 3);
        sprite.Brush = particleBrush;
        sprite.Opacity = 0;

        // 全部粒子只读一份时钟，托管线程每帧只写一次时间。
        using var position = compositor.CreateExpressionAnimation("origin + velocity * Clamp(clock.Time - start, 0.0, 4.2)");
        position.SetReferenceParameter("clock", clock);
        position.SetVector3Parameter("origin", new Vector3((float)(p.X * Width), (float)(p.Y * Height), 0));
        position.SetVector3Parameter("velocity", new Vector3((float)p.Vx, (float)p.Vy, 0));
        position.SetScalarParameter("start", (float)p.In);
        sprite.StartAnimation("Offset", position);

        using var opacity = compositor.CreateExpressionAnimation("clock.Time < start ? 0.0 : Clamp(1.0 - (clock.Time - start) / 4.2, 0.0, 1.0)");
        opacity.SetReferenceParameter("clock", clock);
        opacity.SetScalarParameter("start", (float)p.In);
        sprite.StartAnimation("Opacity", opacity);
        particleLayer.Children.InsertAtTop(sprite);
        particles.Add(sprite);
    }

    private static Color Unpack(uint color)
    {
        uint a = color >> 24;
        if (a == 0) return default;
        byte Channel(int shift) => (byte)Math.Min(255, ((color >> shift & 255) * 255 + a / 2) / a);
        return Color.FromArgb((byte)a, Channel(16), Channel(8), Channel(0));
    }

    public void Dispose()
    {
        target.Root = null;
        foreach (var p in particles) p.Dispose();
        foreach (var s in strokes) s.Dispose();
        particleBrush.Dispose();
        particleLayer.Dispose();
        clock.Dispose();
        ink.Dispose();
        root.Dispose();
        target.Dispose();
        controller.Dispose();
    }

    private sealed class Stroke : IDisposable
    {
        private readonly CompositionRectangleGeometry rectangle;
        private readonly CompositionColorBrush brush;
        private (Vector2 Offset, Vector2 Size, float Angle, uint Color) previous;
        internal CompositionSpriteShape Shape { get; }

        internal Stroke(Compositor compositor)
        {
            rectangle = compositor.CreateRectangleGeometry();
            brush = compositor.CreateColorBrush();
            Shape = compositor.CreateSpriteShape(rectangle);
            Shape.FillBrush = brush;
        }

        internal void Set(Vector2 offset, Vector2 size, float angle, uint color)
        {
            if (offset != previous.Offset) Shape.Offset = offset;
            if (size != previous.Size) rectangle.Size = size;
            if (angle != previous.Angle) Shape.RotationAngle = angle;
            if (color != previous.Color) brush.Color = Unpack(color);
            previous = (offset, size, angle, color);
        }

        public void Dispose()
        {
            Shape.Dispose();
            rectangle.Dispose();
            brush.Dispose();
        }
    }
}
