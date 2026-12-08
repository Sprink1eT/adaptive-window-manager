"""导出应用图标：主 SVG、托盘简化版 SVG、各尺寸 PNG，以及给打包用的多尺寸 ICO。

用法::

    uv run python scripts/export_icons.py --out gallery-out/icons
    uv run python scripts/export_icons.py --sheet            # 定稿在亮/暗背景下的对照图
    uv run python scripts/export_icons.py --sheet --zoom 10   # 把托盘尺寸放大 10 倍逐像素看

为什么自己拼 ICO：Qt 的 ``QImageWriter`` 一次只能写一张图，而 Windows 的 .ico 要把
16/20/24/32/48/64/256 七个尺寸放进同一个文件。这里把每个尺寸先存成 PNG，再按 ICO 容器格式
拼起来。Windows 10/11 支持 PNG 条目；如果以后遇到只认 BMP 条目的老打包工具，再改成
“< 256 用 BMP、256 用 PNG”。输出目录默认在 ``gallery-out/`` 下，不进仓库（见 .gitignore）。
"""

from __future__ import annotations

import argparse
import os
import struct
import sys
from collections.abc import Sequence
from pathlib import Path

if sys.platform != "win32":  # 没有显示器时用离屏平台，Linux 上也能导出
    os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

_SRC = str(Path(__file__).resolve().parent.parent / "src")
if _SRC not in sys.path:  # 直接运行脚本时能找到 wm 包；测试里已经配好路径，不重复插入
    sys.path.insert(0, _SRC)

from PySide6.QtCore import QBuffer, QIODevice, Qt  # noqa: E402
from PySide6.QtGui import QColor, QFont, QGuiApplication, QImage, QPainter, QPixmap  # noqa: E402

from wm.ui import app_icon  # noqa: E402
from wm.ui.tokens import DARK, LIGHT, TYPE, Palette  # noqa: E402

ICO_SIZES: tuple[int, ...] = (16, 20, 24, 32, 48, 64, 256)
TRAY_SIZES: tuple[int, ...] = (16, 20, 24)
ZOOM_SIZES = (*TRAY_SIZES, 32)  # 同时比较最小的主图
SHEET_SIZES: tuple[int, ...] = (16, 20, 24, 32, 48, 64, 128)  # 对照图里展示的尺寸


def png_bytes(pixmap: QPixmap) -> bytes:
    """把位图编码成 PNG 字节（ICO 条目直接用 PNG 数据）。"""
    buffer = QBuffer()
    buffer.open(QIODevice.OpenModeFlag.WriteOnly)
    if not pixmap.save(buffer, "PNG"):
        raise RuntimeError("PNG 编码失败")
    return bytes(
        buffer.data().data()
    )  # QByteArray.data() 在 PySide6 里是 bytes，再包一层让类型明确


def pack_ico(entries: Sequence[tuple[int, bytes]]) -> bytes:
    """把若干 ``(边长, PNG 数据)`` 拼成一个 .ico 文件内容。

    ICO 容器很简单：6 字节文件头 + 每个条目 16 字节目录 + 各自的图片数据。
    边长 256 在目录里要写成 0（一个字节装不下），所以这里对 256 取模。
    """
    header = struct.pack("<HHH", 0, 1, len(entries))  # 保留字 0、类型 1（图标）、条目数
    offset = 6 + 16 * len(entries)
    directory, blobs = [], []
    for size, data in entries:
        directory.append(
            struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        )
        blobs.append(data)
        offset += len(data)
    return header + b"".join(directory) + b"".join(blobs)


def export_icon(out: Path) -> list[Path]:
    """导出定稿 SVG（主图 + 各托盘尺寸，含暂停态）、各尺寸 PNG 和多尺寸 ICO。"""
    out.mkdir(parents=True, exist_ok=True)
    written: list[Path] = []
    variants = [("app-icon", 48), *((f"tray-{size}", size) for size in TRAY_SIZES)]
    for stem, size in variants:
        for paused in (False, True):
            suffix = "-paused" if paused else ""
            path = out / f"{stem}{suffix}.svg"
            path.write_text(app_icon.svg_markup(size, paused=paused), encoding="utf-8")
            written.append(path)
    entries: list[tuple[int, bytes]] = []
    for size in ICO_SIZES:
        pixmap = app_icon.render_app_icon(size)
        entries.append((size, png_bytes(pixmap)))
        path = out / f"app-icon-{size}.png"
        path.write_bytes(entries[-1][1])
        written.append(path)
    ico = out / "app-icon.ico"
    ico.write_bytes(pack_ico(entries))
    written.append(ico)
    return written


