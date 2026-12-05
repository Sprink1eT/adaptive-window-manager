"""wm.layout 的单元测试：全部用 numpy / cv2 画的合成截图，可在任何系统运行。"""

from __future__ import annotations

import time
from typing import Any

import cv2
import numpy as np
import pytest

from wm.layout import LayoutSignature, analyze_layout, describe, keeps_layout, same_layout

Image = np.ndarray[Any, Any]

LIGHT_BG = (255, 255, 255)
LIGHT_FG = (30, 30, 30)
DARK_BG = (30, 30, 30)
DARK_FG = (212, 212, 212)

WORDS = (
    "layout",
    "window",
    "pane",
    "sidebar",
    "chat",
    "editor",
    "the",
    "of",
    "and",
    "to",
    "a",
    "in",
    "is",
    "it",
    "you",
    "that",
    "breakpoint",
    "column",
    "grid",
    "card",
    "video",
    "title",
    "author",
    "views",
    "comment",
    "reply",
    "message",
)


# ---------------------------------------------------------------------------
# 合成截图的画笔
# ---------------------------------------------------------------------------


def _canvas(width: int, height: int, bg: tuple[int, int, int]) -> Image:
    img = np.empty((height, width, 3), dtype=np.uint8)
    img[:] = bg
    return img


def _title_bar(img: Image, color: tuple[int, int, int], height: int = 32) -> None:
    """一条贯穿全宽的标题栏：横向排满文字，若被分析会把所有沟槽填平。"""
    x = 4
    while x < img.shape[1] - 40:
        cv2.putText(img, "Tab", (x, height - 10), cv2.FONT_HERSHEY_SIMPLEX, 0.5, color, 1)
        x += 34


def _paragraph(
    img: Image,
    left: int,
    top: int,
    width: int,
    color: tuple[int, int, int],
    *,
    lines: int = 20,
    seed: int = 0,
    scale: float = 0.5,
    line_height: int = 20,
) -> None:
    """在 [left, left+width) 里画一段按宽度自动换行的“参差”段落（右边不齐）。"""
    rng = np.random.default_rng(seed)
    y = top + line_height
    for _ in range(lines):
        line = ""
        while True:
            word = WORDS[int(rng.integers(len(WORDS)))]
            candidate = f"{line} {word}".strip()
            (tw, _), _ = cv2.getTextSize(candidate, cv2.FONT_HERSHEY_SIMPLEX, scale, 1)
            if tw > width:
                break
            line = candidate
        # 每行随机少放几个词，制造参差的右边缘
        keep = line.split()
        keep = keep[: max(1, len(keep) - int(rng.integers(0, 3)))]
        cv2.putText(
            img, " ".join(keep), (left, y), cv2.FONT_HERSHEY_SIMPLEX, scale, color, 1, cv2.LINE_AA
        )
        y += line_height
        if y > img.shape[0] - 4:
            break


def _three_pane(width: int, height: int, *, dark: bool) -> tuple[Image, list[int]]:
    """三栏应用：侧栏 | 聊天 | 面板，中间两条 1px 分隔线（只比背景差十几级）。"""
    bg, fg = (DARK_BG, DARK_FG) if dark else (LIGHT_BG, LIGHT_FG)
    line = (52, 52, 52) if dark else (229, 229, 229)
    img = _canvas(width, height, bg)
    _title_bar(img, fg)
    seps = [260, width - 420]
    for x in seps:
        img[40:, x] = line
    _paragraph(img, 16, 50, 220, fg, seed=1)
    _paragraph(img, 300, 50, seps[1] - 340, fg, seed=2)
    _paragraph(img, seps[1] + 20, 50, 380, fg, seed=3)
    return img, seps


