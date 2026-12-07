"""叠放切换坞的悬停预览与工作线程截图。"""

from __future__ import annotations

import importlib
import logging
import time
from collections.abc import Callable, Sequence
from concurrent.futures import Future, ThreadPoolExecutor
from contextlib import suppress
from typing import TYPE_CHECKING

from PySide6.QtCore import QEvent, QObject, QPoint, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QGuiApplication, QImage, QPixmap
from PySide6.QtWidgets import QVBoxLayout, QWidget

from wm.ui import icons
from wm.ui.overlay import overlay_window_flags
from wm.ui.theme_manager import theme_manager
from wm.ui.tokens import MOTION, SIZE, SPACE
from wm.ui.widgets import FlyoutSurface, text_label

if TYPE_CHECKING:
    from wm.types import WindowInfo
    from wm.ui.stack_dock import DockItem, StackDock

logger = logging.getLogger(__name__)
_CACHE_SECONDS = 2.0
_PreviewResult = Callable[[QImage | None], None]


def screenshot_allowed(process: str, local_only_apps: Sequence[str]) -> bool:
    """进程名无法确认时也跳过截图，以免误捕获隐私应用。"""
    name = process.strip().casefold()
    return bool(name) and all(name != app.strip().casefold() for app in local_only_apps)


def _warm_backend() -> None:
    # WGC 依赖首次加载可能超过切换预算。先加载模块，不打开捕获会话。
    with suppress(ImportError, OSError):
        importlib.import_module("wm.capture")
        importlib.import_module("windows_capture")


def _grab_image(hwnd: int) -> QImage | None:
    from wm import capture

    try:
        pixels = capture.capture_window(hwnd)
        if capture.is_mostly_black(pixels):
            return None
        h, w = pixels.shape[:2]
        # 拷贝后 QImage 自己持有图像，NumPy 帧可以随工作线程返回而释放。
        return QImage(pixels.data, w, h, pixels.strides[0], QImage.Format.Format_BGR888).copy()
    except (capture.CaptureError, OSError, ValueError):
        logger.debug("叠放窗口截图失败 (hwnd=0x%X)", hwnd, exc_info=True)
        return None


def _close_capture() -> None:
    from wm import capture

    capture.close_all()


class StackCaptures(QObject):
    """串行使用 WGC 的共享会话，截图和清理都离开 GUI 线程。"""

    _ready = Signal(object, object)

    def __init__(self) -> None:
        super().__init__()
        self._worker = ThreadPoolExecutor(max_workers=1, thread_name_prefix="stack-capture")
        self._ready.connect(self._deliver, Qt.ConnectionType.QueuedConnection)
        self._closed = False
        self._warmup = (
            self._worker.submit(_warm_backend)
            if QGuiApplication.platformName() == "windows"
            else None
        )

    @property
    def ready(self) -> bool:
        """首次切换无需在截图队列里等待后端导入。"""
        return self._warmup is None or self._warmup.done()

    def request(
        self, hwnd: int, callback: _PreviewResult, *, thumbnail: QSize | None = None
    ) -> Future[None]:
        def run() -> None:
            try:
                image = _grab_image(hwnd)
                if image is not None and thumbnail is not None:
                    image = image.scaled(
                        thumbnail,
                        Qt.AspectRatioMode.KeepAspectRatio,
                        Qt.TransformationMode.SmoothTransformation,
                    )
            except Exception:
                logger.exception("叠放截图异常 (hwnd=0x%X)", hwnd)
                image = None
            try:
                self._ready.emit(callback, image)
            finally:
                _close_capture()

        return self._worker.submit(run)

    def _deliver(self, callback: _PreviewResult, image: QImage | None) -> None:
        if not self._closed:
            callback(image)

    def release(self) -> None:
        # 在同一个线程排队，确保坞收起时尚在进行的截图不会把黄框重新打开。
        if not self._closed:
            self._worker.submit(_close_capture)

    def shutdown(self) -> None:
        self._closed = True
        self._worker.shutdown(wait=False)