def _zoomed(pixmap: QPixmap, zoom: int) -> QPixmap:
    """按整数倍最近邻放大：看清 16 px 时每个像素到底落在哪（不做平滑，否则会骗人）。"""
    if zoom == 1:
        return pixmap
    return pixmap.scaled(
        pixmap.width() * zoom,
        pixmap.height() * zoom,
        Qt.AspectRatioMode.KeepAspectRatio,
        Qt.TransformationMode.FastTransformation,
    )


def _row_pixmaps(sizes: Sequence[int], zoom: int, *, paused: bool) -> list[QPixmap]:
    return [_zoomed(app_icon.render_app_icon(size, paused=paused), zoom) for size in sizes]


def _draw_row(
    painter: QPainter,
    palette: Palette,
    y: int,
    label: str,
    *,
    label_width: int,
    gap: int,
    row_h: int,
    pixmaps: Sequence[QPixmap],
) -> None:
    """画一行：状态 + 各尺寸位图。"""
    font = QFont()
    # 字号跟应用走：写死会与界面字阶脱节，令牌改了对照图就不一致了
    font.setPixelSize(TYPE["body"].size)
    painter.setFont(font)
    painter.setPen(QColor(palette.text))
    painter.drawText(12, y + 20, label)
    x = label_width
    for pixmap in pixmaps:
        painter.drawPixmap(x, y + (row_h - pixmap.height()) // 2, pixmap)
        x += pixmap.width() + gap


def render_sheet(out: Path, *, sizes: Sequence[int] = SHEET_SIZES, zoom: int = 1) -> Path:
    """在亮/暗背景上对照正常/暂停两种状态；放大时用最近邻保留像素。"""
    label_width, gap = 90, 16
    rows = {
        label: _row_pixmaps(sizes, zoom, paused=paused)
        for label, paused in (("正常", False), ("暂停", True))
    }
    row_h = max(sizes) * zoom + 28
    width = label_width + sum(size * zoom + gap for size in sizes)
    section_h = row_h * len(rows) + 16
    image = QImage(width, section_h * 2, QImage.Format.Format_ARGB32_Premultiplied)
    painter = QPainter(image)
    for index, palette in enumerate((LIGHT, DARK)):
        top = index * section_h
        painter.fillRect(0, top, width, section_h, QColor(palette.window))
        for row, (label, pixmaps) in enumerate(rows.items()):
            _draw_row(
                painter,
                palette,
                top + 8 + row * row_h,
                label,
                label_width=label_width,
                gap=gap,
                row_h=row_h,
                pixmaps=pixmaps,
            )
    painter.end()
    out.mkdir(parents=True, exist_ok=True)
    path = out / ("app-icon-sheet.png" if zoom == 1 else f"app-icon-tray-zoom{zoom}x.png")
    if not image.save(str(path)):
        raise RuntimeError(f"无法保存图标对照图：{path}")
    return path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawTextHelpFormatter
    )
    parser.add_argument("--out", default="gallery-out/icons", help="输出目录（默认不进仓库）")
    parser.add_argument("--sheet", action="store_true", help="只画定稿的亮/暗与正常/暂停对照图")
    parser.add_argument(
        "--zoom", type=int, default=1, help="配合 --sheet：把小尺寸放大几倍（最近邻）"
    )
    args = parser.parse_args(argv)
    _app = QGuiApplication.instance() or QGuiApplication(sys.argv[:1])
    out = Path(args.out)
    if args.sheet:
        sizes = ZOOM_SIZES if args.zoom > 1 else SHEET_SIZES
        print(render_sheet(out, sizes=sizes, zoom=max(1, args.zoom)))
        return 0
    for path in export_icon(out):
        print(path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
