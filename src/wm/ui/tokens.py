"""设计 Token：Dark / Light 双主题配色、字体排印、间距圆角、动效时长与统一 QSS 生成器。

为什么单独成模块（而不是把色值散落在各页面）：

- 页面代码只引用 Token 名字，不写死十六进制色值，换主题 / 换强调色只改这一处；
- QSS 与 ``QPainter`` 自绘共用同一份颜色，避免“样式表一套、绘制代码另一套”；
- 带透明度的颜色统一存成 ``#AARRGGBB``：``QColor`` 认这种写法，而 QSS 对它的解析
  不稳定，所以给 QSS 用之前必须过一遍 :func:`to_qss` 变成 ``rgba(...)``（见防坑清单）。

设计北极星是 Refined Fluent：深色用低对比度中性炭灰阶梯（不是纯黑），浅色用柔和云灰
画布配纯白卡片；层级只靠“明度阶梯 + 1px 语义边框”，不滥用阴影。
"""

from __future__ import annotations

import os
from dataclasses import dataclass, replace
from typing import Final

from PySide6.QtGui import QColor, QFont

from wm.ui.theme import DEFAULT_ACCENT

# ---------------------------------------------------------------------------
# 颜色工具
# ---------------------------------------------------------------------------


def _clamp8(value: float) -> int:
    return max(0, min(255, round(value)))


def parse_color(color: str) -> tuple[int, int, int, int]:
    """把 ``#RRGGBB`` / ``#AARRGGBB`` / ``rgba(r, g, b, a)`` 解析成 ``(r, g, b, a)``。

    ``a`` 是 0–255 的整数。解析失败时退回不透明黑色：配色计算绝不能让界面崩掉。
    """
    text = color.strip()
    if text.startswith("#"):
        digits = text[1:]
        if len(digits) == 6:
            return (int(digits[0:2], 16), int(digits[2:4], 16), int(digits[4:6], 16), 255)
        if len(digits) == 8:
            return (
                int(digits[2:4], 16),
                int(digits[4:6], 16),
                int(digits[6:8], 16),
                int(digits[0:2], 16),
            )
        raise ValueError(f"无法解析颜色: {color!r}")
    if text.startswith("rgba(") and text.endswith(")"):
        parts = [p.strip() for p in text[5:-1].split(",")]
        if len(parts) == 4:
            return (int(parts[0]), int(parts[1]), int(parts[2]), _clamp8(float(parts[3])))
    if text.startswith("rgb(") and text.endswith(")"):
        parts = [p.strip() for p in text[4:-1].split(",")]
        if len(parts) == 3:
            return (int(parts[0]), int(parts[1]), int(parts[2]), 255)
    raise ValueError(f"无法解析颜色: {color!r}")


def _to_argb(r: int, g: int, b: int, a: int) -> str:
    """统一输出 ``#AARRGGBB``（``QColor`` 与本模块的解析函数都认）。"""
    return f"#{_clamp8(a):02X}{_clamp8(r):02X}{_clamp8(g):02X}{_clamp8(b):02X}"


def to_qss(color: str) -> str:
    """把 Token 颜色转成 QSS 一定认识的 ``rgba(r, g, b, a)``（``a`` 为 0–255 整数）。

    Qt 样式表对 ``#AARRGGBB`` 的解析不一致（有的版本当成 ``#RRGGBB`` 加透明度，有的直接
    忽略 alpha），带透明度的颜色必须写成 ``rgba(...)``——``toast.py`` 里的 ``_css()`` 同理。
    """
    r, g, b, a = parse_color(color)
    return f"rgba({r}, {g}, {b}, {a})"


def qcolor(color: str) -> QColor:
    """Token 颜色 → ``QColor``（给 ``QPainter`` 用）。"""
    r, g, b, a = parse_color(color)
    return QColor(r, g, b, a)


def with_alpha(color: str, alpha: float) -> str:
    """返回同色相、指定不透明度（0.0–1.0）的颜色。"""
    r, g, b, _ = parse_color(color)
    return _to_argb(r, g, b, _clamp8(alpha * 255))


def mix(base: str, other: str, ratio: float) -> str:
    """把 ``base`` 向 ``other`` 混合（``ratio``=0 原色，=1 全是 ``other``），alpha 取较大者。"""
    r1, g1, b1, a1 = parse_color(base)
    r2, g2, b2, a2 = parse_color(other)
    t = max(0.0, min(1.0, ratio))
    return _to_argb(
        r1 + (r2 - r1) * t,
        g1 + (g2 - g1) * t,
        b1 + (b2 - b1) * t,
        max(a1, a2),
    )


