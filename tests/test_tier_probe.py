"""wm.tier_probe 的单元测试：用假窗口模拟“宽度跨过断点时布局跳变”。"""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

import pytest

from wm.tier_probe import (
    TierConfig,
    TierProber,
    _saturation_width,
    aspect_height,
    browser_target,
    harmonious_ratio,
    ladder_below,
    scale_px,
    terminal_width,
)
from wm.types import MonitorInfo, Rect, WindowInfo
from wm.uia import UiaSignals

WORK = Rect(0, 0, 2560, 1392)
START = Rect(200, 100, 1800, 1000)


def make_win(
    rect: Rect = START,
    *,
    process: str = "claude.exe",
    cls: str = "Chrome_WidgetWin_1",
    title: str = "Claude",
    dpi: int = 96,
    min_size: tuple[int, int] | None = None,
) -> WindowInfo:
    return WindowInfo(
        hwnd=0x42,
        process_name=process,
        class_name=cls,
        title=title,
        rect=rect,
        monitor=MonitorInfo(handle=1, work_area=WORK, dpi=dpi, resolution=(2560, 1440)),
        min_size=min_size,
    )


def panes_by_width(w: int) -> int:
    """模拟 Claude 桌面版：≥1300 三栏，≥900 两栏，更窄一栏。"""
    if w >= 1300:
        return 3
    if w >= 900:
        return 2
    return 1


class FakeTierBackend:
    """假窗口：“截图”就是当前宽度，布局签名由 ``layout_fn`` 根据宽度算出。"""

    def __init__(
        self,
        *,
        min_w: int = 0,
        uia: UiaSignals | None = None,
        url: str | None = None,
        viewport: Rect | None = None,
        image: bool = True,
        on_set: Callable[[int], None] | None = None,
    ) -> None:
        self.min_w = min_w
        self.uia = uia
        self.url = url
        self.viewport = viewport
        self.image = image
        self.on_set = on_set
        self.rect: Rect | None = None
        self.saved: Rect | None = None
        self.restored = 0
        self.sets: list[Rect] = []

    def save_state(self, win: WindowInfo) -> None:
        self.saved = self.rect = win.rect

    def restore_state(self) -> None:
        self.restored += 1
        self.rect = self.saved

    def is_minimized(self, hwnd: int) -> bool:
        return False

    def set_rect(self, hwnd: int, rect: Rect) -> Rect:
        actual = Rect(rect.x, rect.y, max(rect.width, self.min_w), rect.height)
        self.sets.append(actual)
        self.rect = actual
        if self.on_set is not None:
            self.on_set(len(self.sets))
        return actual

    def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
        assert self.rect is not None
        return self.rect.width if self.image else None

    def read_uia(self, hwnd: int, timeout_s: float) -> UiaSignals | None:
        return self.uia

    def viewport_rect(self, hwnd: int) -> Rect | None:
        return self.viewport

    def read_url(self, hwnd: int, timeout_s: float) -> str | None:
        return self.url


def make_prober(
    backend: FakeTierBackend,
    layout_fn: Callable[[int], Any] = panes_by_width,
    **cfg: Any,
) -> TierProber:
    return TierProber(
        backend=backend,
        config=TierConfig(**cfg),
        analyze=lambda image, dpi: None if image is None else layout_fn(image),
        same=lambda ref, cur, dpi: ref == cur,
        # 固定内容的高度搜索：越接近 700 分越高
        score_fn=lambda inp: (-abs(inp.rect.height - 700) / 1000.0, {}),
    )


# -- 纯函数 ---------------------------------------------------------------


def test_scale_and_terminal_width() -> None:
    assert scale_px(100, 144) == 150
    assert terminal_width(96, 120) == 1240
    assert terminal_width(144, 120) == 1860


def test_ladder_below_skips_values_too_close_to_start() -> None:
    ladder = [1920, 1440, 1280, 1024, 640]
    assert ladder_below(1442, 700, ladder, 8) == [1280, 1024]
    assert ladder_below(2000, 480, ladder, 8) == ladder