class _StackPreviewCard(FlyoutSurface):
    """标题和缩略图沿用浮出层样式，指针始终落在坞或原应用上。"""

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(overlay_window_flags(), parent)
        self._thumbnail = text_label("")
        self._thumbnail.setFixedSize(SIZE["stack_preview_w"], SIZE["stack_preview_h"])
        self._thumbnail.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._title = text_label("", "caption")
        self._title.setTextFormat(Qt.TextFormat.PlainText)
        self._title.setWordWrap(True)
        self._title.setFixedWidth(SIZE["stack_preview_w"])
        layout = QVBoxLayout(self)
        inset = self.shadow_extent() + SPACE["md"]
        layout.setContentsMargins(inset, inset, inset, inset)
        layout.setSpacing(SPACE["xs"])
        layout.addWidget(self._thumbnail)
        layout.addWidget(self._title)

    def clear(self) -> None:
        self.hide()
        self._thumbnail.clear()

    def thumbnail_size(self, anchor: QPoint) -> QSize:
        screen = QGuiApplication.screenAt(anchor)
        dpr = screen.devicePixelRatio() if screen is not None else self.devicePixelRatioF()
        return self._thumbnail.size() * dpr

    def show_preview(self, text: str, anchor: QPoint, image: QImage | None) -> None:
        self._title.setText(text)
        screen = QGuiApplication.screenAt(anchor)
        dpr = screen.devicePixelRatio() if screen is not None else self.devicePixelRatioF()
        if image is None:
            color = theme_manager().theme.p.text_secondary
            pixmap = icons.pixmap("monitor", color, SIZE["icon_card"], dpr=dpr)
        else:
            pixmap = QPixmap.fromImage(image).scaled(
                self._thumbnail.size() * dpr,
                Qt.AspectRatioMode.KeepAspectRatio,
                Qt.TransformationMode.SmoothTransformation,
            )
            pixmap.setDevicePixelRatio(dpr)
        self._thumbnail.setPixmap(pixmap)
        self.adjustSize()
        x = anchor.x() - self.width() // 2
        y = anchor.y() - self.height() - SPACE["xs"] + self.shadow_extent()
        if screen is not None:
            bounds = screen.availableGeometry()
            x = min(max(x, bounds.left()), max(bounds.left(), bounds.right() + 1 - self.width()))
            y = max(y, bounds.top())
        self.move(x, y)
        self.show()
        self.raise_()


class StackPreview(QObject):
    """防抖悬停，复用最近的截图，收坞后作废未返回的截图。"""

    def __init__(
        self, dock: StackDock, captures: StackCaptures, private_apps: Callable[[], Sequence[str]]
    ) -> None:
        super().__init__(dock)
        self._captures = captures
        self._private_apps = private_apps
        self._processes: dict[int, str] = {}
        self._card = _StackPreviewCard(dock)
        self._item: DockItem | None = None
        self._anchor = QPoint()
        self._cache: dict[int, tuple[float, QImage]] = {}
        self._pending: dict[int, Future[None]] = {}
        self._generation = 0
        self._timer = QTimer(self)
        self._timer.setSingleShot(True)
        self._timer.setTimerType(Qt.TimerType.PreciseTimer)
        self._timer.setInterval(MOTION["stack_preview_delay"])
        self._timer.timeout.connect(self._request_preview)
        dock.hover_changed.connect(self._on_hover)
        dock.installEventFilter(self)

    def set_windows(self, windows: Sequence[WindowInfo]) -> None:
        processes = {w.hwnd: w.process_name for w in windows}
        if processes != self._processes:
            self._clear()
            self._processes = processes

    def _on_hover(self, item: DockItem | None, anchor: QPoint) -> None:
        self._timer.stop()
        self._card.clear()
        self._item, self._anchor = item, anchor
        if item is not None:
            self._timer.start()

    def eventFilter(self, watched: QObject, event: QEvent) -> bool:  # noqa: N802
        if event.type() == QEvent.Type.Hide:
            self._clear()
            self._captures.release()
        return super().eventFilter(watched, event)

    def _clear(self) -> None:
        self._on_hover(None, QPoint())
        self._generation += 1
        for future in self._pending.values():
            future.cancel()
        self._pending.clear()
        self._cache.clear()

    def _allowed(self, hwnd: int) -> bool:
        return screenshot_allowed(self._processes.get(hwnd, ""), self._private_apps())

    def _request_preview(self) -> None:
        item = self._item
        if item is None:
            return
        if not self._allowed(item.hwnd):
            self._display(None)
            return
        cached = self._cache.pop(item.hwnd, None)
        if cached is not None and time.monotonic() - cached[0] < _CACHE_SECONDS:
            self._cache[item.hwnd] = cached
            self._display(cached[1])
        else:
            self._display(None)
            self._request_thumbnail(item.hwnd)

    def _request_thumbnail(self, hwnd: int) -> None:
        if hwnd not in self._pending:
            generation = self._generation
            self._pending[hwnd] = self._captures.request(
                hwnd,
                lambda image: self._receive(hwnd, generation, image),
                thumbnail=self._card.thumbnail_size(self._anchor),
            )

    def _receive(self, hwnd: int, generation: int, image: QImage | None) -> None:
        if generation != self._generation:
            return
        self._pending.pop(hwnd, None)
        if not self._allowed(hwnd):
            image = None
        if image is not None:
            self._cache[hwnd] = (time.monotonic(), image)
        if self._item is not None and self._item.hwnd == hwnd and not self._timer.isActive():
            self._display(image)

    def _display(self, image: QImage | None) -> None:
        if self._item is not None:
            self._card.show_preview(self._item.label, self._anchor, image)


def gallery_screens() -> dict[str, Callable[[], QWidget]]:
    def preview() -> QWidget:
        card = _StackPreviewCard()
        card.show_preview("Edge", QPoint(200, 260), None)
        return card

    return {"stack-hover-preview": preview}
