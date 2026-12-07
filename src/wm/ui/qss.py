"""全局样式表生成器：``build_stylesheet(theme)`` 把一个 ``Theme`` 变成整个应用的 Qt 样式表。

约定（组件库和各界面都遵守，新增控件时照着加）：

- **objectName** 标识“是什么”：``Card``、``SettingCard``、``KeyCap``、``Badge``、``InfoBar`` ……
- **动态属性** 标识“哪一种”：
  ``variant``（按钮：``primary`` / ``subtle`` / ``danger``，不写就是标准按钮）、
  ``role``（文字：``title`` / ``subtitle`` / ``section`` / ``secondary`` / ``tertiary`` / ``caption`` / ``mono`` / ``error``）、
  ``tone``（徽章 / 信息条：``neutral`` / ``accent`` / ``success`` / ``caution`` / ``critical``）。
  改属性后要调用 ``wm.ui.widgets.repolish(widget)`` 才会重新套样式。
- 只在这里写颜色 / 字号 / 圆角 / 间距，并且全部取自 ``tokens`` 与 ``Theme``。
- 需要半透明（Mica 透出）的窗口背景不在这里：顶层窗口自己用 ``paintEvent`` 画。
"""

from __future__ import annotations

from wm.ui import icons
from wm.ui.theme import Theme, css, flatten
from wm.ui.tokens import FONT_FAMILIES, MONO_FAMILIES, RADIUS, SIZE, SPACE, TYPE


def _font_stack(families: tuple[str, ...]) -> str:
    return ", ".join(f'"{f}"' if " " in f else f for f in families)


# Fusion 的表格单元格在样式表内边距之外还会给文字加 3 px 边距
# （PM_FocusFrameHMargin 2 px + 1 px）；表头没有，要补上才能让表头和单元格文字左对齐
_ITEM_TEXT_MARGIN = 3


