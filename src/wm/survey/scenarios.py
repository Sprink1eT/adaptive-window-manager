"""调查用场景：复用 ``wm.arrange.bench`` 的基准语料，不复制 JSON。"""

from __future__ import annotations

import hashlib
import random
from pathlib import Path

from wm.arrange.bench import ScenarioSpec, load_scenarios
from wm.arrange.geom import rects_overlap
from wm.types import ArrangeWindowInput, Rect, WindowRole

MIN_WINDOWS = 2
MAX_WINDOWS = 5

ROLE_LABELS: dict[WindowRole, str] = {
    WindowRole.PRIMARY: "主角",
    WindowRole.COMPANION: "伴随",
    WindowRole.REFERENCE: "参考",
    WindowRole.AMBIENT: "背景",
    WindowRole.EXCLUDED: "固定",
}

# 进程名（小写、去 .exe）到友好名称
_FRIENDLY: dict[str, str] = {
    "msedge": "Edge 浏览器",
    "wechat": "微信",
    "antigravity": "Antigravity",
    "windowsterminal": "终端",
    "cloudmusic": "网易云音乐",
    "obsidian": "Obsidian",
    "ticktick": "滴答清单",
    "figma": "Figma",
    "blender": "Blender",
}


def friendly_name(app_id: str) -> str:
    """把 ``msedge.exe:docs`` 之类的应用标识转成界面上的友好名称。"""
    proc, _, site = app_id.partition(":")
    stem = proc.lower().removesuffix(".exe")
    base = _FRIENDLY.get(stem, stem or app_id)
    return f"{base} · {site}" if site else base


def window_label(win: ArrangeWindowInput) -> str:
    """窗口在画布上的标签：友好名称 + 角色。"""
    return f"{friendly_name(win.envelope.app_id)}（{ROLE_LABELS.get(win.role, '')}）"


def min_usable_width(win: ArrangeWindowInput) -> int:
    """最小可用宽度：包络第 0 档（不塌缩硬门槛）。"""
    return win.envelope.tiers[0].width if win.envelope.tiers else win.envelope.min_size[0]


def non_overlapping_initial_rects(spec: ScenarioSpec) -> dict[int, Rect]:
    """为调查画布生成互不重叠的初始窗口矩形。

    若原场景窗口已互不重叠，原样保留；否则固定/排除窗口保持原位，
    其余窗口在工作区内按网格平铺，避免一打开就满屏红框重叠。
    """
    windows = spec.request.windows
    has_overlap = any(
        rects_overlap(a.current_rect, b.current_rect)
        for i, a in enumerate(windows)
        for b in windows[i + 1 :]
    )
    if not has_overlap:
        return {w.hwnd: w.current_rect for w in windows}

    req = spec.request
    work = req.work_area
    margin = max(req.margin, 8)
    gap = max(req.gap, 8)
    locked = [w for w in windows if w.pinned or w.role is WindowRole.EXCLUDED]
    movable = [w for w in windows if not (w.pinned or w.role is WindowRole.EXCLUDED)]

    out: dict[int, Rect] = {w.hwnd: w.current_rect for w in locked}
    if not movable:
        return out

    # 计算避开固定窗口的可用区域（优先取固定窗口上方或右侧的大块矩形）
    avail_x = work.x + margin
    avail_y = work.y + margin
    avail_r = work.x + work.width - margin
    avail_b = work.y + work.height - margin
    for lw in locked:
        lr = lw.current_rect
        if lr.y - avail_y >= avail_b - (lr.y + lr.height):
            avail_b = min(avail_b, lr.y - gap)
        else:
            avail_y = max(avail_y, lr.y + lr.height + gap)

    avail_w = max(240, avail_r - avail_x)
    avail_h = max(180, avail_b - avail_y)

    n = len(movable)
    cols = 2 if n > 1 else 1
    rows = (n + cols - 1) // cols
    cell_w = ((avail_w - gap * (cols - 1)) // cols) // 8 * 8
    cell_h = ((avail_h - gap * (rows - 1)) // rows) // 8 * 8
    for idx, w in enumerate(movable):
        row, col = divmod(idx, cols)
        x = avail_x + col * (cell_w + gap)
        y = avail_y + row * (cell_h + gap)
        out[w.hwnd] = Rect(x, y, max(96, cell_w), max(96, cell_h))
    return out


def _seed(participant_id: str) -> int:
    """用 sha256 派生种子（内置 ``hash`` 每次进程不同，不能用）。"""
    return int.from_bytes(hashlib.sha256(participant_id.encode("utf-8")).digest()[:8], "big")


def select_scenarios(participant_id: str, directory: Path | None = None) -> list[ScenarioSpec]:
    """选出 2–5 个窗口的场景，并按参与者 id 确定性打乱（减少顺序效应）。"""
    specs = [
        s
        for s in load_scenarios(directory)
        if MIN_WINDOWS <= len(s.request.windows) <= MAX_WINDOWS and s.sequence is None
    ]
    random.Random(_seed(participant_id)).shuffle(specs)
    return specs
