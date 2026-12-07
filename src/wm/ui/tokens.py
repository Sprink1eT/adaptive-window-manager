"""设计令牌（Design Tokens）：整套界面的“单一事实来源”。

这里只放**数据**和几个不依赖 Qt、不读系统状态的**纯函数**（弹簧换算、容器色派生），
因此可以在任何平台直接单元测试。
界面里任何颜色 / 字号 / 间距 / 圆角 / 动效时长，都必须来自本文件，不要在控件代码里写字面量。

设计语言：Windows 11 **Fluent 2**（WinUI 3 同源），分三层：

1. 原始值（本文件）：``Palette``、``TYPE``、``SPACE``、``RADIUS``、``MOTION``……
2. 主题（``wm.ui.theme``）：按亮 / 暗 + 系统强调色，把令牌合成一个 ``Theme``。
3. 组件（``wm.ui.widgets``）和样式表（``wm.ui.qss``）：只消费 ``Theme``，不直接读注册表。

颜色统一写成 Qt 习惯的 ``#AARRGGBB``（透明度在前）；
写进样式表前用 ``wm.ui.theme.css`` 转成 ``rgba()``。
色值取自 WinUI 3 的 ``Common_themeresources``（亮 / 暗两套），命名也沿用 WinUI，方便对照官方文档。

v0.3 起叠加 **Material 3 Expressive** 的三样东西（见 ``docs/current/design-language.md`` 第 4 节）：
形状令牌 ``SHAPE``、弹簧令牌 ``SPRING_SPATIAL`` / ``SPRING_EFFECTS`` / ``SPRING_BOUNCY``、
强调色容器色对 ``derive_containers``。原有的 Fluent 2 令牌一个都没删。
"""

from __future__ import annotations

import colorsys
import math
from dataclasses import dataclass
from typing import Final

# --------------------------------------------------------------------------- 颜色


@dataclass(frozen=True)
class Palette:
    """一套主题的全部“中性色”和语义色（强调色另算，见 ``theme.AccentSet``）。"""

    name: str  # "light" / "dark"

    # 背景层级：window（Mica 底）< layer（内容层）< card（卡片）< flyout（浮出层）
    window: str  # 不支持 Mica 时的纯色后备；SolidBackgroundFillColorBase
    layer: str  # Mica 之上的内容层；LayerFillColorDefault
    card: str  # CardBackgroundFillColorDefault
    card_hover: str  # 卡片可点击时的悬停色
    card_stroke: str  # CardStrokeColorDefault
    flyout: str  # 提示卡片 / 菜单底色（近似 Acrylic 的不透明色）
    flyout_stroke: str
    shadow: str  # 阴影基色（只有 alpha 有意义）

    # 控件
    control: str  # ControlFillColorDefault（标准按钮底）
    control_hover: str
    control_pressed: str
    control_disabled: str
    control_stroke: str
    control_stroke_strong: str  # 复选框 / 开关关闭态描边
    control_alt: str  # 输入框底色（ControlAltFillColorSecondary）
    control_active: str  # 输入框获得焦点后的底色（ControlFillColorInputActive）
    subtle_hover: str  # 无底按钮 / 导航项悬停
    subtle_pressed: str
    divider: str

    # 文字
    text: str
    text_secondary: str
    text_tertiary: str
    text_disabled: str

    # 语义色：fg 用于文字 / 图标，bg 用于徽章和信息条底色
    success: str
    success_bg: str
    caution: str
    caution_bg: str
    critical: str
    critical_bg: str
    info_bg: str