def build_stylesheet(t: Theme) -> str:
    """生成完整样式表（字符串）。"""
    p, a = t.p, t.accent
    r_ctl, r_card, r_fly = RADIUS["control"], RADIUS["card"], RADIUS["flyout"]
    body, caption = TYPE["body"], TYPE["caption"]
    ctl_h = SIZE["control_h"]
    text_solid = flatten(p.text, p.window)
    tertiary_solid = flatten(p.text_tertiary, p.window)
    chevron = icons.icon_url("chevron_down", flatten(p.text_secondary, p.window))
    chevron_up = icons.icon_url("chevron_up", flatten(p.text_secondary, p.window))
    check = icons.icon_url("check", a.on_fill, stroke=2.2)

    return f"""
* {{ font-family: {_font_stack(FONT_FAMILIES)}; font-size: {body.size}px; }}
QWidget {{ color: {css(p.text)}; }}
QToolTip {{ background: {css(flatten(p.flyout, p.window))}; color: {css(text_solid)};
    border: 1px solid {css(p.flyout_stroke)}; padding: 4px 8px; }}

/* ---- 文字角色 ---- */
QLabel {{ background: transparent; }}
QLabel[role="title"] {{ font-size: {TYPE["title"].size}px; font-weight: {TYPE["title"].weight}; }}
QLabel[role="subtitle"] {{ font-size: {TYPE["subtitle"].size}px; font-weight: {TYPE["subtitle"].weight}; }}
QLabel[role="section"] {{ font-size: {TYPE["body_strong"].size}px; font-weight: {TYPE["body_strong"].weight}; }}
QLabel[role="secondary"] {{ color: {css(p.text_secondary)}; }}
QLabel[role="tertiary"] {{ color: {css(p.text_tertiary)}; }}
QLabel[role="caption"] {{ color: {css(p.text_secondary)}; font-size: {caption.size}px; }}
QLabel[role="mono"] {{ font-family: {_font_stack(MONO_FAMILIES)}; font-size: {caption.size}px;
    color: {css(p.text_secondary)}; }}
QLabel[role="error"] {{ color: {css(p.critical)}; font-size: {caption.size}px; }}
QLabel[role="link"] {{ color: {css(a.text)}; }}

/* ---- 卡片 ---- */
QFrame#Card, QFrame#SettingCard {{ background: {css(p.card)};
    border: 1px solid {css(p.card_stroke)}; border-radius: {r_card}px; }}
QFrame#SettingCard[clickable="true"]:hover {{ background: {css(p.card_hover)}; }}
QFrame#Divider {{ background: {css(p.divider)}; border: none; max-height: 1px; min-height: 1px; }}
QFrame#InfoBar {{ background: {css(p.info_bg)}; border: 1px solid {css(p.card_stroke)};
    border-radius: {r_card}px; }}
QFrame#InfoBar[tone="success"] {{ background: {css(p.success_bg)}; }}
QFrame#InfoBar[tone="caution"] {{ background: {css(p.caution_bg)}; }}
QFrame#InfoBar[tone="critical"] {{ background: {css(p.critical_bg)}; }}
QFrame#InfoBar[tone="accent"] {{ background: {css(a.selection)}; }}

/* ---- 徽章 / 键帽 ---- */
QLabel#Badge {{ border: 1px solid transparent; border-radius: 10px; padding: 1px 10px; font-size: {caption.size}px;
    font-weight: 600; background: {css(p.control)}; color: {css(p.text_secondary)}; }}
QLabel#Badge[tone="neutral"] {{ background: {css(p.subtle_hover)}; border-color: {css(p.control_stroke)}; }}
QLabel#Badge[tone="accent"] {{ background: {css(a.selection)}; color: {css(a.text)}; }}
QLabel#Badge[tone="success"] {{ background: {css(p.success_bg)}; color: {css(p.success)}; }}
QLabel#Badge[tone="caution"] {{ background: {css(p.caution_bg)}; color: {css(p.caution)}; }}
QLabel#Badge[tone="critical"] {{ background: {css(p.critical_bg)}; color: {css(p.critical)}; }}
QLabel#KeyCap {{ background: {css(p.control)}; color: {css(p.text)};
    border: 1px solid {css(p.control_stroke)}; border-bottom: 2px solid {css(p.control_stroke)};
    border-radius: {r_ctl}px; padding: 2px 8px; min-width: 14px;
    font-family: {_font_stack(MONO_FAMILIES)}; font-size: {caption.size}px; font-weight: 400; }}

/* ---- 按钮 ---- */
QPushButton, QToolButton {{ background: {css(p.control)}; color: {css(p.text)};
    border: 1px solid {css(p.control_stroke)}; border-radius: {r_ctl}px;
    padding: 0 16px; min-height: {ctl_h - 2}px; }}
QPushButton:hover, QToolButton:hover {{ background: {css(p.control_hover)}; }}
QPushButton:pressed, QToolButton:pressed {{ background: {css(p.control_pressed)};
    color: {css(p.text_secondary)}; }}
QPushButton:focus, QToolButton:focus {{ border: 2px solid {css(a.text)}; padding: 0 15px; }}
QPushButton:disabled, QToolButton:disabled {{ background: {css(p.control_disabled)};
    color: {css(p.text_disabled)}; border-color: transparent; }}
QPushButton[variant="primary"] {{ background: {css(a.fill)}; color: {css(a.on_fill)};
    border: 1px solid {css(a.fill)}; font-weight: 600; }}
QPushButton[variant="primary"]:hover {{ background: {css(a.fill_hover)}; border-color: {css(a.fill_hover)}; }}
QPushButton[variant="primary"]:pressed {{ background: {css(a.fill_pressed)};
    border-color: {css(a.fill_pressed)}; color: {css(a.on_fill)}; }}
QPushButton[variant="primary"]:disabled {{ background: {css(p.control_disabled)};
    color: {css(p.text_disabled)}; border-color: transparent; }}
QPushButton[variant="subtle"], QToolButton[variant="subtle"] {{ background: transparent; border: 1px solid transparent; }}
QPushButton[variant="subtle"]:hover, QToolButton[variant="subtle"]:hover {{ background: {css(p.subtle_hover)}; }}
QPushButton[variant="subtle"]:pressed, QToolButton[variant="subtle"]:pressed {{ background: {css(p.subtle_pressed)}; }}
QPushButton[variant="subtle"]:disabled {{ background: transparent; }}
QPushButton[variant="danger"] {{ color: {css(p.critical)}; }}
QPushButton[variant="danger"]:disabled {{ color: {css(p.text_disabled)}; }}
QToolButton {{ padding: 0; min-width: {ctl_h - 2}px; }}

/* ---- 输入框 ---- */
QLineEdit, QKeySequenceEdit QLineEdit {{ background: {css(p.control)}; color: {css(p.text)};
    border: 1px solid {css(p.control_stroke)}; border-bottom: 1px solid {css(p.control_stroke_strong)};
    border-radius: {r_ctl}px; padding: 0 10px; min-height: {ctl_h - 2}px;
    selection-background-color: {css(a.fill)}; selection-color: {css(a.on_fill)}; }}
QLineEdit:hover {{ background: {css(p.control_hover)}; }}
QLineEdit:focus, QKeySequenceEdit QLineEdit:focus {{ background: {css(p.control_active)};
    border-bottom: 2px solid {css(a.text)}; }}
QLineEdit:disabled {{ background: {css(p.control_disabled)}; color: {css(p.text_disabled)}; }}

QSpinBox, QDoubleSpinBox {{ background: {css(p.control)}; color: {css(p.text)};
    border: 1px solid {css(p.control_stroke)}; border-bottom: 1px solid {css(p.control_stroke_strong)};
    border-radius: {r_ctl}px; padding: 0 8px; min-height: {ctl_h - 2}px; min-width: 96px;
    selection-background-color: {css(a.fill)}; selection-color: {css(a.on_fill)}; }}
QSpinBox:hover, QDoubleSpinBox:hover {{ background: {css(p.control_hover)}; }}
QSpinBox:focus, QDoubleSpinBox:focus {{ background: {css(p.control_active)};
    border-bottom: 2px solid {css(a.text)}; }}
QSpinBox:disabled, QDoubleSpinBox:disabled {{ background: {css(p.control_disabled)}; color: {css(p.text_disabled)}; }}
QSpinBox::up-button, QDoubleSpinBox::up-button {{ subcontrol-origin: border; subcontrol-position: top right;
    width: 22px; border: none; border-top-right-radius: {r_ctl}px; background: transparent; }}
QSpinBox::down-button, QDoubleSpinBox::down-button {{ subcontrol-origin: border; subcontrol-position: bottom right;
    width: 22px; border: none; border-bottom-right-radius: {r_ctl}px; background: transparent; }}
QSpinBox::up-button:hover, QDoubleSpinBox::up-button:hover,
QSpinBox::down-button:hover, QDoubleSpinBox::down-button:hover {{ background: {css(p.subtle_hover)}; }}
QSpinBox::up-arrow, QDoubleSpinBox::up-arrow {{ image: url({chevron_up}); width: 10px; height: 10px; }}
QSpinBox::down-arrow, QDoubleSpinBox::down-arrow {{ image: url({chevron}); width: 10px; height: 10px; }}

/* ---- 下拉框 ---- */
QComboBox {{ background: {css(p.control)}; color: {css(p.text)};
    border: 1px solid {css(p.control_stroke)}; border-bottom: 1px solid {css(p.control_stroke_strong)};
    border-radius: {r_ctl}px; padding: 0 12px; min-height: {ctl_h - 2}px; min-width: 120px; }}
QComboBox:hover {{ background: {css(p.control_hover)}; }}
QComboBox:disabled {{ background: {css(p.control_disabled)}; color: {css(p.text_disabled)}; }}
QComboBox::drop-down {{ border: none; width: 28px; }}
QComboBox::down-arrow {{ image: url({chevron}); width: 12px; height: 12px; }}
QComboBox QAbstractItemView {{ background: {css(flatten(p.flyout, p.window))}; color: {css(text_solid)};
    border: 1px solid {css(p.flyout_stroke)}; border-radius: {r_fly}px; padding: 4px; outline: 0;
    selection-background-color: {css(flatten(p.control_hover, flatten(p.flyout, p.window)))};
    selection-color: {css(text_solid)}; }}
QComboBox QAbstractItemView::item {{ min-height: 32px; padding-left: 8px; border-radius: {r_ctl}px; }}

/* ---- 复选框 ---- */
QCheckBox {{ spacing: 8px; background: transparent; }}
QCheckBox::indicator {{ width: 18px; height: 18px; border-radius: {r_ctl}px;
    border: 1px solid {css(p.control_stroke_strong)}; background: {css(p.control_alt)}; }}
QCheckBox::indicator:hover {{ background: {css(p.control_hover)}; }}
QCheckBox::indicator:checked {{ background: {css(a.fill)}; border: 1px solid {css(a.fill)};
    image: url({check}); }}
QCheckBox::indicator:checked:hover {{ background: {css(a.fill_hover)}; border-color: {css(a.fill_hover)}; }}
QCheckBox::indicator:disabled {{ border-color: {css(p.text_disabled)}; background: transparent; }}

/* ---- 表格 ---- */
QTableView, QTableWidget {{ background: transparent; alternate-background-color: transparent;
    border: none; gridline-color: transparent; outline: 0;
    selection-background-color: {css(a.selection)}; selection-color: {css(p.text)}; }}
QTableView::item {{ padding: 0 12px; border: none; border-bottom: 1px solid {css(p.divider)}; }}
QTableView::item:hover {{ background: {css(p.subtle_hover)}; }}
QTableView::item:selected {{ background: {css(a.selection)}; color: {css(p.text)}; }}
QHeaderView {{ background: transparent; }}
QHeaderView::section {{ background: transparent; color: {css(p.text_secondary)}; border: none;
    border-bottom: 1px solid {css(p.divider)}; padding: 8px 12px 8px {12 + _ITEM_TEXT_MARGIN}px;
    font-size: {caption.size}px;
    font-weight: 600; }}
QTableCornerButton::section {{ background: transparent; border: none; }}

/* ---- 滚动条（细、无箭头、悬停变宽的观感由颜色变化代替） ---- */
QScrollArea {{ background: transparent; border: none; }}
QScrollArea > QWidget > QWidget {{ background: transparent; }}
QScrollBar:vertical {{ background: transparent; width: 12px; margin: 2px; }}
QScrollBar:horizontal {{ background: transparent; height: 12px; margin: 2px; }}
QScrollBar::handle:vertical {{ background: {css(p.text_tertiary)}; border-radius: 3px; min-height: 32px; margin: 0 3px; }}
QScrollBar::handle:horizontal {{ background: {css(p.text_tertiary)}; border-radius: 3px; min-width: 32px; margin: 3px 0; }}
QScrollBar::handle:vertical:hover, QScrollBar::handle:horizontal:hover {{ background: {css(p.text_secondary)}; }}
QScrollBar::add-line, QScrollBar::sub-line {{ width: 0; height: 0; background: none; border: none; }}
QScrollBar::add-page, QScrollBar::sub-page {{ background: transparent; }}

/* ---- 菜单（托盘右键菜单） ---- */
QMenu {{ background: {css(flatten(p.flyout, p.window))}; color: {css(text_solid)};
    border: {SIZE["stroke"]}px solid {css(p.flyout_stroke)}; border-radius: {r_fly}px;
    padding: {SPACE["xs"]}px; }}
QMenu::item {{ padding: {SPACE["sm"]}px {SPACE["xxl"]}px {SPACE["sm"]}px {SPACE["md"]}px;
    margin: {SIZE["stroke"]}px 0; border-radius: {r_ctl}px; background: transparent; }}
QMenu::item:selected {{ background: {css(flatten(p.control_hover, flatten(p.flyout, p.window)))}; }}
QMenu::item:disabled {{ color: {css(p.text_disabled)}; }}
QMenu::separator {{ height: {SIZE["stroke"]}px; background: {css(p.divider)};
    margin: {SPACE["xs"]}px {SPACE["sm"]}px; }}
QMenu::icon {{ padding-left: {SPACE["sm"]}px; }}

/* ---- 对话框 ---- */
QDialog, QMessageBox {{ background: {css(flatten(p.flyout, p.window))}; }}
QMessageBox QLabel {{ color: {css(text_solid)}; }}

/* ---- 进度条 ---- */
QProgressBar {{ background: {css(p.divider)}; border: none; border-radius: 2px;
    max-height: 4px; min-height: 4px; text-align: center; color: transparent; }}
QProgressBar::chunk {{ background: {css(a.fill)}; border-radius: 2px; }}

QWidget[tertiaryText="true"] {{ color: {css(tertiary_solid)}; }}
"""
