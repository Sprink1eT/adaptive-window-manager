"""图库用的界面渲染器注册表：名称 → 构造一个“摆好样子”的窗口 / 卡片。

每个界面模块导出一个 ``gallery_screens() -> dict[str, Callable[[], QWidget]]``，
这里统一收集，``scripts/ui_gallery.py`` 就会把它们一起截图（亮 / 暗两套）。
渲染器必须能在没有真实窗口、没有 Windows 的环境下运行（用假数据）。
"""

from __future__ import annotations

import importlib
from collections.abc import Callable

from PySide6.QtWidgets import QWidget

# 登记过 ``gallery_screens`` 的模块（模块不存在时跳过，方便分步开发）
_MODULES = ("wm.ui.settings_window", "wm.ui.probe_ui", "wm.ui.tray_menu", "wm.ui.stack_preview")


def collect_screens() -> dict[str, Callable[[], QWidget]]:
    screens: dict[str, Callable[[], QWidget]] = {}
    for name in _MODULES:
        try:
            module = importlib.import_module(name)
        except ImportError:
            continue
        provider = getattr(module, "gallery_screens", None)
        if provider is not None:
            screens.update(provider())
    return screens