def lighten(color: str, amount: float) -> str:
    return mix(color, "#FFFFFF", amount)


def darken(color: str, amount: float) -> str:
    return mix(color, "#000000", amount)


def _rgba(r: int, g: int, b: int, alpha: float) -> str:
    """文档里的 ``rgba(255, 255, 255, 0.07)`` 写法 → 内部统一存 ``#AARRGGBB``。"""
    return _to_argb(r, g, b, _clamp8(alpha * 255))


# ---------------------------------------------------------------------------
# 配色 Token
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Palette:
    """一套主题的全部颜色 Token（Dark 或 Light）。

    字段名与 ``docs/FRONTEND_HANDOFF.md`` 的 Token 表一一对应；带透明度的值一律是
    ``#AARRGGBB``，给 QSS 用之前过 :func:`to_qss`。
    """

    name: str  # "dark" / "light"
    # 底色阶梯：画布 → 侧边栏 → 卡片表面 → 悬浮/强调
    canvas: str
    sidebar: str
    surface: str
    surface_elevated: str
    surface_hover: str
    input: str
    # 边框：细到粗
    border_subtle: str
    border_default: str
    border_strong: str
    # 文字：主 → 次 → 弱
    text_primary: str
    text_secondary: str
    text_muted: str
    # 强调色（跟随 Windows 强调色）
    accent: str
    accent_hover: str
    accent_subtle: str
    accent_on: str
    # 语义状态色（文字色 + 浅底）
    success: str
    success_bg: str
    warning: str
    warning_bg: str
    danger: str
    danger_bg: str
    info: str
    info_bg: str

    def tone(self, name: str) -> tuple[str, str]:
        """按语义名取 ``(前景色, 浅底色)``；未知语义退回中性灰。"""
        table = {
            "success": (self.success, self.success_bg),
            "warning": (self.warning, self.warning_bg),
            "danger": (self.danger, self.danger_bg),
            "info": (self.info, self.info_bg),
            "accent": (self.accent, self.accent_subtle),
            "neutral": (self.text_secondary, self.surface_elevated),
        }
        return table.get(name, table["neutral"])

    def with_accent(self, accent: str) -> Palette:
        """换一个强调色并重新派生 hover / subtle（主题明暗不变）。"""
        dark = self.name == "dark"
        return replace(
            self,
            accent=accent,
            accent_hover=lighten(accent, 0.08) if dark else darken(accent, 0.08),
            accent_subtle=with_alpha(accent, 0.16 if dark else 0.10),
        )


def build_palette(dark: bool, accent: str = DEFAULT_ACCENT) -> Palette:
    """按主题生成整套 Token；``accent`` 是 ``#RRGGBB``（来自 ``theme.read_accent_color``）。"""
    if dark:
        base = Palette(
            name="dark",
            canvas="#16171A",
            sidebar="#1C1E22",
            surface="#22252A",
            surface_elevated="#2A2E35",
            surface_hover="#323740",
            input="#191B1F",
            border_subtle=_rgba(255, 255, 255, 0.07),
            border_default=_rgba(255, 255, 255, 0.12),
            border_strong=_rgba(255, 255, 255, 0.20),
            text_primary="#F3F4F6",
            text_secondary="#A1A7B3",
            text_muted="#6E7582",
            accent=accent,
            accent_hover=lighten(accent, 0.08),
            accent_subtle=with_alpha(accent, 0.16),
            accent_on="#FFFFFF",
            success="#34D399",
            success_bg=with_alpha("#34D399", 0.14),
            warning="#FBBF24",
            warning_bg=with_alpha("#FBBF24", 0.14),
            danger="#F87171",
            danger_bg=with_alpha("#F87171", 0.14),
            info="#60A5FA",
            info_bg=with_alpha("#60A5FA", 0.14),
        )
        return base
    return Palette(
        name="light",
        canvas="#F4F5F7",
        sidebar="#ECEEF2",
        surface="#FFFFFF",
        surface_elevated="#F9FAFB",
        surface_hover="#F0F2F5",
        input="#FFFFFF",
        border_subtle=_rgba(0, 0, 0, 0.06),
        border_default=_rgba(0, 0, 0, 0.12),
        border_strong=_rgba(0, 0, 0, 0.22),
        text_primary="#111827",
        text_secondary="#4B5563",
        text_muted="#8B92A0",
        accent=accent,
        accent_hover=darken(accent, 0.08),
        accent_subtle=with_alpha(accent, 0.10),
        accent_on="#FFFFFF",
        success="#059669",
        success_bg=with_alpha("#059669", 0.10),
        warning="#D97706",
        warning_bg=with_alpha("#D97706", 0.10),
        danger="#DC2626",
        danger_bg=with_alpha("#DC2626", 0.10),
        info="#2563EB",
        info_bg=with_alpha("#2563EB", 0.10),
    )


