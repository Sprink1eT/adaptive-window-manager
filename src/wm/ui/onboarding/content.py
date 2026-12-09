"""引导四张卡的文案与数据（面向小白，不写开发术语）。

标题 / 说明 / Demo 的无障碍描述都集中在这里：改措辞只动这一个文件。
快捷键只记“动作名”，真正的组合键由窗口在显示时从 ``Settings.hotkeys`` 读取。
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Final


@dataclass(frozen=True)
class CardContent:
    kind: str  # 对应 ``timeline.FRAME_FUNCS`` 的 Demo 种类
    title: str  # 一句话标题
    description: str  # 一句话说明
    keys: tuple[tuple[str, str], ...]  # (动作名, 键帽旁的说明)，动作名同 ``Settings.hotkeys``
    demo_name: str  # Demo 区域的无障碍名称
    demo_description: str  # 用自然语言描述动画正在演示什么


CARDS: Final[tuple[CardContent, ...]] = (
    CardContent(
        kind="fit",
        title="一键让窗口刚好装下内容",
        description="按下快捷键，当前窗口会缩到刚好装下内容的大小，不再浪费桌面空间。",
        keys=(("fit", "一键适配"),),
        demo_name="一键适配演示动画",
        demo_description=(
            "一个铺满屏幕的窗口，在按下快捷键后收拢成刚好装下内容的大小，"
            "随后屏幕右下角弹出提示，告诉你窗口缩小了多少。"
        ),
    ),
    CardContent(
        kind="arrange",
        title="多个窗口，一键整齐排好",
        description="桌面上窗口太乱？按下快捷键，几个窗口会自动排成整齐的格子。",
        keys=(("arrange", "整理桌面"),),
        demo_name="多窗口排布演示动画",
        demo_description="四个互相重叠的杂乱窗口带着一点弹性，依次归位，排成整齐的两行两列。",
    ),
    CardContent(
        kind="stack",
        title="叠在一起的窗口，轻松切换",
        description="把窗口叠在一起更省地方，按快捷键像翻卡片一样轮流切换。",
        keys=(("cycle_stack", "下一个"), ("cycle_stack_back", "上一个")),
        demo_name="叠放切换演示动画",
        demo_description=(
            "四个窗口叠成一摞，每按一次快捷键，最前面的窗口飞到最后，"
            "下一个窗口来到最前并高亮，底部的小圆点同步指示当前位置。"
        ),
    ),
    CardContent(
        kind="edge",
        title="边缘小条，改错了随时撤销",
        description="点一下屏幕边缘的小条就能展开菜单；任何改动都能撤销，窗口一定回到原来的样子。",
        keys=(("toggle_capsule", "显示或隐藏小条"), ("undo", "撤销上一步")),
        demo_name="边缘小条与撤销演示动画",
        demo_description=(
            "鼠标点击屏幕右侧边缘的小条，小条闪过一道高光，菜单带着弹性飞出；"
            "点击其中的“撤销”后，被缩小的窗口恢复成原来的大小和位置。"
        ),
    ),
)

# 窗口里的固定文案
WINDOW_TITLE: Final = "使用引导"
BTN_SKIP: Final = "跳过"
BTN_BACK: Final = "上一步"
BTN_NEXT: Final = "下一步"
BTN_START: Final = "开始使用"
KEYS_CAPTION: Final = "快捷键"
CARD_COUNT: Final = len(CARDS)


def step_text(index: int) -> str:
    """``第 2 步，共 4 步``（进度文字，同时给读屏器用）。"""
    return f"第 {index + 1} 步，共 {CARD_COUNT} 步"


def dot_name(index: int) -> str:
    """底部圆点的无障碍名称：``第 2 步：多个窗口，一键整齐排好``。"""
    return f"第 {index + 1} 步：{CARDS[index].title}"
