"""用单张窗口截图播放叠放切换，完成后才操作真实窗口。"""

from __future__ import annotations

import logging
import time
from collections.abc import Callable
from concurrent.futures import Future

from PySide6.QtCore import QObject, QRectF, QSequentialAnimationGroup, Qt, QTimer, QVariantAnimation
from PySide6.QtGui import QImage, QPainter, QPaintEvent
from PySide6.QtWidgets import QWidget

from wm.types import Rect
from wm.ui import motion
from wm.ui.geometry import physical_to_logical_rect, qt_screens
from wm.ui.overlay import overlay_window_flags
from wm.ui.stack_preview import StackCaptures
from wm.ui.tokens import OFFSET, SCALE_STACK_LIFT

logger = logging.getLogger(__name__)


def _lifted(rect: QRectF) -> QRectF:
    lifted = QRectF(0, 0, rect.width() * SCALE_STACK_LIFT, rect.height() * SCALE_STACK_LIFT)
    lifted.moveCenter(rect.center())
    lifted.translate(0, -OFFSET["stack_lift"])
    return lifted


class _TransitionLayer(QWidget):
    def __init__(self) -> None:
        super().__init__(None, overlay_window_flags())
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
        self._image = QImage()
        self._frame = QRectF()

    def open(self, image: QImage, start: QRectF, lift: QRectF, end: QRectF) -> None:
        # 整段只分配一次窗口表面，Qt 逐帧重绘截图，不挪动任何真实窗口。
        bounds = start.united(lift).united(end).toAlignedRect()
        self.setGeometry(bounds)
        self._image = image
        self.set_frame(start)
        self.show()
        self.raise_()

    def set_frame(self, frame: QRectF) -> None:
        self._frame = frame.translated(-self.x(), -self.y())
        self.update()

    def clear(self) -> None:
        self.hide()
        self._image = QImage()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform)
        painter.drawImage(self._frame, self._image)
        painter.end()


class StackTransition(QObject):
    def __init__(self, captures: StackCaptures) -> None:
        super().__init__()
        self._captures = captures
        self._layer: _TransitionLayer | None = None
        self._done: Callable[[], bool] | None = None
        self._settled: Callable[[], None] | None = None
        self._request: Future[None] | None = None
        self._animation: QSequentialAnimationGroup | None = None
        self._token = 0
        self._started_at = 0.0
        self._played_at: float | None = None
        self._hwnd = 0
        self._deadline = QTimer(self)
        self._deadline.setSingleShot(True)
        self._deadline.setTimerType(Qt.TimerType.PreciseTimer)
        self._deadline.timeout.connect(self.finish_pending)

    def play_transition(
        self,
        hwnd: int,
        from_rect: Rect,
        to_rect: Rect,
        on_done: Callable[[], bool],
        *,
        animated: bool = True,
        on_settled: Callable[[], None] | None = None,
    ) -> bool:
        """接受切换请求；瞬切时直接返回置前操作的结果。"""
        self.finish_pending()
        if not animated or not self._captures.ready or not motion.animations_enabled():
            activated = on_done()
            if activated and on_settled is not None:
                on_settled()
            return activated

        self._token += 1
        token = self._token
        self._hwnd = hwnd
        self._done = on_done
        self._settled = on_settled
        self._started_at = time.perf_counter()
        self._deadline.start(motion.duration("fast"))

        def received(image: QImage | None) -> None:
            if token == self._token:
                self._show_image(image, from_rect, to_rect)

        self._request = self._captures.request(hwnd, received)
        return True

    def _show_image(self, image: QImage | None, from_rect: Rect, to_rect: Rect) -> None:
        self._deadline.stop()
        elapsed_ms = (time.perf_counter() - self._started_at) * 1000
        phase_ms = min(motion.duration("faster"), (motion.duration("normal") - elapsed_ms) // 2)
        if image is None or elapsed_ms >= motion.duration("fast") or phase_ms < motion.FRAME_MS:
            self.finish_pending()
            return

        screens = qt_screens()
        src = physical_to_logical_rect(from_rect, screens)
        dst = physical_to_logical_rect(to_rect, screens)
        start = QRectF(src.x, src.y, src.width, src.height)
        end = QRectF(dst.x, dst.y, dst.width, dst.height)
        lift = _lifted(start)
        if self._layer is None:
            self._layer = _TransitionLayer()
        self._played_at = time.perf_counter()
        self._layer.open(image, start, lift, end)

        group = QSequentialAnimationGroup(self)
        group.addAnimation(self._phase(start, lift, int(phase_ms), "standard"))
        group.addAnimation(self._phase(lift, end, int(phase_ms), "decelerate"))
        group.finished.connect(self.finish_pending)
        self._animation = group
        group.start()
        remaining_ms = motion.duration("normal") - (time.perf_counter() - self._started_at) * 1000
        self._deadline.start(max(0, int(remaining_ms)))

    def _phase(self, start: QRectF, end: QRectF, duration_ms: int, curve: str) -> QVariantAnimation:
        anim = motion.make_animation(self, 0.0, 1.0, speed="faster", curve=curve)
        anim.setDuration(duration_ms)

        def step(progress: float) -> None:
            if self._layer is not None:
                self._layer.set_frame(
                    QRectF(
                        start.topLeft() * (1.0 - progress) + end.topLeft() * progress,
                        start.bottomRight() * (1.0 - progress) + end.bottomRight() * progress,
                    )
                )

        anim.valueChanged.connect(step)
        return anim

    def finish_pending(self) -> None:
        if self._done is None:
            return
        done, self._done = self._done, None
        settled, self._settled = self._settled, None
        played_at, self._played_at = self._played_at, None
        hwnd, started_at = self._hwnd, self._started_at
        self._stop()
        try:
            activated = done()
        finally:
            # 和激活在同一次 Qt 回调内完成，避免抢先露出尚未置前的画面。
            if self._layer is not None:
                self._layer.clear()
            ended_at = time.perf_counter()
            logger.info(
                "叠放切换过渡 (hwnd=0x%X) elapsed_ms=%.1f animation_ms=%.1f",
                hwnd,
                (ended_at - started_at) * 1000,
                (ended_at - played_at) * 1000 if played_at is not None else 0,
            )
        if activated and settled is not None:
            settled()

    def cancel(self) -> None:
        self._done = None
        self._settled = None
        self._played_at = None
        self._stop()
        if self._layer is not None:
            self._layer.clear()

    def _stop(self) -> None:
        self._token += 1
        self._deadline.stop()
        if self._request is not None:
            self._request.cancel()
            self._request = None
        if self._animation is not None:
            self._animation.stop()
            self._animation.deleteLater()
            self._animation = None
