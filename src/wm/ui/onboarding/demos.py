"""循环动画 Demo 控件：``paintEvent`` 自绘，``motion.FrameClock`` 驱动。

生命周期是这个文件最要紧的部分（动画控件最常见的两个事故就出在这里）：

- **不空转**：只有“允许动画 + 可见 + 未暂停”三者同时成立才订阅 ``FrameClock``；
  隐藏 / 关闭 / 暂停 / 销毁都会退订，``FrameClock`` 无人订阅时会自己停表。
- **不炸**：控件的 C++ 对象先于 Python 对象销毁时，帧回调里再碰它会抛
  ``Internal C++ object already deleted``。所以退订不依赖 ``self``——销毁信号里用只读
  共享的订阅号直接退订，帧回调里也兜住 ``RuntimeError`` 自行退订。
- **可降级**：``rich_motion()`` 为假（系统关动画 / 远程桌面 / 已掉帧）时根本不订阅，
  只画一张清晰的静态关键帧。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import QRectF, Qt
from PySide6.QtGui import QCloseEvent, QHideEvent, QMouseEvent, QPainter, QPaintEvent, QShowEvent
from PySide6.QtWidgets import QSizePolicy, QWidget

from wm.ui import motion
from wm.ui.onboarding import demo_paint as dp
from wm.ui.onboarding import timeline as tl
from wm.ui.theme import Theme
from wm.ui.theme_manager import theme_manager
from wm.ui.widgets.base import ThemeAware

_PAINTERS: dict[str, Callable[..., None]] = {
    "fit": dp.paint_fit,
    "arrange": dp.paint_arrange,
    "stack": dp.paint_stack,
    "edge": dp.paint_edge,
}
DEMO_MIN_HEIGHT = 220  # 舞台最小高度（逻辑像素），保证四个 Demo 里的元素都看得清
HINT_PAUSE = "点击可暂停或继续演示"


class DemoCanvas(QWidget, ThemeAware):
    """一个循环 Demo。``set_kind`` 换内容；``animated=False`` 强制只画静态关键帧（图库 / 测试）。"""

    def __init__(
        self, kind: str = "fit", *, animated: bool = True, parent: QWidget | None = None
    ) -> None:
        super().__init__(parent)
        self.setObjectName("OnboardingDemo")
        self.setMinimumHeight(DEMO_MIN_HEIGHT)
        self.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Expanding)
        self.setFocusPolicy(Qt.FocusPolicy.NoFocus)
        self._kind = kind
        self._animated = animated
        self._paused = False
        self._t = 0.0
        # 订阅号放在共享列表里：销毁信号的回调不能引用 self（那时 C++ 对象已经没了）
        self._sub: list[int] = []
        self._theme: Theme = theme_manager().theme
        sub = self._sub
        self.destroyed.connect(lambda *_: _unsubscribe(sub))
        if animated:
            self.setToolTip(HINT_PAUSE)
        self._watch_theme()

    # -- 对外状态 -------------------------------------------------------------

    @property
    def kind(self) -> str:
        return self._kind

    @property
    def running(self) -> bool:
        """是否正在订阅帧时钟（测试断言“不空转”用）。"""
        return bool(self._sub)

    @property
    def static(self) -> bool:
        """当前是否只画静态关键帧。"""
        return not self._animated or not motion.rich_motion()

    @property
    def progress(self) -> float:
        """当前循环进度 0–1；静态时返回静态关键帧的位置。"""
        return tl.STATIC_T[self._kind] if self.static else self._t

    def set_kind(self, kind: str) -> None:
        if kind not in tl.FRAME_FUNCS:
            raise ValueError(f"未知的 Demo 种类：{kind!r}（可选 {sorted(tl.FRAME_FUNCS)}）")
        self._kind = kind
        self._t = 0.0  # 每次换卡都从头演示
        self._sync()
        self.update()

    def set_paused(self, paused: bool) -> None:
        self._paused = paused
        self._sync()

    @property
    def paused(self) -> bool:
        return self._paused

    def stop(self) -> None:
        """彻底退订（窗口关闭 / 应用退出时调用）；之后再次显示会按条件重新订阅。"""
        _unsubscribe(self._sub)

    # -- 订阅管理 -------------------------------------------------------------

    def _sync(self) -> None:
        """按“允许动画 + 可见 + 未暂停”决定订阅还是退订。"""
        want = self.isVisible() and not self._paused and not self.static
        if want and not self._sub:
            self._sub.append(motion.FrameClock.shared().subscribe(self._advance))
        elif not want:
            _unsubscribe(self._sub)

    def _advance(self, dt: float) -> None:
        try:
            self._t = (self._t + dt / tl.CYCLE_SECONDS) % 1.0
            if motion.FrameClock.shared().degraded:
                self._sync()  # 中途掉帧：降级成静态并退订
            self.update()
        except RuntimeError:  # C++ 对象已销毁：只能退订，别的什么都不要碰
            _unsubscribe(self._sub)

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802
        super().showEvent(event)
        self._sync()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802
        super().hideEvent(event)
        self.stop()  # hideEvent 触发时可见标志可能还没更新，直接退订最稳

    def closeEvent(self, event: QCloseEvent) -> None:  # noqa: N802
        self.stop()
        super().closeEvent(event)

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if event.button() == Qt.MouseButton.LeftButton and not self.static:
            self.set_paused(not self._paused)
        super().mousePressEvent(event)

    # -- 主题与绘制 -----------------------------------------------------------

    def on_theme_changed(self, theme: Theme) -> None:
        self._theme = theme
        self.update()

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing)
        stage = QRectF(self.rect()).adjusted(1, 1, -1, -1)
        dp.paint_stage(painter, stage, self._theme)
        painter.setClipRect(stage)
        frame = tl.FRAME_FUNCS[self._kind](self.progress)
        _PAINTERS[self._kind](painter, stage, frame, self._theme)
        painter.end()


def _unsubscribe(sub: list[int]) -> None:
    """退订并清空订阅号；重复调用无害。"""
    while sub:
        motion.FrameClock.shared().unsubscribe(sub.pop())
