"""wm.browser 模块的单元测试（只覆盖纯逻辑；真实窗口相关部分需在 Windows 上手动验证）。"""

from __future__ import annotations

import sys

import pytest

from wm.browser import (
    BROWSER_PROCESSES,
    _is_address_bar,
    chrome_size,
    is_browser,
    normalize_url,
    pick_viewport,
    read_url,
    viewport_rect,
)
from wm.types import Rect

RENDER = "Chrome_RenderWidgetHostHWND"


def test_is_browser_case_insensitive() -> None:
    assert frozenset({"msedge.exe", "chrome.exe"}) == BROWSER_PROCESSES
    assert is_browser("msedge.exe")
    assert is_browser("MSEdge.EXE")
    assert is_browser(" chrome.exe ")
    assert not is_browser("notepad.exe")
    assert not is_browser("firefox.exe")


def test_pick_viewport_largest_visible_render_widget() -> None:
    page = Rect(100, 180, 1600, 900)
    devtools = Rect(1700, 180, 400, 900)
    hidden_tab = Rect(100, 180, 2000, 1000)
    children = [
        ("Chrome_WidgetWin_0", True, Rect(0, 0, 3000, 2000)),
        (RENDER, False, hidden_tab),
        (RENDER, True, devtools),
        (RENDER, True, page),
        (RENDER, True, Rect(0, 0, 0, 500)),
    ]
    assert pick_viewport(children) == page


def test_pick_viewport_none_and_tie() -> None:
    assert pick_viewport([]) is None
    assert pick_viewport([(RENDER, False, Rect(0, 0, 100, 100))]) is None
    first = Rect(0, 0, 100, 50)
    second = Rect(10, 10, 50, 100)
    assert pick_viewport([(RENDER, True, first), (RENDER, True, second)]) == first


def test_chrome_size_measured() -> None:
    window = Rect(0, 0, 1602, 1000)
    viewport = Rect(1, 88, 1600, 911)
    assert chrome_size(window, viewport, 96) == (2, 89)


def test_chrome_size_scaled_limits() -> None:
    # 150% 缩放：上限是 96 和 360
    window = Rect(0, 0, 2000, 1500)
    assert chrome_size(window, Rect(0, 0, 1904, 1140), 144) == (96, 360)
    # 超出常见范围但不到窗口一半（侧栏、竖排标签）：仍然相信实测值
    assert chrome_size(window, Rect(0, 0, 1903, 1140), 144) == (97, 360)
    assert chrome_size(window, Rect(0, 0, 1500, 1139), 144) == (500, 361)
    # 超过窗口一半：多半找错了窗口，用兜底值
    assert chrome_size(window, Rect(0, 0, 900, 1140), 144) == (2, 132)


@pytest.mark.parametrize(
    ("viewport", "dpi", "expected"),
    [
        (None, 96, (2, 88)),
        (None, 120, (2, 110)),
        # 视口比窗口还大（数据错乱）
        (Rect(0, 0, 1700, 900), 96, (2, 88)),
        (Rect(0, 0, 1600, 1100), 96, (2, 88)),
        # 外壳超过窗口一半：多半找错了窗口
        (Rect(0, 0, 700, 900), 96, (2, 88)),
    ],
)
def test_chrome_size_fallback(viewport: Rect | None, dpi: int, expected: tuple[int, int]) -> None:
    assert chrome_size(Rect(0, 0, 1602, 1000), viewport, dpi) == expected


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("bilibili.com/video/BV1xx", "https://bilibili.com/video/BV1xx"),
        ("  www.youtube.com/watch?v=1  ", "https://www.youtube.com/watch?v=1"),
        ("https://github.com/a/b", "https://github.com/a/b"),
        ("http://localhost:8000/x", "http://localhost:8000/x"),
        ("localhost:8000/x", "https://localhost:8000/x"),
        ("edge://settings", "edge://settings"),
        ("about:blank", "about:blank"),
        ("", None),
        ("   ", None),
        ("how to resize window", None),
    ],
)
def test_normalize_url(raw: str, expected: str | None) -> None:
    assert normalize_url(raw) == expected


def test_is_address_bar() -> None:
    assert _is_address_bar("view_1020", "")
    assert _is_address_bar("", "地址和搜索栏")
    assert _is_address_bar("", "Address and search bar")
    assert _is_address_bar("", "address and search bar")
    assert not _is_address_bar("", "搜索")
    assert not _is_address_bar("view_1021", "Find in page")


@pytest.mark.skipif(sys.platform == "win32", reason="只验证非 Windows 平台下安全返回 None")
def test_windows_only_parts_return_none_off_windows() -> None:
    assert viewport_rect(12345) is None
    assert read_url(12345, timeout_s=0.2) is None
