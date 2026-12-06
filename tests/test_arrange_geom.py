"""wm.arrange.geom 纯几何工具单元测试。"""

from __future__ import annotations

from random import Random

import pytest

from wm.arrange.geom import (
    center_distance,
    clamp,
    denormalize_rect,
    free_space_continuity,
    inset_rect,
    intersection_area,
    largest_free_rect,
    normalize_rect,
    rect_center,
    rect_contains,
    rects_overlap,
    round8,
    shared_edge_alignment_rate,
)
from wm.types import Rect


class TestBasicRectOps:
    """基础矩形运算测试。"""

    def test_inset_rect(self) -> None:
        r = Rect(x=10, y=20, width=2560, height=1392)
        assert inset_rect(r, 8) == Rect(x=18, y=28, width=2544, height=1376)
        assert inset_rect(r, 0) == r
        # 边距过大时宽高截断为 0
        small = Rect(x=0, y=0, width=10, height=12)
        assert inset_rect(small, 8) == Rect(x=8, y=8, width=0, height=0)

    def test_rects_overlap_and_intersection_area(self) -> None:
        a = Rect(0, 0, 100, 100)
        b = Rect(50, 50, 100, 100)
        assert rects_overlap(a, b) is True
        assert intersection_area(a, b) == 2500

        # 仅共享边界不算重叠
        adjacent = Rect(100, 0, 100, 100)
        assert rects_overlap(a, adjacent) is False
        assert intersection_area(a, adjacent) == 0

        # 完全分离
        far = Rect(300, 300, 50, 50)
        assert rects_overlap(a, far) is False
        assert intersection_area(a, far) == 0

        # 零宽/零高退化矩形
        zero = Rect(20, 20, 0, 50)
        assert rects_overlap(a, zero) is False
        assert intersection_area(a, zero) == 0

    def test_rect_contains(self) -> None:
        outer = Rect(0, 0, 1000, 800)
        assert rect_contains(outer, Rect(10, 10, 500, 400)) is True
        assert rect_contains(outer, outer) is True
        assert rect_contains(outer, Rect(-1, 0, 500, 400)) is False
        assert rect_contains(outer, Rect(0, 0, 1001, 400)) is False
        assert rect_contains(outer, Rect(0, 0, 500, 801)) is False
        assert rect_contains(outer, Rect(0, 0, -10, 10)) is False

    def test_center_and_distance(self) -> None:
        a = Rect(0, 0, 100, 200)
        b = Rect(300, 400, 100, 200)
        assert rect_center(a) == (50.0, 100.0)
        assert center_distance(a, a) == 0.0
        assert center_distance(a, b) == pytest.approx(500.0)
        assert center_distance(b, a) == pytest.approx(500.0)

    def test_round8(self) -> None:
        assert round8(0) == 0
        assert round8(8) == 8
        assert round8(11) == 8
        assert round8(13) == 16
        assert round8(1279.6) == 1280
        assert round8(-13) == -16

    def test_clamp(self) -> None:
        assert clamp(5.0, 0.0, 10.0) == 5.0
        assert clamp(-3.0, 0.0, 10.0) == 0.0
        assert clamp(15.0, 0.0, 10.0) == 10.0
        with pytest.raises(ValueError):
            clamp(5.0, 10.0, 0.0)


