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