def test_config_rejects_unsorted_ladder() -> None:
    with pytest.raises(ValueError):
        TierConfig(ladder_px=(1000, 1200))


def test_saturation_width() -> None:
    class S:
        def __init__(self, c: int) -> None:
            self.content_width = c

    # 1000→1200 内容跟着长，1200→1600 内容不变：1200 就饱和了
    samples = [(1000, S(900)), (1200, S(1100)), (1600, S(1110))]
    assert _saturation_width(samples) == 1200
    assert _saturation_width([]) == 0


# -- 桌面应用：扫宽找断点 -------------------------------------------------


def test_three_pane_app_keeps_three_panes() -> None:
    """起始 1800 是三栏：结果停在 1300 断点 + 16 px 附近，绝不掉到两栏。"""
    backend = FakeTierBackend()
    result = make_prober(backend).run(make_win(), threading.Event())
    assert result.status == "ok"
    assert result.best_rect is not None
    assert 1300 + 16 <= result.best_rect.width <= 1300 + 8 + 16
    assert panes_by_width(result.best_rect.width) == 3
    # 高度取工作区全高（Claude 是滚动型）
    assert result.best_rect.height == aspect_height(result.best_rect.width, 96, WORK.height)


def test_two_pane_start_keeps_two_panes() -> None:
    """用户起始就是两栏（1100）：保持两栏，取 900 断点 + 余量。"""
    backend = FakeTierBackend()
    win = make_win(Rect(0, 0, 1100, 900), process="someapp.exe", cls="SomeApp")
    result = make_prober(backend).run(win, threading.Event())
    assert result.best_rect is not None
    assert 916 <= result.best_rect.width <= 932


def test_single_column_app_does_not_become_a_strip() -> None:
    """布局从不变化（记事本）：不缩到最小，留在阅读舒适宽度 800 px。"""
    backend = FakeTierBackend()
    result = make_prober(backend, layout_fn=lambda w: 1).run(
        make_win(process="notepad.exe", cls="Notepad"), threading.Event()
    )
    assert result.best_rect is not None
    assert result.best_rect.width == 800


def test_narrow_start_of_known_multipane_app_is_widened_first() -> None:
    """Claude 已被旧探测器挤成 602 px：先放宽到 1600 看完整布局，结果恢复成三栏。"""
    backend = FakeTierBackend()
    narrow = Rect(0, 0, 602, 900)
    result = make_prober(backend).run(make_win(narrow), threading.Event())
    assert result.best_rect is not None
    assert panes_by_width(result.best_rect.width) == 3
    assert result.candidates[0].actual.width == 1600


def test_narrow_start_of_unknown_app_is_not_widened() -> None:
    """不在名单里的小工具：不放大，保持起始布局。"""
    backend = FakeTierBackend()
    narrow = Rect(0, 0, 602, 900)
    result = make_prober(backend).run(
        make_win(narrow, process="calc.exe", cls="CalcFrame"), threading.Event()
    )
    assert result.best_rect is not None
    assert result.best_rect.width == 602


def test_no_screenshot_keeps_width() -> None:
    backend = FakeTierBackend(image=False)
    result = make_prober(backend).run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.width == START.width


def test_app_min_width_stops_scan() -> None:
    backend = FakeTierBackend(min_w=1500)
    result = make_prober(backend).run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.width >= 1500


def test_cancel_restores() -> None:
    cancel = threading.Event()
    backend = FakeTierBackend(on_set=lambda n: cancel.set() if n == 3 else None)
    result = make_prober(backend).run(make_win(), cancel)
    assert result.status == "cancelled"
    assert backend.restored == 1
    assert result.profile is None


def test_budget_uses_verified_width() -> None:
    backend = FakeTierBackend()
    result = make_prober(backend, max_steps=3).run(make_win(), threading.Event())
    assert result.status == "ok"
    assert result.budget_hit
    assert result.best_rect is not None
    assert panes_by_width(result.best_rect.width) == 3