class TestLargestFreeRect:
    """最大空闲矩形精确求解测试。"""

    def test_no_obstacles(self) -> None:
        work = Rect(0, 0, 2560, 1392)
        assert largest_free_rect(work, [], margin=8) == Rect(8, 8, 2544, 1376)
        assert largest_free_rect(work, [], margin=0) == work

    def test_single_obstacle_left_strip(self) -> None:
        work = Rect(0, 0, 1000, 600)
        obs = [Rect(0, 0, 200, 600)]
        assert largest_free_rect(work, obs, margin=0) == Rect(200, 0, 800, 600)

    def test_single_obstacle_center(self) -> None:
        work = Rect(0, 0, 1000, 600)
        # 居中偏左的一个小障碍物：右侧空间最大 (width=600, height=600, area=360000)
        obs = [Rect(200, 200, 200, 200)]
        res = largest_free_rect(work, obs, margin=0)
        assert res == Rect(400, 0, 600, 600)
        assert not rects_overlap(res, obs[0])

    def test_multiple_and_overlapping_obstacles(self) -> None:
        work = Rect(0, 0, 1000, 1000)
        obstacles = [
            Rect(0, 0, 300, 400),
            Rect(200, 300, 200, 200),  # 与第一个障碍物重叠
            Rect(0, 800, 1000, 200),  # 底部通栏障碍物
        ]
        res = largest_free_rect(work, obstacles, margin=0)
        # 右侧 (400..1000, 0..800) 面积 = 600 * 800 = 480000
        assert res == Rect(400, 0, 600, 800)
        for obs in obstacles:
            assert not rects_overlap(res, obs)
        assert rect_contains(work, res)

    def test_obstacle_clipped_and_nonzero_origin(self) -> None:
        work = Rect(100, 50, 800, 600)
        # 障碍物部分越界到工作区外
        obs = [Rect(0, 0, 300, 200)]
        res = largest_free_rect(work, obs, margin=0)
        # 裁剪后占据 (100..300, 50..200)，右侧 (300..900, 50..650) 面积 600*600=360000
        # 下方 (100..900, 200..650) 面积同样为 360000，按确定性选更靠左上的 (300, 50)
        assert res.width * res.height == 360000
        assert rect_contains(work, res)
        assert not rects_overlap(res, obs[0])

    def test_fully_covered_returns_empty_rect(self) -> None:
        work = Rect(0, 0, 1000, 600)
        res = largest_free_rect(work, [Rect(0, 0, 1000, 600)], margin=0)
        assert res.width * res.height == 0

    def test_degenerate_work_area(self) -> None:
        work = Rect(0, 0, 10, 10)
        res = largest_free_rect(work, [], margin=8)
        assert res.width == 0 and res.height == 0


def test_free_grid_matches_pixel_reference() -> None:
    # 逐像素穷举作独立对照，覆盖越界、重叠、退化障碍与面积相同的候选。
    rng = Random(523)
    bounds = Rect(-3, 2, 6, 5)
    bx, by = bounds.x, bounds.y
    for _ in range(80):
        obstacles = [
            Rect(
                rng.randrange(bx - 2, bx + 8),
                rng.randrange(by - 2, by + 7),
                rng.randrange(-1, 8),
                rng.randrange(-1, 7),
            )
            for _ in range(rng.randrange(9))
        ]
        free = {
            (x, y)
            for x in range(bx, bx + bounds.width)
            for y in range(by, by + bounds.height)
            if not any(
                obs.x <= x < obs.x + obs.width and obs.y <= y < obs.y + obs.height
                for obs in obstacles
            )
        }
        best = (0, -by, -bx, 0, 0)
        for x, y in free:
            for w in range(1, bx + bounds.width - x + 1):
                for h in range(1, by + bounds.height - y + 1):
                    candidate = (w * h, -y, -x, w, h)
                    if candidate > best and all(
                        (xx, yy) in free for xx in range(x, x + w) for yy in range(y, y + h)
                    ):
                        best = candidate
        area, neg_y, neg_x, w, h = best
        assert largest_free_rect(bounds, obstacles, margin=0) == Rect(-neg_x, -neg_y, w, h)
        assert free_space_continuity(bounds, obstacles) == (area / len(free) if free else 1.0)


