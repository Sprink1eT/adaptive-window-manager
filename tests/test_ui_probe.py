"""任务 14：探测浮层、结果提示、微调模式与自动探测接入的单元测试。

全部可以在 Linux 上运行：

- Qt 使用 offscreen 平台（不需要显示器）；
- 探测流程使用假执行器 / 假界面 / 假窗口操作，不会导入 wm.capture / wm.uia / wm.scorer；
- ``wm.app`` 顶层导入了 ``wm.winapi``，后者在模块顶层用到 Windows 专有的
  ``ctypes.WINFUNCTYPE``。为了在 Linux 上测 AppController，这里在导入前补一个同签名的
  ``CFUNCTYPE`` 别名（只影响导入，真正的 Win32 调用都被 monkeypatch 掉了）。
"""

from __future__ import annotations

import ctypes
import os
import sys
import threading
import time
from collections.abc import Callable
from dataclasses import replace
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
if sys.platform != "win32" and not hasattr(ctypes, "WINFUNCTYPE"):
    ctypes.WINFUNCTYPE = ctypes.CFUNCTYPE  # type: ignore[attr-defined]

import pytest  # noqa: E402
from PySide6.QtCore import QRect, Qt  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from wm import winapi  # noqa: E402
from wm._winapi_undo import UndoRestoreError  # noqa: E402
from wm.app import APP_NAME, MSG_UNDO_DONE, AppController  # noqa: E402
from wm.hotkey import MOD_NOREPEAT, MOD_SHIFT, HotkeyManager  # noqa: E402
from wm.prober import ProbeConfig, ProbeResult  # noqa: E402
from wm.store import ProfileStore, make_key  # noqa: E402
from wm.tray import TrayController  # noqa: E402
from wm.types import (  # noqa: E402
    Anchor,
    MonitorInfo,
    Profile,
    ProfileSource,
    Rect,
    WindowInfo,
)
from wm.ui import geometry, motion, texts, theme  # noqa: E402
from wm.ui.overlay import BORDER_WIDTH, HALO, ProbeOverlay, compute_layout  # noqa: E402
from wm.ui.probe_flow import (  # noqa: E402
    CANCEL_HOTKEY_NAME,
    FINE_TUNE_BACK_NAME,
    FINE_TUNE_NUDGES,
    FINE_TUNE_SAVE_NAME,
    ProbeFlow,
)
from wm.ui.probe_runner import ProbeRunner  # noqa: E402
from wm.ui.probe_ui import ProbeUi  # noqa: E402
from wm.ui.toast import TOAST_WIDTH, ResultToast, preview_toast  # noqa: E402
from wm.winapi import WindowAccessDenied  # noqa: E402


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    """复用或创建无头 QApplication 实例。"""
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


def _wait_until(qapp: QApplication, cond: Callable[[], bool], timeout_s: float = 5.0) -> bool:
    """一边处理 Qt 事件一边等条件成立（有超时，绝不死等）。"""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        qapp.processEvents()
        if cond():
            return True
        time.sleep(0.005)
    return cond()


# ---------------------------------------------------------------------------
# 测试替身
# ---------------------------------------------------------------------------


class _Sig:
    """极简信号：connect + emit，同步调用。"""

    def __init__(self) -> None:
        self._slots: list[Callable[..., Any]] = []

    def connect(self, slot: Callable[..., Any]) -> None:
        self._slots.append(slot)

    def emit(self, *args: Any) -> None:
        for slot in list(self._slots):
            slot(*args)


class _FakeRunner:
    """假探测执行器：start 只记录，测试手动调用 finish / fail 模拟结束。"""

    def __init__(self) -> None:
        self.progress = _Sig()
        self.finished = _Sig()
        self.failed = _Sig()
        self.started: list[WindowInfo] = []
        self.cancel_calls = 0
        self.wait_calls: list[float] = []
        self.running = False
        self.max_steps = 24

    def start(self, win: WindowInfo) -> bool:
        if self.running:
            return False
        self.started.append(win)
        self.running = True
        return True

    def cancel(self) -> None:
        self.cancel_calls += 1

    def wait(self, timeout_s: float) -> bool:
        self.wait_calls.append(timeout_s)
        return True

    def finish(self, win: WindowInfo, result: ProbeResult) -> None:
        self.running = False
        self.finished.emit(win, result)

    def fail(self, win: WindowInfo, exc: BaseException) -> None:
        self.running = False
        self.failed.emit(win, exc)


class _FakeUi:
    """假界面：记录每次调用，信号由测试手动 emit（模拟用户点按钮）。"""

    def __init__(self) -> None:
        self.keep_requested = _Sig()
        self.undo_requested = _Sig()
        self.fine_tune_requested = _Sig()
        self.save_requested = _Sig()
        self.back_requested = _Sig()
        self.calls: list[tuple[Any, ...]] = []
        self.progress_visible = False
        self.result_visible = False

    def show_progress(self, rect: Rect, step: int) -> None:
        self.progress_visible = True
        self.calls.append(("progress", rect, step))

    def hide_progress(self) -> None:
        self.progress_visible = False
        self.calls.append(("hide_progress",))

    def show_result(self, text: str, work_area: Rect, timeout_ms: int) -> None:
        self.result_visible = True
        self.calls.append(("result", text, work_area, timeout_ms))

    def show_fine_tune(self, rect: Rect) -> None:
        self.progress_visible = True  # 微调边框与探测浮层是同一个窗口
        self.calls.append(("fine_tune", rect))

    def update_fine_tune(self, rect: Rect) -> None:
        self.calls.append(("update_fine_tune", rect))

    def close_result(self) -> None:
        self.result_visible = False
        self.calls.append(("close_result",))

    def close_all(self) -> None:
        self.result_visible = False
        self.progress_visible = False
        self.calls.append(("close_all",))

    def kinds(self) -> list[str]:
        return [str(c[0]) for c in self.calls]


class _FakeUndo:
    """假撤销栈：记录压栈 / 弹栈次数。"""

    def __init__(self) -> None:
        self.stack: list[list[int]] = []
        self.restored: list[list[int]] = []
        self.discarded: list[list[int]] = []
        self.raise_on_pop: BaseException | None = None

    def __len__(self) -> int:
        return len(self.stack)

    def push(self, windows: list[WindowInfo]) -> None:
        self.stack.append([w.hwnd for w in windows])

    def pop_and_restore(self) -> bool:
        if not self.stack:
            return False
        self.restored.append(self.stack.pop())
        if self.raise_on_pop is not None:
            raise self.raise_on_pop
        return True

    def discard_top(self) -> bool:
        if not self.stack:
            return False
        self.discarded.append(self.stack.pop())
        return True


class _FakeOps:
    """假窗口操作：set_rect 记录，read_rect 返回最近一次设置的矩形（可模拟应用最小宽度）。"""

    def __init__(self, *, minimized: bool = False, min_width: int = 0) -> None:
        self.minimized = minimized
        self.min_width = min_width
        self.set_calls: list[tuple[int, Rect]] = []
        self.current: Rect | None = None
        self.alive = True
        self.foreground = 0x3001

    def is_minimized(self, hwnd: int) -> bool:
        del hwnd
        return self.minimized

    def set_rect(self, hwnd: int, rect: Rect) -> None:
        self.set_calls.append((hwnd, rect))
        self.current = Rect(rect.x, rect.y, max(rect.width, self.min_width), rect.height)

    def read_rect(self, hwnd: int) -> Rect | None:
        del hwnd
        return self.current

    def exists(self, hwnd: int) -> bool:
        del hwnd
        return self.alive

    def foreground_hwnd(self) -> int:
        return self.foreground


