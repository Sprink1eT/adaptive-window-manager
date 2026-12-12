namespace WinUIStage;

internal enum DockSide { Edge, Right, Left }

// 摆位规则的纯函数输入：尺寸与间距均由调用方按 tokens.json 逻辑值乘 DPI 换算成物理像素后传入，
// 函数本身不读文件、不调 Win32，可独立表驱动测试。
internal sealed record DockPlaceInput(
    int Mode, // 0=屏幕边缘，1=分组旁
    Rect? Target, string? Unavailable,
    Rect Work, int RowCount,
    int CapsuleW, int CapsuleH, int PanelW, int PanelH,
    int PreviewW, int PreviewH, int Gap, int PreviewGap);

internal sealed record DockPlacementResult(DockSide Side, string Reason, Rect Capsule, Rect Panel, Rect Preview);

internal static class DockPlacement
{
    internal static DockPlacementResult Compute(DockPlaceInput i)
    {
        var edge = EdgeRects(i, "屏幕边缘模式");
        if (i.Mode == 0) return edge;
        if (i.Unavailable is not null || i.Target is not { } target)
            return EdgeRects(i, i.Unavailable ?? "无目标");
        int centerY = (target.Top + target.Bottom) / 2;
        // 右侧优先：胶囊左缘离开目标右边框 Gap，面板自胶囊左缘向右展开。
        int rightLeft = target.Right + i.Gap;
        if (rightLeft + i.PanelW <= i.Work.Right)
        {
            var capsule = new Rect(rightLeft, ClampTop(centerY - i.CapsuleH / 2, i.CapsuleH, i.Work),
                rightLeft + i.CapsuleW, ClampTop(centerY - i.CapsuleH / 2, i.CapsuleH, i.Work) + i.CapsuleH);
            var panel = new Rect(rightLeft, ClampTop(centerY - i.PanelH / 2, i.PanelH, i.Work),
                rightLeft + i.PanelW, ClampTop(centerY - i.PanelH / 2, i.PanelH, i.Work) + i.PanelH);
            int prevLeft = panel.Right + i.PreviewGap;
            if (prevLeft + i.PreviewW > i.Work.Right) prevLeft = i.Work.Right - i.PreviewW;
            prevLeft = Math.Max(i.Work.Left, prevLeft);
            var preview = new Rect(prevLeft, ClampTop(panel.Top, i.PreviewH, i.Work),
                prevLeft + i.PreviewW, ClampTop(panel.Top, i.PreviewH, i.Work) + i.PreviewH);
            return new(DockSide.Right, "右侧有空间", capsule, panel, preview);
        }
        // 左侧镜像：胶囊右缘离开目标左边框 Gap，面板与预览向左展开。
        int leftRight = target.Left - i.Gap;
        if (leftRight - i.PanelW >= i.Work.Left)
        {
            var capsule = new Rect(leftRight - i.CapsuleW, ClampTop(centerY - i.CapsuleH / 2, i.CapsuleH, i.Work),
                leftRight, ClampTop(centerY - i.CapsuleH / 2, i.CapsuleH, i.Work) + i.CapsuleH);
            var panel = new Rect(leftRight - i.PanelW, ClampTop(centerY - i.PanelH / 2, i.PanelH, i.Work),
                leftRight, ClampTop(centerY - i.PanelH / 2, i.PanelH, i.Work) + i.PanelH);
            int prevLeft = panel.Left - i.PreviewGap - i.PreviewW;
            prevLeft = Math.Max(i.Work.Left, prevLeft);
            var preview = new Rect(prevLeft, ClampTop(panel.Top, i.PreviewH, i.Work),
                prevLeft + i.PreviewW, ClampTop(panel.Top, i.PreviewH, i.Work) + i.PreviewH);
            return new(DockSide.Left, "右侧放不下，翻到左侧", capsule, panel, preview);
        }
        return EdgeRects(i, "两侧放不下");
    }

    private static int ClampTop(int desired, int height, Rect work) =>
        height >= work.Height ? work.Top : Math.Clamp(desired, work.Top, work.Bottom - height);

    // 退回屏幕边缘时与原摆法逐像素一致：右缘贴工作区右缘、垂直居中，预览在面板左侧。
    private static DockPlacementResult EdgeRects(DockPlaceInput i, string reason)
    {
        var work = i.Work;
        int capTop = work.Top + work.Height / 2 - i.CapsuleH / 2;
        int panelTop = work.Top + work.Height / 2 - i.PanelH / 2;
        var capsule = new Rect(work.Right - i.CapsuleW, capTop, work.Right, capTop + i.CapsuleH);
        var panel = new Rect(work.Right - i.PanelW, panelTop, work.Right, panelTop + i.PanelH);
        int prevLeft = Math.Max(work.Left, panel.Left - i.PreviewGap - i.PreviewW);
        var preview = new Rect(prevLeft, ClampTop(panel.Top, i.PreviewH, work),
            prevLeft + i.PreviewW, ClampTop(panel.Top, i.PreviewH, work) + i.PreviewH);
        return new(DockSide.Edge, reason, capsule, panel, preview);
    }
}