LIGHT: Final = Palette(
    name="light",
    window="#FFF3F3F3",
    layer="#80FFFFFF",
    card="#B3FFFFFF",
    card_hover="#80F9F9F9",
    card_stroke="#0F000000",
    flyout="#FCF9F9F9",
    flyout_stroke="#26000000",
    shadow="#33000000",
    control="#B3FFFFFF",
    control_hover="#80F9F9F9",
    control_pressed="#4DF9F9F9",
    control_disabled="#4DF9F9F9",
    control_stroke="#0F000000",
    control_stroke_strong="#9C000000",
    control_alt="#80F9F9F9",
    control_active="#FFFFFFFF",
    subtle_hover="#09000000",
    subtle_pressed="#06000000",
    divider="#0F000000",
    text="#E4000000",
    text_secondary="#9E000000",
    text_tertiary="#72000000",
    text_disabled="#5C000000",
    success="#0F7B0F",
    success_bg="#FFDFF6DD",
    caution="#9D5D00",
    caution_bg="#FFFFF4CE",
    critical="#C42B1C",
    critical_bg="#FFFDE7E9",
    info_bg="#80F6F6F6",
)

DARK: Final = Palette(
    name="dark",
    window="#FF202020",
    layer="#4C3A3A3A",
    card="#0DFFFFFF",
    card_hover="#08FFFFFF",
    card_stroke="#19000000",
    flyout="#FC2C2C2C",
    flyout_stroke="#33000000",
    shadow="#66000000",
    control="#0FFFFFFF",
    control_hover="#15FFFFFF",
    control_pressed="#08FFFFFF",
    control_disabled="#0BFFFFFF",
    control_stroke="#12FFFFFF",
    control_stroke_strong="#8BFFFFFF",
    control_alt="#4D000000",
    control_active="#B31E1E1E",
    subtle_hover="#0FFFFFFF",
    subtle_pressed="#0AFFFFFF",
    divider="#15FFFFFF",
    text="#FFFFFFFF",
    text_secondary="#C5FFFFFF",
    text_tertiary="#87FFFFFF",
    text_disabled="#5DFFFFFF",
    success="#6CCB5F",
    success_bg="#FF393D1B",
    caution="#FCE100",
    caution_bg="#FF433519",
    critical="#FF99A4",
    critical_bg="#FF442726",
    info_bg="#08FFFFFF",
)

PALETTES: Final = {"light": LIGHT, "dark": DARK}

# --------------------------------------------------------------------------- 字体

# 西文用 Segoe UI Variable（Win11 自带），中文用微软雅黑 UI；缺失时 Qt 会自动回退。
FONT_FAMILIES: Final[tuple[str, ...]] = (
    "Segoe UI Variable Text",
    "Segoe UI",
    "Microsoft YaHei UI",
    "Noto Sans CJK SC",
    "WenQuanYi Zen Hei",
    "sans-serif",
)
# 数字 / 快捷键 / 路径用等宽字体
MONO_FAMILIES: Final[tuple[str, ...]] = ("Cascadia Mono", "Consolas", "monospace")


@dataclass(frozen=True)
class TypeStyle:
    """一个字体样式：字号和行高单位都是逻辑像素（px），weight 用 CSS 数值。"""

    size: int
    line: int
    weight: int


# 字阶沿用 Windows 官方 Type ramp（Caption / Body / Subtitle / Title…）
TYPE: Final = {
    "caption": TypeStyle(12, 16, 400),
    "body": TypeStyle(14, 20, 400),
    "body_strong": TypeStyle(14, 20, 600),
    "body_large": TypeStyle(18, 24, 400),
    "subtitle": TypeStyle(20, 28, 600),
    "title": TypeStyle(28, 36, 600),
    "display": TypeStyle(40, 52, 600),
}

# --------------------------------------------------------------------------- 间距 / 尺寸 / 圆角

# 4 px 栅格
SPACE: Final = {"xxs": 2, "xs": 4, "sm": 8, "md": 12, "lg": 16, "xl": 24, "xxl": 32}

RADIUS: Final = {
    "control": 4,  # 按钮、输入框、复选框
    "card": 8,  # 设置卡片、信息条
    "flyout": 8,  # 浮出层、提示卡片、菜单（Win11 的 OverlayCornerRadius）
    "window": 8,  # Win11 顶层窗口（由系统绘制，这里仅供自绘窗口参考）
}
# 胶囊形（徽章、开关）：圆角 = 高度的一半，这里给一个足够大的值
RADIUS_PILL: Final = 999

