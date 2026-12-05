"""wm.scorer 的单元测试：全部使用合成图片与合成 UIA 信号，可在任何系统运行。"""

from __future__ import annotations

import math
from typing import Any

import numpy as np
import pytest

from wm.scorer import (
    ScoreInput,
    ScoreWeights,
    estimate_terminal_columns,
    is_terminal,
    score,
    structural_similarity,
    vertical_blank_fraction,
    whitespace_ratio,
)
from wm.types import Rect
from wm.uia import UiaSignals

WORK_AREA = Rect(0, 0, 2560, 1440)


# ---------------------------------------------------------------------------
# 辅助构造
# ---------------------------------------------------------------------------


def _blank(h: int, w: int, value: int = 255) -> np.ndarray[Any, Any]:
    """生成纯色 BGR 图像。"""
    return np.full((h, w, 3), value, dtype=np.uint8)


def _draw_text(
    img: np.ndarray[Any, Any],
    top: int,
    left: int,
    bh: int,
    bw: int,
    *,
    line_h: int = 10,
    line_gap: int = 6,
    value: int = 0,
) -> None:
    """在 ``img`` 的指定区域画“文字”：一行行 5px 宽的小黑块（字形），字间隔 3px。

    纯色实心块只在轮廓处有边缘，不像真实内容；用一排排小字形模拟正文更接近截图。
    """
    y = top
    while y < top + bh:
        y_end = min(y + line_h, top + bh)
        x = left
        while x < left + bw:
            img[y:y_end, x : min(x + 5, left + bw)] = value
            x += 8
        y += line_h + line_gap


def _with_block(
    h: int, w: int, top: int, left: int, bh: int, bw: int, **kw: Any
) -> np.ndarray[Any, Any]:
    """白底上一块“文字”区域。"""
    img = _blank(h, w)
    _draw_text(img, top, left, bh, bw, **kw)
    return img


def _window(h: int, w: int, content_h: int = 300) -> np.ndarray[Any, Any]:
    """模拟一张真实的窗口截图：标题栏 + 正文 + 状态栏 + 1px 边框 + Win11 圆角。

    正文高度固定为 ``content_h``，窗口加高时只会在正文和状态栏之间多出空白。
    """
    img = _blank(h, w)
    # 标题栏（浅灰底）+ 左侧标题文字 + 右侧三个按钮
    img[:32] = 235
    _draw_text(img, 11, 12, 10, 200, value=40)
    _draw_text(img, 11, w - 130, 10, 120, value=40)
    # 正文
    _draw_text(img, 60, 40, content_h, w - 80)
    # 状态栏（深色底）+ 两端文字
    img[h - 24 :] = 90
    _draw_text(img, h - 17, 10, 10, 150, value=230)
    _draw_text(img, h - 17, w - 160, 10, 150, value=230)
    # 1px 窗口边框（贯穿全高的竖线）
    img[:, 0] = 160
    img[:, w - 1] = 160
    # Win11 圆角：四角半径 8px 之外的像素被截成黑色
    r = 8
    yy, xx = np.indices((r, r))
    outside = (yy - r + 0.5) ** 2 + (xx - r + 0.5) ** 2 > r * r
    img[:r, :r][outside] = 0
    img[:r, -r:][outside[:, ::-1]] = 0
    img[-r:, :r][outside[::-1, :]] = 0
    img[-r:, -r:][outside[::-1, ::-1]] = 0
    return img


