"""组件库（Fluent 2 风格）。新界面只从这里导入组件，不要直接写颜色 / 样式表。

======================  ==========================================================
组件                    用途
======================  ==========================================================
``FluentWindow``        顶层窗口基类（Mica / 暗色标题栏）
``Page``                导航右侧的滚动内容页（标题 + 居中限宽内容列）
``NavRail``             左侧导航栏
``Card`` / ``SettingCard``  卡片容器 / “图标 标题 说明 …… 控件”设置行
``InfoBar``             信息条（成功 / 警告 / 错误 / 提示）
``Badge`` / ``KeyCaps`` 状态徽章 / 快捷键键帽
``EmptyState``          空状态
``Button`` / ``IconButton``  按钮（标准 / 主要 / 无底 / 危险）
``ToggleSwitch``        开关
``SegmentedControl``    分段选择器
``ProgressRing``        进度环
``FlyoutSurface``       浮出层基类（阴影 + 圆角卡片 + 淡入淡出）
``ConfirmDialog``       确认对话框（标题 + 说明 + 灰色按钮区）
======================  ==========================================================
"""

from wm.ui.widgets.base import Button, IconButton, ThemeAware, repolish, set_props, text_label
from wm.ui.widgets.controls import NavButton, NavRail, SegmentedControl, ToggleSwitch
from wm.ui.widgets.dialog import ConfirmDialog
from wm.ui.widgets.flyout import FlyoutSurface, paint_shadow
from wm.ui.widgets.hotkey_recorder import HotkeyRecorder
from wm.ui.widgets.page import Page
from wm.ui.widgets.progress import ProgressRing
from wm.ui.widgets.surface import Badge, Card, Divider, EmptyState, InfoBar, KeyCaps, SettingCard
from wm.ui.widgets.window import FluentWindow

__all__ = [
    "Badge",
    "Button",
    "Card",
    "ConfirmDialog",
    "Divider",
    "EmptyState",
    "FlyoutSurface",
    "FluentWindow",
    "IconButton",
    "HotkeyRecorder",
    "InfoBar",
    "KeyCaps",
    "NavButton",
    "NavRail",
    "Page",
    "ProgressRing",
    "SegmentedControl",
    "SettingCard",
    "ThemeAware",
    "ToggleSwitch",
    "paint_shadow",
    "repolish",
    "set_props",
    "text_label",
]
