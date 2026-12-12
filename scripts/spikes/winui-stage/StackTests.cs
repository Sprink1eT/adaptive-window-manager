namespace WinUIStage;

internal static class StackTests
{
    private static void Check(bool ok, string name)
    {
        if (!ok) throw new InvalidOperationException(name);
    }

    internal static void Geometry(string folder)
    {
        using var doc = System.Text.Json.JsonDocument.Parse(File.ReadAllBytes(Path.Combine(folder, "tokens.json")));
        var group = new StackGroup(["A", "B", "C", "D"]);
        var style = new AppearanceSettings();
        var work = new Rect(0, 0, 2560, 1392);
        foreach (uint dpi in new uint[] { 96, 120, 144 })
        {
            var t = new DockTokens(doc.RootElement, dpi);
            var c = new StackController(group, style, t.Notch);
            var view = new DockView(t, c, style, null!);
            var small = view.Bounds(work, 0);
            var panel = view.Bounds(work, 1);
            Check(small.Width == dpi * 40 / 96 && small.Height == dpi * 64 / 96, "capsule");
            Check(panel.Width == dpi * 208 / 96 && panel.Height == dpi * 192 / 96, "expanded");
            Check(panel.Right == work.Right && panel.Bottom + panel.Top == work.Bottom, "anchor");
            for (int i = 0; i < 4; i++)
                Check(view.RowAt(t.Px(30 + i * 44)) == group.Members[i], "hit");
        }
        Placement(doc.RootElement);
    }

    internal static void Placement(System.Text.Json.JsonElement root)
    {
        var group = new StackGroup(["A", "B", "C", "D"]);
        var style = new AppearanceSettings();
        var view = new DockView(new DockTokens(root, 96), new StackController(group, style, 120), style, null!);
        var work = new Rect(0, 0, 2560, 1392);
        DockPlaceInput Input(uint dpi, Rect? target, string? unavailable, int mode)
        {
            var t = new DockTokens(root, dpi);
            return new(mode, target, unavailable, work, 4,
                t.Px(t.SmallW), t.Px(t.SmallH), t.Width, t.Px(2 * t.Pad + 4 * t.Row),
                t.PreviewWidth, t.PreviewHeight, t.PreviewGap, t.PreviewGap);
        }
        var edgeCapsule = new Rect(2520, 664, 2560, 728);
        var edgePanel = new Rect(2352, 600, 2560, 792);
        var edgePreview = new Rect(2044, 600, 2344, 780);
        var cases = new (string Name, DockPlaceInput Case, DockSide Side, Rect Capsule, Rect Panel, Rect Preview, string Reason)[]
        {
            ("right-space", Input(96, new(600, 300, 1500, 900), null, 1), DockSide.Right,
                new(1508, 568, 1548, 632), new(1508, 504, 1716, 696), new(1724, 504, 2024, 684), "右侧有空间"),
            ("flip-left", Input(96, new(1500, 300, 2400, 900), null, 1), DockSide.Left,
                new(1452, 568, 1492, 632), new(1284, 504, 1492, 696), new(976, 504, 1276, 684), "翻到左侧"),
            ("both-no-fit-edge", Input(96, new(100, 300, 2460, 900), null, 1), DockSide.Edge,
                edgeCapsule, edgePanel, edgePreview, "两侧放不下"),
            ("maximized-edge", Input(96, new(600, 300, 1500, 900), "目标已最大化", 1), DockSide.Edge,
                edgeCapsule, edgePanel, edgePreview, "最大化"),
            ("no-target-edge", Input(96, null, "无目标", 1), DockSide.Edge,
                edgeCapsule, edgePanel, edgePreview, "无目标"),
            ("edge-mode", Input(96, new(600, 300, 1500, 900), null, 0), DockSide.Edge,
                edgeCapsule, edgePanel, edgePreview, "屏幕边缘模式"),
            ("clamp-top", Input(96, new(600, 0, 1500, 40), null, 1), DockSide.Right,
                new(1508, 0, 1548, 64), new(1508, 0, 1716, 192), new(1724, 0, 2024, 180), "右侧有空间"),
            ("clamp-bottom", Input(96, new(600, 1352, 1500, 1392), null, 1), DockSide.Right,
                new(1508, 1328, 1548, 1392), new(1508, 1200, 1716, 1392), new(1724, 1200, 2024, 1380), "右侧有空间"),
            ("dpi125-right", Input(120, new(600, 300, 1500, 900), null, 1), DockSide.Right,
                new(1510, 560, 1560, 640), new(1510, 480, 1770, 720), new(1780, 480, 2155, 705), "右侧有空间"),
            ("dpi150-right", Input(144, new(600, 300, 1500, 900), null, 1), DockSide.Right,
                new(1512, 552, 1572, 648), new(1512, 456, 1824, 744), new(1836, 456, 2286, 726), "右侧有空间"),
        };
        foreach (var c in cases)
        {
            var r = DockPlacement.Compute(c.Case);
            Check(r.Side == c.Side && r.Capsule == c.Capsule && r.Panel == c.Panel && r.Preview == c.Preview
                && r.Reason.Contains(c.Reason), c.Name);
        }
        var right = DockPlacement.Compute(cases[0].Case);
        Check(view.Bounds(right, 0) == right.Capsule && view.Bounds(right, 1) == right.Panel
            && view.Bounds(right, .5).Left == right.Capsule.Left, "lerp-right");
        var left = DockPlacement.Compute(cases[1].Case);
        Check(view.Bounds(left, .5).Right == left.Capsule.Right, "lerp-left");
    }