def _two_column(h: int, w: int) -> np.ndarray[Any, Any]:
    """模拟“左侧栏 + 右侧多张卡片”的桌面布局。"""
    img = _blank(h, w)
    img[:, : w // 4] = 60  # 深色侧栏
    for i in range(4):
        y = 8 + i * (h // 4)
        img[y : y + h // 6, w // 4 + 8 : w - 8] = 180
    return img


def _uia(
    *,
    h_scroll: bool = False,
    h_view: float | None = 100.0,
    v_view: float | None = 100.0,
    truncated: int = 0,
    elements: int = 100,
) -> UiaSignals:
    return UiaSignals(
        has_h_scrollbar=h_scroll,
        h_view_pct=h_view,
        v_view_pct=v_view,
        truncated_text_count=truncated,
        element_count=elements,
    )


def _inp(rect: Rect, **kwargs: Any) -> ScoreInput:
    base: dict[str, Any] = {"uia": None, "image": None, "prev_image": None, "work_area": WORK_AREA}
    base.update(kwargs)
    return ScoreInput(rect=rect, **base)


# ---------------------------------------------------------------------------
# 留白比例
# ---------------------------------------------------------------------------


def test_whitespace_centered_block_known_ratio() -> None:
    # 100×100 图中心 50×50 黑块 → 内容包围盒约 50×50 → 留白约 0.75
    img = _with_block(100, 100, 25, 25, 50, 50)
    assert whitespace_ratio(img) == pytest.approx(0.75, abs=0.03)


def test_whitespace_corner_overlap_counted_once() -> None:
    # 内容只占左上 50×50：留白 = 1 - 0.25 = 0.75，而不是“上下 + 左右”重复相加的 1.0
    img = _with_block(100, 100, 0, 0, 50, 50)
    assert whitespace_ratio(img) == pytest.approx(0.75, abs=0.03)


def test_whitespace_content_flush_with_border_counts_as_content() -> None:
    # 紧贴左边、占满整高的侧栏（有图标 / 文字，40/200 宽）是内容
    img = _with_block(100, 200, 0, 0, 100, 40)
    assert whitespace_ratio(img) == pytest.approx(0.8, abs=0.03)


def test_text_lines_with_gaps_count_as_content() -> None:
    # 8 行文字，行高 12、行距 14px：中间的行距要算作内容，不算空白
    img = _with_block(400, 300, 50, 20, 8 * 12 + 7 * 14, 260, line_h=12, line_gap=14)
    assert vertical_blank_fraction(img) == pytest.approx(1 - 194 / 400, abs=0.02)
    # 两段文字之间隔着 200px 的大空白：大空白算留白
    img = _blank(400, 300)
    _draw_text(img, 20, 20, 50, 260)
    _draw_text(img, 270, 20, 50, 260)
    assert vertical_blank_fraction(img) == pytest.approx(1 - 100 / 400, abs=0.03)


def test_gap_fill_scales_with_dpi() -> None:
    # 行距 30px：96 DPI 下（填 24px）算空白，192 DPI 下（填 48px）连成一片
    img = _with_block(300, 200, 20, 20, 2 * 10 + 30, 160, line_gap=30)
    assert vertical_blank_fraction(img, dpi=96) > vertical_blank_fraction(img, dpi=192) + 0.08


def test_window_chrome_does_not_hide_whitespace() -> None:
    # 标题栏、状态栏、边框、圆角都在最外圈，但正文下方的大片空白仍要被统计出来
    img = _window(900, 800, content_h=300)
    vb = vertical_blank_fraction(img)
    # 内容行 ≈ 标题栏文字 + 正文 300 + 状态栏文字 + 圆角，约 360 行
    assert 0.5 < vb < 0.65
    # 正文几乎占满整宽，所以列占用率接近 100%，留白主要来自空白行
    assert whitespace_ratio(img) >= vb
    # 正文只占左半边时，右半边的空白列也计入留白
    narrow = _blank(900, 800)
    _draw_text(narrow, 60, 40, 300, 360)
    assert whitespace_ratio(narrow) > vertical_blank_fraction(narrow) + 0.1


def test_whitespace_blank_and_uniform_dark() -> None:
    assert whitespace_ratio(_blank(40, 60)) == 1.0
    assert whitespace_ratio(_blank(40, 60, value=30)) == 1.0  # 深色主题纯色背景


def test_whitespace_full_content() -> None:
    # “文字”铺满整张图
    img = _with_block(96, 96, 0, 0, 96, 96)
    assert whitespace_ratio(img) == pytest.approx(0.0, abs=0.05)


def test_whitespace_tiny_and_empty_images() -> None:
    assert whitespace_ratio(np.zeros((1, 1, 3), dtype=np.uint8)) == 1.0
    assert whitespace_ratio(np.zeros((0, 10, 3), dtype=np.uint8)) == 1.0
    assert 0.0 <= whitespace_ratio(_with_block(3, 3, 1, 1, 1, 1)) <= 1.0


def test_whitespace_accepts_gray_bgra_and_float() -> None:
    bgr = _with_block(100, 100, 25, 25, 50, 50)
    ref = whitespace_ratio(bgr)
    gray = bgr[:, :, 0]
    bgra = np.dstack([bgr, np.full((100, 100), 255, np.uint8)])
    single = gray[:, :, None]
    as_float = bgr.astype(np.float32)
    normalized = bgr.astype(np.float64) / 255.0  # [0, 1] 浮点图会被放大回 0–255
    for img in (gray, bgra, single, as_float, normalized):
        assert whitespace_ratio(img) == pytest.approx(ref)
    with_nan = normalized.copy()
    with_nan[0, 0, :] = np.nan
    assert 0.0 <= whitespace_ratio(with_nan) <= 1.0


def test_whitespace_rejects_bad_shape() -> None:
    with pytest.raises(ValueError):
        whitespace_ratio(np.zeros((4, 4, 2), dtype=np.uint8))
    with pytest.raises(ValueError):
        whitespace_ratio(np.zeros((4,), dtype=np.uint8))


def test_vertical_blank_fraction() -> None:
    img = _with_block(200, 100, 50, 0, 100, 100)  # 上下各 50 行空白
    assert vertical_blank_fraction(img) == pytest.approx(0.5, abs=0.03)
    assert vertical_blank_fraction(_blank(10, 10)) == 1.0
    assert vertical_blank_fraction(np.zeros((0, 5), dtype=np.uint8)) == 1.0


# ---------------------------------------------------------------------------
# SSIM
# ---------------------------------------------------------------------------


def test_ssim_identical_is_one() -> None:
    img = _two_column(120, 200)
    assert structural_similarity(img, img) == pytest.approx(1.0, abs=1e-9)


def test_ssim_different_below_threshold() -> None:
    a = _two_column(120, 200)
    yy, xx = np.indices((120, 200))
    b = (((yy // 6 + xx // 6) % 2) * 255).astype(np.uint8)  # 完全不同的纹理
    assert structural_similarity(a, b) < ScoreWeights().ssim_only_veto


def test_ssim_mismatched_sizes() -> None:
    a = _two_column(120, 200)
    b = _two_column(120, 180)  # 窗口稍窄一点，结构相同
    s = structural_similarity(a, b)
    assert -1.0 <= s <= 1.0
    assert s > ScoreWeights().ssim_veto


def test_ssim_same_page_at_two_heights_and_widths() -> None:
    w = ScoreWeights()
    # 同一页面、两个高度：只比较上方重叠区域，应高度相似
    assert structural_similarity(_window(600, 800), _window(900, 800)) > w.ssim_veto
    # 同一页面、两个宽度（左侧不变，右侧按钮和正文宽度变了）
    assert structural_similarity(_window(600, 800), _window(600, 700)) > w.ssim_veto
    # 尺寸大于 size 时会缩小；小于 size 时不放大
    big = _window(700, 1200)
    assert structural_similarity(big, big, size=32) == pytest.approx(1.0, abs=1e-9)


def test_ssim_tiny_empty_and_bad_size() -> None:
    assert structural_similarity(_blank(2, 2), _blank(2, 2)) == pytest.approx(1.0)
    empty = np.zeros((0, 0, 3), dtype=np.uint8)
    assert structural_similarity(empty, _blank(10, 10)) == 1.0  # 没有重叠区域：不算突变
    with pytest.raises(ValueError):
        structural_similarity(_blank(4, 4), _blank(4, 4), size=0)


# ---------------------------------------------------------------------------
# 终端
# ---------------------------------------------------------------------------


def test_is_terminal_detection() -> None:
    assert is_terminal("WindowsTerminal.exe", "")
    assert is_terminal("", "CASCADIA_HOSTING_WINDOW_CLASS")
    assert is_terminal("conhost.exe", "ConsoleWindowClass")
    assert not is_terminal("msedge.exe", "Chrome_WidgetWin_1")


def test_estimate_terminal_columns() -> None:
    w = ScoreWeights()
    cols = estimate_terminal_columns(1168, 96)
    assert cols == pytest.approx((1168 - w.terminal_padding_px) / w.terminal_char_width_96dpi)
    # 150% 缩放：宽度同比放大，列数不变
    assert estimate_terminal_columns(1168 * 1.5, 144) == pytest.approx(cols)
    # 显式字符宽度优先；非法 dpi 按 96；宽度小于内边距时为 0
    assert estimate_terminal_columns(1040, 96, char_width_px=8.0) == pytest.approx(125.0)
    assert estimate_terminal_columns(1168, 0) == pytest.approx(cols)
    assert estimate_terminal_columns(10, 96) == 0.0


def test_terminal_under_120_cols_vetoed_and_at_least_120_ok() -> None:
    w = ScoreWeights()
    need = math.ceil(w.terminal_min_cols * w.terminal_char_width_96dpi + w.terminal_padding_px)
    kw: dict[str, Any] = {"process_name": "WindowsTerminal.exe", "uia": _uia()}
    total, bd = score(_inp(Rect(0, 0, need - 20, 800), **kw))
    assert total == float("-inf")
    assert bd["veto_terminal_columns"] == 1.0
    assert bd["terminal_columns"] < 120

    total, bd = score(_inp(Rect(0, 0, need, 800), **kw))
    assert math.isfinite(total)
    assert bd["terminal_columns"] >= 120
    assert "veto_terminal_columns" not in bd


def test_terminal_skips_scroll_and_ssim_vetoes() -> None:
    # 终端：横向滚动条 / h_view / SSIM 都不参与否决
    a = _two_column(100, 160)
    yy, xx = np.indices((100, 160))
    b = (((yy // 6 + xx // 6) % 2) * 255).astype(np.uint8)
    total, bd = score(
        _inp(
            Rect(0, 0, 1400, 800),
            class_name="ConsoleWindowClass",
            uia=_uia(h_scroll=True, h_view=50.0),
            image=a,
            prev_image=b,
            dpi=96,
        )
    )
    assert math.isfinite(total)
    assert "ssim" not in bd
    assert bd["is_terminal"] == 1.0


# ---------------------------------------------------------------------------
# 否决规则
# ---------------------------------------------------------------------------


def test_veto_h_scrollbar() -> None:
    total, bd = score(_inp(Rect(0, 0, 800, 600), uia=_uia(h_scroll=True)))
    assert total == float("-inf")
    assert bd["veto_h_scrollbar"] == 1.0
    assert bd["total"] == float("-inf")


def test_veto_h_view() -> None:
    total, bd = score(_inp(Rect(0, 0, 800, 600), uia=_uia(h_view=95.0)))
    assert total == float("-inf")
    assert bd["veto_h_view"] == 1.0
    # 99.5% 在容忍范围内
    total, _ = score(_inp(Rect(0, 0, 800, 600), uia=_uia(h_view=99.5)))
    assert math.isfinite(total)


def test_veto_invalid_rect() -> None:
    total, bd = score(_inp(Rect(0, 0, 0, 600)))
    assert total == float("-inf")
    assert bd["veto_invalid_rect"] == 1.0


def test_veto_layout_mutation_with_element_counts() -> None:
    prev = _two_column(100, 160)
    yy, xx = np.indices((100, 140))
    cur = (((yy // 6 + xx // 6) % 2) * 255).astype(np.uint8)
    rect = Rect(0, 0, 1400, 1000)
    # SSIM 低 + 元素数变化 50% → 否决
    total, bd = score(
        _inp(rect, uia=_uia(elements=50), prev_uia=_uia(elements=100), image=cur, prev_image=prev)
    )
    assert total == float("-inf")
    assert bd["veto_layout_mutation"] == 1.0
    assert bd["element_change"] == pytest.approx(0.5)
    # SSIM 同样低，但元素数只变 10% → 不否决（多半是正常重排）
    total, bd = score(
        _inp(rect, uia=_uia(elements=90), prev_uia=_uia(elements=100), image=cur, prev_image=prev)
    )
    assert math.isfinite(total)
    assert bd["ssim"] < ScoreWeights().ssim_veto


def test_veto_layout_mutation_ssim_only() -> None:
    prev = _two_column(100, 160)
    yy, xx = np.indices((100, 140))
    cur = (((yy // 6 + xx // 6) % 2) * 255).astype(np.uint8)
    total, bd = score(_inp(Rect(0, 0, 1400, 1000), image=cur, prev_image=prev))
    assert total == float("-inf")
    assert bd["veto_layout_mutation"] == 1.0
    assert "element_change" not in bd
    # 结构相同（只是窄一点）→ 不否决
    total, bd = score(_inp(Rect(0, 0, 1400, 1000), image=_two_column(100, 140), prev_image=prev))
    assert math.isfinite(total)
    assert "veto_layout_mutation" not in bd


def _timed_out(sig: UiaSignals) -> UiaSignals:
    # 任务 11 会给 UiaSignals 加 timed_out 字段；这里先用动态属性模拟
    sig.timed_out = True  # type: ignore[attr-defined]
    return sig


@pytest.mark.parametrize("which", ["cur", "prev"])
def test_timed_out_uia_ignores_element_counts(which: str) -> None:
    # 元素数变化 50% 且 SSIM 介于两个阈值之间：可信元素数时会否决，超时则改用 SSIM-only 不否决
    prev_img = _two_column(100, 160)
    cur_img = prev_img.copy()
    cur_img[:, 40:] = 255  # 卡片全没了：结构有变化，但没到“完全不像”
    cur = _uia(elements=50)
    prev = _uia(elements=100)
    rect = Rect(0, 0, 1400, 1000)
    total, bd = score(_inp(rect, uia=cur, prev_uia=prev, image=cur_img, prev_image=prev_img))
    w = ScoreWeights()
    assert w.ssim_only_veto <= bd["ssim"] < w.ssim_veto
    assert bd["veto_layout_mutation"] == 1.0
    if which == "cur":
        cur = _timed_out(cur)
    else:
        prev = _timed_out(prev)
    total, bd = score(_inp(rect, uia=cur, prev_uia=prev, image=cur_img, prev_image=prev_img))
    assert math.isfinite(total)
    assert "element_change" not in bd


def test_element_change_is_symmetric() -> None:
    img = _two_column(100, 160)
    rect = Rect(0, 0, 1400, 1000)
    _, bd_down = score(
        _inp(rect, uia=_uia(elements=50), prev_uia=_uia(elements=100), image=img, prev_image=img)
    )
    _, bd_up = score(
        _inp(rect, uia=_uia(elements=100), prev_uia=_uia(elements=50), image=img, prev_image=img)
    )
    assert bd_down["element_change"] == pytest.approx(0.5)
    assert bd_up["element_change"] == pytest.approx(0.5)


def test_prev_uia_with_zero_elements_falls_back_to_ssim_only() -> None:
    prev = _two_column(100, 160)
    total, bd = score(
        _inp(
            Rect(0, 0, 1400, 1000),
            uia=_uia(elements=10),
            prev_uia=_uia(elements=0),
            image=_two_column(100, 150),
            prev_image=prev,
        )
    )
    assert math.isfinite(total)
    assert "element_change" not in bd


# ---------------------------------------------------------------------------
# 加减分
# ---------------------------------------------------------------------------


def test_smaller_area_scores_higher_under_equal_conditions() -> None:
    uia = _uia(v_view=100.0)
    big, _ = score(_inp(Rect(0, 0, 1600, 1000), uia=uia))
    small, _ = score(_inp(Rect(0, 0, 1200, 900), uia=uia))
    assert small > big


def test_narrower_window_scores_higher_at_equal_height() -> None:
    # 内容块固定 600×400，窗口高度相同，宽度不同：更窄的留白更少、面积更小
    def img(w: int) -> np.ndarray[Any, Any]:
        return _with_block(500, w, 50, 20, 400, 600)

    uia = _uia(v_view=100.0)
    wide, bd_wide = score(_inp(Rect(0, 0, 1000, 1000), uia=uia, image=img(1000)))
    narrow, bd_narrow = score(_inp(Rect(0, 0, 700, 1000), uia=uia, image=img(700)))
    assert narrow > wide
    assert bd_narrow["content_frac"] == pytest.approx(bd_wide["content_frac"], abs=0.01)


def test_overflowing_content_prefers_taller_window() -> None:
    uia = _uia(v_view=40.0)
    short, bd_short = score(_inp(Rect(0, 0, 1200, 700), uia=uia))
    tall, bd_tall = score(_inp(Rect(0, 0, 1200, 1200), uia=uia))
    assert tall > short
    assert bd_tall["v_overflow"] == 1.0
    assert bd_tall["content_frac"] == pytest.approx(1200 / 1440)
    assert bd_short["v_view_pct"] == 40.0


def test_overflow_holds_even_at_full_work_area_width() -> None:
    # 最坏情况：窗口与工作区一样宽，加高仍应更优（w_content > w_area）
    uia = _uia(v_view=40.0)
    short, _ = score(_inp(Rect(0, 0, 2560, 700), uia=uia))
    tall, _ = score(_inp(Rect(0, 0, 2560, 1290), uia=uia))
    assert tall > short


def test_fitting_content_prefers_shorter_window() -> None:
    # 内容块固定 300 px 高；窗口越高，下方空白越多
    def img(h: int) -> np.ndarray[Any, Any]:
        return _with_block(h, 800, 20, 20, 300, 760)

    uia = _uia(v_view=100.0)
    short, bd_short = score(_inp(Rect(0, 0, 800, 400), uia=uia, image=img(400)))
    tall, bd_tall = score(_inp(Rect(0, 0, 800, 900), uia=uia, image=img(900)))
    assert short > tall
    assert bd_short["content_frac"] == pytest.approx(bd_tall["content_frac"], abs=0.01)
    assert bd_tall["whitespace"] > bd_short["whitespace"]


def test_real_window_taller_scores_lower_when_content_fits() -> None:
    # 带标题栏 / 状态栏 / 圆角的“真实”截图：内容装得下时，更高的窗口只多出空白，应得分更低
    uia = _uia(v_view=100.0)
    short, bd_short = score(_inp(Rect(0, 0, 800, 500), uia=uia, image=_window(500, 800)))
    tall, bd_tall = score(_inp(Rect(0, 0, 800, 1000), uia=uia, image=_window(1000, 800)))
    assert short > tall
    assert bd_short["content_frac"] == pytest.approx(bd_tall["content_frac"], abs=0.01)
    assert bd_tall["vertical_blank"] > bd_short["vertical_blank"]


def test_truncated_penalty_is_capped() -> None:
    rect = Rect(0, 0, 1000, 800)
    base, _ = score(_inp(rect, uia=_uia(truncated=0)))
    some, bd = score(_inp(rect, uia=_uia(truncated=4)))
    many, _ = score(_inp(rect, uia=_uia(truncated=500)))
    capped, _ = score(_inp(rect, uia=_uia(truncated=10)))
    assert some == pytest.approx(base - 4 * 0.05)
    assert many == pytest.approx(capped)
    assert bd["truncated"] == 4.0


def test_none_image_and_none_uia_paths() -> None:
    total, bd = score(_inp(Rect(0, 0, 1280, 720)))
    assert math.isfinite(total)
    assert bd["uia_missing"] == 1.0
    assert bd["whitespace_missing"] == 1.0
    assert bd["content_frac_unknown"] == 1.0
    assert bd["content_frac"] == 0.0
    assert bd["v_view_pct"] == -1.0
    assert total == pytest.approx(-(1280 * 720) / (2560 * 1440))

    # 有截图、没有 UIA：靠截图估计内容高度
    img = _with_block(100, 100, 5, 5, 45, 90)
    total, bd = score(_inp(Rect(0, 0, 1000, 1000), image=img))
    assert bd["content_frac_unknown"] == 0.0
    assert bd["content_frac"] == pytest.approx(450 / 1440, abs=0.03)

    # 只有前一张截图（首个候选之后截图失败）：不算 SSIM
    _, bd = score(_inp(Rect(0, 0, 1000, 1000), prev_image=img))
    assert "ssim" not in bd


def test_area_fallback_without_work_area() -> None:
    _, bd = score(_inp(Rect(0, 0, 1280, 720), work_area=None))
    assert bd["area_ref_fallback"] == 1.0
    assert bd["area_frac"] == pytest.approx(0.25)
    _, bd = score(_inp(Rect(0, 0, 1280, 720), work_area=Rect(0, 0, 0, 0)))
    assert bd["area_ref_fallback"] == 1.0
    _, bd = score(_inp(Rect(0, 0, 1280, 696), work_area=Rect(0, 0, 2560, 1392)))
    assert bd["area_ref_fallback"] == 0.0
    assert bd["area_frac"] == pytest.approx(0.25)


def test_breakdown_keys_present_and_sum_to_total() -> None:
    img = _with_block(100, 100, 10, 10, 80, 80)
    total, bd = score(
        _inp(
            Rect(0, 0, 1000, 800),
            uia=_uia(v_view=80.0, truncated=2),
            prev_uia=_uia(),
            image=img,
            prev_image=img,
        )
    )
    expected = {
        "is_terminal",
        "uia_missing",
        "v_view_pct",
        "area_frac",
        "area_ref_fallback",
        "truncated",
        "ssim",
        "element_change",
        "v_overflow",
        "vertical_blank",
        "content_frac",
        "content_frac_unknown",
        "whitespace",
        "whitespace_missing",
        "score_content",
        "score_whitespace",
        "score_area",
        "score_truncated",
        "total",
    }
    assert expected <= bd.keys()
    assert not any(k.startswith("veto_") for k in bd)
    parts = bd["score_content"] + bd["score_whitespace"] + bd["score_area"]
    assert parts + bd["score_truncated"] == pytest.approx(total)
    assert bd["total"] == total


def test_custom_weights_change_result() -> None:
    w = ScoreWeights(h_view_min_pct=90.0)
    total, _ = score(_inp(Rect(0, 0, 800, 600), uia=_uia(h_view=95.0)), w)
    assert math.isfinite(total)


# ---------------------------------------------------------------------------
# ScoreWeights
# ---------------------------------------------------------------------------


def test_weights_from_mapping() -> None:
    w = ScoreWeights.from_mapping(
        {"w_area": 2, "terminal_min_cols": 100, "ssim_veto": 0.5, "unknown_key": "x"}
    )
    assert w.w_area == 2.0
    assert isinstance(w.w_area, float)
    assert w.terminal_min_cols == 100
    assert w.ssim_veto == 0.5
    assert w.w_content == ScoreWeights().w_content  # 未给出的保留默认值
    assert ScoreWeights.from_mapping({}) == ScoreWeights()


@pytest.mark.parametrize(
    ("mapping", "exc"),
    [
        ({"w_area": "1.0"}, TypeError),
        ({"w_area": True}, TypeError),
        ({"terminal_min_cols": 120.5}, TypeError),
        ({"w_area": float("nan")}, ValueError),
        ({"terminal_char_width_96dpi": 0}, ValueError),
        ({"ssim_size": -1}, ValueError),
        ({"truncated_cap": -1}, ValueError),
        ({"terminal_padding_px": -5}, ValueError),
    ],
)
def test_weights_from_mapping_rejects_bad_values(mapping: dict[str, object], exc: type) -> None:
    with pytest.raises(exc):
        ScoreWeights.from_mapping(mapping)


def test_weights_defaults_relationships() -> None:
    w = ScoreWeights()
    assert w.w_content > w.w_area  # 长内容时加高必须划算
    assert w.ssim_only_veto < w.ssim_veto


# ---------------------------------------------------------------------------
# 重排否决（实测反馈：B 站被挤成单栏也不否决）
# ---------------------------------------------------------------------------


def _sig(v: float | None, *, timed_out: bool = False) -> UiaSignals:
    s = UiaSignals(
        has_h_scrollbar=False,
        h_view_pct=100.0,
        v_view_pct=v,
        truncated_text_count=0,
        element_count=100,
    )
    if timed_out:
        s.timed_out = True  # type: ignore[attr-defined]
    return s


def _reflow_input(
    cur_v: float | None, base_v: float | None, *, h: int = 1296, **kw: Any
) -> ScoreInput:
    return ScoreInput(
        rect=Rect(0, 0, 1048, h),
        uia=_sig(cur_v, timed_out=kw.get("cur_timeout", False)),
        image=None,
        prev_image=None,
        work_area=Rect(0, 0, 2560, 1392),
        base_uia=None
        if base_v is None and not kw.get("force_base")
        else _sig(base_v, timed_out=kw.get("base_timeout", False)),
        base_rect=Rect(0, 0, 1310, kw.get("base_h", 1296)),
    )


def test_reflow_veto_from_real_bilibili_log() -> None:
    """实测：1310 px 时 v=31.6%，1048 px 时 27.3%（内容变长 16%）→ 否决；不变时不否决。"""
    total, bd = score(_reflow_input(27.26, 31.65))
    assert total == float("-inf")
    assert bd["veto_reflow"] == 1.0
    assert bd["content_growth"] == pytest.approx(31.65 / 27.26 - 1, rel=1e-6)
    total, bd = score(_reflow_input(31.65, 31.65))
    assert total != float("-inf")
    assert bd["content_growth"] == pytest.approx(0.0)


def test_reflow_normalizes_by_height() -> None:
    # 基准高 1000、可视 50%；当前高 1296、可视 64.8% → 内容总长度相同
    total, bd = score(_reflow_input(64.8, 50.0, base_h=1000))
    assert total != float("-inf")
    assert bd["content_growth"] == pytest.approx(0.0, abs=1e-9)


@pytest.mark.parametrize(
    "cur_v, base_v, kw",
    [
        (None, 31.6, {}),
        (27.0, None, {"force_base": True}),
        (100.0, 31.6, {}),
        (27.0, 100.0, {}),
        (27.0, 31.6, {"cur_timeout": True}),
        (27.0, 31.6, {"base_timeout": True}),
    ],
)
def test_reflow_skipped_without_reliable_signal(
    cur_v: float | None, base_v: float | None, kw: dict[str, Any]
) -> None:
    _, bd = score(_reflow_input(cur_v, base_v, **kw))
    assert "content_growth" not in bd
    assert "veto_reflow" not in bd


def test_reflow_not_applied_to_terminals() -> None:
    inp = _reflow_input(20.0, 31.6)
    inp.process_name = "WindowsTerminal.exe"
    inp.rect = Rect(0, 0, 1400, 1296)
    _, bd = score(inp)
    assert "veto_reflow" not in bd


def test_h_content_frac_in_breakdown() -> None:
    img = np.full((200, 400, 3), 255, np.uint8)
    img[50:150, 100:300] = 0
    img[60:140:10, 110:290] = 255
    _, bd = score(ScoreInput(rect=Rect(0, 0, 400, 200), uia=None, image=img, prev_image=None))
    assert 0.3 < bd["h_content_frac"] < 0.8
