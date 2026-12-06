"""调查用场景：复用 ``wm.arrange.bench`` 的基准语料，不复制 JSON。"""

from __future__ import annotations

import hashlib
import random
from pathlib import Path

from wm.arrange.bench import ScenarioSpec, load_scenarios
from wm.types import ArrangeWindowInput, WindowRole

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
