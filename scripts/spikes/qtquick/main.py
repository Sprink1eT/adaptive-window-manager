"""任务 70 原型入口：无边框 Acrylic 圆角 QML 窗口（额度面板一屏）。

用法::

    uv run python scripts/spikes/qtquick/main.py [--material acrylic|mica|mica_alt]
        [--legacy] [--with-widget] [--shots] [--quit-after 5]

按键 1/2/3 切 Acrylic / Mica / Mica Alt。
QSG_RHI_BACKEND=d3d11|opengl|vulkan 可切换渲染后端；QT_QUICK_BACKEND=software 走软件渲染。
截图只写到 ``%LOCALAPPDATA%\\AdaptiveWM\\debug\\qtquick-spike``，不进仓库。
"""

from __future__ import annotations

import argparse
import ctypes
import logging
import os
import sys
from pathlib import Path

import backdrop
import shiboken6
from probe import FrameProbe
from PySide6.QtCore import Property, QObject, Qt, QTimer, QUrl, Signal, Slot
from PySide6.QtGui import QGuiApplication
from PySide6.QtQml import QQmlApplicationEngine
from PySide6.QtQuick import QQuickWindow
from PySide6.QtQuickControls2 import QQuickStyle
from PySide6.QtWidgets import QApplication, QLabel

# 冻结成 exe 后 QML 文件被 PyInstaller 解包到 _MEIPASS，而不是源码目录。
HERE = (
    Path(getattr(sys, "_MEIPASS", ""))
    if getattr(sys, "frozen", False)
    else Path(__file__).resolve().parent
)
logger = logging.getLogger("spike")
MATERIAL_KEYS = {"1": "acrylic", "2": "mica", "3": "mica_alt"}
DEBUG_DIR = Path(os.environ.get("LOCALAPPDATA", ".")) / "AdaptiveWM" / "debug" / "qtquick-spike"
CORNER_RADIUS_DIP = 12


class SpikeBridge(QObject):
    """暴露给 QML 的最小 Python 对象：属性 + 信号 + 槽。"""

    counterChanged = Signal()
    segmentChanged = Signal()
    springDemoChanged = Signal()
    materialRequested = Signal(str)

    def __init__(self) -> None:
        super().__init__()
        self._counter = 0
        self._segment = 0
        self._spring_demo = False

    @Property(int, notify=counterChanged)  # type: ignore[arg-type,misc,untyped-decorator,unused-ignore]
    def counter(self) -> int:
        return self._counter

    @Property(int, notify=segmentChanged)  # type: ignore[arg-type,misc,untyped-decorator,unused-ignore]
    def segment(self) -> int:
        return self._segment

    @Property(bool, notify=springDemoChanged)  # type: ignore[arg-type,misc,untyped-decorator,unused-ignore]
    def springDemo(self) -> bool:
        return self._spring_demo

    @Slot(int)
    def write(self, value: int) -> None:
        # 验收用例 4：Python 端日志 + 属性回写，QML 里的数字随之更新。
        logger.info("[spike] clicked: %s", value)
        self._counter = value
        self.counterChanged.emit()

    @Slot(int)
    def setSegment(self, index: int) -> None:
        if index != self._segment:
            self._segment = index
            self.segmentChanged.emit()

    @Slot(str)
    def setMaterial(self, name: str) -> None:
        self.materialRequested.emit(name)

    def set_spring_demo(self, on: bool) -> None:
        self._spring_demo = on
        self.springDemoChanged.emit()


