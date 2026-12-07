"""图标库：全部是内置的 24×24 描边 SVG，没有外部图片文件，也不依赖 Segoe Fluent Icons 字体。

为什么自带而不用系统图标字体：Segoe Fluent Icons 只有 Win11 才有（Win10 是 Segoe MDL2 Assets，
字形码点不完全一致），自带矢量图标在任何机器上都一样，而且可以在 Linux 上截图验证。

风格统一：1.5 px 描边、圆头圆角、不填充（唯一例外是 ``record`` 的中心圆点，单独标注为“实心”），
与 Fluent 的 Regular 线性图标一致。
新增图标只需往 ``_PATHS`` 里加一行（SVG 子元素字符串，``currentColor`` 会被替换成目标颜色）。
"""

from __future__ import annotations

import hashlib
import tempfile
from functools import lru_cache
from pathlib import Path

from PySide6.QtCore import QByteArray, QRectF, Qt
from PySide6.QtGui import QIcon, QImage, QPainter, QPixmap
from PySide6.QtSvg import QSvgRenderer

# 名称 → SVG 子元素（viewBox 0 0 24 24，描边 1.5，currentColor）
_PATHS: dict[str, str] = {
    # 导航
    "overview": '<path d="M4 11.2 12 4l8 7.2V19a1 1 0 0 1-1 1h-4.5v-5.5h-5V20H5a1 1 0 0 1-1-1z"/>',
    "library": '<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M3 9.5h18M7 7h.01M10 7h.01"/>',
    "keyboard": '<rect x="2.5" y="6" width="19" height="12" rx="2.5"/><path d="M6.5 10h.01M10 10h.01M14 10h.01M17.5 10h.01M7.5 14h9"/>',
    "settings": '<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>',
    # 动作
    "pause": '<path d="M8.5 5.5v13M15.5 5.5v13"/>',
    "play": '<path d="M7.5 5.5v13l11-6.5z"/>',
    "refresh": '<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.5 4.5v4h-4"/>',
    "trash": '<path d="M4.5 7h15M10 7V5h4v2M6.5 7l.8 11.2a1.5 1.5 0 0 0 1.5 1.3h6.4a1.5 1.5 0 0 0 1.5-1.3L17.5 7M10 11v5M14 11v5"/>',
    "search": '<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/>',
    "check": '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
    "close": '<path d="m6 6 12 12M18 6 6 18"/>',
    "undo": '<path d="M9 8H4V3"/><path d="M4.5 8A8.5 8.5 0 1 1 6 17"/>',
    "resize": '<path d="M14 4h6v6M10 20H4v-6M20 4l-7 7M4 20l7-7"/>',
    "shrink": '<path d="M20 9h-5V4M4 15h5v5M15 9l6-6M9 15l-6 6"/>',
    "folder": '<path d="M3.5 7.5a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>',
    "file": '<path d="M7 3.5h6.5L19 9v10.5a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1v-15a1 1 0 0 1 1-1z"/><path d="M13.5 3.5V9H19M9 13h6M9 16.5h6"/>',
    "power": '<path d="M12 3.5v8"/><path d="M7.2 6.8a7.5 7.5 0 1 0 9.6 0"/>',
    "clock": '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
    "ruler": '<rect x="3" y="8" width="18" height="8" rx="1.5"/><path d="M7 8v3M11 8v4M15 8v3M19 8v2"/>',
    "timer": '<circle cx="12" cy="13.5" r="7"/><path d="M12 13.5V10M9.5 3.5h5"/>',
    "layers": '<path d="m12 4 8.5 4.5L12 13 3.5 8.5z"/><path d="m3.5 12.5 8.5 4.5 8.5-4.5M3.5 16.5 12 21l8.5-4.5"/>',
    "info": '<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5M12 8h.01"/>',
    "warning": '<path d="M12 4 3 19.5h18z"/><path d="M12 10v4.5M12 17h.01"/>',
    "error": '<circle cx="12" cy="12" r="8.5"/><path d="m9 9 6 6M15 9l-6 6"/>',
    "chevron_down": '<path d="m6 9.5 6 6 6-6"/>',
    "chevron_up": '<path d="m6 14.5 6-6 6 6"/>',
    "chevron_right": '<path d="m9.5 6 6 6-6 6"/>',
    "edit": '<path d="M4.5 19.5 5 15 15.5 4.5a2 2 0 0 1 3 3L8 18z"/><path d="m13.5 6.5 3 3"/>',
    "monitor": '<rect x="3" y="4.5" width="18" height="12" rx="2"/><path d="M9 20h6M12 16.5V20"/>',
    "sparkle": '<path d="M12 3.5 13.8 10 20.5 12 13.8 14 12 20.5 10.2 14 3.5 12 10.2 10z"/>',
    # v0.3 新增（任务 50b）：形状取自 Material Symbols Rounded（Apache-2.0），
    # 按本文件统一的 24 网格 / 1.5 描边重画；用途见 docs/current/design-system.md 第 6 节。
    "restart_alt": '<path d="M4.5 12a7.5 7.5 0 1 0 2.2-5.3"/><path d="M4.5 4.5v4h4"/>',
    "record": '<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="2.8" fill="currentColor" stroke="none"/>',
    "shield": '<path d="M12 3.5 19.5 6.5v5.3c0 4.3-3 7.5-7.5 8.7-4.5-1.2-7.5-4.4-7.5-8.7V6.5z"/>',
    "grid_view": '<rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/>',
    "speed": '<path d="M3.5 17.5a8.5 8.5 0 1 1 17 0"/><path d="M12 17.5 16 10.5"/>',
    "notifications": '<path d="M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 2h-15z"/><path d="M10 20.5a2 2 0 0 0 4 0"/>',
}