# M3 Expressive 的形状阶梯：圆角随控件尺寸变大，胶囊用 full。
# 变形规则（由 ``motion.Spring`` 驱动半径）：按下 → sm；悬停 → 当前值 + 4；选中 ↔ 胶囊互换。
SHAPE: Final = {
    "xs": 4,  # 键帽、徽章
    "sm": 8,  # 输入框、小按钮
    "md": 12,  # 卡片
    "lg": 16,  # Flyout、对话框
    "xl": 28,  # 大面板、边缘菜单
    "full": 999,  # 胶囊（隐藏条、Toast、按钮）
}
SHAPE_HOVER_BUMP: Final = 4  # 悬停时圆角加大的量

SIZE: Final = {
    "control_h": 32,  # 按钮 / 输入框 / 下拉框高度
    "control_h_compact": 28,
    "icon": 16,  # 控件里的图标
    "icon_card": 20,  # 设置卡片左侧图标
    "nav_item_h": 40,
    "nav_width": 220,
    "nav_width_compact": 56,
    "setting_card_h": 64,  # 设置卡片最小高度
    "page_margin_x": 36,
    "page_max_width": 960,
    "toggle_w": 40,
    "toggle_h": 20,
    "stroke": 1,
    "focus_stroke": 2,
    "stack_preview_w": 240,
    "stack_preview_h": 135,
}

# --------------------------------------------------------------------------- 动效

MOTION: Final = {
    "faster": 83,  # 悬停 / 按下的颜色变化
    "fast": 167,  # 开关滑块、导航指示条
    "normal": 250,  # 卡片淡入 / 滑入
    "slow": 400,  # 浮层出现 / 页面切换
    "stagger": 24,  # 多元素错峰：相邻两个元素的启动间隔
    "stagger_cap": 120,  # 错峰总延迟上限（元素再多，最后一个也不会晚于此）
    "ghost": 200,  # 窗口轨迹幻影：从旧矩形走到新矩形
    "ghost_hold": 120,  # 幻影到位后停留再淡出
    "stack_preview_delay": 250,  # 悬停确认，关闭系统动画后仍保留
}
# 三次贝塞尔：(x1, y1, x2, y2)
EASING: Final = {
    "decelerate": (0.0, 0.0, 0.0, 1.0),  # Fluent 的 FastInvoke：元素进入屏幕
    "accelerate": (0.9, 0.1, 1.0, 0.2),  # 元素离开屏幕
    "standard": (0.8, 0.0, 0.2, 1.0),  # 位置 / 大小变化（一次性、不会被打断）
    "emphasized_decel": (0.05, 0.7, 0.1, 1.0),  # Material 3 强调减速：Toast / 胶囊进场
    "emphasized_accel": (0.3, 0.0, 0.8, 0.15),  # Material 3 强调加速：快速退场
    "exit": (1.0, 0.0, 1.0, 1.0),  # Windows 官方 Slow-Out-Fast-In：退场
}

# 弹簧：(刚度 stiffness, 阻尼 damping, 质量 mass)。
# 由“响应时间 response”和“阻尼比 ζ”换算：k = (2π/response)², c = 4πζ/response, m = 1。
SPRING: Final = {
    "snappy": (632.0, 42.7, 1.0),  # response 0.25 s, ζ 0.85（轻微过冲）：跟随目标、微调
    "smooth": (439.0, 41.9, 1.0),  # response 0.30 s, ζ 1.0（无过冲）：矩形插值、幻影
    "gentle": (247.0, 31.4, 1.0),  # response 0.40 s, ζ 1.0：整页级切换
}
SPRING_REST: Final = (0.5, 5.0)  # 判定静止：位置误差 < 0.5 px 且速度 < 5 px/s
# 位移距离（逻辑像素）与缩放起点
OFFSET: Final = {"enter": 8, "toast": 12, "exit": 4, "stack_lift": 6}
SCALE_ENTER: Final = 0.96
SCALE_STACK_LIFT: Final = 1.01