def _card_grid(
    n: int, *, gutter: int = 20, card: int = 200, margin: int = 40, height: int = 700
) -> Image:
    """视频卡片网格：每张卡片 = 噪点“缩略图” + 两行标题，卡片之间留 ``gutter`` 像素。"""
    width = 2 * margin + n * card + (n - 1) * gutter
    img = _canvas(width, height, LIGHT_BG)
    _title_bar(img, LIGHT_FG)
    rng = np.random.default_rng(7)
    for row_top in (60, 380):
        for i in range(n):
            x = margin + i * (card + gutter)
            thumb = rng.integers(0, 256, size=(card * 9 // 16, card, 3), dtype=np.uint8)
            img[row_top : row_top + thumb.shape[0], x : x + card] = thumb
            ty = row_top + thumb.shape[0] + 22
            cv2.putText(img, "Video title", (x, ty), cv2.FONT_HERSHEY_SIMPLEX, 0.5, LIGHT_FG, 1)
            cv2.putText(
                img, "author 12k", (x, ty + 22), cv2.FONT_HERSHEY_SIMPLEX, 0.45, LIGHT_FG, 1
            )
    return img


# ---------------------------------------------------------------------------
# 分隔线
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("dark", [False, True])
def test_three_pane_one_px_separators(dark: bool) -> None:
    img, seps = _three_pane(1400, 800, dark=dark)
    sig = analyze_layout(img)
    assert len(sig.separators) == 2
    for found, expected in zip(sig.separators, seps, strict=True):
        assert abs(found - expected) <= 1
    assert sig.panes == 3
    assert sig.columns == 3
    assert sig.width == 1400


def test_darker_sidebar_block_is_one_separator() -> None:
    img = _canvas(1200, 800, (255, 255, 255))
    img[:, :280] = (243, 243, 243)  # 侧栏只比主区暗 12 级，没有分隔线
    _paragraph(img, 16, 50, 240, LIGHT_FG, seed=4)
    _paragraph(img, 330, 50, 800, LIGHT_FG, seed=5)
    sig = analyze_layout(img)
    assert len(sig.separators) == 1
    assert abs(sig.separators[0] - 280) <= 1
    assert sig.columns == 2


def test_window_border_is_not_a_separator() -> None:
    img = _canvas(1000, 600, LIGHT_BG)
    img[:, 0] = (120, 120, 120)
    img[:, -1] = (120, 120, 120)
    img[:, 3] = (200, 200, 200)
    _paragraph(img, 40, 50, 900, LIGHT_FG, seed=6)
    sig = analyze_layout(img)
    assert sig.separators == ()
    assert sig.columns == 1


def test_photo_region_is_not_a_separator_field() -> None:
    """视频播放器这类大片纹理每个 x 都“有边缘”，但不应变成一堆分隔线。"""
    img = _canvas(1200, 800, LIGHT_BG)
    rng = np.random.default_rng(3)
    img[40:780, 200:1000] = rng.integers(0, 256, size=(740, 800, 3), dtype=np.uint8)
    sig = analyze_layout(img)
    assert len(sig.separators) <= 2  # 只可能是播放器左右边缘
    assert sig.columns == 1


# ---------------------------------------------------------------------------
# 内容列
# ---------------------------------------------------------------------------


def test_card_grid_five_vs_four_columns() -> None:
    five = analyze_layout(_card_grid(5))
    four = analyze_layout(_card_grid(4))
    assert five.columns == 5
    assert four.columns == 4
    assert five.separators == () and four.separators == ()
    assert not same_layout(five, four)


def test_ragged_text_is_one_column_at_any_width() -> None:
    wide_img = _canvas(1000, 700, LIGHT_BG)
    _paragraph(wide_img, 20, 50, 940, LIGHT_FG, lines=30, seed=11)
    narrow_img = _canvas(700, 700, LIGHT_BG)
    _paragraph(narrow_img, 20, 50, 640, LIGHT_FG, lines=30, seed=11)
    wide = analyze_layout(wide_img)
    narrow = analyze_layout(narrow_img)
    for sig in (wide, narrow):
        assert sig.columns == 1
        assert sig.separators == ()
    assert same_layout(wide, narrow)
    assert wide.content_width > narrow.content_width


def test_dark_theme_text_is_one_column() -> None:
    img = _canvas(900, 600, DARK_BG)
    _paragraph(img, 30, 50, 820, DARK_FG, lines=25, seed=12)
    sig = analyze_layout(img)
    assert sig.columns == 1
    assert sig.separators == ()


def test_centered_content_left_right() -> None:
    img = _canvas(1600, 800, LIGHT_BG)
    rng = np.random.default_rng(5)
    img[100:500, 500:1100] = rng.integers(0, 256, size=(400, 600, 3), dtype=np.uint8)
    sig = analyze_layout(img)
    assert sig.columns == 1
    assert abs(sig.content_left - 500) <= 1
    assert abs(sig.content_right - 1100) <= 1
    assert abs(sig.content_width - 600) <= 2


def test_vertical_line_in_gutter_does_not_merge_columns() -> None:
    """沟槽中间的一条细竖线（只占一半高度，不算分隔线）不能把两列粘成一列。"""
    img = _canvas(1000, 800, LIGHT_BG)
    _paragraph(img, 40, 50, 400, LIGHT_FG, seed=13)
    _paragraph(img, 480, 50, 400, LIGHT_FG, seed=14)
    img[100:500, 460] = (150, 150, 150)
    sig = analyze_layout(img)
    assert sig.columns == 2
    assert sig.separators == ()


def test_blank_image_has_no_columns() -> None:
    sig = analyze_layout(_canvas(800, 600, LIGHT_BG))
    assert sig == LayoutSignature(800, (), 0, 0, 0)
    assert sig.content_width == 0
    assert sig.panes == 1


# ---------------------------------------------------------------------------
# 区域、标题栏、DPI
# ---------------------------------------------------------------------------


def test_title_band_excluded_by_default() -> None:
    img = _card_grid(5)
    assert analyze_layout(img).columns == 5
    # 把标题栏也算进来：标题栏只占很少几行，不足以把沟槽填平（至少 2% 的行才算内容），
    # 但默认区域的起点确实不同
    whole = analyze_layout(img, region=(0, 0, img.shape[1], img.shape[0]))
    assert whole.columns == 5


def test_region_crop() -> None:
    img, seps = _three_pane(1400, 800, dark=False)
    x0 = 100
    sig = analyze_layout(img, region=(x0, 40, 1000, 760))
    assert sig.width == 1000
    # 两条分隔线都在裁剪区内，坐标改为相对裁剪区左边缘
    assert len(sig.separators) == 2
    assert abs(sig.separators[0] - (seps[0] - x0)) <= 1
    assert abs(sig.separators[1] - (seps[1] - x0)) <= 1
    small = analyze_layout(img, region=(x0, 40, 400, 760))
    assert small.width == 400
    assert len(small.separators) == 1


def test_region_out_of_bounds_is_clipped() -> None:
    img = _canvas(500, 400, LIGHT_BG)
    assert analyze_layout(img, region=(450, 0, 200, 400)).width == 50
    assert analyze_layout(img, region=(900, 0, 200, 400)).width == 0
    assert analyze_layout(img, region=(-50, -50, 100, 100)).width == 50
    assert analyze_layout(img, region=(0, 0, -5, 10)).columns == 0


def test_dpi_scaling() -> None:
    base = _card_grid(5)
    big = cv2.resize(base, None, fx=1.5, fy=1.5, interpolation=cv2.INTER_NEAREST)
    # 150% 下：沟槽 30px、标题栏 48px，阈值按 1.5 倍放大后结论与 96 DPI 一致
    sig = analyze_layout(big, dpi=144)
    assert sig.columns == 5
    # 同一张 1x 截图当成 144 DPI：间距阈值变成 24px，20px 的沟槽被填平
    assert analyze_layout(base, dpi=144).columns == 1
    # 标题栏 60px 被切掉，区域高度相应减少
    assert analyze_layout(big, dpi=144).width == big.shape[1]


# ---------------------------------------------------------------------------
# 奇怪的输入
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "image",
    [
        np.zeros((0, 0, 3), dtype=np.uint8),
        np.zeros((0, 100, 3), dtype=np.uint8),
        np.zeros((3, 3, 3), dtype=np.uint8),
        np.zeros((1, 1), dtype=np.uint8),
        np.zeros((50, 1, 3), dtype=np.uint8),
        np.zeros((10,), dtype=np.uint8),
        np.zeros((2, 2, 2, 2), dtype=np.uint8),
        np.full((30, 40, 3), np.nan),
        np.zeros((100, 100, 2), dtype=np.uint8),
    ],
)
def test_odd_inputs_never_raise(image: Image) -> None:
    sig = analyze_layout(image)
    assert sig.columns == 0
    assert sig.separators == ()


def test_grayscale_and_bgra_inputs() -> None:
    img, _ = _three_pane(1400, 800, dark=True)
    gray = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY)
    bgra = cv2.cvtColor(img, cv2.COLOR_BGR2BGRA)
    ref = analyze_layout(img)
    assert analyze_layout(gray) == ref
    assert analyze_layout(bgra) == ref
    assert analyze_layout(gray[:, :, None]) == ref


