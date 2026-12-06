"""快照/样本共用的归一化矩形几何（纯函数）。"""

from __future__ import annotations

from collections.abc import Sequence

NRect = tuple[float, float, float, float]


def nrect_iou(a: NRect, b: NRect) -> float:
    """两个归一化矩形的交并比。"""
    ix = max(0.0, min(a[0] + a[2], b[0] + b[2]) - max(a[0], b[0]))
    iy = max(0.0, min(a[1] + a[3], b[1] + b[3]) - max(a[1], b[1]))
    inter = ix * iy
    union = a[2] * a[3] + b[2] * b[3] - inter
    return inter / union if union > 0 else 0.0


def layout_similarity(a: Sequence[tuple[str, NRect]], b: Sequence[tuple[str, NRect]]) -> float:
    """两个布局的平均 IoU：按 app_id 配对（同 app 多窗口时按矩形排序后逐一配对）。

    应用集合不同返回 0；空布局返回 0。
    """
    if len(a) != len(b) or not a:
        return 0.0
    sa = sorted(a)
    sb = sorted(b)
    if [x[0] for x in sa] != [x[0] for x in sb]:
        return 0.0
    return sum(nrect_iou(x[1], y[1]) for x, y in zip(sa, sb, strict=True)) / len(sa)