class _Clock:
    def __init__(self) -> None:
        self.now = 1000.0

    def __call__(self) -> float:
        return self.now


def _make_win(
    *,
    hwnd: int = 0x3001,
    rect: Rect | None = None,
    work_area: Rect | None = None,
) -> WindowInfo:
    return WindowInfo(
        hwnd=hwnd,
        process_name="Weixin.exe",
        class_name="Qt51514QWindowIcon",
        title="微信",
        rect=rect if rect is not None else Rect(100, 80, 1600, 1000),
        monitor=MonitorInfo(
            handle=0x10001,
            work_area=work_area if work_area is not None else Rect(0, 0, 2560, 1392),
            dpi=144,
            resolution=(2560, 1440),
        ),
        min_size=None,
    )


def _ok_result(win: WindowInfo, best: Rect, *, score: float = 0.9) -> ProbeResult:
    profile = Profile(
        key=make_key(win),
        width=best.width,
        height=best.height,
        anchor=Anchor.KEEP,
        source=ProfileSource.AUTO,
        score=score,
        updated_at=0.0,
    )
    return ProbeResult(
        profile=profile, original_rect=win.rect, best_rect=best, status="ok", elapsed_s=2.5
    )


def _status_result(win: WindowInfo, status: str) -> ProbeResult:
    return ProbeResult(profile=None, original_rect=win.rect, best_rect=None, status=status)


class _Env:
    """一套组装好的 ProbeFlow 与它的全部替身。"""

    def __init__(self, qapp: QApplication, *, ops: _FakeOps | None = None) -> None:
        self.store = ProfileStore(":memory:")
        self.undo = _FakeUndo()
        self.runner = _FakeRunner()
        self.ui = _FakeUi()
        self.ops = ops or _FakeOps()
        self.clock = _Clock()
        self.messages: list[str] = []
        self.records: list[Any] = []
        self.registered: dict[int, tuple[int, int]] = {}
        self.hotkeys = HotkeyManager(
            qapp,
            register_fn=self._register,
            unregister_fn=lambda _h, hid: self.registered.pop(hid, None) is not None,
        )
        self.flow = ProbeFlow(
            store=self.store,
            undo_stack=self.undo,  # type: ignore[arg-type]
            hotkeys=self.hotkeys,
            notify=self.messages.append,
            runner=self.runner,  # type: ignore[arg-type]
            ui=self.ui,  # type: ignore[arg-type]
            window_ops=self.ops,
            friendly_name=lambda _w: "微信",
            defer=lambda cb: cb,  # 测试里热键回调直接执行
            clock=self.clock,
            on_record=self.records.append,
        )

    def _register(self, _hwnd: int, hotkey_id: int, mods: int, vk: int) -> bool:
        self.registered[hotkey_id] = (mods, vk)
        return True

    def names(self) -> set[str]:
        return set(self.hotkeys._by_name)

    def fire(self, name: str) -> None:
        assert self.hotkeys._handle_hotkey_id(self.hotkeys._by_name[name].hotkey_id)

    def close(self) -> None:
        self.flow.shutdown()
        self.hotkeys.unregister_all()
        self.store.close()


@pytest.fixture
def env(qapp: QApplication) -> Any:
    e = _Env(qapp)
    yield e
    e.close()


# ---------------------------------------------------------------------------
# 1. 纯函数：坐标换算、卡片位置、微调尺寸、配色、文案
# ---------------------------------------------------------------------------


def test_physical_to_logical_identity_and_scaled_primary() -> None:
    """100% 缩放原样返回；150% 缩放的主屏上物理坐标除以 1.5。"""
    plain = [geometry.ScreenGeom(0, 0, 2560, 1440, 1.0)]
    assert geometry.physical_to_logical_rect(Rect(10, 20, 300, 400), plain) == Rect(
        10, 20, 300, 400
    )

    scaled = [geometry.ScreenGeom(0, 0, 1707, 960, 1.5)]
    assert geometry.physical_to_logical_rect(Rect(300, 150, 1500, 900), scaled) == Rect(
        200, 100, 1000, 600
    )
    assert geometry.physical_to_logical_point(300, 150, scaled[0]) == (200.0, 100.0)


def test_physical_to_logical_secondary_screen_uses_its_own_origin_and_dpr() -> None:
    """副屏的换算以副屏左上角为原点、用副屏自己的缩放比例。"""
    screens = [
        geometry.ScreenGeom(0, 0, 2560, 1440, 1.0),
        geometry.ScreenGeom(2560, 0, 1920, 1080, 2.0),  # 物理 3840×2160
    ]
    rect = Rect(2560 + 400, 200, 800, 600)
    assert geometry.find_screen(2960, 300, screens) is screens[1]
    assert geometry.physical_to_logical_rect(rect, screens) == Rect(2560 + 200, 100, 400, 300)
    # 不在任何屏幕上的点：取最近的一块；没有屏幕时原样返回
    assert geometry.find_screen(-50, 100, screens) is screens[0]
    assert geometry.find_screen(0, 0, []) is None
    assert geometry.physical_to_logical_rect(rect, []) == rect


def test_place_card_prefers_outside_then_inside() -> None:
    """卡片优先放在窗口外左上方，其次左下方，都放不下才放进窗口内。"""
    bounds = Rect(0, 0, 1920, 1080)
    above = geometry.place_card(Rect(100, 200, 800, 600), 240, 30, bounds)
    assert above == Rect(100, 200 - 8 - 30, 240, 30)

    below = geometry.place_card(Rect(100, 0, 800, 600), 240, 30, bounds)
    assert below == Rect(100, 608, 240, 30)

    maximized = geometry.place_card(Rect(0, 0, 1920, 1080), 240, 30, bounds)
    assert maximized == Rect(16, 16, 240, 30)


def test_bottom_right_rect() -> None:
    assert geometry.bottom_right_rect(Rect(0, 0, 1920, 1040), 380, 120) == Rect(
        1920 - 380 - 16, 1040 - 120 - 16, 380, 120
    )


def test_fine_tune_rect_math_and_clamps() -> None:
    """方向键改尺寸：左上角不动、不小于下限、不超出工作区（越界时整体平移回来）。"""
    work = Rect(0, 0, 2560, 1392)
    cur = Rect(100, 80, 1280, 860)
    assert geometry.fine_tune_rect(cur, 10, 0, work) == Rect(100, 80, 1290, 860)
    assert geometry.fine_tune_rect(cur, 0, -1, work) == Rect(100, 80, 1280, 859)
    # 下限
    small = Rect(100, 80, 125, 125)
    assert geometry.fine_tune_rect(small, -10, -10, work) == Rect(
        100, 80, geometry.FINE_TUNE_MIN_SIZE_PX, geometry.FINE_TUNE_MIN_SIZE_PX
    )
    # 贴右边继续变宽：宽度照加，位置左移保持在工作区内
    edge = Rect(2560 - 1280, 80, 1280, 860)
    assert geometry.fine_tune_rect(edge, 10, 0, work) == Rect(2560 - 1290, 80, 1290, 860)
    # 不超过工作区
    full = Rect(0, 0, 2560, 1392)
    assert geometry.fine_tune_rect(full, 10, 10, work) == full


