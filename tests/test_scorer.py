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


def _with_block(
    h: int, w: int, top: int, left: int, bh: int, bw: int, value: int = 0
) -> np.ndarray[Any, Any]:
    """白底上画一个实心黑块。"""
    img = _blank(h, w)
    img[top : top + bh, left : left + bw] = value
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
    # 紧贴左边、占满整高的深色侧栏（40/200 宽）是内容，不是留白
    img = _blank(100, 200)
    img[:, :40] = 40
    assert whitespace_ratio(img) == pytest.approx(0.8, abs=0.02)
    # 占满整宽、贴着顶部的标题栏 + 下方空白：只有标题栏那一段是内容
    img = _blank(100, 200)
    img[:20, :] = 40
    assert vertical_blank_fraction(img) == pytest.approx(0.8, abs=0.02)


def test_whitespace_blank_and_uniform_dark() -> None:
    assert whitespace_ratio(_blank(40, 60)) == 1.0
    assert whitespace_ratio(_blank(40, 60, value=30)) == 1.0  # 深色主题纯色背景


def test_whitespace_full_content() -> None:
    # 棋盘格：每一行每一列都有边缘
    yy, xx = np.indices((64, 64))
    img = (((yy // 4 + xx // 4) % 2) * 255).astype(np.uint8)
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
    for img in (gray, bgra, single, as_float):
        assert whitespace_ratio(img) == pytest.approx(ref)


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


def test_ssim_tiny_empty_and_bad_size() -> None:
    assert structural_similarity(_blank(2, 2), _blank(2, 2)) == pytest.approx(1.0)
    empty = np.zeros((0, 0, 3), dtype=np.uint8)
    assert structural_similarity(empty, empty) == pytest.approx(1.0)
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
    assert bd["content_frac"] == pytest.approx(450 / 1440, abs=0.02)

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