def test_nonpositive_dpi_falls_back_to_96() -> None:
    img = _card_grid(5)
    assert analyze_layout(img, dpi=0) == analyze_layout(img)


def test_describe_and_properties() -> None:
    sig = LayoutSignature(
        width=1200, separators=(260, 900), columns=3, content_left=10, content_right=1150
    )
    assert sig.panes == 3
    assert sig.content_width == 1140
    assert describe(sig) == {
        "panes": 3.0,
        "columns": 3.0,
        "content_width": 1140.0,
        "width": 1200.0,
        "sep1": 260.0,
        "sep2": 900.0,
    }


def test_same_layout_ignores_positions_and_widths() -> None:
    a = LayoutSignature(1400, (260, 980), 3, 16, 1380)
    b = LayoutSignature(1100, (260, 680), 3, 16, 1080)
    c = LayoutSignature(900, (260,), 2, 16, 880)
    assert same_layout(a, b)
    assert not same_layout(a, c)


# ---------------------------------------------------------------------------
# 性能
# ---------------------------------------------------------------------------


def test_speed_on_large_screenshot() -> None:
    img, _ = _three_pane(2560, 1392, dark=False)
    rng = np.random.default_rng(9)
    img[200:800, 400:1600] = rng.integers(0, 256, size=(600, 1200, 3), dtype=np.uint8)
    analyze_layout(img)  # 预热（首次调用 OpenCV 有初始化开销）
    start = time.perf_counter()
    runs = 5
    for _ in range(runs):
        analyze_layout(img)
    elapsed = (time.perf_counter() - start) / runs
    assert elapsed < 0.150, f"analyze_layout took {elapsed * 1000:.1f} ms"