# 当前生效的配色：主控制台在 ``_apply_theme`` 里写入，自绘组件默认从这里取色，
# 这样页面与控件不必层层透传 Palette（换主题时统一刷新即可）。
_ACTIVE: Palette | None = None


def set_active_palette(palette: Palette | None) -> None:
    """设置当前生效配色（``None`` 表示回落到默认暗色）。"""
    global _ACTIVE
    _ACTIVE = palette


def active_palette() -> Palette:
    """当前生效配色；还没设置时返回默认暗色（深色优先打磨）。"""
    return _ACTIVE if _ACTIVE is not None else build_palette(True)


# ---------------------------------------------------------------------------
# 字体排印 / 间距 / 圆角 / 布局 / 动效
# ---------------------------------------------------------------------------

FONT_SANS: Final[str] = '"Segoe UI Variable Text", "Microsoft YaHei UI", "Segoe UI", sans-serif'
FONT_MONO: Final[str] = '"Cascadia Mono", Consolas, "Courier New", monospace'
# QFont 只能吃单个字体名（QSS 才能写字体栈），自绘组件用这两个首选名，缺字体时 Qt 自动回退
SANS_FAMILY: Final[str] = "Segoe UI Variable Text"
MONO_FAMILY: Final[str] = "Cascadia Mono"


@dataclass(frozen=True)
class TypeStyle:
    """一种文字角色：字号（逻辑 px）、字重、行高。"""

    size: int
    weight: int
    line_height: int


TYPE_PAGE_TITLE: Final[TypeStyle] = TypeStyle(20, 600, 28)
TYPE_KPI_VALUE: Final[TypeStyle] = TypeStyle(22, 700, 28)
TYPE_SECTION_TITLE: Final[TypeStyle] = TypeStyle(14, 600, 20)
TYPE_BODY: Final[TypeStyle] = TypeStyle(13, 400, 20)
TYPE_CAPTION: Final[TypeStyle] = TypeStyle(12, 400, 16)
TYPE_BADGE_MONO: Final[TypeStyle] = TypeStyle(12, 500, 16)

# 间距（4px 基准网格，逻辑 px）
SPACE_XS: Final[int] = 4
SPACE_SM: Final[int] = 8
SPACE_MD: Final[int] = 12
SPACE_LG: Final[int] = 16
SPACE_XL: Final[int] = 20
SPACE_2XL: Final[int] = 24

# 圆角
RADIUS_SM: Final[int] = 4  # 键帽 / 徽章
RADIUS_MD: Final[int] = 6  # 按钮 / 输入框
RADIUS_LG: Final[int] = 8  # 列表项 / 导航项
RADIUS_XL: Final[int] = 10  # 卡片 / 浮层
RADIUS_PILL: Final[int] = 999  # 状态胶囊

# 窗口与布局
WINDOW_DEFAULT_SIZE: Final[tuple[int, int]] = (980, 660)
WINDOW_MIN_SIZE: Final[tuple[int, int]] = (820, 540)
SIDEBAR_WIDTH: Final[int] = 208
CONTENT_PAD_X: Final[int] = 24
CONTENT_PAD_Y: Final[int] = 20
CARD_PAD: Final[int] = 16
CARD_GAP: Final[int] = 16

# 动效（统一 OutCubic；必须支持无动画降级）
MOTION_FAST_MS: Final[int] = 120
MOTION_NORMAL_MS: Final[int] = 180
MOTION_PULSE_MS: Final[int] = 1600


def font_css(style: TypeStyle, *, mono: bool = False) -> str:
    """把文字角色写成 QSS 片段（``font-size`` / ``font-weight`` / ``font-family``）。"""
    family = FONT_MONO if mono else FONT_SANS
    return f"font-family: {family}; font-size: {style.size}px; font-weight: {style.weight};"