def test_fixed_content_app_uses_height_search() -> None:
    """不在滚动名单、UIA 读不到纵向滚动 → 固定内容，高度不直接拉满。"""
    signals = UiaSignals(False, None, None, 0, 20)
    backend = FakeTierBackend(uia=signals)
    result = make_prober(backend, layout_fn=lambda w: 1).run(
        make_win(Rect(0, 0, 900, 600), process="tool.exe", cls="ToolWnd"), threading.Event()
    )
    assert result.best_rect is not None
    assert any(c.phase == "height" for c in result.candidates)
    assert abs(result.best_rect.height - 700) <= 32


def test_exception_restores_and_reraises() -> None:
    class Boom(FakeTierBackend):
        def set_rect(self, hwnd: int, rect: Rect) -> Rect:
            if len(self.sets) == 2:
                raise OSError("模拟失败")
            return super().set_rect(hwnd, rect)

    backend = Boom()
    with pytest.raises(OSError):
        make_prober(backend).run(make_win(), threading.Event())
    assert backend.restored == 1


# -- 终端 / 浏览器 ----------------------------------------------------------


def test_terminal_uses_120_columns_and_full_height() -> None:
    backend = FakeTierBackend()
    win = make_win(process="WindowsTerminal.exe", cls="CASCADIA_HOSTING_WINDOW_CLASS")
    result = make_prober(backend).run(win, threading.Event())
    assert result.best_rect == Rect(200, 100, 1240, 850)  # 3:2 是 824，不够 40 行，加到 850
    assert len(backend.sets) == 1


def test_browser_bilibili_video_uses_bound_height() -> None:
    from wm.sites import match_site

    win = make_win(
        Rect(0, 0, 1400, 900),
        process="msedge.exe",
        cls="Chrome_WidgetWin_1",
        title="某视频_哔哩哔哩_bilibili 和另外 3 个页面 - 个人 - Microsoft\u200b Edge",
    )
    viewport = Rect(1, 88, 1398, 811)  # 外壳：宽 2、高 89
    backend = FakeTierBackend(url="https://www.bilibili.com/video/BV1xx", viewport=viewport)
    result = make_prober(backend).run(win, threading.Event())
    assert result.best_rect is not None
    rule = match_site("https://www.bilibili.com/video/BV1xx", "")
    expected_h = rule.viewport_height(1600, WORK.height)
    assert expected_h is not None
    assert result.best_rect.width == 1600 + 2
    assert result.best_rect.height == expected_h + 89