class TestFreeSpaceContinuity:
    """空白连续度测试（M4 指标）。"""

    def test_empty_and_full_work_area(self) -> None:
        work = Rect(0, 0, 1000, 1000)
        assert free_space_continuity(work, []) == pytest.approx(1.0)
        assert free_space_continuity(work, [work]) == pytest.approx(1.0)
        assert free_space_continuity(Rect(0, 0, 0, 0), []) == pytest.approx(1.0)

    def test_single_side_rect_has_full_continuity(self) -> None:
        work = Rect(0, 0, 1000, 1000)
        # 左半边被占，右半边是一整块完整空闲矩形
        assert free_space_continuity(work, [Rect(0, 0, 500, 1000)]) == pytest.approx(1.0)

    def test_centered_rect_splits_space_in_half(self) -> None:
        work = Rect(0, 0, 1000, 1000)
        # 中间通高条把空白切成左右各 300×1000，最大空闲矩形占总空闲面积的 0.5
        mid = Rect(300, 0, 400, 1000)
        assert free_space_continuity(work, [mid]) == pytest.approx(0.5)

    def test_overlapping_stacked_rects_stay_in_unit_interval(self) -> None:
        work = Rect(0, 0, 1000, 1000)
        stacked = [Rect(0, 0, 600, 1000), Rect(0, 0, 600, 1000)]
        # 叠放格重叠不应导致总空闲面积计算异常
        assert free_space_continuity(work, stacked) == pytest.approx(1.0)


class TestSharedEdgeAlignmentRate:
    """相邻窗口共边对齐率测试（M7 指标）。"""

    def test_zero_or_one_rect(self) -> None:
        assert shared_edge_alignment_rate([]) == 1.0
        assert shared_edge_alignment_rate([Rect(0, 0, 500, 500)]) == 1.0

    def test_master_plus_stack_fully_aligned(self) -> None:
        # 左侧大窗 + 右侧上下堆叠两个窗口，间距 8 px
        rects = [
            Rect(8, 8, 1280, 1000),
            Rect(1296, 8, 1200, 496),
            Rect(1296, 512, 1200, 496),
        ]
        assert shared_edge_alignment_rate(rects, gap=8, tolerance=4) == pytest.approx(1.0)

    def test_grid_2x2_fully_aligned(self) -> None:
        rects = [
            Rect(8, 8, 1000, 600),
            Rect(1016, 8, 1000, 600),
            Rect(8, 616, 1000, 600),
            Rect(1016, 616, 1000, 600),
        ]
        assert shared_edge_alignment_rate(rects, gap=8, tolerance=4) == pytest.approx(1.0)

    def test_within_tolerance_counts_as_aligned(self) -> None:
        rects = [
            Rect(0, 0, 500, 500),
            Rect(508, 4, 500, 496),  # 顶边差 4 px（在容差内），底边对齐
        ]
        assert shared_edge_alignment_rate(rects, gap=8, tolerance=4) == pytest.approx(1.0)

    def test_misaligned_pair_reduces_rate(self) -> None:
        rects = [
            Rect(0, 0, 500, 500),
            Rect(508, 20, 500, 460),  # 顶边差 20，底边差 20，均超容差
        ]
        assert shared_edge_alignment_rate(rects, gap=8, tolerance=4) == pytest.approx(0.0)

    def test_non_adjacent_rects_ignored(self) -> None:
        # 两个窗口相距 200 px，远大于 gap + tolerance，不视为相邻对
        rects = [
            Rect(0, 0, 300, 300),
            Rect(500, 50, 300, 200),
        ]
        assert shared_edge_alignment_rate(rects, gap=8, tolerance=4) == 1.0


class TestNormalization:
    """矩形归一化与反归一化测试。"""

    def test_roundtrip_same_work_area(self) -> None:
        work = Rect(100, 40, 2560, 1392)
        orig = Rect(228, 110, 1280, 696)
        norm = normalize_rect(orig, work)
        assert norm == pytest.approx((0.05, 70 / 1392, 0.5, 0.5))
        restored = denormalize_rect(norm, work)
        assert restored == orig

    def test_denormalize_to_different_resolution(self) -> None:
        work_2k = Rect(0, 0, 2560, 1400)
        work_1080p = Rect(0, 0, 1920, 1050)
        norm = normalize_rect(Rect(0, 0, 1280, 700), work_2k)
        assert denormalize_rect(norm, work_1080p) == Rect(0, 0, 960, 525)

    def test_invalid_work_area_raises(self) -> None:
        with pytest.raises(ValueError):
            normalize_rect(Rect(0, 0, 100, 100), Rect(0, 0, 0, 100))
        with pytest.raises(ValueError):
            denormalize_rect((0.0, 0.0, 0.5, 0.5), Rect(0, 0, 100, -10))