def test_accent_color_parsing_and_reader_fallbacks() -> None:
    """AccentColor 是 0xAABBGGRR，ColorizationColor 是 0xAARRGGBB；读不到用默认蓝。"""
    assert theme.abgr_dword_to_hex(0xFFD47800) == "#0078D4"
    assert theme.argb_dword_to_hex(0xC40078D4) == "#0078D4"
    assert theme.abgr_dword_to_hex(0xFF2211AA) == "#AA1122"

    values: dict[str, int] = {"AccentColor": 0xFF0000FF, "ColorizationColor": 0xFF00FF00}
    assert theme.read_accent_color(values.get) == "#FF0000"
    assert theme.read_accent_color({"ColorizationColor": 0xFF00FF00}.get) == "#00FF00"
    assert theme.read_accent_color(lambda _n: None) == theme.DEFAULT_ACCENT

    def _boom(_name: str) -> int | None:
        raise OSError("registry unavailable")

    assert theme.read_accent_color(_boom) == theme.DEFAULT_ACCENT


def test_transparency_enabled_reads_registry_and_falls_back() -> None:
    """EnableTransparency=0 表示关闭透明效果；缺失或读取失败按 Windows 默认（开启）处理。"""
    assert theme.transparency_enabled({"EnableTransparency": 1}.get) is True
    assert theme.transparency_enabled({"EnableTransparency": 0}.get) is False
    assert theme.transparency_enabled(lambda _name: None) is True

    def _boom(_name: str) -> int | None:
        raise OSError("registry unavailable")

    assert theme.transparency_enabled(_boom) is True


def test_transparency_enabled_defaults_on_non_windows(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(theme.sys, "platform", "linux")
    assert theme.transparency_enabled() is True


def test_theme_lightness_and_build() -> None:
    """亮 / 暗判断；Theme.build 按亮暗选中性色，强调色派生出按钮底和其上的字色。"""
    assert theme.is_dark_lightness(30) is True
    assert theme.is_dark_lightness(240) is False
    dark = theme.Theme.build(True, "#123456")
    light = theme.Theme.build(False, "#123456")
    assert dark.dark and not light.dark
    assert dark.p.text != light.p.text
    assert dark.p.flyout != light.p.flyout
    assert dark.accent.base == light.accent.base == "#123456"
    for t in (dark, light):
        assert theme.contrast_ratio(t.accent.on_fill, t.accent.fill) >= 4.5


def test_texts_toast_progress_countdown() -> None:
    """结果文案、面积百分比、进度与倒计时格式。"""
    original = Rect(0, 0, 1600, 1000)
    assert texts.format_toast_text(original, Rect(0, 0, 1280, 860)) == (
        "已适配 1280×860，比原来小 31%"
    )
    assert texts.format_change(Rect(0, 0, 1000, 1000), Rect(0, 0, 1100, 1000)) == "比原来大 10%"
    assert texts.format_change(original, original) == "与原来大小相同"
    assert texts.format_progress_text(3, Rect(0, 0, 1280, 860)) == (
        "正在测量 · 第 3 步 · 1280×860 · Esc 取消"
    )
    assert texts.format_progress_text(0, Rect(0, 0, 1280, 860)).startswith("准备测量")
    assert texts.split_progress_caption("正在测量 · 第 3 步 · 1280×860 · Esc 取消") == (
        "正在测量",
        " · 第 3 步 · 1280×860",
        True,
    )
    assert texts.split_progress_caption("准备测量") == ("准备测量", "", False)
    assert texts.split_toast_text("已适配 1280×860，比原来小 23%") == (
        "已适配 1280×860",
        "比原来小 23%",
    )
    assert texts.split_toast_text("已适配 1280×860") == ("已适配 1280×860", "")
    assert texts.format_countdown(8000) == "8 秒后自动保留"
    assert texts.format_countdown(7001) == "8 秒后自动保留"
    assert texts.format_countdown(7000) == "7 秒后自动保留"
    assert texts.format_countdown(0) == "0 秒后自动保留"
    assert texts.format_fine_tune_text(Rect(0, 0, 1290, 860)) == "微调中 1290×860"


# ---------------------------------------------------------------------------
# 2. 窗口部件（offscreen）
# ---------------------------------------------------------------------------


def test_overlay_flags_geometry_and_paint(qapp: QApplication) -> None:
    """浮层：鼠标穿透、不抢焦点、无任务栏、置顶；边框围在目标外侧；绘制不报错。"""
    overlay = ProbeOverlay()
    flags = overlay.windowFlags()
    for flag in (
        Qt.WindowType.WindowTransparentForInput,
        Qt.WindowType.WindowDoesNotAcceptFocus,
        Qt.WindowType.Tool,
        Qt.WindowType.WindowStaysOnTopHint,
        Qt.WindowType.FramelessWindowHint,
    ):
        assert flags & flag
    assert overlay.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)
    assert overlay.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)

    target = Rect(100, 100, 400, 300)
    overlay.show_target(target, "正在测量 · 第 3 步 · 400×300 · Esc 取消")
    qapp.processEvents()
    assert overlay.isVisible()
    border = QRect(
        100 - BORDER_WIDTH, 100 - BORDER_WIDTH, 400 + 2 * BORDER_WIDTH, 300 + 2 * BORDER_WIDTH
    )
    assert overlay.geometry().contains(border)
    assert overlay.geometry().top() < border.top()  # 卡片放在了窗口外的上方
    assert not overlay.grab().isNull()

    capsule = overlay.capsule_rect()
    assert capsule is not None and overlay.geometry().contains(capsule)  # 窗口范围包含胶囊
    assert capsule.bottom() < border.top()

    overlay.show_target(target, None)  # 微调：只画边框 + 尺寸标签，不画胶囊
    ring = border.adjusted(
        -(HALO - BORDER_WIDTH), -(HALO - BORDER_WIDTH), HALO - BORDER_WIDTH, HALO - BORDER_WIDTH
    )
    assert overlay.geometry().contains(ring)
    assert overlay.caption is None
    assert overlay.capsule_rect() is None
    assert overlay.size_tags == ("400", "300")
    w_tag, h_tag = overlay.tag_rects()
    assert w_tag is not None and h_tag is not None
    assert overlay.geometry().contains(w_tag) and overlay.geometry().contains(h_tag)
    assert abs(w_tag.center().x() - border.center().x()) <= 1  # 顶边中点
    assert abs(h_tag.center().y() - border.center().y()) <= 1  # 右边中点
    assert not overlay.grab().isNull()
    overlay.hide()
    overlay.deleteLater()


def test_toast_buttons_signals_and_fine_tune_mode(qapp: QApplication) -> None:
    """提示卡片：按钮发出对应信号；微调模式切换按钮并暂停倒计时。"""
    toast = ResultToast()
    flags = toast.windowFlags()
    assert flags & Qt.WindowType.WindowDoesNotAcceptFocus
    assert flags & Qt.WindowType.Tool
    assert not flags & Qt.WindowType.WindowTransparentForInput  # 按钮要能点
    assert toast.testAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating)

    got: list[Any] = []
    toast.keep_requested.connect(lambda auto: got.append(("keep", auto)))
    toast.undo_requested.connect(lambda: got.append("undo"))
    toast.fine_tune_requested.connect(lambda: got.append("fine"))
    toast.save_requested.connect(lambda: got.append("save"))
    toast.back_requested.connect(lambda: got.append("back"))

    toast.show_result("已适配 1280×860，比原来小 23%", Rect(0, 0, 800, 600), 8000)
    qapp.processEvents()
    assert toast.mode == "result"
    assert toast.isVisible()
    assert toast.title_text == "已适配 1280×860"
    assert toast.detail_text == "比原来小 23% · 8 秒后自动保留"
    assert toast.countdown_running
    assert toast.glyph_icon == "check"
    # 右下角：卡片本体（不含阴影外圈）距工作区右 / 下边正好 16 px，宽 380
    card = toast.card_rect()
    assert round(card.right()) == 800 - 16
    assert round(card.bottom()) == 600 - 16
    assert round(card.width()) == TOAST_WIDTH
    assert toast.geometry().contains(card.toAlignedRect())  # 阴影外圈在窗口里
    for text in ("保留", "撤销", "微调"):
        btn = toast.button(text)
        assert btn is not None and not btn.isHidden()
        assert btn.focusPolicy() == Qt.FocusPolicy.NoFocus
    for text in ("保存", "返回"):
        btn = toast.button(text)
        assert btn is not None and btn.isHidden()
    assert not toast.grab().isNull()

    for text in ("保留", "撤销", "微调"):
        btn = toast.button(text)
        assert btn is not None
        btn.click()
    assert got == [("keep", False), "undo", "fine"]

    toast.show_fine_tune("微调中 1280×860")
    assert toast.mode == "fine_tune"
    assert not toast.countdown_running
    assert "Enter" in toast.detail_text
    assert toast.countdown_bar_rect() is None  # 微调模式隐藏倒计时
    assert toast.glyph_icon == "resize"
    assert not toast.key_hints.isHidden()
    toast.update_fine_tune("微调中 1290×860")
    assert toast.title_text == "微调中 1290×860"
    for text in ("保存", "返回"):
        btn = toast.button(text)
        assert btn is not None and not btn.isHidden()
        btn.click()
    assert got[-2:] == ["save", "back"]

    toast.close_toast()  # 淡出后隐藏
    assert toast.mode == "hidden"
    assert _wait_until(qapp, lambda: not toast.isVisible(), timeout_s=3.0)
    toast.deleteLater()