class SpikeApp:
    """把 QApplication、QML 引擎、桥对象和 DWM 材质接在一起。"""

    def __init__(
        self, *, legacy: bool = False, with_widget: bool = False, style: str = "FluentWinUI3"
    ) -> None:
        self.legacy = legacy
        QQuickStyle.setStyle(style)  # 必须在创建引擎前设置
        self.app = QApplication.instance() or QApplication(sys.argv)
        # 界面是深色玻璃：让 Controls 的 Fluent 样式也走深色配色（跟随系统会是浅色）
        QGuiApplication.styleHints().setColorScheme(Qt.ColorScheme.Dark)
        self.bridge = SpikeBridge()
        self.engine = QQmlApplicationEngine()
        self.engine.addImportPath(str(HERE))  # 让 `import SpikeUi` 找到 qmldir
        self.engine.rootContext().setContextProperty("bridge", self.bridge)
        self.engine.warnings.connect(
            lambda ws: [logger.warning("QML 警告：%s", w.toString()) for w in ws]
        )
        self.engine.load(QUrl.fromLocalFile(str(HERE / "Panel.qml")))
        if not self.engine.rootObjects():
            raise RuntimeError("QML 加载失败（见上方 QML 警告）")
        self.window: QQuickWindow = self.engine.rootObjects()[0]
        self.probe = FrameProbe(self.window)
        self.material = "acrylic"
        self.bridge.materialRequested.connect(self.set_material)
        self.widget = self._make_widget() if with_widget else None
        self._place_window()
        self.window.sceneGraphInitialized.connect(self._log_backend)
        QTimer.singleShot(0, lambda: self.set_material(self.material))

    def _make_widget(self) -> QLabel:
        # 共存验证：同进程里一个普通 Widgets 窗口与 QML 窗口并行存在；
        # 竖条纹底色放在面板正后方，用来肉眼确认材质到底在不在模糊/着色。
        label = QLabel("Widgets 窗口与 QML 窗口同进程共存")
        label.setWindowTitle("Widgets 伙伴窗口")
        label.setStyleSheet(
            "font-size: 28px; color: black; background: qlineargradient(x1:0,y1:0,x2:1,y2:0,"
            "stop:0 #e53935, stop:0.2 #e53935, stop:0.2 #fdd835, stop:0.4 #fdd835,"
            "stop:0.4 #43a047, stop:0.6 #43a047, stop:0.6 #1e88e5, stop:0.8 #1e88e5,"
            "stop:0.8 #ffffff, stop:1 #ffffff);"
        )
        label.resize(760, 620)
        screen = QGuiApplication.primaryScreen().availableGeometry()
        label.move(screen.center().x() - 380, screen.center().y() - 310)
        label.show()
        return label

    def _place_window(self) -> None:
        screen = QGuiApplication.primaryScreen().availableGeometry()
        self.window.setPosition(
            screen.center().x() - self.window.width() // 2,
            screen.center().y() - self.window.height() // 2,
        )

    def _log_backend(self) -> None:
        api = self.window.rendererInterface().graphicsApi()
        screen = self.window.screen()
        logger.info(
            "[spike] backend=%s dpr=%.2f screen=%s refresh=%.1fHz",
            api.name,
            self.window.devicePixelRatio(),
            screen.size().toTuple(),
            screen.refreshRate(),
        )

    def set_material(self, name: str) -> None:
        self.material = name
        dpr = self.window.devicePixelRatio()
        size_px = (round(self.window.width() * dpr), round(self.window.height() * dpr))
        ok = backdrop.apply_material(
            int(self.window.winId()),
            name,
            size_px=size_px,
            radius_px=round(CORNER_RADIUS_DIP * dpr),
            legacy=self.legacy,
        )
        rect = (self.window.x(), self.window.y(), self.window.width(), self.window.height())
        active = ctypes.windll.user32.GetForegroundWindow() == int(self.window.winId())
        logger.info(
            "[spike] material=%s legacy=%s ok=%s rect=%s active=%s",
            name,
            self.legacy,
            ok,
            rect,
            active,
        )

    def shutdown(self) -> None:
        """先销毁 QML 引擎再放掉桥对象，否则退出时 QML 绑定会读到空对象而刷警告。"""
        self.window.close()
        shiboken6.delete(self.engine)  # 立即析构 C++ 引擎，此时桥对象还活着

    def grab_desktop(self, tag: str) -> Path:
        """用桌面截图（含 DWM 合成后的材质）保存窗口所在区域；只写 debug 目录。"""
        DEBUG_DIR.mkdir(parents=True, exist_ok=True)
        dpr = self.window.devicePixelRatio()
        screen = self.window.screen()
        pad = 40
        g = self.window.geometry().adjusted(-pad, -pad, pad, pad)
        pix = screen.grabWindow(0, g.x(), g.y(), g.width(), g.height())
        path = DEBUG_DIR / f"{tag}-{self.material}-dpr{dpr:g}.png"
        pix.save(str(path))
        logger.info("[spike] shot=%s", path)
        return path


class _KeyFilter(QObject):
    def __init__(self, spike: SpikeApp) -> None:
        super().__init__(spike.window)
        self.spike = spike

    def eventFilter(self, obj: QObject, event: object) -> bool:  # noqa: N802
        from PySide6.QtCore import QEvent
        from PySide6.QtGui import QKeyEvent

        if isinstance(event, QKeyEvent) and event.type() == QEvent.Type.KeyPress:
            name = MATERIAL_KEYS.get(event.text())
            if name:
                self.spike.set_material(name)
                return True
        return False


def _run_shots(spike: SpikeApp, tag: str) -> None:
    """依次切三种材质并截图，然后退出（用于无人值守的视觉验证）。"""
    names = list(MATERIAL_KEYS.values())

    def step(i: int) -> None:
        if i >= len(names):
            spike.app.quit()
            return
        spike.set_material(names[i])
        QTimer.singleShot(700, lambda: (spike.grab_desktop(tag), step(i + 1)))

    QTimer.singleShot(1200, lambda: step(0))


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--material", choices=["acrylic", "mica", "mica_alt"], default="acrylic")
    p.add_argument("--legacy", action="store_true", help="强制走 Win10 回退路径")
    p.add_argument("--with-widget", action="store_true", help="同进程再开一个 Widgets 窗口")
    p.add_argument("--shots", default="", help="截图标签；给了就依次切材质截图后退出")
    p.add_argument(
        "--style", default="FluentWinUI3", help="Qt Quick Controls 样式：FluentWinUI3 / Basic"
    )
    p.add_argument("--topmost", action="store_true", help="窗口置顶（外部截图验证用）")
    p.add_argument("--quit-after", type=float, default=0, help="N 秒后自动退出（0=不退出）")
    return p.parse_args(argv)


def main() -> int:
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(name)s %(message)s")
    args = parse_args()
    QQuickWindow.setDefaultAlphaBuffer(True)  # 透明清屏色需要带 alpha 的交换链
    spike = SpikeApp(legacy=args.legacy, with_widget=args.with_widget, style=args.style)
    spike.material = args.material
    spike.window.installEventFilter(_KeyFilter(spike))
    if args.shots or args.topmost:
        # 无人值守截图时置顶，避免被别的窗口盖住后截到无关内容。
        spike.window.setFlag(Qt.WindowType.WindowStaysOnTopHint, True)
    spike.window.raise_()
    spike.window.requestActivate()
    if args.shots:
        _run_shots(spike, args.shots)
    if args.quit_after:
        QTimer.singleShot(int(args.quit_after * 1000), spike.app.quit)
    code = spike.app.exec()
    spike.shutdown()
    logger.info("[spike] exit code=%s", code)
    return int(code)


if __name__ == "__main__":
    raise SystemExit(main())