    internal static void Run()
    {
        var group = new StackGroup(["A","B","C","D"]);
        var settings = new AppearanceSettings();
        var c = new StackController(group, settings, 120);
        bool Activate(Intent? next, string id) => next is { } i && i.Id == id && c.Confirm(i, id);
        Check(c.Wheel(-60) == null && group.Current == "A", "half");
        Check(Activate(c.Wheel(-60), "B") && Activate(c.Wheel(120), "A"), "wheel");
        var fixture = new Target(100, 200, "AWMFixtureTarget", 1);
        Check(!fixture.Matches(fixture with { Pid = 201 }) && !fixture.Matches(fixture with { Born = 2 }), "reuse");
        var old = c.Click("B")!.Value;
        c.Remove("C");
        Check(!c.Confirm(old, "B") && group.Current == "A", "stale group");
        int calls = 0;
        bool Fail() { calls++; return false; }
        Check(!DockPreview.TryLive(true, Fail) && calls == 0, "privacy zero");
        Check(!DockPreview.TryLive(false, Fail) && calls == 1 && group.Current == "A", "fallback B");
        Check(Activate(c.Click("D"), "D") && !c.Confirm(old, "B") && group.Current == "D", "late");
        Check(Activate(c.Wheel(-120), "A"), "wrap");
        var b = c.Wheel(-120)!.Value;
        Check(!c.Confirm(b, "A") && group.Current == "A", "refused");
        Check(c.Wheel(-60) == null, "denied no retry");
        c.Remove("B");
        Check(!c.Valid(b) && !c.Confirm(b, "B"), "destroyed");
        settings.Wheel = false;
        Check(c.Wheel(-120) == null, "disabled");
        c.Hover(true, "A", 1);
        c.Hover(false, null, 2);
        c.Hover(true, "D", 3);
        Check(c.Inside && c.Hovered == "D" && c.Changed == 3, "reenter");
        c.Remove("D");
        Check(AnalysisDemo.Read(() => { Thread.Sleep(100); return []; }, 5, out var late) == "timeout"
            && late.Count == 0, "timeout");
        List<Node> nodes = [new(50032, 0, true, new(0,0,900,600))];
        Check(StructureReader.Columns(nodes) == null, "unknown");
        nodes.Add(new(50033, 1, true, new(0,0,300,600)));
        nodes.Add(new(50033, 1, true, new(300,0,900,600)));
        Check(StructureReader.Columns(nodes) == 2, "two");
        Check(c.Hovered == null && group.Members.Count == 1, "hide");
    }
}