def test_toast_auto_keep_after_timeout(qapp: QApplication) -> None:
    """倒计时结束后自动发出 keep_requested(True)，且只发一次。"""
    toast = ResultToast()
    got: list[bool] = []
    toast.keep_requested.connect(got.append)
    toast.show_result("已适配 1280×860，比原来小 23%", Rect(0, 0, 800, 600), 150)
    assert _wait_until(qapp, lambda: bool(got), timeout_s=3.0)
    qapp.processEvents()
    assert got == [True]
    assert not toast.countdown_running
    toast.close_toast()
    toast.deleteLater()


@pytest.mark.usefixtures("enable_animations")
def test_overlay_breathing_follows_visibility(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """探测中呼吸；隐藏即停（不空转）；微调模式不呼吸；系统关闭动画时不呼吸。"""
    overlay = ProbeOverlay()
    target = Rect(200, 200, 400, 300)
    overlay.show_target(target, "正在测量 · 第 1 步 · 400×300 · Esc 取消")
    assert overlay.breathing
    assert _wait_until(qapp, lambda: overlay.breath < 0.99, timeout_s=3.0)
    assert 0.65 - 1e-6 <= overlay.breath <= 1.0
    overlay.hide()
    assert not overlay.breathing
    assert overlay.breath == 1.0
    overlay.show()
    assert overlay.breathing  # 重新显示后继续
    overlay.show_target(target, None)
    assert not overlay.breathing  # 微调：实线不呼吸
    overlay.hide()

    monkeypatch.setattr(motion, "animations_enabled", lambda: False)
    overlay.show_target(target, "正在测量 · 第 1 步 · 400×300 · Esc 取消")
    assert overlay.isVisible() and not overlay.breathing
    assert overlay.breath == 1.0
    overlay.hide()
    overlay.deleteLater()


def test_overlay_layout_flips_capsule_inside_near_screen_edge() -> None:
    """胶囊放不到窗口外（贴屏幕顶 / 最大化）时翻到内侧；窗口范围总是包含胶囊和光晕。"""
    screen = Rect(0, 0, 1920, 1080)
    normal = compute_layout(Rect(300, 300, 800, 500), screen, (300, 32), None)
    assert normal.capsule is not None
    assert normal.capsule.bottom() < 300 - HALO  # 在窗口外上方，不压住光晕
    near_top = compute_layout(Rect(300, 10, 800, 500), screen, (300, 32), None)
    assert near_top.capsule is not None and near_top.capsule.top() > 10 + 500  # 翻到下方
    maxed = compute_layout(Rect(0, 0, 1920, 1080), screen, (300, 32), None)
    assert maxed.capsule is not None
    assert maxed.capsule.left() > 0 and maxed.capsule.top() > 0  # 窗口内左上角
    for lay in (normal, near_top, maxed):
        assert lay.capsule is not None
        whole = lay.window
        assert whole.contains(lay.capsule.toAlignedRect())
        assert whole.contains(lay.ring().toAlignedRect())
    # 尺寸标签贴边时被钳回屏幕内
    tags = compute_layout(Rect(0, 0, 1920, 1080), screen, None, (40, 32))
    assert tags.width_tag is not None and tags.width_tag.top() >= 0
    assert tags.height_tag is not None and tags.height_tag.right() <= 1920


def test_toast_countdown_bar_fraction_and_clip(qapp: QApplication) -> None:
    """倒计时细线长度 = 卡片宽 × 剩余比例，贴在卡片底边内侧；悬停暂停倒计时。"""
    toast = ResultToast()
    toast.show_result("已适配 1280×860，比原来小 23%", Rect(0, 0, 1600, 900), 8000)
    bar = toast.countdown_bar_rect()
    card = toast.surface_rect()
    assert bar is not None
    assert bar.width() == pytest.approx(card.width())
    assert bar.bottom() == pytest.approx(card.bottom())
    assert bar.height() == 2
    toast._remaining_ms = 2000  # noqa: SLF001 - 直接设剩余时间看比例
    assert toast.countdown_fraction == pytest.approx(0.25)
    bar = toast.countdown_bar_rect()
    assert bar is not None and bar.width() == pytest.approx(card.width() * 0.25)
    assert bar.left() == pytest.approx(card.left())
    assert not toast.grab().isNull()

    # 鼠标移入暂停、移出继续
    from PySide6.QtCore import QEvent, QPointF
    from PySide6.QtGui import QEnterEvent

    pos = QPointF(10, 10)
    toast.enterEvent(QEnterEvent(pos, pos, pos))
    assert not toast.countdown_running
    toast.leaveEvent(QEvent(QEvent.Type.Leave))
    assert toast.countdown_running
    toast.close_toast()
    toast.deleteLater()


def test_toast_fine_tune_key_rows_and_no_truncation(qapp: QApplication) -> None:
    """微调模式：两行键帽说明都在；按钮不换行、不截断；卡片至少 380 宽。"""
    from wm.ui.widgets import KeyCaps

    toast = preview_toast("fine_tune")
    caps = [c.combo for c in toast.key_hints.findChildren(KeyCaps)]
    assert caps == [combo for row in texts.FINE_TUNE_KEYS for combo, _ in row]
    assert len(texts.FINE_TUNE_KEYS) == 2
    assert round(toast.surface_rect().width()) >= TOAST_WIDTH
    toast.show()
    qapp.processEvents()
    for text in ("返回", "保存"):
        btn = toast.button(text)
        assert btn is not None and btn.width() >= btn.sizeHint().width()
    ys = {toast.button(t).y() for t in ("返回", "保存")}  # type: ignore[union-attr]
    assert len(ys) == 1  # 同一行
    toast.hide()

    result = preview_toast("result")
    result.show()
    qapp.processEvents()
    buttons = [result.button(t) for t in ("撤销", "微调", "保留")]
    assert all(b is not None for b in buttons)
    assert len({b.y() for b in buttons if b is not None}) == 1
    xs = [b.x() for b in buttons if b is not None]
    assert xs == sorted(xs)  # 层级从左到右递增，主要按钮在最右
    assert buttons[-1] is not None and buttons[-1].property("variant") == "primary"
    for b in buttons:
        assert b is not None and b.width() >= b.sizeHint().width()
    result.hide()
    toast.deleteLater()
    result.deleteLater()


def test_probe_ui_gallery_screens_render(qapp: QApplication) -> None:
    """图库四个构造器都能离线渲染。"""
    from wm.ui.probe_ui import gallery_screens

    screens = gallery_screens()
    assert set(screens) == {"toast-result", "toast-finetune", "overlay-probing", "overlay-finetune"}
    for build in screens.values():
        widget = build()
        widget.show()
        qapp.processEvents()
        assert not widget.grab().isNull()
        widget.close()
        widget.deleteLater()


# ---------------------------------------------------------------------------
# 3. ProbeRunner：真实工作线程 + 信号回到主线程
# ---------------------------------------------------------------------------


class _ThreadProber:
    """在工作线程里被调用的假 Prober。"""

    def __init__(
        self,
        on_progress: Callable[[int, int, Rect], None],
        *,
        gate: threading.Event | None = None,
        raise_exc: BaseException | None = None,
    ) -> None:
        self._on_progress = on_progress
        self._gate = gate
        self._raise = raise_exc
        self.config = ProbeConfig(max_steps=12)

    def run(self, win: WindowInfo, cancel: threading.Event) -> ProbeResult:
        self._on_progress(1, 12, Rect(0, 0, 1400, 1000))
        self._on_progress(2, 12, Rect(0, 0, 1260, 1000))
        if self._raise is not None:
            raise self._raise
        if self._gate is not None:
            # 等待放行或取消（有超时）
            deadline = time.monotonic() + 5.0
            while not self._gate.is_set() and not cancel.is_set():
                if time.monotonic() > deadline:
                    break
                time.sleep(0.005)
        if cancel.is_set():
            return _status_result(win, "cancelled")
        return _ok_result(win, Rect(100, 80, 1260, 900))


def test_probe_runner_delivers_progress_and_result_on_main_thread(qapp: QApplication) -> None:
    gate = threading.Event()
    runner = ProbeRunner(prober_factory=lambda cb: _ThreadProber(cb, gate=gate))
    events: list[tuple[str, Any, bool]] = []
    main = threading.current_thread()
    runner.progress.connect(
        lambda step, total, rect: events.append(
            ("progress", (step, total, rect), threading.current_thread() is main)
        )
    )
    runner.finished.connect(
        lambda win, result: events.append(
            ("finished", result.status, threading.current_thread() is main)
        )
    )
    win = _make_win()
    assert runner.start(win) is True
    assert runner.running
    assert runner.max_steps == 12
    assert runner.start(win) is False  # 同一时间只允许一个探测
    gate.set()
    assert _wait_until(qapp, lambda: any(e[0] == "finished" for e in events))
    assert runner.wait(2.0)
    assert not runner.running
    assert [e[0] for e in events] == ["progress", "progress", "finished"]
    assert events[0][1] == (1, 12, Rect(0, 0, 1400, 1000))
    assert events[-1][1] == "ok"
    assert all(e[2] for e in events)  # 全部在主线程收到


def test_probe_runner_cancel_and_failure(qapp: QApplication) -> None:
    gate = threading.Event()
    runner = ProbeRunner(prober_factory=lambda cb: _ThreadProber(cb, gate=gate))
    statuses: list[str] = []
    runner.finished.connect(lambda _w, result: statuses.append(result.status))
    assert runner.start(_make_win())
    runner.cancel()
    assert _wait_until(qapp, lambda: statuses == ["cancelled"])
    assert runner.wait(2.0)

    failing = ProbeRunner(
        prober_factory=lambda cb: _ThreadProber(cb, raise_exc=WindowAccessDenied(0x3001))
    )
    failures: list[BaseException] = []
    failing.failed.connect(lambda _w, exc: failures.append(exc))
    assert failing.start(_make_win())
    assert _wait_until(qapp, lambda: bool(failures))
    assert isinstance(failures[0], WindowAccessDenied)
    assert not failing.running


# ---------------------------------------------------------------------------
# 4. ProbeFlow：探测流程状态机
# ---------------------------------------------------------------------------


def test_probe_success_shows_toast_and_writes_nothing_until_keep(env: _Env) -> None:
    win = _make_win()
    assert env.flow.start(win, reprobe=False) is True
    assert env.undo.stack == [[win.hwnd]]  # 先压撤销栈
    assert env.runner.started == [win]
    assert env.flow.busy
    # 临时 Esc：无修饰键（只有 MOD_NOREPEAT）
    assert CANCEL_HOTKEY_NAME in env.names()
    assert (MOD_NOREPEAT, 0x1B) in env.registered.values()
    assert env.ui.calls[0] == ("progress", win.rect, 0)
    assert env.flow.watchdog_active

    env.runner.progress.emit(3, 24, Rect(100, 80, 1440, 1000))
    assert env.ui.calls[-1] == ("progress", Rect(100, 80, 1440, 1000), 3)

    best = Rect(100, 80, 1280, 860)
    env.runner.finish(win, _ok_result(win, best))
    assert not env.flow.busy
    assert env.flow.has_pending
    assert not env.flow.watchdog_active
    assert CANCEL_HOTKEY_NAME not in env.names()
    assert env.registered == {}
    assert not env.ui.progress_visible
    kind, text, work_area, timeout = env.ui.calls[-1]
    assert kind == "result"
    assert text == "已适配 1280×860，比原来小 31%"
    assert work_area == win.monitor.work_area
    assert timeout == 8000
    assert env.store.get(make_key(win)) is None  # 完成时不写缓存

    env.ui.keep_requested.emit(False)
    saved = env.store.get(make_key(win))
    assert saved is not None
    assert saved.source is ProfileSource.AUTO
    assert (saved.width, saved.height) == (1280, 860)
    assert saved.updated_at > 0
    assert not env.flow.has_pending
    assert not env.ui.result_visible
    assert env.undo.stack == [[win.hwnd]]  # 保留后 Ctrl+Alt+Z 仍能回到探测前
    assert env.messages == []


def test_auto_keep_writes_auto(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    env.ui.keep_requested.emit(True)  # 倒计时结束
    saved = env.store.get(make_key(win))
    assert saved is not None and saved.source is ProfileSource.AUTO


def test_reprobe_keep_deletes_manual_profile(env: _Env) -> None:
    """重新探测并保留：写 AUTO，同时删掉旧 MANUAL（否则 MANUAL 仍优先，重新探测像没生效）。"""
    win = _make_win()
    key = make_key(win)
    env.store.put(Profile(key, 1000, 700, Anchor.KEEP, ProfileSource.MANUAL, None, updated_at=1.0))
    env.flow.start(win, reprobe=True)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    assert env.store.get(key) is not None
    assert env.store.get(key).source is ProfileSource.MANUAL  # type: ignore[union-attr]
    env.ui.keep_requested.emit(False)
    saved = env.store.get(key)
    assert saved is not None
    assert saved.source is ProfileSource.AUTO
    assert (saved.width, saved.height) == (1280, 860)
    assert [p.source for p in env.store.list_all()] == [ProfileSource.AUTO]


def test_non_reprobe_keep_leaves_other_sources_alone(env: _Env) -> None:
    """普通探测（缓存未命中）保留时不会去删 MANUAL。"""
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    # 模拟用户在提示卡片显示期间用 Ctrl+Alt+S 另存了 MANUAL
    key = make_key(win)
    env.store.put(Profile(key, 900, 700, Anchor.KEEP, ProfileSource.MANUAL, None, 1.0))
    env.ui.keep_requested.emit(False)
    assert sorted(p.source.value for p in env.store.list_all()) == ["auto", "manual"]


def test_toast_undo_restores_and_writes_nothing(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    env.ui.undo_requested.emit()
    assert env.undo.restored == [[win.hwnd]]
    assert env.undo.stack == []
    assert env.store.list_all() == []
    assert not env.flow.has_pending
    assert not env.ui.result_visible


def test_esc_cancel_unregisters_and_writes_nothing(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.fire(CANCEL_HOTKEY_NAME)  # 用户按 Esc
    assert env.runner.cancel_calls == 1
    env.runner.finish(win, _status_result(win, "cancelled"))
    assert CANCEL_HOTKEY_NAME not in env.names()
    assert env.registered == {}
    assert not env.ui.progress_visible
    assert "result" not in env.ui.kinds()  # 不显示提示卡片
    assert env.undo.stack == []  # 撤销记录已弹出，之后 Ctrl+Alt+Z 不会重复还原
    # Prober 已还原过：只丢弃记录，不再还原一次（避免最大化窗口闪烁）
    assert env.undo.restored == []
    assert env.undo.discarded == [[win.hwnd]]
    assert env.store.list_all() == []
    assert env.messages == [texts.MSG_PROBE_CANCELLED]
    assert not env.flow.busy


@pytest.mark.parametrize(
    ("outcome", "expected"),
    [
        ("no_feasible", texts.MSG_PROBE_NO_FEASIBLE),
        ("minimized", texts.MSG_PROBE_MINIMIZED),
        ("weird_status", texts.MSG_PROBE_FAILED),
        (RuntimeError("boom"), texts.MSG_PROBE_FAILED),
        (WindowAccessDenied(0x3001), "无法调整「微信」：该窗口可能以管理员权限运行"),
    ],
)
def test_probe_failure_paths(env: _Env, outcome: Any, expected: str) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    if isinstance(outcome, str):
        env.runner.finish(win, _status_result(win, outcome))
    else:
        env.runner.fail(win, outcome)
    assert env.messages == [expected]
    assert env.store.list_all() == []
    assert env.undo.stack == []
    # 状态结果：Prober 已还原 → 只丢弃；异常：不知道还原是否成功 → 再还原一次
    if isinstance(outcome, str):
        assert env.undo.restored == [] and env.undo.discarded == [[win.hwnd]]
    else:
        assert env.undo.restored == [[win.hwnd]] and env.undo.discarded == []
    assert env.registered == {}
    assert not env.ui.progress_visible
    assert not env.flow.busy and not env.flow.has_pending


def test_drop_undo_entry_tolerates_restore_failure(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.undo.raise_on_pop = WindowAccessDenied(win.hwnd)
    env.runner.fail(win, WindowAccessDenied(win.hwnd))
    assert env.undo.stack == []
    # 只弹一条说明（还原失败不再额外弹气泡）
    assert env.messages == ["无法调整「微信」：该窗口可能以管理员权限运行"]


def test_restore_pre_probe_reports_partial_undo_failure(env: _Env) -> None:
    """撤销栈汇总的部分还原失败也要被探测流程捕获并提示。"""
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.undo.raise_on_pop = UndoRestoreError("撤销窗口失败", [RuntimeError("窗口恢复失败")])
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    assert env.flow.undo_pending() is False
    assert env.messages[-1] == "还原窗口失败，请查看日志"


def test_restore_failed_result_uses_pop_and_restore(env: _Env) -> None:
    """Prober 报告还原失败时，用撤销栈再还原一次。"""
    win = _make_win()
    env.flow.start(win, reprobe=False)
    result = _status_result(win, "cancelled")
    result.restore_failed = True
    env.runner.finish(win, result)
    assert env.undo.restored == [[win.hwnd]]
    assert env.undo.discarded == []
    assert env.messages == [texts.MSG_PROBE_CANCELLED]


def test_late_cancel_ok_result_is_undone(env: _Env) -> None:
    """取消后工作线程仍返回 ok（取消来得太晚）：按撤销处理，不写缓存、不弹卡片。"""
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.fire(CANCEL_HOTKEY_NAME)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    assert env.undo.restored == [[win.hwnd]]
    assert env.store.list_all() == []
    assert "result" not in env.ui.kinds()
    assert not env.flow.has_pending
    assert env.messages == [texts.MSG_PROBE_CANCELLED]


def test_runner_start_exception_cleans_up(env: _Env) -> None:
    def _boom(_win: WindowInfo) -> bool:
        raise RuntimeError("thread start failed")

    env.runner.start = _boom  # type: ignore[method-assign]
    win = _make_win()
    assert env.flow.start(win, reprobe=False) is False
    assert not env.flow.busy
    assert env.registered == {}
    assert not env.ui.progress_visible
    assert env.undo.stack == [] and env.undo.restored == []
    assert env.messages == [texts.MSG_PROBE_START_FAILED]
    assert not env.flow.watchdog_active


def test_watchdog_cancels_probe_when_target_closes(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.flow.check_target()
    assert env.runner.cancel_calls == 0
    env.ops.alive = False
    env.flow.check_target()
    assert env.runner.cancel_calls == 1
    env.flow.check_target()  # 已请求取消，不重复
    assert env.runner.cancel_calls == 1
    env.runner.finish(win, _status_result(win, "cancelled"))
    assert env.registered == {}
    assert not env.flow.watchdog_active


def _enter_fine_tune(env: _Env, win: WindowInfo, best: Rect) -> None:
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, best))
    env.ops.current = best
    env.ui.fine_tune_requested.emit()
    assert env.flow.fine_tuning
    assert env.flow.watchdog_active


@pytest.mark.parametrize("trigger", ["foreground", "closed", "idle"])
def test_watchdog_leaves_fine_tune(env: _Env, trigger: str) -> None:
    """微调中目标失去前台 / 被关闭 / 30 秒无操作：按“返回”退出，临时热键全部注销。"""
    win = _make_win()
    best = Rect(100, 80, 1280, 860)
    _enter_fine_tune(env, win, best)
    env.fire("fine_right")
    env.clock.now += 20
    env.ops.foreground = 0  # 切换瞬间返回 0：忽略
    env.flow.check_target()
    assert env.flow.fine_tuning
    env.ops.foreground = win.hwnd
    if trigger == "foreground":
        env.ops.foreground = 0x9999
    elif trigger == "closed":
        env.ops.alive = False
    else:
        env.clock.now += 30
    env.flow.check_target()
    assert not env.flow.fine_tuning
    assert env.flow.has_pending  # 回到结果卡片
    assert env.registered == {}
    assert env.ui.kinds()[-1] == "result"
    assert env.ops.set_calls[-1] == (win.hwnd, best)
    assert not env.flow.watchdog_active


def test_minimized_window_is_refused(qapp: QApplication) -> None:
    e = _Env(qapp, ops=_FakeOps(minimized=True))
    try:
        assert e.flow.start(_make_win(), reprobe=False) is False
        assert e.messages == [texts.MSG_PROBE_MINIMIZED]
        assert e.undo.stack == []
        assert e.runner.started == []
        assert e.registered == {}
        # 尺寸为 0 的窗口同样拒绝
        e.ops.minimized = False
        assert e.flow.start(_make_win(rect=Rect(-32000, -32000, 0, 0)), reprobe=False) is False
    finally:
        e.close()


def test_second_probe_while_running_is_ignored(env: _Env) -> None:
    win = _make_win()
    assert env.flow.start(win, reprobe=False)
    assert env.flow.start(_make_win(hwnd=0x3002), reprobe=True) is False
    assert len(env.runner.started) == 1
    assert env.undo.stack == [[win.hwnd]]


def test_new_probe_keeps_previous_pending_result(env: _Env) -> None:
    """只允许一张提示卡片：新探测开始时上一张按“保留”收尾。"""
    first = _make_win(hwnd=0x3001)
    env.flow.start(first, reprobe=False)
    env.runner.finish(first, _ok_result(first, Rect(100, 80, 1280, 860)))
    second = replace(_make_win(hwnd=0x3002), process_name="Code.exe")
    assert env.flow.start(second, reprobe=False)
    saved = env.store.get(make_key(first))
    assert saved is not None and saved.source is ProfileSource.AUTO
    assert "close_result" in env.ui.kinds()


def test_fine_tune_keys_resize_and_enter_saves_manual(env: _Env) -> None:
    win = _make_win()
    best = Rect(100, 80, 1280, 860)
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, best))
    env.ops.current = best

    env.ui.fine_tune_requested.emit()
    assert env.flow.fine_tuning
    expected_names = {n for n, *_ in FINE_TUNE_NUDGES} | {FINE_TUNE_SAVE_NAME, FINE_TUNE_BACK_NAME}
    assert env.names() == expected_names
    combos = set(env.registered.values())
    assert (0, 0x25) in combos  # Left：无修饰键，且允许按住连发（不带 MOD_NOREPEAT）
    assert (MOD_SHIFT, 0x28) in combos  # Shift+Down
    assert (MOD_NOREPEAT, 0x0D) in combos  # Enter 不连发
    assert (MOD_NOREPEAT, 0x1B) in combos  # Esc 不连发
    assert env.ui.calls[-1] == ("fine_tune", best)

    # 微调中倒计时结束 / 点保留不应生效
    env.ui.keep_requested.emit(True)
    assert env.store.list_all() == []

    env.fire("fine_right")  # 宽 +10
    env.fire("fine_right")
    env.fire("fine_up")  # 高 −10
    env.fire("fine_shift_down")  # 高 +1
    env.fire("fine_shift_left")  # 宽 −1
    assert [r for _h, r in env.ops.set_calls] == [
        Rect(100, 80, 1290, 860),
        Rect(100, 80, 1300, 860),
        Rect(100, 80, 1300, 850),
        Rect(100, 80, 1300, 851),
        Rect(100, 80, 1299, 851),
    ]
    assert env.ui.calls[-1] == ("update_fine_tune", Rect(100, 80, 1299, 851))

    env.fire(FINE_TUNE_SAVE_NAME)  # Enter
    saved = env.store.get(make_key(win))
    assert saved is not None
    assert saved.source is ProfileSource.MANUAL
    assert saved.anchor is Anchor.KEEP
    assert (saved.width, saved.height) == (1299, 851)
    assert [p.source for p in env.store.list_all()] == [ProfileSource.MANUAL]
    assert env.registered == {}  # 临时热键全部注销
    assert not env.flow.has_pending
    assert env.messages == ["已记住 微信 1299×851"]


def test_fine_tune_uses_read_back_size_at_app_minimum(qapp: QApplication) -> None:
    """应用有最小宽度时，继续按左键不会让记录的尺寸“虚缩”。"""
    e = _Env(qapp, ops=_FakeOps(min_width=1275))
    try:
        win = _make_win()
        best = Rect(100, 80, 1280, 860)
        e.flow.start(win, reprobe=False)
        e.runner.finish(win, _ok_result(win, best))
        e.ops.current = best
        e.ui.fine_tune_requested.emit()
        e.fire("fine_left")
        e.fire("fine_left")
        assert e.ui.calls[-1] == ("update_fine_tune", Rect(100, 80, 1275, 860))
        assert [r.width for _h, r in e.ops.set_calls] == [1270, 1265]
    finally:
        e.close()


def test_fine_tune_esc_returns_to_result_card(env: _Env) -> None:
    """微调中 Esc：窗口回到探测结果尺寸，重新显示结果卡片（倒计时重新开始），暂不写缓存。"""
    win = _make_win()
    best = Rect(100, 80, 1280, 860)
    _enter_fine_tune(env, win, best)
    env.fire("fine_down")
    env.fire(FINE_TUNE_BACK_NAME)  # Esc
    assert env.ops.set_calls[-1] == (win.hwnd, best)
    assert env.registered == {}
    assert env.flow.has_pending and not env.flow.fine_tuning
    assert not env.ui.progress_visible  # 微调边框已去掉
    assert env.ui.calls[-1] == (
        "result",
        "已适配 1280×860，比原来小 31%",
        win.monitor.work_area,
        8000,
    )
    assert env.store.list_all() == []

    # 回到卡片后可以再次保留 / 撤销 / 微调
    env.ui.keep_requested.emit(True)
    saved = env.store.get(make_key(win))
    assert saved is not None and saved.source is ProfileSource.AUTO
    assert (saved.width, saved.height) == (1280, 860)
    assert not env.flow.has_pending


def test_pause_cancels_probe_and_finalizes_fine_tune(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.flow.on_paused()
    assert env.runner.cancel_calls == 1
    env.runner.finish(win, _status_result(win, "cancelled"))
    assert env.registered == {}

    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    env.ops.current = Rect(100, 80, 1280, 860)
    env.ui.fine_tune_requested.emit()
    env.flow.on_paused()
    assert env.registered == {}
    assert not env.flow.has_pending
    saved = env.store.get(make_key(win))
    assert saved is not None and saved.source is ProfileSource.AUTO


def test_shutdown_cancels_running_probe_and_ignores_late_result(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.flow.shutdown()
    assert env.runner.cancel_calls == 1
    assert env.runner.wait_calls == [3.0]
    assert env.registered == {}
    assert not env.ui.progress_visible
    assert env.ui.kinds()[-1] == "close_all"
    # 工作线程之后才送达的结果被忽略
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    assert env.messages == []
    assert not env.flow.has_pending
    assert env.flow.start(win, reprobe=False) is False


def test_shutdown_keeps_pending_result(env: _Env) -> None:
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    env.flow.shutdown()
    saved = env.store.get(make_key(win))
    assert saved is not None and saved.source is ProfileSource.AUTO


def test_flow_with_real_ui_auto_keeps_after_timeout(qapp: QApplication) -> None:
    """真实 ProbeUi（offscreen）+ 很短的倒计时：无操作时自动保留并关闭卡片。"""
    store = ProfileStore(":memory:")
    runner = _FakeRunner()
    ui = ProbeUi()
    hotkeys = HotkeyManager(qapp, register_fn=lambda *_a: True, unregister_fn=lambda *_a: True)
    flow = ProbeFlow(
        store=store,
        undo_stack=_FakeUndo(),  # type: ignore[arg-type]
        hotkeys=hotkeys,
        notify=lambda _m: None,
        runner=runner,  # type: ignore[arg-type]
        ui=ui,
        window_ops=_FakeOps(),
        toast_timeout_ms=120,
        defer=lambda cb: cb,
    )
    try:
        win = _make_win(rect=Rect(100, 100, 500, 400), work_area=Rect(0, 0, 800, 600))
        assert flow.start(win, reprobe=False)
        assert ui.overlay is not None and ui.overlay.isVisible()
        runner.progress.emit(2, 24, Rect(100, 100, 450, 400))
        assert ui.overlay.caption == "正在测量 · 第 2 步 · 450×400 · Esc 取消"
        runner.finish(win, _ok_result(win, Rect(100, 100, 450, 380)))
        assert ui.toast is not None and ui.toast.isVisible()  # 结果卡片立即出现，不等回响
        assert _wait_until(
            qapp, lambda: not ui.overlay.isVisible(), timeout_s=2.0
        )  # 回响放完后隐藏
        assert _wait_until(qapp, lambda: store.get(make_key(win)) is not None, timeout_s=3.0)
        assert _wait_until(qapp, lambda: not ui.toast.isVisible(), timeout_s=3.0)  # 淡出
    finally:
        flow.shutdown()
        hotkeys.unregister_all()
        store.close()


# ---------------------------------------------------------------------------
# 5. AppController 接入
# ---------------------------------------------------------------------------


class _AppEnv(_Env):
    """在 _Env 基础上再组装一个 AppController（托盘气泡被替换为记录）。"""

    def __init__(self, qapp: QApplication, monkeypatch: pytest.MonkeyPatch) -> None:
        super().__init__(qapp)
        self.tray = TrayController(target_window_finder=lambda: 0)
        self.app_messages: list[tuple[str, str]] = []
        self.tray.show_message = (  # type: ignore[method-assign]
            lambda title, msg, duration_ms=3000, **_kw: self.app_messages.append((title, msg))
        )
        self.set_calls: list[tuple[int, Rect]] = []
        monkeypatch.setattr(
            winapi, "set_window_rect", lambda hwnd, r: self.set_calls.append((hwnd, r))
        )
        self.controller = AppController(
            store=self.store,
            undo_stack=self.undo,  # type: ignore[arg-type]
            tray=self.tray,
            hotkeys=self.hotkeys,
            quit_callback=lambda: None,
            probe_flow=self.flow,
        )

    def close(self) -> None:
        self.controller.shutdown()
        self.hotkeys.unregister_all()


def test_app_cache_miss_starts_probe_and_hit_keeps_phase1(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
        assert e.controller.fit_foreground() is True
        assert e.runner.started == [win]
        assert e.set_calls == []
        # 探测中再按 Ctrl+Alt+F / 重新探测 / 保存：全部忽略
        assert e.controller.fit_foreground() is False
        assert e.controller.reprobe_foreground() is False
        assert e.controller.save_foreground() is False
        assert len(e.runner.started) == 1
        assert e.runner.cancel_calls == 0

        e.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
        e.ui.keep_requested.emit(False)

        # 命中缓存：阶段 1 行为不变（压撤销栈 + set_window_rect），不再探测
        assert e.controller.fit_foreground() is True
        assert e.set_calls == [(win.hwnd, Rect(100, 80, 1280, 860))]
        assert len(e.runner.started) == 1
    finally:
        e.close()


def test_app_reprobe_ignores_cache(qapp: QApplication, monkeypatch: pytest.MonkeyPatch) -> None:
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        e.store.put(Profile(make_key(win), 1000, 700, Anchor.KEEP, ProfileSource.MANUAL, None, 1.0))
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
        assert e.controller.reprobe_foreground() is True
        assert e.runner.started == [win]
        assert e.set_calls == []
        e.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
        e.ui.keep_requested.emit(False)
        saved = e.store.get(make_key(win))
        assert saved is not None and saved.source is ProfileSource.AUTO

        # 没有前台窗口
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: None)
        assert e.controller.reprobe_foreground() is False
    finally:
        e.close()


def test_app_fine_tune_save_makes_next_fit_use_manual(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    """验收：微调保存后，下次一键适配使用 MANUAL 尺寸。"""
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
        best = Rect(100, 80, 1280, 860)
        e.controller.fit_foreground()
        e.runner.finish(win, _ok_result(win, best))
        e.ops.current = best
        e.ui.fine_tune_requested.emit()
        e.fire("fine_right")
        e.fire("fine_down")
        e.fire(FINE_TUNE_SAVE_NAME)

        assert e.controller.fit_foreground() is True
        assert e.set_calls[-1] == (win.hwnd, Rect(100, 80, 1290, 870))
    finally:
        e.close()


def test_app_undo_hotkey_with_pending_result_and_after_keep(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
        # 提示卡片还在时按 Ctrl+Alt+Z：等同“撤销”，不写缓存
        e.controller.fit_foreground()
        e.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
        assert e.controller.undo_last() is True
        assert e.undo.restored == [[win.hwnd]]
        assert e.store.list_all() == []
        assert e.app_messages[-1] == (APP_NAME, MSG_UNDO_DONE)

        # 保留之后按 Ctrl+Alt+Z：走普通撤销栈，回到探测前
        e.controller.fit_foreground()
        e.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
        e.ui.keep_requested.emit(False)
        assert e.undo.stack == [[win.hwnd]]
        assert e.controller.undo_last() is True
        assert e.undo.stack == []
        assert len(e.store.list_all()) == 1  # 撤销窗口尺寸不删缓存
    finally:
        e.close()


def test_app_undo_hotkey_during_probe_cancels(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
        e.controller.fit_foreground()
        assert e.controller.undo_last() is True
        assert e.runner.cancel_calls == 1
        e.runner.finish(win, _status_result(win, "cancelled"))
        assert e.undo.stack == []
        assert e.store.list_all() == []
    finally:
        e.close()


def test_app_undo_hotkey_reports_restore_failure(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
        e.controller.fit_foreground()
        e.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
        e.undo.raise_on_pop = WindowAccessDenied(win.hwnd)
        assert e.controller.undo_last() is False
        # 失败说明由探测流程弹出（_Env 把流程的气泡记在 messages 里），不会再弹“已撤销”
        assert "管理员权限" in e.messages[-1]
        assert all(msg != MSG_UNDO_DONE for _t, msg in e.app_messages)
        assert e.store.list_all() == []
    finally:
        e.close()


def test_app_pause_blocks_probe_from_tray(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    e = _AppEnv(qapp, monkeypatch)
    try:
        win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
        monkeypatch.setattr(winapi, "get_window_info", lambda _h: win)
        e.controller.on_pause_toggled(True)
        assert e.controller.fit_window_by_hwnd(win.hwnd) is False
        assert e.runner.started == []
        assert e.app_messages[-1] == (APP_NAME, texts.MSG_PROBE_PAUSED)

        e.controller.on_pause_toggled(False)
        assert e.controller.fit_window_by_hwnd(win.hwnd) is True
        assert e.runner.started == [win]
        # 暂停会取消进行中的探测
        e.controller.on_pause_toggled(True)
        assert e.runner.cancel_calls == 1
    finally:
        e.close()


def test_app_shutdown_cancels_probe_before_closing_store(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    e = _AppEnv(qapp, monkeypatch)
    win = replace(_make_win(), process_name="notepad.exe", class_name="Notepad", title="test")
    monkeypatch.setattr(winapi, "get_foreground_window", lambda: win)
    e.controller.fit_foreground()
    e.controller.shutdown()
    assert e.runner.cancel_calls == 1
    assert e.registered == {}
    e.hotkeys.unregister_all()


def test_records_success_cancel_and_failure(env: _Env) -> None:
    """成功 / 无可行尺寸 / 异常都会留下一条摘要，供设置面板“最近探测记录”显示。"""
    win = _make_win()
    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    rec = env.records[-1]
    assert rec.status == "ok" and rec.app_name == "微信"
    assert rec.best_size == (1280, 860)
    env.flow.finalize_pending()

    env.flow.start(win, reprobe=False)
    env.runner.finish(win, _status_result(win, "no_feasible"))
    assert env.records[-1].status == "no_feasible"
    assert env.records[-1].best_size is None

    env.flow.start(win, reprobe=False)
    env.runner.fail(win, RuntimeError("boom"))
    assert env.records[-1].status == "failed"


def test_progress_overlay_can_be_disabled_and_timeout_changed(env: _Env) -> None:
    env.flow.show_progress_overlay = False
    win = _make_win()
    env.flow.start(win, reprobe=False)
    assert "progress" not in env.ui.kinds()
    env.flow.set_toast_timeout_ms(3000)
    env.runner.finish(win, _ok_result(win, Rect(100, 80, 1280, 860)))
    assert env.ui.calls[-1][-1] == 3000