def icon_names() -> list[str]:
    """全部可用图标名（图库脚本、测试用）。"""
    return sorted(_PATHS)


def svg_markup(name: str, color: str, stroke: float = 1.5) -> str:
    """生成完整 SVG 文本；``color`` 为 ``#RRGGBB``（半透明色请先用 ``theme.flatten`` 压平）。"""
    body = _PATHS[name].replace("currentColor", color)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" '
        f'stroke="{color}" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">'
        f"{body}</svg>"
    )


def _rgb(color: str) -> tuple[str, float]:
    """``#AARRGGBB`` / ``#RRGGBB`` → (``#RRGGBB``, 不透明度 0–1)，SVG 用 stroke-opacity 表达透明。"""
    h = color.lstrip("#")
    if len(h) == 8:
        return "#" + h[2:], int(h[:2], 16) / 255
    return "#" + h, 1.0


def pixmap(
    name: str, color: str, size: int = 16, *, dpr: float = 1.0, stroke: float = 1.5
) -> QPixmap:
    """把图标渲染成 ``size``×``size``（逻辑像素）的位图；``dpr`` 为设备像素比，保证高分屏锐利。"""
    rgb, alpha = _rgb(color)
    renderer = QSvgRenderer(QByteArray(svg_markup(name, rgb, stroke).encode("utf-8")))
    px = max(1, round(size * dpr))
    image = QImage(px, px, QImage.Format.Format_ARGB32_Premultiplied)
    image.fill(Qt.GlobalColor.transparent)
    painter = QPainter(image)
    painter.setOpacity(alpha)
    renderer.render(painter, QRectF(0, 0, px, px))
    painter.end()
    result = QPixmap.fromImage(image)
    result.setDevicePixelRatio(dpr)
    return result


def icon(name: str, color: str, size: int = 16, *, stroke: float = 1.5) -> QIcon:
    """给 ``QPushButton.setIcon`` 等用的图标（1x / 2x / 3x 三档，高分屏自动选清晰的）。"""
    result = QIcon()
    for dpr in (1.0, 2.0, 3.0):
        result.addPixmap(pixmap(name, color, size, dpr=dpr, stroke=stroke))
    return result


@lru_cache(maxsize=1)
def _cache_dir() -> Path:
    path = Path(tempfile.gettempdir()) / "awm-ui-icons"
    path.mkdir(parents=True, exist_ok=True)
    return path


def icon_url(name: str, color: str, stroke: float = 1.5) -> str:
    """把图标写成 SVG 文件并返回样式表可用的 ``url(...)`` 路径。

    为什么需要文件：Qt 样式表里的 ``image: url(...)``（复选框对勾、下拉箭头、微调按钮）
    只能引用文件，不能引用内存里的图。文件名带内容哈希，同样的图标只写一次。
    """
    rgb, alpha = _rgb(color)
    markup = svg_markup(name, rgb, stroke)
    if alpha < 1.0:
        # 描边和填充都要跟着变透明：只写 stroke-opacity 的话，实心图标（record 的中心圆点）
        # 会比描边更实，和 pixmap() 的整体透明度不一致。
        markup = markup.replace(
            "<svg ", f'<svg stroke-opacity="{alpha:.3f}" fill-opacity="{alpha:.3f}" ', 1
        )
    digest = hashlib.sha1(markup.encode("utf-8")).hexdigest()[:12]
    path = _cache_dir() / f"{name}-{digest}.svg"
    if not path.exists():
        path.write_text(markup, encoding="utf-8")
    return path.as_posix()
