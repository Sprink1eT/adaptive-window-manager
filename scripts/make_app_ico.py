"""生成打包用的品牌图标 scripts/assets/app.ico（exe、安装包共用）。

用法::

    uv run python scripts/make_app_ico.py

图形直接取自 ``wm.ui.app_icon``（16/20/24 自动用托盘简化稿），不另画一套；改了图标后重新运行本脚本
并提交新的 .ico。ICO 拼装复用 ``export_icons.py``，PNG 条目由 Windows 10/11 直接支持。
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

if sys.platform != "win32":  # 没有显示器时用离屏平台，Linux 上也能生成
    os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

_SCRIPTS = Path(__file__).resolve().parent
if str(_SCRIPTS) not in sys.path:  # 直接运行或按路径加载时都能找到同目录的 export_icons
    sys.path.insert(0, str(_SCRIPTS))

from export_icons import pack_ico, png_bytes  # noqa: E402
from PySide6.QtGui import QGuiApplication  # noqa: E402

from wm.ui import app_icon  # noqa: E402

APP_ICO_SIZES: tuple[int, ...] = (16, 20, 24, 32, 40, 48, 64, 128, 256)
APP_ICO_PATH = _SCRIPTS / "assets" / "app.ico"


def build_app_ico() -> bytes:
    """渲染各尺寸并拼成 .ico 内容。"""
    _app = QGuiApplication.instance() or QGuiApplication(sys.argv[:1])
    return pack_ico([(s, png_bytes(app_icon.render_app_icon(s))) for s in APP_ICO_SIZES])


def main() -> int:
    APP_ICO_PATH.parent.mkdir(parents=True, exist_ok=True)
    APP_ICO_PATH.write_bytes(build_app_ico())
    print(APP_ICO_PATH)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
