using System.Runtime.InteropServices;

namespace WinUIStage;

internal readonly record struct Node(int Type, int Depth, bool Visible, Rect Box);

internal static unsafe class StructureReader
{
    [DllImport("ole32")] private static extern int CoInitializeEx(nint reserved, uint model);
    [DllImport("ole32")] private static extern void CoUninitialize();
    [DllImport("ole32")] private static extern int CoCreateInstance(in Guid cls, nint outer, uint context,
        in Guid iid, out nint result);

    // Windows SDK 22621 UIAutomationClient.h，x64 COM 槽含 IUnknown 的前三个方法。
    private static void Check(int hr)
    {
        if (hr < 0) throw new InvalidOperationException("UIA unavailable");
    }

    private static T Property<T>(nint instance, int slot) where T : unmanaged
    {
        T value = default;
        var read = (delegate* unmanaged[Stdcall]<nint, void*, int>)(*(nint**)instance)[slot];
        Check(read(instance, &value));
        return value;
    }

    private static nint Resolve(nint instance, int slot, nint argument)
    {
        nint child = 0;
        var read = (delegate* unmanaged[Stdcall]<nint, nint, nint*, int>)(*(nint**)instance)[slot];
        Check(read(instance, argument, &child));
        return child;
    }

    internal static List<Node> Read(Target target)
    {
        Check(CoInitializeEx(0, 0));
        nint automation = 0, root = 0, walker = 0;
        try
        {
            Check(CoCreateInstance(new("ff48dba4-60ef-4201-aa87-54103eef594e"), 0, 1,
                new("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"), out automation));
            if (!target.Verified || target.Protected) return [];
            root = Resolve(automation, 6, target.Handle);
            if (root == 0) return [];
            walker = Property<nint>(automation, 14);
            if (walker == 0) return [];
            List<Node> nodes = [];
            Walk(target, walker, root, 0, 3, nodes);
            if (nodes.Count > 1 && Columns(nodes) == null && nodes.Any(n => n.Depth == 2))
            {
                nodes.Clear();
                Walk(target, walker, root, 0, 5, nodes);
            }
            return nodes;
        }
        finally
        {
            if (walker != 0) Marshal.Release(walker);
            if (root != 0) Marshal.Release(root);
            if (automation != 0) Marshal.Release(automation);
            CoUninitialize();
        }
    }

    private static void Walk(Target target, nint walker, nint element, int depth, int limit, List<Node> nodes)
    {
        if (!target.Live || target.Protected || nodes.Count >= 96) throw new InvalidOperationException();
        nodes.Add(new(Property<int>(element, 21), depth, Property<int>(element, 38) == 0, Property<Rect>(element, 43)));
        if (depth + 1 >= limit) return;
        nint child = Resolve(walker, 4, element);
        while (child != 0)
        {
            nint next;
            try
            {
                Walk(target, walker, child, depth + 1, limit, nodes);
                next = Resolve(walker, 6, child);
            }
            finally { Marshal.Release(child); }
            child = next;
        }
    }

    internal static int? Columns(List<Node> nodes)
    {
        if (nodes.Count == 0) return null;
        var root = nodes[0].Box;
        // 仅接纳同层、横向不重叠且覆盖主体的高栏。工具条和碎片不能证明单栏。
        var levels = nodes.Where(n => n.Depth > 0 && n.Visible && n.Box.Height > root.Height * .55 &&
            n.Box.Width > root.Width * .07 && n.Box.Left >= root.Left && n.Box.Right <= root.Right)
            .GroupBy(n => n.Depth);
        int? count = null;
        foreach (var level in levels)
        {
            var boxes = level.Select(n => n.Box).Distinct().OrderBy(b => b.Left).ToArray();
            if (boxes.Length is not (2 or 3) || boxes.Sum(b => b.Width) < root.Width * .78) continue;
            if (boxes.Zip(boxes.Skip(1)).Any(pair => pair.First.Right > pair.Second.Left)) continue;
            if (count != null && count != boxes.Length) return null;
            count = boxes.Length;
        }
        return count;
    }
}
