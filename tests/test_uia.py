"""wm.uia 的单元测试。

真实的 UI Automation 只能在 Windows 上运行，这里分三部分测试：
1. 纯函数 ``summarize`` 及其辅助函数；
2. 线程/超时机制（注入假的遍历函数）；
3. 遍历逻辑 ``_uia_walk``（注入假的 uiautomation 模块与假控件树）。
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Iterator
from types import SimpleNamespace
from typing import Any

import pytest

from wm import uia
from wm.types import Rect
from wm.uia import NodeInfo, UiaSignals, summarize

WINDOW = Rect(x=0, y=0, width=1000, height=800)

DOCUMENT = 50030
PANE = 50033
TEXT = 50020
BUTTON = 50000
MENUITEM = 50011
SCROLLBAR = 50014
WINDOW_CT = 50032


def scroll_node(
    rect: Rect,
    *,
    depth: int = 2,
    h: bool = False,
    h_view: float | None = 100.0,
    v: bool = False,
    v_view: float | None = 100.0,
    control_type: int = PANE,
) -> NodeInfo:
    return NodeInfo(
        depth=depth,
        control_type=control_type,
        rect=rect,
        has_scroll_pattern=True,
        h_scrollable=h,
        h_view_size=h_view,
        v_scrollable=v,
        v_view_size=v_view,
    )


def scrollbar(rect: Rect, orientation: int = 1, *, offscreen: bool = False) -> NodeInfo:
    return NodeInfo(
        depth=3, control_type=SCROLLBAR, rect=rect, orientation=orientation, is_offscreen=offscreen
    )


# ---------------------------------------------------------------------------
# 纯函数：summarize
# ---------------------------------------------------------------------------


def test_timed_out_field_defaults_false_and_is_last() -> None:
    s = UiaSignals(False, None, None, 0, 0)
    assert s.timed_out is False
    assert list(s.__dataclass_fields__)[-1] == "timed_out"


def test_empty_nodes_give_empty_signals() -> None:
    s = summarize([], WINDOW)
    assert s == UiaSignals(False, None, None, 0, 0, False)


def test_no_scroll_pattern_gives_none_view_pct() -> None:
    nodes = [
        NodeInfo(depth=0, control_type=WINDOW_CT, rect=WINDOW),
        NodeInfo(depth=1, control_type=TEXT, name="hello", rect=Rect(10, 10, 100, 20)),
    ]
    s = summarize(nodes, WINDOW)
    assert s.h_view_pct is None
    assert s.v_view_pct is None
    assert s.has_h_scrollbar is False
    assert s.element_count == 2


def test_largest_area_scroll_element_is_main() -> None:
    small = scroll_node(Rect(0, 0, 200, 800), v=True, v_view=10.0)  # 侧栏
    big = scroll_node(Rect(200, 0, 800, 800), v=True, v_view=40.0)  # 主内容
    s = summarize([small, big], WINDOW)
    assert s.v_view_pct == 40.0
    assert s.h_view_pct == 100.0


def test_area_is_clipped_to_window() -> None:
    # 很长的文档元素大部分在窗口外，裁剪后只有 300x200 可见
    long_doc = scroll_node(Rect(0, 600, 300, 10000), v=True, v_view=5.0)
    pane = scroll_node(Rect(300, 0, 700, 800), v=True, v_view=60.0)
    s = summarize([long_doc, pane], WINDOW)
    assert s.v_view_pct == 60.0


def test_element_fully_outside_window_is_not_candidate() -> None:
    outside = scroll_node(Rect(2000, 0, 900, 900), v=True, v_view=5.0)
    s = summarize([outside], WINDOW)
    assert s.v_view_pct is None


def test_without_window_rect_root_rect_is_used_for_clipping() -> None:
    root = NodeInfo(depth=0, control_type=WINDOW_CT, rect=WINDOW)
    long_doc = scroll_node(Rect(0, 600, 300, 10000), v=True, v_view=5.0)
    pane = scroll_node(Rect(300, 0, 700, 800), v=True, v_view=60.0)
    assert summarize([root, long_doc, pane], None).v_view_pct == 60.0
    # 没有根边框也没有窗口边框时不裁剪：长文档的原始面积最大
    assert summarize([long_doc, pane], None).v_view_pct == 5.0


def test_near_equal_area_prefers_actually_scrollable() -> None:
    outer = scroll_node(Rect(0, 0, 1000, 800), depth=1)  # 不能滚
    inner = scroll_node(Rect(0, 5, 1000, 795), depth=5, v=True, v_view=30.0)
    s = summarize([outer, inner], WINDOW)
    assert s.v_view_pct == 30.0


def test_much_larger_non_scrollable_still_wins() -> None:
    outer = scroll_node(Rect(0, 0, 1000, 800), depth=1)
    inner = scroll_node(Rect(0, 0, 500, 400), depth=5, v=True, v_view=30.0)
    s = summarize([outer, inner], WINDOW)
    assert s.v_view_pct == 100.0


def test_h_scrollbar_from_pattern() -> None:
    main = scroll_node(Rect(0, 0, 1000, 800), h=True, h_view=80.0, v=True, v_view=50.0)
    s = summarize([main], WINDOW)
    assert s.has_h_scrollbar is True
    assert s.h_view_pct == 80.0
    assert s.v_view_pct == 50.0


def test_h_scrollable_with_full_view_is_not_scrollbar() -> None:
    main = scroll_node(Rect(0, 0, 1000, 800), h=True, h_view=99.99)
    assert summarize([main], WINDOW).has_h_scrollbar is False


def test_h_scrollable_with_unreadable_view_counts_as_scrollbar() -> None:
    main = scroll_node(Rect(0, 0, 1000, 800), h=True, h_view=None)
    s = summarize([main], WINDOW)
    assert s.has_h_scrollbar is True
    assert s.h_view_pct is None


def test_not_scrollable_direction_reports_100_even_with_sentinel() -> None:
    main = scroll_node(Rect(0, 0, 1000, 800), h=False, h_view=-1.0, v=False, v_view=-1.0)
    s = summarize([main], WINDOW)
    assert (s.h_view_pct, s.v_view_pct) == (100.0, 100.0)
    assert s.has_h_scrollbar is False


def test_view_pct_is_clamped() -> None:
    main = scroll_node(Rect(0, 0, 1000, 800), v=True, v_view=150.0)
    assert summarize([main], WINDOW).v_view_pct == 100.0


def test_h_scrollbar_from_scrollbar_control_without_pattern() -> None:
    nodes = [
        NodeInfo(depth=0, control_type=WINDOW_CT, rect=WINDOW),
        scrollbar(Rect(0, 780, 980, 17), orientation=1),
    ]
    s = summarize(nodes, WINDOW)
    assert s.has_h_scrollbar is True
    assert s.h_view_pct is None


def test_scrollbar_orientation_inferred_from_shape() -> None:
    assert summarize([scrollbar(Rect(0, 780, 980, 17), orientation=0)], WINDOW).has_h_scrollbar
    assert not summarize([scrollbar(Rect(980, 0, 17, 780), orientation=0)], WINDOW).has_h_scrollbar


def test_vertical_scrollbar_is_ignored() -> None:
    assert not summarize([scrollbar(Rect(0, 780, 980, 17), orientation=2)], WINDOW).has_h_scrollbar


def test_tiny_or_offscreen_scrollbar_is_ignored() -> None:
    assert not summarize([scrollbar(Rect(0, 780, 20, 10))], WINDOW).has_h_scrollbar
    assert not summarize([scrollbar(Rect(0, 780, 980, 1))], WINDOW).has_h_scrollbar
    assert not summarize([scrollbar(Rect(0, 780, 980, 17), offscreen=True)], WINDOW).has_h_scrollbar


def test_scrollbar_must_be_inside_main_area() -> None:
    main = scroll_node(Rect(300, 0, 700, 800), v=True, v_view=50.0)
    side_bar_scroll = scrollbar(Rect(0, 780, 280, 17))  # 侧栏底部的横向滚动条
    assert summarize([main, side_bar_scroll], WINDOW).has_h_scrollbar is False
    main_bar = scrollbar(Rect(300, 783, 683, 17))  # 主内容区底部
    assert summarize([main, main_bar], WINDOW).has_h_scrollbar is True


def test_scrollbar_outside_window_is_ignored_when_no_main() -> None:
    assert not summarize([scrollbar(Rect(1200, 780, 500, 17))], WINDOW).has_h_scrollbar


@pytest.mark.parametrize(
    ("name", "control_type", "expected"),
    [
        ("一段很长的标题…", TEXT, True),
        ("A long title...", TEXT, True),
        ("  padded text…  ", TEXT, True),
        ("complete text", TEXT, False),
        ("…", TEXT, False),
        ("...", TEXT, False),
        (" .... ", TEXT, False),
        ("另存为...", MENUITEM, False),
        ("Open Folder...", BUTTON, False),
        ("", TEXT, False),
    ],
)
def test_truncation_detection(name: str, control_type: int, expected: bool) -> None:
    node = NodeInfo(depth=1, control_type=control_type, name=name, rect=Rect(0, 0, 10, 10))
    assert summarize([node], WINDOW).truncated_text_count == (1 if expected else 0)


def test_truncation_count_and_element_count_skip_offscreen() -> None:
    nodes = [
        NodeInfo(depth=0, control_type=WINDOW_CT, rect=WINDOW),
        NodeInfo(depth=1, control_type=TEXT, name="abc…"),
        NodeInfo(depth=1, control_type=TEXT, name="def..."),
        NodeInfo(depth=1, control_type=TEXT, name="hidden…", is_offscreen=True),
        NodeInfo(depth=1, control_type=TEXT, name="plain"),
    ]
    s = summarize(nodes, WINDOW)
    assert s.truncated_text_count == 2
    assert s.element_count == 4


def test_offscreen_scroll_element_is_not_main() -> None:
    hidden = NodeInfo(
        depth=1,
        control_type=PANE,
        rect=WINDOW,
        is_offscreen=True,
        has_scroll_pattern=True,
        v_scrollable=True,
        v_view_size=10.0,
    )
    assert summarize([hidden], WINDOW).v_view_pct is None


@pytest.mark.parametrize("flag", [True, False])
def test_timed_out_pass_through(flag: bool) -> None:
    assert summarize([], WINDOW, timed_out=flag).timed_out is flag


# ---------------------------------------------------------------------------
# 线程 / 超时机制
# ---------------------------------------------------------------------------


@pytest.fixture(autouse=True)
def reset_worker_state() -> Iterator[None]:
    """每个测试使用全新的工作线程池与告警状态。"""
    uia._current_worker = None
    uia._stuck_workers.clear()
    uia._import_warned = False
    yield
    uia._current_worker = None
    uia._stuck_workers.clear()
    uia._import_warned = False


def node(i: int) -> NodeInfo:
    return NodeInfo(depth=1, control_type=TEXT, name=f"n{i}", rect=Rect(0, 0, 10, 10))


def test_fast_walker_completes_without_timeout() -> None:
    def walker(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        assert (hwnd, max_depth) == (0x1234, 7)
        for i in range(5):
            collector.add(node(i))

    result = uia._read(0x1234, 1.0, 7, walker, WINDOW)
    assert result.signals.element_count == 5
    assert result.signals.timed_out is False


def test_stuck_walker_returns_partial_result_on_time() -> None:
    release = threading.Event()

    def stuck_walker(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        for i in range(3):
            collector.add(node(i))
        release.wait(5.0)  # 模拟卡在挂起应用的 COM 调用里，完全不检查停止标志

    try:
        started = time.monotonic()
        result = uia._read(1, 0.2, 12, stuck_walker, WINDOW)
        elapsed = time.monotonic() - started
        assert result.signals.timed_out is True
        assert result.signals.element_count == 3
        assert elapsed < 0.6

        # 上一个线程仍卡着：新请求不能排队等它，应换新线程并按时完成
        stuck = uia._current_worker
        started = time.monotonic()
        quick = uia._read(1, 1.0, 12, lambda h, c, d: None, WINDOW)
        assert time.monotonic() - started < 0.5
        assert quick.signals.timed_out is False
        assert uia._current_worker is not stuck
        assert stuck in uia._stuck_workers
    finally:
        release.set()


def test_cooperative_walker_stops_and_worker_is_reused() -> None:
    stopped = threading.Event()

    def endless_walker(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        i = 0
        while not collector.should_stop():
            collector.add(node(i))
            i += 1
            time.sleep(0.001)
        stopped.set()

    result = uia._read(1, 0.1, 12, endless_walker, WINDOW)
    assert result.signals.timed_out is True
    assert result.signals.element_count > 0
    assert stopped.wait(1.0)

    first = uia._current_worker
    uia._read(1, 0.5, 12, lambda h, c, d: None, WINDOW)
    assert uia._current_worker is first  # 已正常收尾的线程会被复用


def test_nodes_added_after_snapshot_are_rejected() -> None:
    collector = uia._Collector(time.monotonic() + 10)
    assert collector.add(node(0)) is True
    nodes, _ = collector.stop_and_snapshot()
    assert collector.add(node(1)) is False
    assert len(nodes) == 1
    assert collector.should_stop() is True


def test_walker_exception_becomes_empty_signals(caplog: pytest.LogCaptureFixture) -> None:
    def broken(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        raise RuntimeError("COM 炸了")

    with caplog.at_level(logging.WARNING, logger="wm.uia"):
        result = uia._read(1, 0.5, 12, broken, WINDOW)
    assert result.signals == UiaSignals(False, None, None, 0, 0, False)
    assert "COM 炸了" in caplog.text


def test_walker_exception_keeps_partial_nodes() -> None:
    def half_broken(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        collector.add(node(0))
        raise RuntimeError("boom")

    assert uia._read(1, 0.5, 12, half_broken, WINDOW).signals.element_count == 1


def test_import_error_warns_only_once(caplog: pytest.LogCaptureFixture) -> None:
    def no_uia(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        raise ImportError("No module named 'uiautomation'")

    with caplog.at_level(logging.WARNING, logger="wm.uia"):
        uia._read(1, 0.5, 12, no_uia, WINDOW)
        uia._read(1, 0.5, 12, no_uia, WINDOW)
    assert caplog.text.count("UI Automation 不可用") == 1


def test_too_many_stuck_workers_returns_empty_immediately() -> None:
    release = threading.Event()

    def stuck(hwnd: int, collector: uia._Collector, max_depth: int) -> None:
        release.wait(5.0)

    try:
        for _ in range(uia._MAX_STUCK_WORKERS + 1):
            uia._read(1, 0.05, 12, stuck, WINDOW)
        started = time.monotonic()
        result = uia._read(1, 0.5, 12, stuck, WINDOW)
        assert time.monotonic() - started < 0.3
        assert result.signals.timed_out is True
        assert result.signals.element_count == 0
    finally:
        release.set()


def test_read_signals_never_raises(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(uia, "_uia_available", lambda: True)

    def boom(*args: Any, **kwargs: Any) -> uia._ReadResult:
        raise RuntimeError("unexpected")

    monkeypatch.setattr(uia, "_read", boom)
    assert uia.read_signals(1) == UiaSignals(False, None, None, 0, 0, False)


def test_read_signals_without_uia_returns_empty(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(uia, "_uia_available", lambda: False)
    assert uia.read_signals(1, 0.5) == UiaSignals(False, None, None, 0, 0, False)


def test_read_signals_uses_walker_and_window_rect(monkeypatch: pytest.MonkeyPatch) -> None:
    calls: dict[str, Any] = {}

    def fake_walk(
        hwnd: int, collector: uia._Collector, max_depth: int, *, wake_chromium: bool = True
    ) -> None:
        calls.update(hwnd=hwnd, max_depth=max_depth, wake=wake_chromium)
        collector.add(scroll_node(Rect(0, 0, 3000, 800), v=True, v_view=50.0))
        collector.add(scroll_node(Rect(0, 0, 900, 800), depth=3, v=True, v_view=20.0))

    monkeypatch.setattr(uia, "_uia_available", lambda: True)
    monkeypatch.setattr(uia, "_uia_walk", fake_walk)
    monkeypatch.setattr(uia, "_get_window_rect", lambda hwnd: Rect(0, 0, 500, 800))
    s = uia.read_signals(0x42, 1.0, max_depth=5, wake_chromium=False)
    assert calls == {"hwnd": 0x42, "max_depth": 5, "wake": False}
    # 裁剪到 500 宽后两个候选面积相同且都能滚动，按规则取更深的那个
    assert s.v_view_pct == 20.0
    assert s.element_count == 2
    assert s.timed_out is False


def test_uia_available_checks(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(uia, "_uia_available_cache", None)
    monkeypatch.setattr(uia.sys, "platform", "linux")
    assert uia._uia_available() is False

    monkeypatch.setattr(uia, "_uia_available_cache", None)
    monkeypatch.setattr(uia.sys, "platform", "win32")
    monkeypatch.setattr(uia.importlib.util, "find_spec", lambda name: None)
    assert uia._uia_available() is False

    monkeypatch.setattr(uia, "_uia_available_cache", None)
    monkeypatch.setattr(uia.importlib.util, "find_spec", lambda name: object())
    assert uia._uia_available() is True


# ---------------------------------------------------------------------------
# 遍历逻辑：假 uiautomation 模块 + 假控件树
# ---------------------------------------------------------------------------


class FakePattern:
    def __init__(self, h: bool, h_view: float, v: bool, v_view: float) -> None:
        self.HorizontallyScrollable = h
        self.HorizontalViewSize = h_view
        self.VerticallyScrollable = v
        self.VerticalViewSize = v_view


class FakeControl:
    """模拟 uiautomation.Control 的最小子集，并记录哪些控件被读取过。"""

    visited: list[str] = []

    def __init__(
        self,
        tag: str,
        control_type: int,
        rect: tuple[int, int, int, int] = (0, 0, 100, 100),
        *,
        name: str = "",
        offscreen: bool = False,
        pattern: FakePattern | None = None,
        orientation: int = 0,
        children: list[FakeControl] | None = None,
        broken_name: bool = False,
    ) -> None:
        self.tag = tag
        self._control_type = control_type
        self._rect = SimpleNamespace(left=rect[0], top=rect[1], right=rect[2], bottom=rect[3])
        self._name = name
        self._offscreen = offscreen
        self._pattern = pattern
        self.Orientation = orientation
        self.ClassName = f"cls-{tag}"
        self.children = children or []
        self._next: FakeControl | None = None
        self._broken_name = broken_name
        for a, b in zip(self.children, self.children[1:], strict=False):
            a._next = b

    @property
    def ControlType(self) -> int:
        FakeControl.visited.append(self.tag)
        return self._control_type

    @property
    def IsOffscreen(self) -> bool:
        return self._offscreen

    @property
    def BoundingRectangle(self) -> Any:
        return self._rect

    @property
    def Name(self) -> str:
        if self._broken_name:
            raise OSError("COMError: element not available")
        return self._name

    def GetPattern(self, pattern_id: int) -> FakePattern | None:
        return self._pattern if pattern_id == 10004 else None

    def GetFirstChildControl(self) -> FakeControl | None:
        return self.children[0] if self.children else None

    def GetNextSiblingControl(self) -> FakeControl | None:
        return self._next


def install_fake_uia(monkeypatch: pytest.MonkeyPatch, root: FakeControl) -> None:
    FakeControl.visited = []
    fake = SimpleNamespace(
        ControlFromHandle=lambda hwnd: root,
        PatternId=SimpleNamespace(ScrollPattern=10004),
        InitializeUIAutomationInCurrentThread=lambda: None,
    )
    monkeypatch.setattr(uia, "_uia_module", fake)


def walk(root_hwnd: int = 1, max_depth: int = 12, deadline_s: float = 5.0) -> list[NodeInfo]:
    collector = uia._Collector(time.monotonic() + deadline_s)
    uia._uia_walk(root_hwnd, collector, max_depth, wake_chromium=False)
    nodes, _ = collector.stop_and_snapshot()
    return nodes


def test_walk_reads_tree_breadth_first_and_prunes(monkeypatch: pytest.MonkeyPatch) -> None:
    root = FakeControl(
        "root",
        WINDOW_CT,
        (0, 0, 1000, 800),
        children=[
            FakeControl(
                "hidden",
                PANE,
                offscreen=True,
                children=[FakeControl("hidden-child", TEXT, name="x…")],
            ),
            FakeControl(
                "doc",
                DOCUMENT,
                (0, 100, 1000, 800),
                pattern=FakePattern(True, 70.0, True, 25.0),
                children=[FakeControl("title", TEXT, name="很长的标题…")],
            ),
            FakeControl("button", BUTTON, children=[FakeControl("button-child", TEXT)]),
            FakeControl("hbar", SCROLLBAR, (0, 780, 980, 797), orientation=1),
        ],
    )
    install_fake_uia(monkeypatch, root)
    nodes = walk()

    tags_read = FakeControl.visited
    assert "hidden-child" not in tags_read  # 屏幕外子树整棵跳过
    assert "button-child" not in tags_read  # 叶子型控件不展开
    assert [n.depth for n in nodes] == sorted(n.depth for n in nodes)  # 广度优先
    assert all(not n.is_offscreen for n in nodes)
    assert len(nodes) == 5  # root, doc, button, hbar, title

    doc = next(n for n in nodes if n.control_type == DOCUMENT)
    assert doc.has_scroll_pattern and doc.h_scrollable
    assert (doc.h_view_size, doc.v_view_size) == (70.0, 25.0)
    assert doc.rect == Rect(0, 100, 1000, 700)
    assert doc.class_name == "cls-doc"
    bar = next(n for n in nodes if n.control_type == SCROLLBAR)
    assert bar.orientation == 1

    s = summarize(nodes, WINDOW)
    assert s.has_h_scrollbar is True
    assert (s.h_view_pct, s.v_view_pct) == (70.0, 25.0)
    assert s.truncated_text_count == 1
    assert s.element_count == 5


def test_walk_respects_max_depth(monkeypatch: pytest.MonkeyPatch) -> None:
    leaf = FakeControl("d20", PANE)
    current = leaf
    for depth in range(19, -1, -1):
        current = FakeControl(f"d{depth}", PANE, children=[current])
    install_fake_uia(monkeypatch, current)
    nodes = walk(max_depth=12)
    assert max(n.depth for n in nodes) == 12
    assert len(nodes) == 13


def test_walk_survives_property_errors(monkeypatch: pytest.MonkeyPatch) -> None:
    root = FakeControl("root", WINDOW_CT, children=[FakeControl("bad", TEXT, broken_name=True)])
    install_fake_uia(monkeypatch, root)
    nodes = walk()
    assert len(nodes) == 2
    assert nodes[1].name == ""


def test_walk_stops_at_deadline(monkeypatch: pytest.MonkeyPatch) -> None:
    root = FakeControl("root", WINDOW_CT, children=[FakeControl(f"c{i}", TEXT) for i in range(50)])
    install_fake_uia(monkeypatch, root)
    assert walk(deadline_s=-1.0) == []


def test_walk_handles_missing_root(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = SimpleNamespace(
        ControlFromHandle=lambda hwnd: None,
        PatternId=SimpleNamespace(ScrollPattern=10004),
        InitializeUIAutomationInCurrentThread=lambda: None,
    )
    monkeypatch.setattr(uia, "_uia_module", fake)
    assert walk() == []


# ---------------------------------------------------------------------------
# Chromium 唤醒（纯逻辑部分）
# ---------------------------------------------------------------------------


def test_wake_targets_for_chromium_window() -> None:
    children = [(11, "Intermediate D3D Window"), (12, "Chrome_RenderWidgetHostHWND")]
    assert uia._wake_targets(10, "Chrome_WidgetWin_1", children) == [10, 12]


def test_wake_targets_render_child_in_non_chromium_top() -> None:
    # 例如嵌入了 Chromium 内核网页视图的 Qt 窗口
    children = [(21, "Chrome_RenderWidgetHostHWND")]
    assert uia._wake_targets(20, "Qt51514QWindowIcon", children) == [20, 21]


def test_wake_targets_non_chromium_window() -> None:
    assert uia._wake_targets(30, "CASCADIA_HOSTING_WINDOW_CLASS", [(31, "Foo")]) == []


def test_wake_targets_are_capped() -> None:
    children = [(100 + i, "Chrome_RenderWidgetHostHWND") for i in range(10)]
    targets = uia._wake_targets(1, "Chrome_WidgetWin_1", children)
    assert len(targets) == 1 + uia._MAX_RENDER_TARGETS


def test_wake_is_rate_limited() -> None:
    uia._wake_history.clear()
    assert uia._should_wake(5, 1000.0) is True
    assert uia._should_wake(5, 1010.0) is False
    assert uia._should_wake(6, 1010.0) is True
    assert uia._should_wake(5, 1000.0 + uia._WAKE_INTERVAL_S + 1) is True
    uia._wake_history.clear()


class FakeUser32:
    def __init__(self, top_class: str, children: list[tuple[int, str]]) -> None:
        self.top_class = top_class
        self.children = children
        self.sent: list[tuple[int, int]] = []
        self.released: list[int] = []

    def class_name(self, hwnd: int) -> str:
        return self.top_class

    def child_windows(self, hwnd: int) -> list[tuple[int, str]]:
        return self.children

    def send_get_object(self, hwnd: int, timeout_ms: int) -> int:
        self.sent.append((hwnd, timeout_ms))
        return 1234

    def release_lresult(self, lresult: int) -> None:
        self.released.append(lresult)


def test_wake_sends_bounded_messages_and_releases(monkeypatch: pytest.MonkeyPatch) -> None:
    uia._wake_history.clear()
    api = FakeUser32("Chrome_WidgetWin_1", [(2, "Chrome_RenderWidgetHostHWND")])
    monkeypatch.setattr(uia, "_get_user32", lambda: api)
    assert uia._wake_chromium_accessibility(1, time.monotonic() + 0.5) == 2
    assert [h for h, _ in api.sent] == [1, 2]
    assert all(0 < t <= uia._WAKE_TIMEOUT_MS for _, t in api.sent)
    assert api.released == [1234, 1234]
    # 限频期内不再发送
    assert uia._wake_chromium_accessibility(1, time.monotonic() + 0.5) == 0
    uia._wake_history.clear()


def test_wake_skips_non_chromium_and_expired_deadline(monkeypatch: pytest.MonkeyPatch) -> None:
    uia._wake_history.clear()
    api = FakeUser32("Notepad", [])
    monkeypatch.setattr(uia, "_get_user32", lambda: api)
    assert uia._wake_chromium_accessibility(1, time.monotonic() + 0.5) == 0
    api2 = FakeUser32("Chrome_WidgetWin_1", [])
    monkeypatch.setattr(uia, "_get_user32", lambda: api2)
    assert uia._wake_chromium_accessibility(3, time.monotonic() - 1.0) == 0
    assert api2.sent == []
    uia._wake_history.clear()


# ---------------------------------------------------------------------------
# 命令行辅助
# ---------------------------------------------------------------------------


def test_format_node_marks_interesting_nodes() -> None:
    main = scroll_node(Rect(0, 0, 100, 100), h=True, h_view=50.0, control_type=DOCUMENT)
    line = uia._format_node(main, is_main=True)
    assert "MAIN" in line and "SCROLL" in line and "Document" in line and "50.0%" in line
    bar = scrollbar(Rect(0, 90, 100, 10))
    assert uia._is_interesting(bar)
    assert "SCROLLBAR-H" in uia._format_node(bar, is_main=False)
    assert not uia._is_interesting(NodeInfo(depth=1, control_type=TEXT, name="plain"))