def test_browser_unknown_site_defaults_to_1280_viewport() -> None:
    win = make_win(
        Rect(0, 0, 2000, 900), process="msedge.exe", title="随便什么页面 - Microsoft Edge"
    )
    backend = FakeTierBackend(viewport=Rect(0, 88, 1998, 811))
    result = make_prober(backend).run(win, threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.width == 1280 + 2
    assert result.best_rect.height == 928  # 1282/1.49 ≈ 860，接近工作区 2/3（928）就吸附过去


def test_browser_target_falls_back_to_compact_on_small_screen() -> None:
    from wm.sites import match_site

    rule = match_site("https://www.bilibili.com/video/BV1", "")
    small = Rect(0, 0, 1500, 900)
    w, h, vw = browser_target(rule, (2, 88), 96, small, 480)
    assert vw == rule.compact_width
    assert w == min(rule.compact_width + 2, 1500)
    assert 480 <= h <= 900


def test_flaky_reading_is_confirmed_by_second_grab() -> None:
    """同一宽度第一次读数像是变了、第二次正常：按“没变”处理（实测 Claude 1152 px）。"""

    class Flaky(FakeTierBackend):
        def __init__(self) -> None:
            super().__init__()
            self.grabs = 0

        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            self.grabs += 1
            assert self.rect is not None
            # 1440 宽第一次截图给出一个“噪声”宽度（读成两栏），复核时正常
            if self.rect.width == 1440 and self.grabs % 2 == 0:
                return 1000
            return self.rect.width

    backend = Flaky()
    result = make_prober(backend).run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert 1316 <= result.best_rect.width <= 1324 + 8


def test_verify_failure_falls_back_to_verified_wider_width() -> None:
    """最终尺寸复核掉档时，退到扫描验证过的更宽宽度，而不是直接回起始宽度。"""

    class BadAtFinal(FakeTierBackend):
        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            assert self.rect is not None
            # 最终宽度 1317（断点 1301 + 16）在这个假应用里总是读成两栏
            return 1000 if self.rect.width == 1317 else self.rect.width

    backend = BadAtFinal()
    result = make_prober(backend).run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.width == 1323  # 扫描时验证过的下一个更宽宽度
    assert [c.phase for c in result.candidates][-2:] == ["verify", "verify"]


def test_blank_capture_keeps_width() -> None:
    """截图全黑：真实的布局分析给出空签名，按“没有截图”处理，不会一路缩到底（审核 B1）。"""
    import numpy as np

    class Black(FakeTierBackend):
        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            assert self.rect is not None
            return np.zeros((self.rect.height, self.rect.width, 3), np.uint8)

    backend = Black()
    prober = TierProber(backend=backend, config=TierConfig())
    result = prober.run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.width == START.width


def test_cancel_during_verify_reports_cancelled() -> None:
    """复核那一步被取消：返回 cancelled 并还原，而不是把内部异常抛出去（审核 B3）。"""
    cancel = threading.Event()
    backend = FakeTierBackend()
    prober = make_prober(backend)
    original = prober._apply_final

    def cancel_then_apply(*args: Any, **kw: Any) -> Any:
        cancel.set()
        return original(*args, **kw)

    prober._apply_final = cancel_then_apply  # type: ignore[method-assign]
    result = prober.run(make_win(), cancel)
    assert result.status == "cancelled"
    assert backend.restored == 1


def test_stale_frame_is_regrabbed() -> None:
    """宽度变了但两条分隔线分毫不差：当作旧画面，多等一会儿再截一次。"""
    from wm.layout import LayoutSignature

    class Stale(FakeTierBackend):
        def __init__(self) -> None:
            super().__init__()
            self.waits: list[int] = []
            self.fresh = False

        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            self.waits.append(min_wait_ms)
            assert self.rect is not None
            w = self.rect.width
            # 每个新宽度第一次截图返回上一步的画面
            if min_wait_ms < 250 and w != 1800:
                return ("old", w)
            return ("new", w)

    def analyze(image: Any, dpi: int) -> LayoutSignature:
        kind, w = image
        if kind == "old":
            return LayoutSignature(w, (330, 1092), 3, 0, w)
        return LayoutSignature(w, (330, w - 825), 3, 0, w)

    backend = Stale()
    prober = TierProber(backend=backend, config=TierConfig(), analyze=analyze)
    result = prober.run(make_win(Rect(0, 0, 1917, 1000)), threading.Event())
    assert 250 in backend.waits
    assert any(c.breakdown.get("stale_retry") for c in result.candidates)


def test_fixed_left_panes_stop_regrabbing() -> None:
    """微信：图标栏 + 会话列表都贴左、分隔线从不移动。复截一次确认后不再每步复截。"""
    from wm.layout import LayoutSignature

    waits: list[int] = []

    class Wechat(FakeTierBackend):
        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            waits.append(min_wait_ms)
            return super().grab(hwnd, max_ms, min_wait_ms)

    def analyze(image: Any, dpi: int) -> LayoutSignature:
        return LayoutSignature(image, (61, 277), 3, 0, image)

    backend = Wechat()
    prober = TierProber(backend=backend, config=TierConfig(), analyze=analyze)
    result = prober.run(make_win(process="weixin.exe", cls="Qt51514QWindowIcon"), threading.Event())
    assert result.best_rect is not None
    assert waits.count(250) == 3  # 微信算慢应用：连续三步复截都不动才认定（审核 S4）
    # 聊天区至少 560：277 + 560 + 16 附近
    assert 277 + 560 <= result.best_rect.width <= 277 + 560 + 8 + 16


def test_harmonious_ratio_and_aspect_height() -> None:
    """调研报告给的算例：微信 768→1088、Antigravity 788→1112、GitHub 1290→928。"""
    assert harmonious_ratio(700) == 0.707
    assert harmonious_ratio(2000) == 1.6
    assert 0.707 < harmonious_ratio(1100) < 1.6
    assert aspect_height(768, 96, 1392) == 1088
    assert aspect_height(788, 96, 1392) == 1112
    assert aspect_height(1290, 96, 1392) == 928
    assert aspect_height(1440, 96, 1392) == 928  # 900 离工作区 2/3（928）不到 3%，吸附
    assert aspect_height(1440, 96, 1440) == 904  # 16:10 → 900，按 8 取整
    assert aspect_height(500, 96, 600) == 600  # 不超过工作区
    assert aspect_height(1600, 96, 1392, ratio=2.0) == 800


def test_height_style_full_keeps_whole_column() -> None:
    backend = FakeTierBackend()
    result = make_prober(backend, height_style="full").run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.height == WORK.height


def test_height_style_validation() -> None:
    with pytest.raises(ValueError):
        TierConfig(height_style="tall")


def test_column_jitter_and_height_change_do_not_fake_a_breakpoint() -> None:
    """实测微信 / Antigravity：列数随内容在 5/6、7/8 间跳，改高度后列数又变。

    有窗格分隔线时只看窗格；复核在扫描高度上做，最后才改成按比例算出的高度。
    """
    from wm.layout import LayoutSignature

    class Jitter(FakeTierBackend):
        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            assert self.rect is not None
            return (self.rect.width, self.rect.height, len(self.sets))

    def analyze(image: Any, dpi: int) -> LayoutSignature:
        w, h, n = image
        cols = (5 + n % 2) if h > 1300 else 4  # 列数抖动，矮的时候更少
        return LayoutSignature(w, (61, 277), cols, 0, w)

    backend = Jitter()
    prober = TierProber(backend=backend, config=TierConfig(), analyze=analyze)
    result = prober.run(make_win(process="weixin.exe", cls="Qt51514QWindowIcon"), threading.Event())
    assert result.best_rect is not None
    assert 277 + 560 <= result.best_rect.width <= 277 + 560 + 8 + 16
    assert result.best_rect.height < WORK.height  # 最后按长宽比定高
    verify = [c for c in result.candidates if c.phase == "verify"]
    assert len(verify) == 1 and verify[0].actual.height == WORK.height


def test_stale_detection_needs_consecutive_evidence() -> None:
    """普通应用连续两步复截都不动才关掉复截（审核 S4）。"""
    from wm.layout import LayoutSignature

    waits: list[int] = []

    class Slow(FakeTierBackend):
        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            waits.append(min_wait_ms)
            return super().grab(hwnd, max_ms, min_wait_ms)

    def analyze(image: Any, dpi: int) -> LayoutSignature:
        return LayoutSignature(image, (61, 277), 3, 0, image)

    backend = Slow()
    prober = TierProber(backend=backend, config=TierConfig(), analyze=analyze)
    prober.run(make_win(process="someapp.exe", cls="X"), threading.Event())
    assert waits.count(250) == 2


def test_fallback_width_gets_its_own_height() -> None:
    """复核掉档退到更宽的宽度后，高度按新宽度重新算（审核 S2）。"""
    verifying = threading.Event()

    class BadWhenVerifying(FakeTierBackend):
        def grab(self, hwnd: int, max_ms: int, min_wait_ms: int) -> Any:
            assert self.rect is not None
            if verifying.is_set() and self.rect.width < 1700:
                return 1000
            return self.rect.width

    backend = BadWhenVerifying()
    prober = make_prober(backend)
    original = prober._apply_final

    def flag_then_apply(*args: Any, **kw: Any) -> Any:
        verifying.set()
        return original(*args, **kw)

    prober._apply_final = flag_then_apply  # type: ignore[method-assign]
    result = prober.run(make_win(), threading.Event())
    assert result.best_rect is not None
    assert result.best_rect.width >= 1700
    assert result.best_rect.height == aspect_height(result.best_rect.width, 96, WORK.height)