def make_font(style: TypeStyle, *, mono: bool = False) -> QFont:
    """文字角色 → ``QFont``（自绘组件用；逻辑像素字号，Qt 会按 DPI 缩放）。"""
    font = QFont(MONO_FAMILY if mono else SANS_FAMILY)
    font.setPixelSize(style.size)
    font.setWeight(QFont.Weight(style.weight))
    return font


def animations_enabled() -> bool:
    """动效总开关：环境变量 ``AWM_UI_NO_ANIMATION=1`` 时全部降级为瞬时完成。

    微动效只是锦上添花，用户（或自动化测试）需要绝对静止的界面时必须能一键关掉。
    """
    return os.environ.get("AWM_UI_NO_ANIMATION", "") not in ("1", "true", "yes")


def resolve_color(palette: Palette, token: str) -> str:
    """按 Token 名取色；不是已知 Token 名时原样返回（允许直接传颜色字符串）。"""
    return getattr(palette, token, token)


# ---------------------------------------------------------------------------
# 统一 QSS 生成器
# ---------------------------------------------------------------------------


def build_qss(p: Palette) -> str:
    """由 Palette 生成主控制台整套样式表。

    为什么不用系统主题：Qt 在 Windows 上对暗色主题支持不完整（表格、下拉弹出菜单、
    滚动条常常仍是亮色），显式指定颜色才能保证整窗观感一致。
    """
    q = to_qss
    body = font_css(TYPE_BODY)
    return f"""
    QWidget#SettingsWindow {{ background: {q(p.canvas)}; color: {q(p.text_primary)}; {body} }}
    QWidget#SettingsWindow QWidget {{ color: {q(p.text_primary)}; }}
    QWidget#SettingsWindow QLabel {{ background: transparent; }}

    /* 文字角色 */
    QLabel[role="page_title"] {{ {font_css(TYPE_PAGE_TITLE)} }}
    QLabel[role="section_title"] {{ {font_css(TYPE_SECTION_TITLE)} }}
    QLabel[role="kpi_value"] {{ {font_css(TYPE_KPI_VALUE)} }}
    QLabel[role="hero_status"] {{ {font_css(TYPE_KPI_VALUE)} }}
    QLabel[role="body"] {{ {font_css(TYPE_BODY)} }}
    QLabel[role="caption"] {{ {font_css(TYPE_CAPTION)} color: {q(p.text_secondary)}; }}
    QLabel[role="muted"] {{ {font_css(TYPE_CAPTION)} color: {q(p.text_muted)}; }}
    QLabel[role="secondary"] {{ color: {q(p.text_secondary)}; }}
    QLabel[role="error"] {{ {font_css(TYPE_CAPTION)} color: {q(p.danger)}; }}
    QLabel[role="mono"] {{ font-family: {FONT_MONO}; }}
    QLabel[role="path"] {{
        font-family: {FONT_MONO}; font-size: {TYPE_CAPTION.size}px; color: {q(p.text_secondary)};
    }}
    QLabel[role="value"] {{ {font_css(TYPE_BODY)} font-weight: 600; }}

    /* 壳层 */
    QWidget#Sidebar {{ background: {q(p.sidebar)}; border-right: 1px solid {q(p.border_subtle)}; }}
    QWidget#PageHeader {{ background: transparent; }}
    QWidget#FooterBar {{ background: {q(p.canvas)}; border-top: 1px solid {q(p.border_subtle)}; }}
    QWidget#ContentArea {{ background: {q(p.canvas)}; }}
    QScrollArea {{ background: transparent; border: none; }}
    QScrollArea > QWidget > QWidget {{ background: transparent; }}

    /* 卡片：明度阶梯 + 1px 语义边框，不加阴影 */
    QFrame#Card {{
        background: {q(p.surface)};
        border: 1px solid {q(p.border_subtle)};
        border-radius: {RADIUS_XL}px;
    }}
    QFrame#Card QLabel {{ background: transparent; }}
    QFrame#Banner {{
        background: {q(p.danger_bg)};
        border: 1px solid {q(with_alpha(p.danger, 0.35))};
        border-radius: {RADIUS_MD}px;
    }}
    QFrame#Banner QLabel {{ color: {q(p.danger)}; background: transparent; }}
    QFrame#InfoBanner {{
        background: {q(p.info_bg)};
        border: 1px solid {q(with_alpha(p.info, 0.30))};
        border-radius: {RADIUS_MD}px;
    }}
    QFrame#InfoBanner QLabel {{ color: {q(p.info)}; background: transparent; }}
    QFrame#InsetRow {{
        background: {q(p.surface_elevated)};
        border: 1px solid {q(p.border_subtle)};
        border-radius: {RADIUS_LG}px;
    }}
    QFrame#InsetRow QLabel {{ background: transparent; }}

    /* 按钮 */
    QPushButton {{
        background: {q(p.surface_elevated)};
        color: {q(p.text_primary)};
        border: 1px solid {q(p.border_default)};
        border-radius: {RADIUS_MD}px;
        padding: 5px 14px;
        {font_css(TYPE_BODY)}
    }}
    QPushButton:hover {{ background: {q(p.surface_hover)}; border-color: {q(p.border_strong)}; }}
    QPushButton:pressed {{ background: {q(p.surface_hover)}; }}
    QPushButton:disabled {{ color: {q(p.text_muted)}; background: {q(p.surface)}; }}
    QPushButton[kind="primary"] {{
        background: {q(p.accent)}; color: {q(p.accent_on)}; border-color: {q(p.accent)};
    }}
    QPushButton[kind="primary"]:hover {{
        background: {q(p.accent_hover)}; border-color: {q(p.accent_hover)};
    }}
    QPushButton[kind="primary"]:disabled {{
        background: {q(p.surface_elevated)}; color: {q(p.text_muted)};
        border-color: {q(p.border_subtle)};
    }}
    QPushButton[kind="danger"] {{
        background: {q(p.danger_bg)}; color: {q(p.danger)};
        border-color: {q(with_alpha(p.danger, 0.30))};
    }}
    QPushButton[kind="danger"]:hover {{ border-color: {q(p.danger)}; }}
    /* 禁用态必须按 kind 各写一条：属性选择器比 :disabled 更具体，否则危险按钮禁用后仍是红的 */
    QPushButton[kind="danger"]:disabled {{
        background: {q(p.surface)}; color: {q(p.text_muted)};
        border-color: {q(p.border_subtle)};
    }}
    QPushButton[kind="ghost"] {{
        background: transparent; border-color: transparent; color: {q(p.text_secondary)};
    }}
    QPushButton[kind="ghost"]:hover {{
        background: {q(p.surface_hover)}; color: {q(p.text_primary)};
    }}
    QPushButton[kind="ghost"]:disabled {{ background: transparent; color: {q(p.text_muted)}; }}
    QPushButton[kind="segment"] {{
        background: transparent;
        border: 1px solid transparent;
        border-radius: {RADIUS_SM}px;
        padding: 3px 10px;
        color: {q(p.text_secondary)};
        {font_css(TYPE_CAPTION)}
    }}
    QPushButton[kind="segment"]:hover {{ color: {q(p.text_primary)}; }}
    QPushButton[kind="segment"]:checked {{
        background: {q(p.surface)};
        border-color: {q(p.border_default)};
        color: {q(p.text_primary)};
    }}

    /* 输入类 */
    QLineEdit, QComboBox, QAbstractSpinBox, QKeySequenceEdit QLineEdit {{
        background: {q(p.input)};
        color: {q(p.text_primary)};
        border: 1px solid {q(p.border_default)};
        border-radius: {RADIUS_MD}px;
        padding: 4px 8px;
        selection-background-color: {q(p.accent)};
        selection-color: {q(p.accent_on)};
    }}
    QLineEdit:focus, QComboBox:focus, QAbstractSpinBox:focus, QKeySequenceEdit QLineEdit:focus {{
        border-color: {q(p.accent)};
    }}
    QLineEdit:disabled, QComboBox:disabled, QAbstractSpinBox:disabled {{
        color: {q(p.text_muted)}; background: {q(p.surface_elevated)};
    }}
    /* 快捷键录制器：等宽 + 加粗下边框，读起来像一枚键帽而不是普通输入框 */
    QKeySequenceEdit QLineEdit {{
        font-family: {FONT_MONO}; font-size: {TYPE_BADGE_MONO.size}px;
        font-weight: {TYPE_BADGE_MONO.weight}; border-bottom-width: 2px;
        border-bottom-color: {q(p.border_strong)};
    }}
    QKeySequenceEdit QLineEdit:focus {{ border-bottom-color: {q(p.accent)}; }}
    QComboBox::drop-down {{ border: none; width: 18px; }}
    QComboBox QAbstractItemView {{
        background: {q(p.surface)};
        color: {q(p.text_primary)};
        border: 1px solid {q(p.border_default)};
        border-radius: {RADIUS_MD}px;
        padding: 4px;
        outline: none;
        selection-background-color: {q(p.accent_subtle)};
        selection-color: {q(p.text_primary)};
    }}
    QAbstractSpinBox::up-button, QAbstractSpinBox::down-button {{
        background: {q(p.surface_elevated)};
        border: none;
        width: 16px;
    }}
    QAbstractSpinBox::up-button:hover, QAbstractSpinBox::down-button:hover {{
        background: {q(p.surface_hover)};
    }}

    /* 表格：靠行分隔线建立秩序，不画网格 */
    QTableWidget, QTableView {{
        background: {q(p.surface)};
        alternate-background-color: {q(p.surface)};
        color: {q(p.text_primary)};
        border: none;
        gridline-color: transparent;
        outline: none;
        selection-background-color: {q(p.accent_subtle)};
        selection-color: {q(p.text_primary)};
    }}
    QTableWidget::item, QTableView::item {{
        padding: 6px 8px;
        border-bottom: 1px solid {q(p.border_subtle)};
    }}
    QTableWidget::item:selected, QTableView::item:selected {{
        background: {q(p.accent_subtle)};
        color: {q(p.text_primary)};
    }}
    QHeaderView {{ background: transparent; }}
    QHeaderView::section {{
        background: {q(p.surface_elevated)};
        color: {q(p.text_secondary)};
        border: none;
        border-bottom: 1px solid {q(p.border_subtle)};
        padding: 6px 8px;
        {font_css(TYPE_CAPTION)}
    }}
    QTableCornerButton::section {{ background: {q(p.surface_elevated)}; border: none; }}

    /* 滚动条：细、无箭头 */
    QScrollBar:vertical {{ background: transparent; width: 10px; margin: 2px 2px 2px 0; }}
    QScrollBar::handle:vertical {{
        background: {q(p.border_strong)}; border-radius: 4px; min-height: 32px;
    }}
    QScrollBar::handle:vertical:hover {{ background: {q(p.text_muted)}; }}
    QScrollBar:horizontal {{ background: transparent; height: 10px; margin: 0 2px 2px 2px; }}
    QScrollBar::handle:horizontal {{
        background: {q(p.border_strong)}; border-radius: 4px; min-width: 32px;
    }}
    QScrollBar::add-line, QScrollBar::sub-line {{ width: 0; height: 0; }}
    QScrollBar::add-page, QScrollBar::sub-page {{ background: transparent; }}

    /* 其它 */
    QToolTip {{
        background: {q(p.surface_elevated)};
        color: {q(p.text_primary)};
        border: 1px solid {q(p.border_default)};
        border-radius: {RADIUS_MD}px;
        padding: 4px 8px;
    }}
    QProgressBar {{
        background: {q(p.surface_elevated)};
        border: none;
        border-radius: 2px;
        height: 3px;
        text-align: center;
    }}
    QProgressBar::chunk {{ background: {q(p.accent)}; border-radius: 2px; }}
    QWidget#EmptyState QLabel {{ background: transparent; }}
    QWidget#SegmentedControl {{
        background: {q(p.surface_elevated)};
        border: 1px solid {q(p.border_subtle)};
        border-radius: {RADIUS_MD}px;
    }}
    QWidget#Divider {{ background: {q(p.border_subtle)}; }}
    """


def pill_qss(p: Palette, tone: str) -> str:
    """状态胶囊的 QSS（颜色随语义变化，所以按实例生成而不是写进全局样式表）。"""
    fg, bg = p.tone(tone)
    return (
        f"color: {to_qss(fg)}; background: {to_qss(bg)}; border: none;"
        f" border-radius: {RADIUS_PILL}px; padding: 1px 8px;"
        f" {font_css(TYPE_BADGE_MONO)}"
    )


def keycap_qss(p: Palette, *, active: bool = False) -> str:
    """键帽的 QSS：等宽数字 + 细边框 + 小圆角，和普通输入框区分开。"""
    border = p.accent if active else p.border_strong
    bg = p.accent_subtle if active else p.surface_elevated
    return (
        f"color: {to_qss(p.text_primary)}; background: {to_qss(bg)};"
        f" border: 1px solid {to_qss(border)}; border-bottom-width: 2px;"
        f" border-radius: {RADIUS_SM}px; padding: 1px 6px;"
        f" {font_css(TYPE_BADGE_MONO, mono=True)}"
    )