def _spring(stiffness: float, zeta: float) -> tuple[float, float, float]:
    """``(刚度, 阻尼比)`` → ``SPRING`` 用的 ``(刚度, 阻尼, 质量)``；质量固定为 1。

    M3 Expressive 的弹簧表给的是“刚度 / 阻尼比”，我们自己的 ``motion.Spring`` 用的是
    “刚度 / 阻尼 / 质量”，所以在这里换算一次（c = 2ζ√(k·m)），别处不要再手算。
    """
    return (stiffness, 2.0 * zeta * math.sqrt(stiffness), 1.0)


# M3 Expressive 的两类弹簧。规则：位置 / 尺寸一律走空间弹簧，透明度 / 颜色走效果弹簧。
SPRING_SPATIAL: Final = {
    "fast": _spring(1400.0, 0.9),  # 小控件位移、按钮形变
    "default": _spring(700.0, 0.9),  # 边缘菜单飞出、卡片移动
    "slow": _spring(300.0, 0.9),  # 整页、大面板、网格飞入
}
SPRING_EFFECTS: Final = {
    "fast": _spring(3800.0, 1.0),  # 透明度、颜色、高光扫过（不过冲）
    "default": _spring(1600.0, 1.0),
    "slow": _spring(800.0, 1.0),
}
# 需要“明显弹性”的场景（飞出、吸附）：阻尼比取 0.6–0.75，刚度沿用空间弹簧的 default。
SPRING_BOUNCY: Final = {
    "soft": _spring(700.0, 0.75),
    "strong": _spring(700.0, 0.6),
}

# --------------------------------------------------------------------------- 强调色容器色对


@dataclass(frozen=True)
class ContainerPair:
    """强调色的容器色对：容器底色 + 压在上面的文字 / 图标色。"""

    container: str
    on_container: str


def _hls(color: str) -> tuple[float, float, float]:
    """``#RRGGBB`` / ``#AARRGGBB`` → ``(色相, 亮度, 饱和度)``，各 0–1。"""
    digits = color.lstrip("#")
    if len(digits) == 8:  # Qt 写法是透明度在前
        digits = digits[2:]
    if len(digits) != 6:
        raise ValueError(f"无法解析颜色：{color!r}")
    r, g, b = (int(digits[i : i + 2], 16) / 255 for i in (0, 2, 4))
    return colorsys.rgb_to_hls(r, g, b)


def _hex(hue: float, lightness: float, saturation: float) -> str:
    r, g, b = colorsys.hls_to_rgb(hue, lightness, saturation)
    return "#" + "".join(f"{round(min(1.0, max(0.0, c)) * 255):02X}" for c in (r, g, b))


def derive_containers(accent: str, dark: bool) -> ContainerPair:
    """由强调色派生容器色对（用于胶囊、选中项、Toast 底）。

    做法照 M3 的色调对：亮色主题用“很淡的强调色底 + 深色字”，暗色主题反过来。
    饱和度按固定比例收一点，免得系统强调色选成高饱和色时容器刺眼。
    纯函数：只做颜色换算，不读系统状态，所以能在任何平台直接测试。
    """
    hue, _lightness, saturation = _hls(accent)
    if dark:
        return ContainerPair(_hex(hue, 0.28, saturation * 0.55), _hex(hue, 0.92, saturation * 0.40))
    return ContainerPair(_hex(hue, 0.90, saturation * 0.60), _hex(hue, 0.15, saturation))


# --------------------------------------------------------------------------- 阴影

# (模糊半径, 竖直偏移, 不透明度系数)；系数乘以 Palette.shadow 的 alpha
ELEVATION: Final = {
    "flyout": (24, 8, 1.0),  # 提示卡片、菜单
    "card": (4, 1, 0.5),  # 备用：需要轻微浮起的卡片
}

# 强调色缺省值：Windows 默认蓝
DEFAULT_ACCENT: Final = "#0078D4"
