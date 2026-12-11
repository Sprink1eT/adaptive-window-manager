"""舞台层原型 ①：Qt Quick（QQuickWindow 全屏透明置顶穿透 + ParticleSystem）。"""

from __future__ import annotations

import time
from pathlib import Path

from probe import FrameProbe
from PySide6.QtCore import QMetaObject, QUrl
from PySide6.QtGui import QGuiApplication
from PySide6.QtQml import QQmlApplicationEngine
from PySide6.QtQuick import QQuickWindow

HERE = Path(__file__).resolve().parent


class QuickStage:
    """创建 → ``start()`` 开演 → ``close()`` 销毁；``created_ns`` 用于算“创建到首帧”延迟。"""

    kind = "stage-qquick"

    def __init__(self, particles: int, atlas: Path) -> None:
        self.created_ns = time.perf_counter_ns()
        self.engine = QQmlApplicationEngine()
        self.engine.addImportPath(str(HERE))
        ctx = self.engine.rootContext()
        ctx.setContextProperty("particleCount", particles)
        ctx.setContextProperty("glyphAtlas", QUrl.fromLocalFile(str(atlas)))
        self.engine.load(QUrl.fromLocalFile(str(HERE / "Stage.qml")))
        if not self.engine.rootObjects():
            raise RuntimeError("Stage.qml 加载失败")
        self.window: QQuickWindow = self.engine.rootObjects()[0]
        screen = QGuiApplication.primaryScreen()
        self.window.setGeometry(screen.geometry())
        self.probe = FrameProbe(self.window)
        self.finished_ns = 0
        self.window.finishedChanged.connect(self._on_finished)  # type: ignore[attr-defined]

    def _on_finished(self) -> None:
        self.finished_ns = time.perf_counter_ns()

    @property
    def stamps_ns(self) -> list[int]:
        return self.probe.stamps_ns

    def hwnd(self) -> int:
        return int(self.window.winId())

    def start(self) -> None:
        self.window.show()
        QMetaObject.invokeMethod(self.window, "start")

    def finished(self) -> bool:
        return bool(self.window.property("finished"))

    def close(self) -> None:
        import shiboken6

        self.window.close()
        shiboken6.delete(self.engine)