def _sig(width: int, seps: tuple[int, ...], cols: int = 3) -> LayoutSignature:
    return LayoutSignature(width, seps, cols, 0, width)


def test_keeps_layout_ignores_extra_separator() -> None:
    """实测 Claude：某个宽度下正文里多出一条长竖边，不算布局变化。"""
    ref = _sig(1917, (260, 1300))  # 左栏贴左，右面板宽 617 贴右
    assert keeps_layout(ref, _sig(1500, (260, 883, 1100)))  # 多了一条 1100：忽略
    assert keeps_layout(ref, _sig(1500, (260, 883)))


def test_keeps_layout_detects_missing_pane() -> None:
    ref = _sig(1917, (260, 1300))
    assert not keeps_layout(ref, _sig(1100, (260,)))  # 右面板没了
    assert not keeps_layout(ref, _sig(1100, (48, 483, 700)))  # 多一条线但原来的线没了
    assert not keeps_layout(ref, _sig(1100, (260, 483), cols=2))  # 列数变了


def test_keeps_layout_proportional_split() -> None:
    ref = _sig(2000, (1000,))
    assert keeps_layout(ref, _sig(1200, (600,)))


def test_keeps_layout_same_count_with_moved_separators() -> None:
    """实测 Claude 1600–1660 px：分隔线数量不变、位置不规则移动，仍是同一档。"""
    ref = _sig(1917, (260, 1300))
    assert keeps_layout(ref, _sig(1640, (300, 900)))


def test_keeps_layout_rejects_squeezed_middle_pane() -> None:
    """实测 Claude 第三轮：三栏都在，但对话栏被挤到 117 px，必须判为掉档。"""
    ref = _sig(1917, (330, 1092))  # 侧栏 330、对话栏 762、右面板 825
    assert keeps_layout(ref, _sig(1500, (330, 900)))  # 对话栏 570、右栏 600，都 ≥ 560
    assert not keeps_layout(ref, _sig(1366, (330, 827)))  # 对话栏 497 < 560
    assert not keeps_layout(ref, _sig(728, (330, 447)))  # 117 px
    # 起始就比 480 窄的侧栏：只要不比起始更窄就行
    assert not keeps_layout(ref, _sig(1600, (200, 900)))


def test_status_bar_row_does_not_merge_columns() -> None:
    """一整行横贯全宽的状态栏不应把两列内容合成一列（审核 S4）。"""
    img = _canvas(1200, 800, (255, 255, 255))
    _paragraph(img, 40, 60, 480, (30, 30, 30), lines=28, seed=1)
    _paragraph(img, 640, 60, 480, (30, 30, 30), lines=28, seed=2)
    assert analyze_layout(img).columns == 2
    for x in range(20, 1180, 70):  # 底部状态栏：散开的一排小字
        cv2.putText(img, "Ln 1", (x, 785), cv2.FONT_HERSHEY_SIMPLEX, 0.4, (60, 60, 60), 1)
    assert analyze_layout(img).columns == 2


def test_keeps_layout_can_ignore_column_jitter() -> None:
    ref = _sig(1600, (61, 277), cols=6)
    assert not keeps_layout(ref, _sig(1000, (61, 277), cols=5))
    assert keeps_layout(ref, _sig(1000, (61, 277), cols=5), column_tolerance=1)
    assert keeps_layout(ref, _sig(1000, (61, 277), cols=7), column_tolerance=1)


def test_keeps_layout_column_tolerance_still_catches_big_drop() -> None:
    """有分隔线时容忍列数 ±1 抖动，但少两列以上仍算掉档（审核 S3）。"""
    ref = _sig(1600, (61, 277), cols=6)
    assert not keeps_layout(ref, _sig(1000, (61, 277), cols=4), column_tolerance=1)
    assert not keeps_layout(ref, _sig(1000, (61, 277), cols=1), column_tolerance=1)
