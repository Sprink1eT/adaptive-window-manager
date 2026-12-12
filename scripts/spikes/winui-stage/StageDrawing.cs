namespace WinUIStage;

internal sealed class StageDrawing
{
    internal const double Duration = 6;
    private const int Cell = 80;
    private const double GridSpread = .6, GridStroke = .5, RulerIn = .8, PenStart = 1.4, Edge = .55;
    private const double GhostStart = 3.6, GhostDuration = .5, RulerExit = 4.4, FadeStart = 5.2;
    private const double ParticleStart = 1, ParticleSpread = .6, ParticleLife = 4.2;
    internal readonly Particle[] Particles;
    internal readonly record struct Particle(double In, double X, double Y, double Vx, double Vy, int Length);

    internal StageDrawing(int count)
    {
        var random = new Random(72);
        Particles = new Particle[count];
        for (int i = 0; i < Particles.Length; i++)
            Particles[i] = new(ParticleStart + random.NextDouble() * ParticleSpread, random.NextDouble(),
                random.NextDouble(), random.NextDouble() * 90 - 45, random.NextDouble() * 100 - 50, random.Next(4, 14));
    }

    internal void Draw(IStageSurface canvas, double t, Rect target, bool simple)
    {
        canvas.Clear(Tokens.Mat);
        Grid(canvas, t);
        if (!simple) Ruler(canvas, target, t);
        Trace(canvas, target, t, !simple);
        Ghost(canvas, target, t);
        if (canvas is CompositionStageSurface gpu)
        {
            gpu.SetTime(t);
            return;
        }
        foreach (var p in Particles)
        {
            double age = t - p.In;
            if (age < 0 || age > ParticleLife) continue;
            int x = (int)(p.X * canvas.Width + age * p.Vx);
            int y = (int)(p.Y * canvas.Height + age * p.Vy);
            uint ink = Tokens.Ink(220, 224, 229, (int)(134 * (1 - age / ParticleLife)));
            canvas.Line(new Point(x, y), new Point(x + p.Length, y - p.Length / 3), 1, ink);
        }
    }

    internal static byte Opacity(double t) => (byte)(255 * (1 - Progress(t, FadeStart, .8)));

    private static void Grid(IStageSurface c, double t)
    {
        for (int x = 0; x < c.Width; x += Cell)
            c.Fill(x, 0, 1, (int)(c.Height * EaseOut(Progress(t, x * GridSpread / c.Width, GridStroke))), Tokens.Grid);
        for (int y = 0; y < c.Height; y += Cell)
            c.Fill(0, y, (int)(c.Width * EaseOut(Progress(t, y * GridSpread / c.Height, GridStroke))), 1, Tokens.Grid);
    }

    private static void Ruler(IStageSurface c, Rect r, double t)
    {
        if (t < GridSpread || t >= FadeStart) return;
        const int depth = 28;
        int alignedTop = r.Top >= depth ? r.Top - depth : r.Top + 2;
        int y = (int)(alignedTop - (r.Top + 80) *
            (1 - EaseOut(Progress(t, GridSpread, RulerIn)) + Math.Pow(Progress(t, RulerExit, .8), 3)));
        int x = Math.Max(5, r.Left - depth);
        int width = r.Right - x + 48;
        c.Fill(x, y, width, depth, Tokens.Tool);
        c.Fill(x, y + depth - 1, width, 1, Tokens.Line);
        c.Fill(x, y + depth, depth, 92, Tokens.Tool);
        c.Fill(x + depth - 1, y + depth, 1, 92, Tokens.Line);
        for (int i = 0; i < width; i += 10)
        {
            int mark = i % 50 == 0 ? 13 : 6;
            c.Fill(x + i, y + depth - mark, 1, mark, Tokens.Line);
        }
    }

    private static void Trace(IStageSurface c, Rect r, double t, bool pencil)
    {
        Span<Point> corners = stackalloc Point[] {
            new(r.Left, r.Top), new(r.Right - 2, r.Top), new(r.Right - 2, r.Bottom - 2),
            new(r.Left, r.Bottom - 2), new(r.Left, r.Top)
        };
        for (int i = 0; i < 4; i++)
        {
            double progress = Progress(t, PenStart + i * Edge, Edge);
            if (progress == 0) break;
            Point from = corners[i], to = corners[i + 1], tip = Lerp(from, to, progress);
            uint ink = Tokens.Ink(243, 246, 249, (int)(220 * Math.Min(1, .25 + progress * 3)));
            c.Line(from, tip, 2, ink);
            if (!pencil || progress >= 1) continue;
            tip.Y += (int)(Math.Sin(t * 113) * 2);
            c.Line(tip, new Point(tip.X + 11, tip.Y - 13), 2, Tokens.Line);
            c.Line(new Point(tip.X + 11, tip.Y - 13), new Point(tip.X + 49, tip.Y - 52), 7, Tokens.Line);
        }
    }

    private static void Ghost(IStageSurface c, Rect r, double t)
    {
        double p = Progress(t, GhostStart, GhostDuration);
        if (p <= 0) return;
        int shift = (int)(-56 * (1 - EaseOut(p)));
        uint ghost = Tokens.Ink(210, 223, 245, (int)(48 * p));
        c.Fill(r.Left + 4, r.Top + 4 + shift, r.Width - 8, r.Height - 8, ghost);
        c.Fill(r.Left + 4, r.Top + 33 + shift, r.Width - 8, 1, Tokens.Ink(245, 247, 250, (int)(138 * p)));
        for (int i = 0; i < 3; i++)
            c.Fill(r.Right - 28 - 16 * i, r.Top + 16 + shift, 7, 5, Tokens.Line);
    }

    private static Point Lerp(Point a, Point b, double t) =>
        new(a.X + (int)((b.X - a.X) * t), a.Y + (int)((b.Y - a.Y) * t));
    private static double Progress(double t, double start, double duration) => Math.Clamp((t - start) / duration, 0, 1);
    private static double EaseOut(double p) => 1 - Math.Pow(1 - p, 3);
}
