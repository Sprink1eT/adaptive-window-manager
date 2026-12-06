"""多窗口自动排布确定性切分树求解器（对应方案 §9）。

核心流程：
1. **障碍物扣除**：合并 ``request.obstacles`` 与 ``pinned=True`` 窗口矩形，
   调用 ``geom.largest_free_rect`` 取得最大可用空闲矩形。
2. **松弛阶梯（0 -> 1 -> 2 -> 3 级）**：
   - 0 级：严格档位与协调长宽比软下限；
   - 1 级：放宽软门槛（解锁浏览器 compact 档、``ASPECT`` 改自由高度、终端 40 行退至 30 行），
     绝不放宽多栏不塌缩宽度与终端 120 列硬最小档；
   - 2 级：将低权重非主角窗口合并进“叠放格”（共享矩形，``stacked=True``）；
   - 3 级：将放不下的最低权重窗口留在原位不排布（``unplaced=True``）。
3. **Stockmeyer 形状曲线 + 交替多叉规范切分树**：
   - ``n <= 5``：按子集位掩码自底向上完整枚举规范切分树（消除同向结合律冗余并即时剪枝不可行子树）；
   - ``6 <= n <= 8``：按窗口权重降序逐个插入，执行宽度为 64 的确定性束搜索（Beam Search）；
   - ``n > 8``：超出 8 个的低权重窗口预先并入第 8 槽位的叠放格。
4. **自顶向下三阶段倒水分配与吸附**：
   主角优先涨至偏好档 -> 其余窗口按权重涨至偏好档 -> 按权重涨至饱和上限，
   宽度按 8px 对齐，高度优先吸附工作区高度的 1/2、2/3、1/3（±3%），紧凑策略整体居中。

本模块严格保持纯 Python，不依赖任何 Windows API 或 PySide6，且完全不使用随机数（M9 确定性 100%）。
"""

from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import NamedTuple

from wm.arrange.cost import (
    STABILITY_DIAG_FRACTION,
    evaluate_candidate,
    harmonious_ratio,
    is_simultaneous_view_task,
    preferred_tier_index,
    target_aspect_ratio,
)
from wm.arrange.geom import clamp, inset_rect, largest_free_rect, rect_contains, rects_overlap
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    LayoutCandidate,
    LayoutMode,
    Rect,
    SizeEnvelope,
    SlackStrategy,
    WindowPlacement,
    WindowRole,
)

# 交替多叉切分树节点类型：叶子用槽位整数索引表示，内部节点为 ("LR" | "TB", children_tuple)
TreeNode = int | tuple[str, tuple["TreeNode", ...]]

# Stockmeyer 帕累托前沿：按 width 严格递增、min_height 严格递减排列的 (width, min_height) 元组
ParetoCurve = tuple[tuple[int, int], ...]

_ROLE_SORT_ORDER: dict[WindowRole, int] = {
    WindowRole.PRIMARY: 0,
    WindowRole.COMPANION: 1,
    WindowRole.REFERENCE: 2,
    WindowRole.AMBIENT: 3,
    WindowRole.EXCLUDED: 4,
}

_BEAM_WIDTH = 64
_QUICK_FILTER_THRESHOLD = 120
_FAST_FILTER_THRESHOLD = 24
_EXACT_RESCORE_LIMIT = 24
_SNAP_FRACTIONS: tuple[float, ...] = (2.0 / 3.0, 1.0 / 2.0, 1.0 / 3.0)
_SNAP_TOLERANCE = 0.03
STACK_OFFSET_MIN_PX = 24
STACK_OFFSET_MAX_PX = 48
_STACK_OFFSET_BASE_96_PX = 32.0


def select_default_layout_mode(windows: Sequence[ArrangeWindowInput]) -> LayoutMode:
    """根据窗口集合的任务形态选择默认布局模式（任务 42）。

    - 需要同时看的场景（如“视频 + 聊天” / 含 ``MEDIA`` 媒体窗口、无主角或纯浏览场景）
      默认返回 ``LayoutMode.TILED``（平铺）；
    - 专注工作场景（编码、写作等，含 ``PRIMARY`` 主角且存在持续输入或多栏工作台）
      默认返回 ``LayoutMode.STACKED``（居中叠放）。
    """
    if is_simultaneous_view_task(windows):
        return LayoutMode.TILED
    return LayoutMode.STACKED


def stack_offset_px(dpi: int) -> int:
    """按显示器 DPI 计算居中叠放模式的逐级错开步长，严格落在 ``[24, 48]`` 物理像素内。"""
    scaled = _round8_bounded(
        _STACK_OFFSET_BASE_96_PX * max(dpi, 1) / 96.0,
        STACK_OFFSET_MIN_PX,
        STACK_OFFSET_MAX_PX,
    )
    return int(clamp(float(scaled), float(STACK_OFFSET_MIN_PX), float(STACK_OFFSET_MAX_PX)))


def optimal_window_size(
    inp: ArrangeWindowInput,
    usable_rect: Rect,
) -> tuple[int, int] | None:
    """计算单个窗口在可用工作区内的能力 A 最佳尺寸（偏好档/高舒适度档）。

    若可用工作区连该窗口的不塌缩硬最小尺寸都无法容纳，返回 ``None``。
    """
    bw, bh = usable_rect.width, usable_rect.height
    if bw <= 0 or bh <= 0:
        return None

    env = inp.envelope
    sys_min_w = inp.window.min_size[0] if inp.window.min_size is not None else 0
    sys_min_h = inp.window.min_size[1] if inp.window.min_size is not None else 0
    hard_min_w = max(1, env.min_size[0], sys_min_w, env.tiers[0].width if env.tiers else 1)
    hard_min_h = max(1, env.min_size[1], sys_min_h, env.tiers[0].min_height if env.tiers else 1)
    if hard_min_w > bw or hard_min_h > bh:
        return None

    fixed_size = (
        env.source is EnvelopeSource.ESTIMATED and len(env.tiers) <= 1
    ) or env.height_rule is HeightRule.FIXED
    chosen_idx = 0
    if env.tiers:
        if inp.role is WindowRole.AMBIENT:
            chosen_idx = 0
        else:
            cost_pref = preferred_tier_index(env, inp.role)
            max_q = max(t.quality for t in env.tiers)
            qual_pref = next(
                (i for i, t in enumerate(env.tiers) if t.quality >= max_q - 1e-9),
                cost_pref,
            )
            ideal_idx = max(cost_pref, qual_pref)
            chosen_idx = 0
            for idx in range(ideal_idx, -1, -1):
                if env.tiers[idx].width <= bw and max(hard_min_h, env.tiers[idx].min_height) <= bh:
                    chosen_idx = idx
                    break

    tier = env.tiers[chosen_idx] if env.tiers else None
    raw_w = max(hard_min_w, tier.width if tier is not None else hard_min_w)
    capped_w = min(bw, raw_w)
    opt_w = capped_w if fixed_size else _round8_bounded(capped_w, capped_w, bw)

    tier_min_h = tier.min_height if tier is not None else hard_min_h
    lo_h = min(bh, max(hard_min_h, tier_min_h))
    tier_max_h = tier.max_height if tier is not None else bh
    hi_h = max(lo_h, min(bh, tier_max_h))

    if fixed_size:
        if env.aspect_ratio is not None and env.aspect_ratio > 0.0:
            ideal_h = round(opt_w / env.aspect_ratio)
            opt_h = int(clamp(float(ideal_h), float(lo_h), float(hi_h)))
        else:
            opt_h = lo_h
    else:
        ratio = target_aspect_ratio(env, opt_w, tier)
        # 自由高度窗口无显式宽高比时采用 3:2 舒适阅读比例（与切分树倒水第 1 阶段一致）
        ideal_h = round(opt_w / ratio) if ratio is not None and ratio > 0.0 else round(opt_w / 1.5)
        opt_h = int(clamp(float(ideal_h), float(lo_h), float(hi_h)))

    return opt_w, opt_h


@dataclass(frozen=True)
class _SlotSpec:
    """参与切分树搜索的单个槽位规格（可对应单窗口或多个共享矩形的叠放窗口）。"""

    members: tuple[ArrangeWindowInput, ...]
    role: WindowRole
    weight: float
    app_key: str
    curve: ParetoCurve
    hard_min_w: int
    hard_min_h: int
    pref_w: int
    pref_h: int
    sat_w: int
    sat_h: int
    max_h: int
    height_rule: HeightRule
    aspect_ratio: float | None
    dpi: int
    fixed_size: bool
    soft_relaxed: bool

    @property
    def is_stack(self) -> bool:
        """是否为包含多个窗口的叠放格。"""
        return len(self.members) > 1


def _scale_px(px: float, dpi: int) -> int:
    """将 96 DPI 基准像素换算为当前 DPI 物理像素。"""
    return round(px * max(dpi, 1) / 96.0)


def _pareto_prune(points: Sequence[tuple[int, int]], max_w: int, max_h: int) -> ParetoCurve:
    """裁剪越界点并保留帕累托最优前沿（宽度递增、高度严格递减）。"""
    valid = [(w, h) for w, h in points if 0 < w <= max_w and 0 < h <= max_h]
    if not valid:
        return ()
    valid.sort(key=lambda item: (item[0], item[1]))
    frontier: list[tuple[int, int]] = []
    min_h_seen = max_h + 1
    last_w = -1
    for w, h in valid:
        if w == last_w:
            continue
        last_w = w
        if h < min_h_seen:
            frontier.append((w, h))
            min_h_seen = h
    return tuple(frontier)


def _merge_lr(a: ParetoCurve, b: ParetoCurve, gap: int, max_w: int, max_h: int) -> ParetoCurve:
    """左右并排合并两条帕累托前沿：宽度相加 + gap，高度取较大者。"""
    if not a or not b:
        return ()
    raw: list[tuple[int, int]] = []
    for wa, ha in a:
        rem_w = max_w - wa - gap
        if rem_w <= 0:
            break
        for wb, hb in b:
            if wb > rem_w:
                break
            h = ha if ha >= hb else hb
            if h <= max_h:
                raw.append((wa + gap + wb, h))
    return _pareto_prune(raw, max_w, max_h)


def _merge_tb(a: ParetoCurve, b: ParetoCurve, gap: int, max_w: int, max_h: int) -> ParetoCurve:
    """上下堆叠合并两条帕累托前沿：宽度取较大者，高度相加 + gap。"""
    if not a or not b:
        return ()
    raw: list[tuple[int, int]] = []
    for wa, ha in a:
        rem_h = max_h - ha - gap
        if rem_h <= 0:
            continue
        for wb, hb in b:
            if hb <= rem_h:
                w = wa if wa >= wb else wb
                if w <= max_w:
                    raw.append((w, ha + gap + hb))
    return _pareto_prune(raw, max_w, max_h)


def _is_compact_browser_tier(env: SizeEnvelope, inp: ArrangeWindowInput, idx: int) -> bool:
    """判断第 ``idx`` 档是否为浏览器紧凑（compact）软门槛档位。

    0 级松弛下优先使用标准视口档；无解升至 1 级松弛时才解锁该紧凑档。
    多栏应用（``MULTIPANE``）与终端（``TEXT_STREAM``）的第一档属于硬最小档，不在此列。
    """
    if idx != 0 or len(env.tiers) < 2:
        return False
    if inp.traits.shape in (ContentShape.MULTIPANE, ContentShape.TEXT_STREAM):
        return False
    tier0 = env.tiers[0]
    label_low = tier0.label.strip().lower()
    if "compact" in label_low or "紧凑" in label_low:
        return True
    return env.source is EnvelopeSource.PRESET and tier0.quality < env.tiers[1].quality


def _aspect_target_h(width: int, dpi: int, explicit_ratio: float | None) -> int:
    """根据显式比例或能力 A 协调比例计算给定宽度对应的理想高度。"""
    if explicit_ratio is not None and explicit_ratio > 0.0:
        r = explicit_ratio
    else:
        r = harmonious_ratio(width * 96.0 / max(dpi, 1))
    return max(1, round(width / r))


def _build_single_slot(
    inp: ArrangeWindowInput,
    usable_rect: Rect,
    soft_relax: bool,
) -> _SlotSpec:
    """从单个窗口输入构建切分树叶子槽位规格。"""
    env = inp.envelope
    bw = max(1, usable_rect.width)
    bh = max(1, usable_rect.height)

    sys_min_w = inp.window.min_size[0] if inp.window.min_size is not None else 0
    sys_min_h = inp.window.min_size[1] if inp.window.min_size is not None else 0
    base_min_w = max(1, env.min_size[0], sys_min_w, env.tiers[0].width if env.tiers else 1)
    base_min_h = max(1, env.min_size[1], sys_min_h)
    fixed_size = (
        env.source is EnvelopeSource.ESTIMATED and len(env.tiers) <= 1
    ) or env.height_rule is HeightRule.FIXED

    raw_points: list[tuple[int, int]] = []
    relaxed_used = False

    if env.tiers:
        allowed_indices = [
            idx
            for idx in range(len(env.tiers))
            if soft_relax or not _is_compact_browser_tier(env, inp, idx)
        ]
        if not allowed_indices:
            allowed_indices = [0]
        if soft_relax and any(_is_compact_browser_tier(env, inp, i) for i in range(len(env.tiers))):
            relaxed_used = True

        for idx in allowed_indices:
            tier = env.tiers[idx]
            tw = max(base_min_w, tier.width)
            th = max(base_min_h, tier.min_height)
            if not fixed_size:
                if not soft_relax and env.height_rule is HeightRule.ASPECT:
                    # 0 级下保持协调长宽比不低于目标的 85%，防止正常态把多栏窗口压成扁条
                    asp_h = _aspect_target_h(tw, env.dpi, env.aspect_ratio)
                    asp_floor = min(max(th, tier.max_height), round(asp_h * 0.85))
                    th = max(th, asp_floor)
                elif soft_relax:
                    if env.height_rule is HeightRule.ASPECT:
                        relaxed_used = True
                    # 1 级松弛：非固定窗口允许放宽档位软高度门槛至系统/包络声明的绝对最小高度
                    # （终端如未显式调低 min_size[1]，同时支持 40 行 -> 30 行软退让）
                    soft_h = base_min_h
                    if inp.traits.shape is ContentShape.TEXT_STREAM:
                        rows30_h = max(base_min_h, _scale_px(30.0 * 19.5 + 70.0, env.dpi))
                        soft_h = min(th, base_min_h if env.min_size[1] > 300 else rows30_h)
                    if soft_h < th:
                        th = soft_h
                        relaxed_used = True
            raw_points.append((tw, th))
    else:
        raw_points.append((base_min_w, base_min_h))

    curve = _pareto_prune(raw_points, bw, bh)
    eff_min_h = min(h for _, h in raw_points)

    pref_idx = preferred_tier_index(env, inp.role)
    pref_tier = env.tiers[pref_idx] if env.tiers else None
    pref_w = max(base_min_w, pref_tier.width if pref_tier is not None else base_min_w)

    if env.saturation_width is not None and env.saturation_width > 0:
        sat_w = max(pref_w, env.saturation_width)
    elif env.tiers:
        sat_w = max(pref_w, env.tiers[-1].width)
    else:
        sat_w = max(pref_w, inp.current_rect.width)

    last_tier = env.tiers[-1] if env.tiers else None
    tier_max_h = last_tier.max_height if last_tier is not None else bh
    max_h = max(eff_min_h, min(bh, max(tier_max_h, eff_min_h)))

    eff_height_rule = (
        HeightRule.FREE
        if (soft_relax and env.height_rule is HeightRule.ASPECT and not fixed_size)
        else env.height_rule
    )

    if fixed_size:
        pref_h = eff_min_h
        sat_h = max_h
    elif eff_height_rule in (HeightRule.ASPECT, HeightRule.BOUND) or env.aspect_ratio is not None:
        ratio_pref = target_aspect_ratio(env, pref_w, pref_tier)
        if ratio_pref is not None and ratio_pref > 0.0:
            pref_h = int(clamp(float(round(pref_w / ratio_pref)), float(eff_min_h), float(max_h)))
        else:
            pref_h = eff_min_h
        ratio_sat = target_aspect_ratio(env, min(bw, sat_w), last_tier)
        if ratio_sat is not None and ratio_sat > 0.0:
            sat_h = int(
                clamp(float(round(min(bw, sat_w) / ratio_sat)), float(eff_min_h), float(max_h))
            )
        else:
            sat_h = max_h
    else:
        # 自由滚动型窗口：倒水第 1 阶段先满足 3:2 舒适阅读高度，第 2 阶段可伸展至列满高
        comfort_h = round(pref_w / 1.5)
        pref_h = int(clamp(float(comfort_h), float(eff_min_h), float(max_h)))
        sat_h = max_h

    return _SlotSpec(
        members=(inp,),
        role=inp.role,
        weight=max(0.05, inp.weight),
        app_key=inp.app_id,
        curve=curve,
        hard_min_w=base_min_w,
        hard_min_h=eff_min_h,
        pref_w=min(bw, pref_w) if pref_w <= bw else pref_w,
        pref_h=pref_h,
        sat_w=sat_w,
        sat_h=sat_h,
        max_h=max_h,
        height_rule=eff_height_rule,
        aspect_ratio=env.aspect_ratio,
        dpi=env.dpi,
        fixed_size=fixed_size,
        soft_relaxed=relaxed_used,
    )


def _build_stack_slot(
    group: Sequence[ArrangeWindowInput],
    usable_rect: Rect,
    soft_relax: bool,
) -> _SlotSpec:
    """将多个低权重窗口合并为一个共享矩形的叠放格槽位。

    为确保 M1 零硬约束违例，共享矩形的最小宽高取组内所有窗口硬最小宽高的最大值，
    确保组内任何一个窗口都不会因为叠放而低于其不塌缩最小档。
    """
    sub_slots = [_build_single_slot(w, usable_rect, soft_relax=soft_relax) for w in group]
    bw = max(1, usable_rect.width)
    bh = max(1, usable_rect.height)

    req_min_w = max(s.hard_min_w for s in sub_slots)
    req_min_h = max(s.hard_min_h for s in sub_slots)
    curve = _pareto_prune(((req_min_w, req_min_h),), bw, bh)

    lead = sub_slots[0]
    pref_w = max(req_min_w, max(s.pref_w for s in sub_slots))
    sat_w = max(pref_w, max(s.sat_w for s in sub_slots))
    max_h = max(req_min_h, min(bh, max(s.max_h for s in sub_slots)))
    pref_h = int(clamp(float(max(s.pref_h for s in sub_slots)), float(req_min_h), float(max_h)))
    sat_h = int(clamp(float(max(s.sat_h for s in sub_slots)), float(pref_h), float(max_h)))

    return _SlotSpec(
        members=tuple(group),
        role=lead.role,
        weight=max(s.weight for s in sub_slots),
        app_key="+".join(w.app_id for w in group),
        curve=curve,
        hard_min_w=req_min_w,
        hard_min_h=req_min_h,
        pref_w=pref_w,
        pref_h=pref_h,
        sat_w=sat_w,
        sat_h=sat_h,
        max_h=max_h,
        height_rule=HeightRule.FREE,
        aspect_ratio=None,
        dpi=lead.dpi,
        fixed_size=False,
        soft_relaxed=soft_relax,
    )


def _enumerate_exhaustive_trees(
    slots: Sequence[_SlotSpec],
    usable_w: int,
    usable_h: int,
    gap: int,
) -> tuple[list[tuple[TreeNode, ParetoCurve]], dict[TreeNode, ParetoCurve]]:
    """对 ``n <= 5`` 按位掩码自底向上完整枚举所有可行的交替多叉规范切分树。

    为什么使用交替多叉规范形 + 位掩码 DP：
    - 消除 ``LR(LR(A,B),C)`` 与 ``LR(A,LR(B,C))`` 这类完全等价的三栏几何重复，
      树规模从 26,880 降至 10,800，且保证候选结构签名真正几何互异；
    - 共享子树的 Stockmeyer 帕累托曲线只计算一次，不可行子集在底层立即剪枝。
    """
    n = len(slots)
    curve_map: dict[TreeNode, ParetoCurve] = {}
    if n == 0:
        return [], curve_map
    if any(not s.curve for s in slots):
        return [], curve_map

    if n == 1:
        curve_map[0] = slots[0].curve
        return [(0, slots[0].curve)], curve_map

    full_mask = (1 << n) - 1
    # unit_lr[mask] 存放可作为 LR 直接子节点的树（单叶子或 TB 根节点）
    unit_for_lr: dict[int, list[tuple[TreeNode, ParetoCurve]]] = {
        m: [] for m in range(1, full_mask + 1)
    }
    unit_for_tb: dict[int, list[tuple[TreeNode, ParetoCurve]]] = {
        m: [] for m in range(1, full_mask + 1)
    }
    lr_trees: dict[int, list[tuple[TreeNode, ParetoCurve]]] = {
        m: [] for m in range(1, full_mask + 1)
    }
    tb_trees: dict[int, list[tuple[TreeNode, ParetoCurve]]] = {
        m: [] for m in range(1, full_mask + 1)
    }

    for i in range(n):
        bit = 1 << i
        c = slots[i].curve
        curve_map[i] = c
        unit_for_lr[bit].append((i, c))
        unit_for_tb[bit].append((i, c))

    masks_by_pop: list[list[int]] = [[] for _ in range(n + 1)]
    for m in range(1, full_mask + 1):
        masks_by_pop[m.bit_count()].append(m)

    for pop in range(2, n + 1):
        for mask in masks_by_pop[pop]:
            # 枚举 mask 的所有非空真子集 first_mask 作为第一个子块，剩余 rest_mask 接单块或同向链
            sub = (mask - 1) & mask
            lr_list: list[tuple[TreeNode, ParetoCurve]] = []
            tb_list: list[tuple[TreeNode, ParetoCurve]] = []
            while sub > 0:
                rest = mask ^ sub
                # 构造 LR 树：首项取自 unit_for_lr[sub]，尾部接单块或同向 LR 链
                first_lr_units = unit_for_lr[sub]
                if first_lr_units:
                    tails_lr = unit_for_lr[rest] + lr_trees[rest]
                    for head_node, head_curve in first_lr_units:
                        head_min_w = head_curve[0][0]
                        if head_min_w + gap >= usable_w:
                            continue
                        for tail_node, tail_curve in tails_lr:
                            if head_min_w + gap + tail_curve[0][0] > usable_w:
                                continue
                            merged = _merge_lr(head_curve, tail_curve, gap, usable_w, usable_h)
                            if not merged:
                                continue
                            if isinstance(tail_node, tuple) and tail_node[0] == "LR":
                                children = (head_node, *tail_node[1])
                            else:
                                children = (head_node, tail_node)
                            node: TreeNode = ("LR", children)
                            if pop < n:
                                curve_map[node] = merged
                            lr_list.append((node, merged))

                # 构造 TB 树：首项取自 unit_for_tb[sub]，尾部接单块或同向 TB 链
                first_tb_units = unit_for_tb[sub]
                if first_tb_units:
                    tails_tb = unit_for_tb[rest] + tb_trees[rest]
                    for head_node, head_curve in first_tb_units:
                        head_min_h = head_curve[-1][1]
                        if head_min_h + gap >= usable_h:
                            continue
                        for tail_node, tail_curve in tails_tb:
                            if head_min_h + gap + tail_curve[-1][1] > usable_h:
                                continue
                            merged = _merge_tb(head_curve, tail_curve, gap, usable_w, usable_h)
                            if not merged:
                                continue
                            if isinstance(tail_node, tuple) and tail_node[0] == "TB":
                                children = (head_node, *tail_node[1])
                            else:
                                children = (head_node, tail_node)
                            node = ("TB", children)
                            if pop < n:
                                curve_map[node] = merged
                            tb_list.append((node, merged))

                sub = (sub - 1) & mask

            lr_trees[mask] = lr_list
            tb_trees[mask] = tb_list
            unit_for_lr[mask] = tb_list
            unit_for_tb[mask] = lr_list

    all_root = lr_trees[full_mask] + tb_trees[full_mask]
    return all_root, curve_map


def _compute_tree_curve(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    usable_w: int,
    usable_h: int,
    gap: int,
    memo: dict[TreeNode, ParetoCurve],
) -> ParetoCurve:
    """递归计算并缓存任意规范切分树的 Stockmeyer 帕累托前沿。"""
    cached = memo.get(node)
    if cached is not None:
        return cached
    if isinstance(node, int):
        c = slots[node].curve
        memo[node] = c
        return c

    op, children = node
    acc = _compute_tree_curve(children[0], slots, usable_w, usable_h, gap, memo)
    for child in children[1:]:
        if not acc:
            break
        cc = _compute_tree_curve(child, slots, usable_w, usable_h, gap, memo)
        if op == "LR":
            acc = _merge_lr(acc, cc, gap, usable_w, usable_h)
        else:
            acc = _merge_tb(acc, cc, gap, usable_w, usable_h)
    memo[node] = acc
    return acc


def _make_binary_norm(op: str, left: TreeNode, right: TreeNode) -> TreeNode:
    """将二元切分规范化为交替多叉切分树节点（展平同向子节点）。"""
    left_items = left[1] if (isinstance(left, tuple) and left[0] == op) else (left,)
    right_items = right[1] if (isinstance(right, tuple) and right[0] == op) else (right,)
    return (op, (*left_items, *right_items))


def _insert_leaf_variants(tree: TreeNode, new_leaf: int) -> list[TreeNode]:
    """枚举将新叶子 ``new_leaf`` 插入现有切分树各个子节点的全部规范树变体。"""
    variants: list[TreeNode] = [
        _make_binary_norm("LR", tree, new_leaf),
        _make_binary_norm("LR", new_leaf, tree),
        _make_binary_norm("TB", tree, new_leaf),
        _make_binary_norm("TB", new_leaf, tree),
    ]
    if isinstance(tree, tuple):
        op, children = tree
        for idx, child in enumerate(children):
            for sub_var in _insert_leaf_variants(child, new_leaf):
                # 若替换后子节点与父节点同向则自动展平保持交替规范性
                if isinstance(sub_var, tuple) and sub_var[0] == op:
                    new_children = (*children[:idx], *sub_var[1], *children[idx + 1 :])
                else:
                    new_children = (*children[:idx], sub_var, *children[idx + 1 :])
                variants.append((op, new_children))
    return variants


def _tree_lex_key(node: TreeNode) -> str:
    """生成用于确定性平局打破的树结构紧凑字符串键。"""
    if isinstance(node, int):
        return str(node)
    op, children = node
    return f"{op}({','.join(_tree_lex_key(c) for c in children)})"


def _round8_bounded(target: float, lo: int, hi: int) -> int:
    """在绝不越出 ``[lo, hi]`` 硬边界的前提下对齐到最近的 8 像素网格。"""
    if lo >= hi:
        return lo
    r = int(target / 8.0 + 0.5) * 8
    if lo <= r <= hi:
        return r
    if r < lo:
        ceil8 = ((lo + 7) // 8) * 8
        return ceil8 if ceil8 <= hi else lo
    floor8 = (hi // 8) * 8
    return floor8 if floor8 >= lo else hi


def _waterfill_1d(
    avail: int,
    mins: Sequence[int],
    prefs: Sequence[int],
    caps: Sequence[int],
    weights: Sequence[float],
    has_primary: Sequence[bool],
    *,
    align8: bool,
) -> list[int]:
    """一维三阶段倒水分配器（主角先达偏好 -> 其余按权重达偏好 -> 按权重达饱和）。

    保证每个分项结果严格落在 ``[mins[i], caps[i]]`` 内，且总和不超过 ``avail``。
    """
    k = len(mins)
    alloc = [float(m) for m in mins]
    rem = float(max(0, avail - sum(mins)))

    def pour_towards(targets: Sequence[int], mask_indices: Sequence[int]) -> None:
        nonlocal rem
        active = [i for i in mask_indices if targets[i] > alloc[i] + 1e-6]
        while rem > 1e-6 and active:
            w_sum = sum(weights[i] for i in active)
            if w_sum <= 0.0:
                break
            capped_any = False
            consumed = 0.0
            still_active: list[int] = []
            for i in active:
                share = rem * (weights[i] / w_sum)
                room = float(targets[i]) - alloc[i]
                if share >= room - 1e-6:
                    alloc[i] = float(targets[i])
                    consumed += room
                    capped_any = True
                else:
                    still_active.append(i)
            if capped_any:
                rem = max(0.0, rem - consumed)
                active = still_active
            else:
                for i in active:
                    alloc[i] += rem * (weights[i] / w_sum)
                rem = 0.0
                break

    all_idx = list(range(k))
    pri_idx = [i for i in all_idx if has_primary[i]]
    non_pri_idx = [i for i in all_idx if not has_primary[i]]

    # 阶段 1a：主角所在子树优先涨到偏好尺寸
    if pri_idx and rem > 0.0:
        pour_towards(prefs, pri_idx)
    # 阶段 1b：其余子树按权重涨到偏好尺寸
    if non_pri_idx and rem > 0.0:
        pour_towards(prefs, non_pri_idx)
    # 阶段 2：所有子树按权重涨向饱和上限
    if rem > 0.0:
        pour_towards(caps, all_idx)

    if align8:
        int_alloc = [_round8_bounded(alloc[i], mins[i], max(mins[i], caps[i])) for i in range(k)]
    else:
        int_alloc = [
            int(clamp(float(round(alloc[i])), float(mins[i]), float(max(mins[i], caps[i]))))
            for i in range(k)
        ]

    # 修剪取整可能带来的总和溢出，再按权重顺序补齐可分配的 8px/1px 余量
    overflow = sum(int_alloc) - avail
    if overflow > 0:
        order_trim = sorted(all_idx, key=lambda i: (has_primary[i], weights[i], i))
        for i in order_trim:
            if overflow <= 0:
                break
            reducible = int_alloc[i] - mins[i]
            if reducible <= 0:
                continue
            cut = min(reducible, overflow)
            int_alloc[i] -= cut
            overflow -= cut

    leftover = avail - sum(int_alloc)
    step = 8 if align8 else 1
    if leftover >= step:
        order_grow = sorted(all_idx, key=lambda i: (not has_primary[i], -weights[i], i))
        for i in order_grow:
            if leftover < step:
                break
            cap_i = max(mins[i], caps[i])
            room_steps = (cap_i - int_alloc[i]) // step
            if room_steps <= 0:
                continue
            give = min(leftover // step, room_steps) * step
            int_alloc[i] += give
            leftover -= give

    return int_alloc


class _NodeStats(NamedTuple):
    """切分树节点的聚合权重与偏好/饱和尺寸统计（基于 C 层元组实现以消除热循环分配开销）。"""

    weight: float
    has_primary: bool
    pref_w: int
    sat_w: int
    pref_h: int
    sat_h: int


def _gather_node_stats(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    bw: int,
    bh: int,
    gap: int,
    fill_mode: bool,
    memo: dict[TreeNode, _NodeStats],
) -> _NodeStats:
    """自底向上汇总每个切分树节点的权重、主角标记及偏好/饱和宽高上限。"""
    cached = memo.get(node)
    if cached is not None:
        return cached

    if isinstance(node, int):
        s = slots[node]
        has_pri = s.role is WindowRole.PRIMARY
        if fill_mode and not s.fixed_size:
            res = _NodeStats(
                weight=s.weight,
                has_primary=has_pri,
                pref_w=min(bw, max(s.hard_min_w, s.pref_w)),
                sat_w=bw,
                pref_h=min(bh, max(s.hard_min_h, s.pref_h)),
                sat_h=bh,
            )
        else:
            res = _NodeStats(
                weight=s.weight,
                has_primary=has_pri,
                pref_w=min(bw, max(s.hard_min_w, s.pref_w)),
                sat_w=min(bw, max(s.hard_min_w, s.sat_w)),
                pref_h=min(bh, max(s.hard_min_h, s.pref_h)),
                sat_h=min(bh, max(s.hard_min_h, s.sat_h)),
            )
        memo[node] = res
        return res

    op, children = node
    c_stats = [_gather_node_stats(c, slots, bw, bh, gap, fill_mode, memo) for c in children]
    m = len(children)
    has_pri = any(cs.has_primary for cs in c_stats)
    # 节点竞争权重取最大子权重与总权重的折中，避免多背景窗口合并后压倒单栏主角
    max_w = max(cs.weight for cs in c_stats)
    sum_w = sum(cs.weight for cs in c_stats)
    agg_weight = 0.7 * max_w + 0.3 * (sum_w / m)

    if op == "LR":
        pref_w = min(bw, sum(cs.pref_w for cs in c_stats) + gap * (m - 1))
        sat_w = min(bw, sum(cs.sat_w for cs in c_stats) + gap * (m - 1))
        pref_h = min(bh, max(cs.pref_h for cs in c_stats))
        sat_h = min(bh, max(cs.sat_h for cs in c_stats))
    else:
        pref_w = min(bw, max(cs.pref_w for cs in c_stats))
        sat_w = min(bw, max(cs.sat_w for cs in c_stats))
        pref_h = min(bh, sum(cs.pref_h for cs in c_stats) + gap * (m - 1))
        sat_h = min(bh, sum(cs.sat_h for cs in c_stats) + gap * (m - 1))

    res = _NodeStats(
        weight=agg_weight,
        has_primary=has_pri,
        pref_w=pref_w,
        sat_w=sat_w,
        pref_h=pref_h,
        sat_h=sat_h,
    )
    memo[node] = res
    return res


def _snap_leaf_height(h: int, lo_h: int, hi_h: int, work_area_h: int) -> int:
    """将独立窗口高度优先吸附到工作区高度的 2/3、1/2、1/3（±3% 误差内且不越界）。"""
    if work_area_h <= 0 or lo_h > hi_h:
        return h
    for frac in _SNAP_FRACTIONS:
        target = round(work_area_h * frac)
        if lo_h <= target <= hi_h and abs(h - target) <= _SNAP_TOLERANCE * max(1, target):
            return target
    return h


def _allocate_rects_tuples(
    root: TreeNode,
    root_pt: tuple[int, int],
    slots: Sequence[_SlotSpec],
    curve_map: dict[TreeNode, ParetoCurve],
    stats_map: dict[TreeNode, _NodeStats],
    usable_rect: Rect,
    work_area_h: int,
    gap: int,
    slack_strategy: SlackStrategy,
) -> list[tuple[int, int, int, int]]:
    """自顶向下为每个槽位分配物理像素矩形 ``(x, y, w, h)``（纯元组无 dataclass 开销）。"""
    n_slots = len(slots)
    out: list[tuple[int, int, int, int]] = [(0, 0, 0, 0)] * n_slots
    bx, by, bw, bh = usable_rect.x, usable_rect.y, usable_rect.width, usable_rect.height
    root_min_w, root_min_h = root_pt
    root_stats = stats_map[root]
    fill_mode = slack_strategy is SlackStrategy.FILL

    if fill_mode:
        target_w = (
            bw
            if not (isinstance(root, int) and slots[root].fixed_size)
            else min(bw, max(root_min_w, root_stats.sat_w))
        )
        target_h = (
            bh
            if not (isinstance(root, int) and slots[root].fixed_size)
            else min(bh, max(root_min_h, root_stats.sat_h))
        )
    else:
        raw_w = min(bw, max(root_min_w, root_stats.sat_w))
        target_w = _round8_bounded(raw_w, root_min_w, raw_w)
        target_h = min(bh, max(root_min_h, root_stats.sat_h))
        if isinstance(root, int) and target_h < bh:
            target_h = _snap_leaf_height(
                target_h, root_min_h, min(bh, slots[root].max_h), work_area_h
            )

    tree_left = bx
    tree_top = by
    tree_right = bx + target_w
    tree_bottom = by + target_h

    def assign(node: TreeNode, cx: int, cy: int, cw: int, ch: int) -> None:
        if isinstance(node, int):
            s = slots[node]
            # 在当前分配格子 (cw, ch) 内查找能放入高度的最窄硬门槛宽度
            leaf_min_w = s.hard_min_w
            leaf_min_h = s.hard_min_h
            for pw, ph in s.curve:
                if pw <= cw and ph <= ch:
                    leaf_min_w = pw
                    leaf_min_h = ph
                    break

            cap_w = cw if (fill_mode and not s.fixed_size) else min(cw, max(leaf_min_w, s.sat_w))
            win_w = _round8_bounded(cap_w, min(leaf_min_w, cw), cap_w)

            # 已知实际宽度 win_w 后精确求理想高度上限
            if s.fixed_size:
                cap_h = min(ch, max(leaf_min_h, s.max_h))
            elif fill_mode:
                cap_h = ch
            elif (
                s.height_rule in (HeightRule.ASPECT, HeightRule.BOUND) or s.aspect_ratio is not None
            ):
                asp_h = _aspect_target_h(win_w, s.dpi, s.aspect_ratio)
                # 若处于多行/分栏内部且相差不大，允许最多上浮 15% 以贴合整列高度消除碎空白
                stretch_h = round(asp_h * 1.15) if (cw < target_w or ch < target_h) else asp_h
                cap_h = min(
                    ch, max(leaf_min_h, min(s.max_h, stretch_h if ch <= stretch_h else asp_h))
                )
            else:
                cap_h = min(ch, max(leaf_min_h, s.max_h))

            win_h = max(min(leaf_min_h, ch), cap_h)
            if win_h < ch:
                win_h = _snap_leaf_height(
                    win_h,
                    min(leaf_min_h, ch),
                    min(ch, max(leaf_min_h, s.max_h)),
                    work_area_h,
                )

            # 格子内部定位：多窗口树内贴靠外侧边缘以同时满足共边对齐（M7）与角落吸附（edge_dock）
            if win_w >= cw:
                wx = cx
            elif n_slots == 1:
                wx = cx + (cw - win_w) // 2
            elif cx == tree_left and cx + cw < tree_right:
                wx = cx
            elif cx + cw == tree_right and cx > tree_left:
                wx = cx + cw - win_w
            elif s.role is WindowRole.PRIMARY and cw == target_w:
                wx = cx + (cw - win_w) // 2
            else:
                wx = cx

            if win_h >= ch:
                wy = cy
            elif n_slots == 1:
                wy = cy + (ch - win_h) // 2
            elif cy == tree_top and cy + ch < tree_bottom:
                wy = cy
            elif (cy + ch == tree_bottom and cy > tree_top) or s.role is WindowRole.AMBIENT:
                wy = cy + ch - win_h
            else:
                wy = cy

            out[node] = (wx, wy, win_w, win_h)
            return

        op, children = node
        m = len(children)
        if op == "LR":
            avail_w = max(0, cw - gap * (m - 1))
            mins_w: list[int] = []
            for c in children:
                cc = curve_map[c]
                chosen_w = cc[0][0]
                for pw, ph in cc:
                    if ph <= ch:
                        chosen_w = pw
                        break
                mins_w.append(chosen_w)

            c_st = [stats_map[c] for c in children]
            prefs_w = [max(mins_w[i], min(avail_w, c_st[i].pref_w)) for i in range(m)]
            caps_w: list[int] = []
            for i in range(m):
                child_i = children[i]
                is_fixed_leaf = isinstance(child_i, int) and slots[child_i].fixed_size
                if fill_mode and not is_fixed_leaf:
                    caps_w.append(avail_w)
                else:
                    caps_w.append(max(prefs_w[i], min(avail_w, c_st[i].sat_w)))
            widths = _waterfill_1d(
                avail_w,
                mins_w,
                prefs_w,
                caps_w,
                [cs.weight for cs in c_st],
                [cs.has_primary for cs in c_st],
                align8=True,
            )
            cur_x = cx
            for i, c in enumerate(children):
                assign(c, cur_x, cy, widths[i], ch)
                cur_x += widths[i] + gap
        else:
            avail_h = max(0, ch - gap * (m - 1))
            mins_h: list[int] = []
            for c in children:
                cc = curve_map[c]
                chosen_h = cc[-1][1]
                for pw, ph in reversed(cc):
                    if pw <= cw:
                        chosen_h = ph
                        break
                mins_h.append(chosen_h)

            prefs_h: list[int] = []
            caps_h: list[int] = []
            c_st = [stats_map[c] for c in children]
            for i, c in enumerate(children):
                if isinstance(c, int):
                    sl = slots[c]
                    eff_w = min(cw, sl.sat_w) if not fill_mode else cw
                    if sl.fixed_size:
                        ph_i = mins_h[i]
                        ch_i = max(mins_h[i], min(avail_h, sl.max_h))
                    elif (
                        sl.height_rule in (HeightRule.ASPECT, HeightRule.BOUND)
                        or sl.aspect_ratio is not None
                    ):
                        asp_h = _aspect_target_h(eff_w, sl.dpi, sl.aspect_ratio)
                        ph_i = int(
                            clamp(float(asp_h), float(mins_h[i]), float(min(avail_h, sl.max_h)))
                        )
                        ch_i = (
                            avail_h
                            if fill_mode
                            else int(
                                clamp(
                                    float(max(ph_i, round(asp_h * 1.15))),
                                    float(ph_i),
                                    float(min(avail_h, sl.max_h)),
                                )
                            )
                        )
                    else:
                        comfort = round(eff_w / 1.5)
                        ph_i = int(
                            clamp(float(comfort), float(mins_h[i]), float(min(avail_h, sl.max_h)))
                        )
                        ch_i = max(ph_i, min(avail_h, sl.max_h))
                else:
                    ph_i = max(mins_h[i], min(avail_h, c_st[i].pref_h))
                    ch_i = avail_h if fill_mode else max(ph_i, min(avail_h, c_st[i].sat_h))
                prefs_h.append(ph_i)
                caps_h.append(ch_i)

            heights = _waterfill_1d(
                avail_h,
                mins_h,
                prefs_h,
                caps_h,
                [cs.weight for cs in c_st],
                [cs.has_primary for cs in c_st],
                align8=False,
            )

            # 两行堆叠且铺满列高时，优先吸附到 2/3、1/2、1/3 分割线（±3% 误差内）
            if m == 2 and heights[0] + heights[1] == avail_h and avail_h > 0:
                for frac in _SNAP_FRACTIONS:
                    snap0 = round(avail_h * frac)
                    snap1 = avail_h - snap0
                    if (
                        mins_h[0] <= snap0 <= caps_h[0]
                        and mins_h[1] <= snap1 <= caps_h[1]
                        and abs(heights[0] - snap0) <= _SNAP_TOLERANCE * max(1, snap0)
                    ):
                        heights = [snap0, snap1]
                        break

            cur_y = cy
            for i, c in enumerate(children):
                assign(c, cx, cur_y, cw, heights[i])
                cur_y += heights[i] + gap

    assign(root, bx, by, target_w, target_h)

    # COMPACT_CENTER 策略：将整组窗口的实际外接包围盒在可用区内精确居中，两侧留白均分
    if not fill_mode and out:
        min_x = min(r[0] for r in out)
        min_y = min(r[1] for r in out)
        max_r = max(r[0] + r[2] for r in out)
        max_b = max(r[1] + r[3] for r in out)
        used_w = max_r - min_x
        used_h = max_b - min_y
        dx = (bx + (bw - used_w) // 2) - min_x
        dy = (by + (bh - used_h) // 2) - min_y
        if dx != 0 or dy != 0:
            out = [(rx + dx, ry + dy, rw, rh) for rx, ry, rw, rh in out]

    return out


def _fast_score_tuples(
    slot_rects: Sequence[tuple[int, int, int, int]],
    slots: Sequence[_SlotSpec],
    request: ArrangeRequest,
    usable_rect: Rect,
    work_cx: float,
    half_work_w: float,
    diag: float,
) -> float:
    """热点预筛评分器：纯元组与标量运算，零对象分配，用于大规模可行树快速初筛与束搜索引导。"""
    n = len(slots)
    if n == 0:
        return 0.0
    w = request.weights
    bx, by, bw, bh = usable_rect.x, usable_rect.y, usable_rect.width, usable_rect.height

    shortfall_num = 0.0
    shortfall_den = 0.0
    growth_num = 0.0
    growth_den = 0.0
    aspect_sum = 0.0
    ecc_sum = 0.0
    ecc_cnt = 0
    dock_sum = 0.0
    dock_cnt = 0
    pri_area = -1
    max_other_area = 0
    total_area = 0
    log2 = 0.6931471805599453

    for i in range(n):
        rx, ry, rw, rh = slot_rects[i]
        sl = slots[i]
        area = rw * rh
        total_area += area
        eff_area = area / float(len(sl.members)) if sl.is_stack else float(area)

        pref_area = float(max(1, sl.pref_w * sl.pref_h))
        deficit = 0.0 if eff_area >= pref_area else (pref_area - eff_area) / pref_area
        shortfall_num += sl.weight * (deficit * deficit)
        shortfall_den += sl.weight

        if sl.role in (WindowRole.PRIMARY, WindowRole.COMPANION):
            sat_area = float(max(1, min(bw, sl.sat_w) * min(bh, sl.sat_h)))
            g_gap = 0.0 if eff_area >= sat_area else (1.0 - eff_area / sat_area)
            growth_num += sl.weight * g_gap
            growth_den += sl.weight

        if sl.role is WindowRole.PRIMARY:
            if area > pri_area:
                pri_area = area
            cx = rx + rw * 0.5
            ecc_sum += min(1.0, abs(cx - work_cx) / half_work_w)
            ecc_cnt += 1
        elif sl.role is not WindowRole.AMBIENT and area > max_other_area:
            max_other_area = area

        if sl.height_rule in (HeightRule.ASPECT, HeightRule.BOUND) or sl.aspect_ratio is not None:
            r_target = (
                sl.aspect_ratio
                if (sl.aspect_ratio is not None and sl.aspect_ratio > 0.0)
                else harmonious_ratio(rw * 96.0 / max(sl.dpi, 1))
            )
            if rh > 0 and r_target > 0.0:
                aspect_sum += min(1.0, abs(math.log((rw / float(rh)) / r_target)) / log2)

        if sl.role is WindowRole.AMBIENT:
            d_lr = min(abs(rx - bx), abs((bx + bw) - (rx + rw)))
            d_tb = min(abs(ry - by), abs((by + bh) - (ry + rh)))
            hp = 0.0 if d_lr <= 8 else min(1.0, d_lr / max(1.0, bw * 0.5))
            vp = 0.0 if d_tb <= 8 else min(1.0, d_tb / max(1.0, bh * 0.5))
            dock_sum += 0.7 * hp + 0.3 * vp
            dock_cnt += 1

    c_shortfall = shortfall_num / shortfall_den if shortfall_den > 0.0 else 0.0
    c_growth = growth_num / growth_den if growth_den > 0.0 else 0.0
    if pri_area >= 0 and max_other_area > pri_area and max_other_area > 0:
        c_role = min(1.0, 0.25 + 0.75 * (max_other_area - pri_area) / float(max_other_area))
    else:
        c_role = 0.0
    c_aspect = aspect_sum / n
    c_ecc = ecc_sum / ecc_cnt if ecc_cnt > 0 else 0.0
    c_dock = dock_sum / dock_cnt if dock_cnt > 0 else 0.0

    # 轻量估算关联度、稳定性与偏好
    c_adj = 0.0
    if request.associations and n >= 2:
        adj_num = 0.0
        adj_den = 0.0
        for i in range(n):
            ai = slots[i].members[0].app_id
            rxi, ryi, rwi, rhi = slot_rects[i]
            cxi, cyi = rxi + rwi * 0.5, ryi + rhi * 0.5
            for j in range(i + 1, n):
                aj = slots[j].members[0].app_id
                av = max(
                    request.associations.get((ai, aj), 0.0),
                    request.associations.get((aj, ai), 0.0),
                )
                if av > 0.0:
                    rxj, ryj, rwj, rhj = slot_rects[j]
                    dist = math.hypot(cxi - (rxj + rwj * 0.5), cyi - (ryj + rhj * 0.5))
                    adj_num += av * min(1.0, dist / diag)
                    adj_den += av
        if adj_den > 0.0:
            c_adj = adj_num / adj_den

    c_stab = 0.0
    if request.previous_rects or any(m.recently_moved for s in slots for m in s.members):
        stab_sum = 0.0
        for i in range(n):
            rx, ry, rw, rh = slot_rects[i]
            lead = slots[i].members[0]
            ref = request.previous_rects.get(lead.hwnd)
            mult = 10.0 if lead.recently_moved else 1.0
            if ref is None and lead.recently_moved:
                ref = lead.current_rect
                mult = 10.0
            if ref is not None:
                cs = math.hypot(
                    (rx + rw * 0.5) - (ref.x + ref.width * 0.5),
                    (ry + rh * 0.5) - (ref.y + ref.height * 0.5),
                )
                ss = 0.5 * (abs(rw - ref.width) + abs(rh - ref.height))
                stab_sum += min(1.0, mult * (cs + ss) / (diag * STABILITY_DIAG_FRACTION))
        c_stab = stab_sum / n

    c_pref = 0.0
    if (request.preferred_sides or request.scene_rects) and bw > 0:
        ps_hits = 0.0
        ps_cnt = 0
        sc_hits = 0.0
        sc_cnt = 0
        for i in range(n):
            app_id_i = slots[i].members[0].app_id
            rx, ry, rw, rh = slot_rects[i]
            side = request.preferred_sides.get(app_id_i)
            if side is not None:
                ps_cnt += 1
                rel = ((rx + rw * 0.5) - bx) / float(bw)
                sk = side.strip().lower()
                if (
                    (sk == "left" and rel <= 0.42)
                    or (sk == "right" and rel >= 0.58)
                    or (sk == "center" and abs(rel - 0.5) <= 0.12)
                ):
                    ps_hits += 1.0
            srect = request.scene_rects.get(app_id_i)
            if srect is not None and srect.width > 0 and srect.height > 0:
                sc_cnt += 1
                dist_s = math.hypot(
                    (rx + rw * 0.5) - (srect.x + srect.width * 0.5),
                    (ry + rh * 0.5) - (srect.y + srect.height * 0.5),
                )
                sc_hits += max(0.0, 1.0 - dist_s / max(1.0, 0.30 * diag))
        if ps_cnt > 0 and sc_cnt > 0:
            c_pref = -(0.4 * (ps_hits / ps_cnt) + 0.6 * (sc_hits / sc_cnt))
        elif ps_cnt > 0:
            c_pref = -(ps_hits / ps_cnt)
        elif sc_cnt > 0:
            c_pref = -(sc_hits / sc_cnt)

    # 快速整数共边对齐与包围盒空白估算
    adj_pairs = 0
    aligned_pairs = 0
    max_d = max(0, request.gap) + 4
    for i in range(n):
        ax, ay, aw, ah = slot_rects[i]
        ar, ab = ax + aw, ay + ah
        for j in range(i + 1, n):
            bx_j, by_j, bw_j, bh_j = slot_rects[j]
            br, bb = bx_j + bw_j, by_j + bh_j
            if min(ab, bb) - max(ay, by_j) > 0 and 0 <= max(bx_j - ar, ax - br) <= max_d:
                adj_pairs += 1
                if abs(ay - by_j) <= 4 or abs(ab - bb) <= 4:
                    aligned_pairs += 1
            elif min(ar, br) - max(ax, bx_j) > 0 and 0 <= max(by_j - ab, ay - bb) <= max_d:
                adj_pairs += 1
                if abs(ax - bx_j) <= 4 or abs(ar - br) <= 4:
                    aligned_pairs += 1
    c_align = 0.0 if adj_pairs == 0 else (1.0 - aligned_pairs / float(adj_pairs))

    min_x = min(r[0] for r in slot_rects)
    max_r = max(r[0] + r[2] for r in slot_rects)
    left_free = max(0, min_x - bx) * bh
    right_free = max(0, (bx + bw) - max_r) * bh
    tot_free = max(0, bw * bh - total_area)
    c_free = 0.0 if tot_free <= 0 else max(0.0, 1.0 - max(left_free, right_free) / float(tot_free))

    return (
        w.shortfall * c_shortfall
        + w.growth * c_growth
        + w.role_order * c_role
        + w.aspect * c_aspect
        + w.eccentricity * c_ecc
        + w.adjacency * c_adj
        + w.free_space * c_free
        + w.edge_dock * c_dock
        + w.alignment * c_align
        + w.stability * c_stab
        + w.preference * c_pref
    )


def _quick_tree_heuristic(
    tree: TreeNode,
    root_pt: tuple[int, int],
    stats_map: dict[TreeNode, _NodeStats],
    slots: Sequence[_SlotSpec],
    bw: int,
    bh: int,
) -> float:
    """零分配 O(1) 切分树结构启发式评分，用于在束搜索与海量可行树中极速预筛前百棵候选树。

    优先偏好：饱和面积能充分展开、最小包络余量充裕、树深适中（避免 5 层以上碎切）、
    以及背景窗口位于外侧分支的结构。
    """
    st = stats_map[tree]
    min_w, min_h = root_pt
    # 饱和覆盖度越接近可用区越好（鼓励能充分利用宽高的树形）
    cov_w = min(bw, st.sat_w) / float(max(1, bw))
    cov_h = min(bh, st.sat_h) / float(max(1, bh))
    slack_margin = ((bw - min_w) / float(max(1, bw))) + ((bh - min_h) / float(max(1, bh)))

    # 惩罚过深嵌套（桌面布局以 2–3 层最规整可读）
    depth_pen = 0.0
    if isinstance(tree, tuple):
        for c in tree[1]:
            if isinstance(c, tuple):
                for gc in c[1]:
                    if isinstance(gc, tuple):
                        depth_pen += 0.15

    # 检查主角是否避免被压在过窄的多重并排中，背景窗口是否靠外侧
    role_pen = 0.0
    if isinstance(tree, tuple) and tree[0] == "LR" and len(tree[1]) >= 3:
        mid_children = tree[1][1:-1]
        for mc in mid_children:
            if isinstance(mc, int) and slots[mc].role is WindowRole.AMBIENT:
                role_pen += 0.25

    return -(0.6 * cov_w + 0.4 * cov_h + 0.25 * slack_margin) + depth_pen + role_pen


def _beam_search_trees(
    slots: Sequence[_SlotSpec],
    request: ArrangeRequest,
    usable_rect: Rect,
    gap: int,
) -> tuple[list[tuple[TreeNode, ParetoCurve]], dict[TreeNode, ParetoCurve]]:
    """对 ``6 <= n <= 8`` 执行宽度为 64 的确定性束搜索（按权重从高到低依次插入窗口）。"""
    n = len(slots)
    curve_map: dict[TreeNode, ParetoCurve] = {}
    if n == 0 or any(not s.curve for s in slots):
        return [], curve_map

    bw, bh = usable_rect.width, usable_rect.height
    work_cx = request.work_area.x + request.work_area.width * 0.5
    half_work_w = max(1.0, request.work_area.width * 0.5)
    diag = max(1.0, math.hypot(request.work_area.width, request.work_area.height))
    fill_mode = request.slack_strategy is SlackStrategy.FILL
    # 跨步复用节点聚合统计缓存，消除重复递归与对象创建
    stats_memo: dict[TreeNode, _NodeStats] = {}

    curve_map[0] = slots[0].curve
    _gather_node_stats(0, slots, bw, bh, gap, fill_mode, stats_memo)
    beam: list[tuple[TreeNode, ParetoCurve]] = [(0, slots[0].curve)]

    for step in range(1, n):
        curve_map[step] = slots[step].curve
        _gather_node_stats(step, slots, bw, bh, gap, fill_mode, stats_memo)
        seen: set[TreeNode] = set()
        quick_raw: list[tuple[float, TreeNode, ParetoCurve]] = []
        partial_slots = slots[: step + 1]

        for tree, _ in beam:
            for cand_tree in _insert_leaf_variants(tree, step):
                if cand_tree in seen:
                    continue
                seen.add(cand_tree)
                c = _compute_tree_curve(cand_tree, slots, bw, bh, gap, curve_map)
                if not c:
                    continue
                _gather_node_stats(cand_tree, slots, bw, bh, gap, fill_mode, stats_memo)
                q_score = _quick_tree_heuristic(cand_tree, c[0], stats_memo, slots, bw, bh)
                quick_raw.append((round(q_score, 9), cand_tree, c))

        if not quick_raw:
            return [], curve_map

        # 仅在截止阈值附近的候选上计算字典序键，避免对上万被淘汰树做字符串递归格式化
        if len(quick_raw) > _BEAM_WIDTH:
            scores_only = sorted(item[0] for item in quick_raw)
            cutoff = scores_only[_BEAM_WIDTH - 1]
            near = [
                (qs, _tree_lex_key(ct), ct, cv) for qs, ct, cv in quick_raw if qs <= cutoff + 1e-12
            ]
            near.sort(key=lambda item: (item[0], item[1]))
            shortlist = near[:_BEAM_WIDTH]
        else:
            shortlist = [(qs, _tree_lex_key(ct), ct, cv) for qs, ct, cv in quick_raw]
            shortlist.sort(key=lambda item: (item[0], item[1]))

        # 中间步仅对前 24 棵精算倒水，末步对全部 64 棵精算，兼顾束多样性与低延迟
        eval_limit = _BEAM_WIDTH if step == n - 1 else min(24, len(shortlist))
        scored_next: list[tuple[float, str, TreeNode, ParetoCurve]] = []
        for idx_s, (qs, lex_k, cand_tree, c) in enumerate(shortlist):
            if idx_s < eval_limit:
                rect_tuples = _allocate_partial_tree(
                    cand_tree,
                    c[0],
                    slots,
                    step + 1,
                    curve_map,
                    stats_memo,
                    usable_rect,
                    request.work_area.height,
                    gap,
                    request.slack_strategy,
                )
                f_score = _fast_score_tuples(
                    rect_tuples,
                    partial_slots,
                    request,
                    usable_rect,
                    work_cx,
                    half_work_w,
                    diag,
                )
                scored_next.append((round(f_score, 9), lex_k, cand_tree, c))
            else:
                # 保留启发式次优树补足 64 束宽，加常量偏移确保排在精算树之后且确定性保序
                scored_next.append((round(1000.0 + qs, 9), lex_k, cand_tree, c))

        scored_next.sort(key=lambda item: (item[0], item[1]))
        beam = [(t, c) for _, _, t, c in scored_next[:_BEAM_WIDTH]]

    return beam, curve_map


def _allocate_partial_tree(
    root: TreeNode,
    root_pt: tuple[int, int],
    all_slots: Sequence[_SlotSpec],
    active_count: int,
    curve_map: dict[TreeNode, ParetoCurve],
    stats_map: dict[TreeNode, _NodeStats],
    usable_rect: Rect,
    work_area_h: int,
    gap: int,
    slack_strategy: SlackStrategy,
) -> list[tuple[int, int, int, int]]:
    """束搜索中间步对前 ``active_count`` 个槽位的分配包装。"""
    return _allocate_rects_tuples(
        root,
        root_pt,
        all_slots[:active_count],
        curve_map,
        stats_map,
        usable_rect,
        work_area_h,
        gap,
        slack_strategy,
    )


def _structure_signature_memo(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    memo: dict[TreeNode, str],
) -> str:
    """带记忆化的结构签名生成（树形 + 切分方向 + 槽位角色顺序）。"""
    cached = memo.get(node)
    if cached is not None:
        return cached
    if isinstance(node, int):
        s = slots[node]
        if s.is_stack:
            roles = "+".join(m.role.value for m in s.members)
            res = f"stack({roles})"
        else:
            res = s.role.value
    else:
        op, children = node
        res = f"{op}({','.join(_structure_signature_memo(c, slots, memo) for c in children)})"
    memo[node] = res
    return res


def _app_order_key_memo(
    node: TreeNode,
    slots: Sequence[_SlotSpec],
    memo: dict[TreeNode, tuple[str, ...]],
) -> tuple[str, ...]:
    """带记忆化的切分树先序 ``app_id`` 元组提取。"""
    cached = memo.get(node)
    if cached is not None:
        return cached
    if isinstance(node, int):
        res: tuple[str, ...] = (slots[node].app_key,)
    else:
        out: list[str] = []
        for c in node[1]:
            out.extend(_app_order_key_memo(c, slots, memo))
        res = tuple(out)
    memo[node] = res
    return res


def _role_order_key(node: TreeNode, slots: Sequence[_SlotSpec]) -> tuple[int, ...]:
    """按切分树先序提取角色优先级元组，平局时将主角自然排在阅读顺序左上方。"""
    if isinstance(node, int):
        return (_ROLE_SORT_ORDER.get(slots[node].role, 9),)
    out: list[int] = []
    for c in node[1]:
        out.extend(_role_order_key(c, slots))
    return tuple(out)


def _select_tier_index(env: SizeEnvelope, allocated_width: int) -> int:
    """根据分配到的实际宽度选择已满足的最高档位索引。"""
    if not env.tiers:
        return 0
    chosen = 0
    for idx, tier in enumerate(env.tiers):
        if allocated_width >= tier.width:
            chosen = idx
        else:
            break
    return chosen


def _describe_tree_shape(node: TreeNode, slots: Sequence[_SlotSpec]) -> str:
    """将规范切分树结构翻译为直观的中文版式名称。"""
    if isinstance(node, int):
        return "单栏叠放布局" if slots[node].is_stack else "单窗口居中布局"
    op, children = node
    m = len(children)
    if op == "LR":
        if (
            m == 2
            and isinstance(children[0], tuple)
            and children[0][0] == "TB"
            and len(children[0][1]) == 2
            and isinstance(children[1], tuple)
            and children[1][0] == "TB"
            and len(children[1][1]) == 2
        ):
            return "田字四宫格布局"
        if m == 2:
            left_sub = isinstance(children[0], tuple)
            right_sub = isinstance(children[1], tuple)
            if not left_sub and right_sub:
                return "左主右叠分栏布局"
            if left_sub and not right_sub:
                return "左叠右主分栏布局"
            if not left_sub and not right_sub:
                return "左右双栏并排布局"
            return "左右双列复合布局"
        if m == 3:
            return "左中右三栏布局"
        return f"横向 {m} 栏并排布局"
    if m == 2 and all(isinstance(c, int) for c in children):
        return "上下双行堆叠布局"
    return f"纵向 {m} 行切分布局"


def _position_label(rect: Rect, usable_rect: Rect) -> str:
    """描述窗口相对可用工作区的方位（如左上、左侧、居中、右侧等）。"""
    if usable_rect.width <= 0 or usable_rect.height <= 0:
        return "原位"
    cx = (rect.x + rect.width * 0.5 - usable_rect.x) / float(usable_rect.width)
    cy = (rect.y + rect.height * 0.5 - usable_rect.y) / float(usable_rect.height)
    h_tag = "左" if cx < 0.42 else ("右" if cx > 0.58 else "中")
    v_tag = "上" if cy < 0.42 else ("下" if cy > 0.58 else "中")
    if h_tag == "中" and v_tag == "中":
        return "居中"
    if v_tag == "中":
        return f"{h_tag}侧"
    if h_tag == "中":
        return f"{v_tag}方"
    return f"{h_tag}{v_tag}"


def _build_explanation(
    node: TreeNode | None,
    slots: Sequence[_SlotSpec],
    placements: Sequence[WindowPlacement],
    usable_rect: Rect,
    relaxation_level: int,
    stack_groups: Sequence[tuple[int, ...]],
) -> str:
    """生成面向用户的中文排布解释（涵盖版式结构、主角方位与松弛等级）。"""
    shape_desc = "原位保留布局" if node is None else _describe_tree_shape(node, slots)

    primaries = [p for p in placements if p.role is WindowRole.PRIMARY and not p.unplaced]
    if primaries:
        pri = primaries[0]
        pos = _position_label(pri.rect, usable_rect)
        pri_desc = f"主角 {pri.app_id} 位于{pos}（{pri.rect.width}×{pri.rect.height}）"
    else:
        placed_list = [p for p in placements if not p.unplaced]
        if placed_list:
            lead = placed_list[0]
            pri_desc = f"主窗口 {lead.app_id} 尺寸 {lead.rect.width}×{lead.rect.height}"
        else:
            pri_desc = "无窗口被移动"

    hwnd_to_app = {p.hwnd: p.app_id for p in placements}
    if relaxation_level == 0:
        relax_desc = "满足常规档位约束（松弛 0 级）"
    elif relaxation_level == 1:
        relax_desc = "已放宽软门槛适配工作区（松弛 1 级）"
    elif relaxation_level == 2:
        grouped_names = ["/".join(hwnd_to_app.get(h, str(h)) for h in grp) for grp in stack_groups]
        joined = "、".join(grouped_names) if grouped_names else "低权重窗口"
        relax_desc = f"空间不足，已将 {joined} 并入叠放格（松弛 2 级）"
    else:
        unplaced_names = [p.app_id for p in placements if p.unplaced]
        joined = "、".join(unplaced_names) if unplaced_names else "部分窗口"
        relax_desc = f"空间受限，{joined} 保持原位未排布（松弛 3 级）"

    return f"{shape_desc}；{pri_desc}；{relax_desc}。"


def _has_hard_violation(
    placements: Sequence[WindowPlacement],
    win_map: dict[int, ArrangeWindowInput],
    slot_min_map: dict[int, tuple[int, int]],
    work_area: Rect,
    obstacles: Sequence[Rect],
    stack_groups: Sequence[tuple[int, ...]],
) -> bool:
    """内部安全网断言：检查候选方案是否存在任何 M1 硬约束违例。"""
    stack_peer_map: dict[int, set[int]] = {}
    for grp in stack_groups:
        grp_set = set(grp)
        for h in grp:
            stack_peer_map[h] = grp_set

    active = [p for p in placements if not p.unplaced]
    for p in active:
        inp = win_map[p.hwnd]
        if inp.pinned:
            continue
        if not rect_contains(work_area, p.rect):
            return True
        req_w, req_h = slot_min_map.get(p.hwnd, inp.envelope.min_size)
        if p.rect.width < req_w or p.rect.height < req_h:
            return True
        for obs in obstacles:
            if rects_overlap(p.rect, obs):
                return True

    for i in range(len(active)):
        pa = active[i]
        for j in range(i + 1, len(active)):
            pb = active[j]
            if win_map[pa.hwnd].pinned and win_map[pb.hwnd].pinned:
                continue
            if pb.hwnd in stack_peer_map.get(pa.hwnd, set()):
                continue
            if rects_overlap(pa.rect, pb.rect):
                return True
    return False


def _solve_for_slots(
    slots: Sequence[_SlotSpec],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
    all_obstacles: Sequence[Rect],
    relaxation_level: int,
    eff_gap: int,
) -> list[LayoutCandidate]:
    """在固定槽位集合与松弛等级下求取结构互异的最优候选列表。"""
    bw, bh = usable_rect.width, usable_rect.height
    if bw <= 0 or bh <= 0 or not slots:
        return []

    n = len(slots)
    if n <= 5:
        feasible, curve_map = _enumerate_exhaustive_trees(slots, bw, bh, eff_gap)
    else:
        feasible, curve_map = _beam_search_trees(slots, request, usable_rect, eff_gap)

    if not feasible:
        return []

    fill_mode = request.slack_strategy is SlackStrategy.FILL
    stats_map: dict[TreeNode, _NodeStats] = {}
    for i in range(n):
        _gather_node_stats(i, slots, bw, bh, eff_gap, fill_mode, stats_map)
    for tree, _ in feasible:
        if isinstance(tree, tuple):
            for child in tree[1]:
                _gather_node_stats(child, slots, bw, bh, eff_gap, fill_mode, stats_map)

    # 展开每个可行树的根帕累托点（通常每棵树仅 1–2 个点）
    tree_points: list[tuple[TreeNode, tuple[int, int]]] = []
    for tree, curve in feasible:
        for pt in curve:
            tree_points.append((tree, pt))

    work_cx = request.work_area.x + request.work_area.width * 0.5
    half_work_w = max(1.0, request.work_area.width * 0.5)
    diag = max(1.0, math.hypot(request.work_area.width, request.work_area.height))

    sig_memo: dict[TreeNode, str] = {}
    app_memo: dict[TreeNode, tuple[str, ...]] = {}

    # 若可行树极多（如 5 个小窗口全枚举达上万棵），先用纯数值启发式削减到前 320 棵再算签名与倒水
    if len(tree_points) > _QUICK_FILTER_THRESHOLD:
        q_raw: list[tuple[float, TreeNode, tuple[int, int]]] = []
        for tree, pt in tree_points:
            if isinstance(tree, int):
                st_root = stats_map[tree]
                sat_w_r, sat_h_r = st_root.sat_w, st_root.sat_h
            else:
                op_r, ch_r = tree
                m_r = len(ch_r)
                if op_r == "LR":
                    sat_w_r = min(bw, sum(stats_map[c].sat_w for c in ch_r) + eff_gap * (m_r - 1))
                    sat_h_r = min(bh, max(stats_map[c].sat_h for c in ch_r))
                else:
                    sat_w_r = min(bw, max(stats_map[c].sat_w for c in ch_r))
                    sat_h_r = min(bh, sum(stats_map[c].sat_h for c in ch_r) + eff_gap * (m_r - 1))
            min_w_r, min_h_r = pt
            cov_w = sat_w_r / float(max(1, bw))
            cov_h = sat_h_r / float(max(1, bh))
            slack_m = ((bw - min_w_r) / float(max(1, bw))) + ((bh - min_h_r) / float(max(1, bh)))
            depth_p = 0.0
            role_p = 0.0
            if isinstance(tree, tuple):
                for c in tree[1]:
                    if isinstance(c, tuple):
                        for gc in c[1]:
                            if isinstance(gc, tuple):
                                depth_p += 0.15
                if tree[0] == "LR" and len(tree[1]) >= 3:
                    for mc in tree[1][1:-1]:
                        if isinstance(mc, int) and slots[mc].role is WindowRole.AMBIENT:
                            role_p += 0.25
            qh = -(0.6 * cov_w + 0.4 * cov_h + 0.25 * slack_m) + depth_p + role_p
            q_raw.append((round(qh, 9), tree, pt))
        if len(q_raw) > 320:
            q_scores = sorted(it[0] for it in q_raw)
            q_cut = q_scores[319]
            q_raw = [it for it in q_raw if it[0] <= q_cut + 1e-12]

        q_by_sig: dict[str, list[tuple[float, tuple[str, ...], TreeNode, tuple[int, int]]]] = {}
        for qh, tree, pt in q_raw:
            sig = _structure_signature_memo(tree, slots, sig_memo)
            app_k = _app_order_key_memo(tree, slots, app_memo)
            q_by_sig.setdefault(sig, []).append((qh, app_k, tree, pt))
        reduced_pts: list[tuple[TreeNode, tuple[int, int]]] = []
        scored_sigs: list[
            tuple[float, str, list[tuple[float, tuple[str, ...], TreeNode, tuple[int, int]]]]
        ] = []
        for sig, q_items in q_by_sig.items():
            q_items.sort(key=lambda it: (it[0], it[1]))
            scored_sigs.append((q_items[0][0], sig, q_items))
        scored_sigs.sort(key=lambda it: (it[0], it[1]))
        for _, _, q_items in scored_sigs[:40]:
            for _, _, tree, pt in q_items[:2]:
                reduced_pts.append((tree, pt))
        tree_points = reduced_pts

    # 仅为通过初筛的少量根节点补齐根级聚合统计
    for tree, _ in tree_points:
        _gather_node_stats(tree, slots, bw, bh, eff_gap, fill_mode, stats_map)

    rescore_cap = max(_EXACT_RESCORE_LIMIT, request.max_candidates * 6)
    allocated_pool: list[
        tuple[TreeNode, list[tuple[int, int, int, int]], str, tuple[str, ...]]
    ] = []
    if len(tree_points) > _FAST_FILTER_THRESHOLD:
        by_sig: dict[
            str,
            list[tuple[float, tuple[str, ...], TreeNode, list[tuple[int, int, int, int]]]],
        ] = {}
        for tree, pt in tree_points:
            rect_tuples = _allocate_rects_tuples(
                tree,
                pt,
                slots,
                curve_map,
                stats_map,
                usable_rect,
                request.work_area.height,
                eff_gap,
                request.slack_strategy,
            )
            f_cost = _fast_score_tuples(
                rect_tuples, slots, request, usable_rect, work_cx, half_work_w, diag
            )
            sig = _structure_signature_memo(tree, slots, sig_memo)
            app_key = _app_order_key_memo(tree, slots, app_memo)
            bucket = by_sig.setdefault(sig, [])
            bucket.append((round(f_cost, 9), app_key, tree, rect_tuples))

        shortlisted: list[
            tuple[float, str, tuple[str, ...], TreeNode, list[tuple[int, int, int, int]]]
        ] = []
        for sig, items in by_sig.items():
            items.sort(key=lambda it: (it[0], it[1]))
            for f_cost, app_key, tree, rect_tuples in items[:2]:
                shortlisted.append((f_cost, sig, app_key, tree, rect_tuples))
        shortlisted.sort(key=lambda it: (it[0], it[1], it[2]))
        for _, sig, app_key, tree, rect_tuples in shortlisted[:rescore_cap]:
            allocated_pool.append((tree, rect_tuples, sig, app_key))
    else:
        for tree, pt in tree_points:
            rect_tuples = _allocate_rects_tuples(
                tree,
                pt,
                slots,
                curve_map,
                stats_map,
                usable_rect,
                request.work_area.height,
                eff_gap,
                request.slack_strategy,
            )
            sig = _structure_signature_memo(tree, slots, sig_memo)
            app_key = _app_order_key_memo(tree, slots, app_memo)
            allocated_pool.append((tree, rect_tuples, sig, app_key))

    win_map = {w.hwnd: w for w in request.windows}
    slot_min_map: dict[int, tuple[int, int]] = {}
    for s in slots:
        for m in s.members:
            slot_min_map[m.hwnd] = (s.hard_min_w, s.hard_min_h)

    stack_groups = tuple(tuple(m.hwnd for m in s.members) for s in slots if s.is_stack)

    best_by_sig: dict[
        str, tuple[tuple[float, tuple[int, ...], tuple[str, ...], str], LayoutCandidate]
    ] = {}

    for tree, rect_tuples, sig, app_key in allocated_pool:
        by_hwnd: dict[int, WindowPlacement] = {}
        for idx, s in enumerate(slots):
            rx, ry, rw, rh = rect_tuples[idx]
            r = Rect(x=rx, y=ry, width=rw, height=rh)
            for m in s.members:
                t_idx = _select_tier_index(m.envelope, rw)
                pref_idx = preferred_tier_index(m.envelope, m.role)
                if s.is_stack:
                    reason = "空间不足，并入叠放格共享区域"
                elif relaxation_level == 1 and s.soft_relaxed:
                    reason = "放宽软门槛适配工作区"
                elif t_idx >= pref_idx:
                    reason = "满足偏好档"
                else:
                    reason = "采用次优档位"
                by_hwnd[m.hwnd] = WindowPlacement(
                    hwnd=m.hwnd,
                    app_id=m.app_id,
                    rect=r,
                    role=m.role,
                    tier_index=t_idx,
                    stacked=s.is_stack,
                    unplaced=False,
                    reason=reason,
                )

        for p_inp in pinned_inputs:
            by_hwnd[p_inp.hwnd] = WindowPlacement(
                hwnd=p_inp.hwnd,
                app_id=p_inp.app_id,
                rect=p_inp.current_rect,
                role=p_inp.role,
                tier_index=_select_tier_index(p_inp.envelope, p_inp.current_rect.width),
                stacked=False,
                unplaced=False,
                reason="已锁定原位",
            )

        for u_inp in unplaced_inputs:
            by_hwnd[u_inp.hwnd] = WindowPlacement(
                hwnd=u_inp.hwnd,
                app_id=u_inp.app_id,
                rect=u_inp.current_rect,
                role=u_inp.role,
                tier_index=-1,
                stacked=False,
                unplaced=True,
                reason="空间不足，保持原位不参与排布",
            )

        ordered_placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
        if _has_hard_violation(
            ordered_placements,
            win_map,
            slot_min_map,
            request.work_area,
            request.obstacles,
            stack_groups,
        ):
            continue

        total_cost, breakdown = evaluate_candidate(
            ordered_placements,
            request,
            effective_area=usable_rect,
        )
        explanation = _build_explanation(
            tree,
            slots,
            ordered_placements,
            usable_rect,
            relaxation_level,
            stack_groups,
        )
        cand = LayoutCandidate(
            placements=ordered_placements,
            total_cost=total_cost,
            cost_breakdown=breakdown,
            relaxation_level=relaxation_level,
            structure_signature=sig,
            explanation=explanation,
            stack_groups=stack_groups,
        )
        role_k = _role_order_key(tree, slots)
        sort_key = (round(total_cost, 12), role_k, app_key, sig)
        prev = best_by_sig.get(sig)
        if prev is None or sort_key < prev[0]:
            best_by_sig[sig] = (sort_key, cand)

    ranked = sorted(
        best_by_sig.values(),
        key=lambda item: (item[0][0], item[0][1], item[0][3], item[0][2]),
    )
    return [cand for _, cand in ranked[: max(1, request.max_candidates)]]


def _build_slots_with_stacking(
    ordered_movable: Sequence[ArrangeWindowInput],
    target_slot_count: int,
    usable_rect: Rect,
    soft_relax: bool,
) -> list[_SlotSpec]:
    """将可移动窗口压缩为 ``target_slot_count`` 个槽位（末尾低权重合并为叠放格）。"""
    m = len(ordered_movable)
    if target_slot_count >= m:
        return [_build_single_slot(w, usable_rect, soft_relax=soft_relax) for w in ordered_movable]

    # 合并数量 = m - target_slot_count + 1 个窗口共享最后 1 个叠放格
    # 优先仅合并非主角窗口；仅当槽位数压到极致（非主角数量不足以凑够合并数）时才允许从末尾合并
    merge_count = m - target_slot_count + 1
    non_primaries = [w for w in ordered_movable if w.role is not WindowRole.PRIMARY]
    if len(non_primaries) >= merge_count:
        stacked_set = {w.hwnd for w in non_primaries[-merge_count:]}
    elif target_slot_count >= 1:
        stacked_set = {w.hwnd for w in ordered_movable[-merge_count:]}
    else:
        return []
    stacked_members = [w for w in ordered_movable if w.hwnd in stacked_set]
    individual_members = [w for w in ordered_movable if w.hwnd not in stacked_set]

    slots = [_build_single_slot(w, usable_rect, soft_relax=soft_relax) for w in individual_members]
    slots.append(_build_stack_slot(stacked_members, usable_rect, soft_relax=soft_relax))
    return slots


def _incremental_candidate(
    movable: Sequence[ArrangeWindowInput],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
    eff_gap: int,
) -> LayoutCandidate | None:
    """构造"保持上次排布、新来的窗口只占空闲区"的增量候选（原则 4：稳定优先）。

    为什么需要它：切分树求解会把整列的剩余空间重新分配（拉高到比例目标），
    产出的矩形永远不会恰好等于上次结果，于是增删一个背景窗口就会牵动全部窗口。
    这里直接沿用 ``previous_rects`` 中仍然合法的矩形，只为没有历史记录的新窗口
    在空闲区里找位置；任何一步不合法就返回 ``None``，由完整求解兜底。
    """
    prev = request.previous_rects
    if not prev:
        return None
    kept = [w for w in movable if w.hwnd in prev]
    newcomers = [w for w in movable if w.hwnd not in prev]
    # 没有可沿用的旧位置时增量没有意义；没有新窗口时只在全部沿用时才有意义
    if not kept:
        return None

    win_map = {w.hwnd: w for w in request.windows}
    slot_min_map: dict[int, tuple[int, int]] = {}
    slot_by_hwnd: dict[int, _SlotSpec] = {}
    for w in movable:
        sl = _build_single_slot(w, usable_rect, soft_relax=False)
        if not sl.curve:
            return None
        slot_min_map[w.hwnd] = (sl.hard_min_w, sl.hard_min_h)
        slot_by_hwnd[w.hwnd] = sl

    rects: dict[int, Rect] = {}
    for w in sorted(kept, key=lambda x: x.hwnd):
        r = prev[w.hwnd]
        mw, mh = slot_min_map[w.hwnd]
        if r.width < mw or r.height < mh or not rect_contains(usable_rect, r):
            return None
        rects[w.hwnd] = r

    def _free(r: Rect) -> bool:
        """r 与已占矩形（含间距）和障碍物都不相交。"""
        for o in rects.values():
            grown = Rect(
                x=o.x - eff_gap,
                y=o.y - eff_gap,
                width=o.width + 2 * eff_gap,
                height=o.height + 2 * eff_gap,
            )
            if rects_overlap(r, grown):
                return False
        return not any(rects_overlap(r, ob) for ob in request.obstacles) and not any(
            rects_overlap(r, p.current_rect) for p in pinned_inputs
        )

    # 新窗口按权重降序依次落位；候选锚点取已占矩形的右/下邻位与可用区原点
    for w in sorted(newcomers, key=lambda x: (-x.weight, x.hwnd)):
        sl = slot_by_hwnd[w.hwnd]
        xs = {usable_rect.x, *(o.x for o in rects.values())}
        ys = {usable_rect.y, *(o.y for o in rects.values())}
        for o in rects.values():
            xs.add(o.x + o.width + eff_gap)
            ys.add(o.y + o.height + eff_gap)
        best: tuple[tuple[int, int, int, int], Rect] | None = None
        for cw, ch in sl.curve:
            for ax in sorted(xs):
                for ay in sorted(ys):
                    r = Rect(x=ax, y=ay, width=cw, height=ch)
                    if not rect_contains(usable_rect, r) or not _free(r):
                        continue
                    # 偏好：面积小、再靠上靠左，保证确定性
                    key = (cw * ch, ay, ax, cw)
                    if best is None or key < best[0]:
                        best = (key, r)
        if best is None:
            return None
        rects[w.hwnd] = best[1]

    by_hwnd: dict[int, WindowPlacement] = {}
    for w in movable:
        r = rects[w.hwnd]
        by_hwnd[w.hwnd] = WindowPlacement(
            hwnd=w.hwnd,
            app_id=w.app_id,
            rect=r,
            role=w.role,
            tier_index=_select_tier_index(w.envelope, r.width),
            stacked=False,
            unplaced=False,
            reason="沿用上次位置" if w.hwnd in prev else "新窗口落入空闲区",
        )
    for p_inp in pinned_inputs:
        by_hwnd[p_inp.hwnd] = WindowPlacement(
            hwnd=p_inp.hwnd,
            app_id=p_inp.app_id,
            rect=p_inp.current_rect,
            role=p_inp.role,
            tier_index=_select_tier_index(p_inp.envelope, p_inp.current_rect.width),
            stacked=False,
            unplaced=False,
            reason="已锁定原位",
        )
    for u_inp in unplaced_inputs:
        by_hwnd[u_inp.hwnd] = WindowPlacement(
            hwnd=u_inp.hwnd,
            app_id=u_inp.app_id,
            rect=u_inp.current_rect,
            role=u_inp.role,
            tier_index=-1,
            stacked=False,
            unplaced=True,
            reason="空间不足，保持原位不参与排布",
        )
    placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
    if _has_hard_violation(
        placements, win_map, slot_min_map, request.work_area, request.obstacles, ()
    ):
        return None
    total_cost, breakdown = evaluate_candidate(placements, request, effective_area=usable_rect)
    return LayoutCandidate(
        placements=placements,
        total_cost=total_cost,
        cost_breakdown=breakdown,
        relaxation_level=0,
        structure_signature="incremental",
        explanation="沿用上次排布，新窗口仅占用空闲区（松弛 0 级）。",
    )


def _attempt_up_to_level2(
    movable: Sequence[ArrangeWindowInput],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
    all_obstacles: Sequence[Rect],
    eff_gap: int,
    *,
    force_min_level: int = 0,
) -> list[LayoutCandidate]:
    """对给定的可移动窗口集合依次尝试 0 -> 1 -> 2 级松弛求解。"""
    m = len(movable)
    if m == 0:
        return []

    slots_l0: list[_SlotSpec] | None = None
    if m <= 8 and force_min_level in (0, 3):
        slots_l0 = [_build_single_slot(w, usable_rect, soft_relax=False) for w in movable]
        cands_l0 = _solve_for_slots(
            slots_l0,
            pinned_inputs,
            unplaced_inputs,
            request,
            usable_rect,
            all_obstacles,
            relaxation_level=max(0, force_min_level),
            eff_gap=eff_gap,
        )
        # 增量候选：与完整求解的候选一起按总代价排序，稳定性代价会让它在集合只增减
        # 少量窗口时胜出；放置不合法时返回 None，不影响原有流程
        inc = (
            _incremental_candidate(
                movable, pinned_inputs, unplaced_inputs, request, usable_rect, eff_gap
            )
            if force_min_level == 0
            else None
        )
        if inc is not None:
            cands_l0 = sorted(
                [*cands_l0, inc], key=lambda c: (round(c.total_cost, 12), c.structure_signature)
            )[: max(1, request.max_candidates)]
        if cands_l0:
            return cands_l0

    if m <= 8 and force_min_level in (0, 1, 3):
        slots_l1 = [_build_single_slot(w, usable_rect, soft_relax=True) for w in movable]
        if slots_l0 is None or [s.curve for s in slots_l1] != [s.curve for s in slots_l0]:
            lvl = max(1, force_min_level)
            cands_l1 = _solve_for_slots(
                slots_l1,
                pinned_inputs,
                unplaced_inputs,
                request,
                usable_rect,
                all_obstacles,
                relaxation_level=lvl,
                eff_gap=eff_gap,
            )
            if cands_l1:
                return cands_l1

    # 第 2 级松弛：逐步将低权重窗口合并进叠放格（优先保持主角独立，万不得已再退至单叠放格）
    if m >= 2:
        max_slots = min(8, m - 1)
        lvl = max(2, force_min_level)
        for k in range(max_slots, 0, -1):
            prev_curves: list[ParetoCurve] | None = None
            for soft in (False, True):
                slots_l2 = _build_slots_with_stacking(movable, k, usable_rect, soft_relax=soft)
                if not slots_l2:
                    continue
                cur_curves = [s.curve for s in slots_l2]
                if prev_curves is not None and cur_curves == prev_curves:
                    continue
                prev_curves = cur_curves
                cands_l2 = _solve_for_slots(
                    slots_l2,
                    pinned_inputs,
                    unplaced_inputs,
                    request,
                    usable_rect,
                    all_obstacles,
                    relaxation_level=lvl,
                    eff_gap=eff_gap,
                )
                if cands_l2:
                    return cands_l2

    return []


def _stack_cascade_rect(
    lead_rect: Rect,
    step_index: int,
    win_w: int,
    win_h: int,
    step_px: int,
    usable_rect: Rect,
) -> Rect:
    """计算居中叠放组中第 ``step_index``（>=1）个后景窗口的目标矩形。

    默认相对居中主窗口向左上逐级错开 ``step_px``（24–48 px），使无论后景窗口比主窗口大或小，
    其顶部标题栏与左侧边框始终露出 ``step_px`` 宽的可点击区域；若左上空间不足（例如贴近障碍物），
    自动改向右下外露。坐标仅依赖 ``(lead_rect, step_index)``，保证增删末尾背景窗口时其余窗口零位移。
    """
    ux1, uy1 = usable_rect.x, usable_rect.y
    ux2, uy2 = usable_rect.x + usable_rect.width, usable_rect.y + usable_rect.height

    cand_x = lead_rect.x - step_index * step_px
    if cand_x < ux1:
        # 左侧空间不足时向右外露可点击边缘
        right_protrude = (lead_rect.x + lead_rect.width) + step_index * step_px - win_w
        if right_protrude + win_w <= ux2 and right_protrude >= ux1:
            cand_x = right_protrude
        else:
            cand_x = int(clamp(float(cand_x), float(ux1), float(max(ux1, ux2 - win_w))))
    else:
        cand_x = min(cand_x, max(ux1, ux2 - win_w))

    cand_y = lead_rect.y - step_index * step_px
    if cand_y < uy1:
        bottom_protrude = (lead_rect.y + lead_rect.height) + step_index * step_px - win_h
        if bottom_protrude + win_h <= uy2 and bottom_protrude >= uy1:
            cand_y = bottom_protrude
        else:
            cand_y = int(clamp(float(cand_y), float(uy1), float(max(uy1, uy2 - win_h))))
    else:
        cand_y = min(cand_y, max(uy1, uy2 - win_h))

    return Rect(x=cand_x, y=cand_y, width=win_w, height=win_h)


def _previous_rects_has_overlap(
    movable: Sequence[ArrangeWindowInput],
    previous_rects: dict[int, Rect],
) -> bool | None:
    """检查 ``previous_rects`` 中已记录的可移动窗口布局是平铺（False）还是叠放（True）。

    少于 2 个历史窗口时返回 ``None``（不构成既有模式约束）。
    """
    kept_rects = [previous_rects[w.hwnd] for w in movable if w.hwnd in previous_rects]
    if len(kept_rects) < 2:
        return None
    for i in range(len(kept_rects)):
        for j in range(i + 1, len(kept_rects)):
            if rects_overlap(kept_rects[i], kept_rects[j]):
                return True
    return False


def _centered_stacked_candidate(
    ordered_movable: Sequence[ArrangeWindowInput],
    pinned_inputs: Sequence[ArrangeWindowInput],
    unplaced_inputs: Sequence[ArrangeWindowInput],
    request: ArrangeRequest,
    usable_rect: Rect,
) -> LayoutCandidate | None:
    """构造“居中叠放”候选布局（任务 42）：

    - 主窗口按能力 A 最佳尺寸在可用工作区内水平+垂直居中；
    - 其余可移动窗口按各自最佳尺寸逐级错开 24–48 px 叠放在主窗口后面，露出边缘可点击；
    - 若 ``previous_rects`` 已是一组叠放布局，则保持已有窗口原位不动（M8 = 0 位移），
      仅将新增窗口按错开步长排入后景。
    """
    if len(ordered_movable) < 2 or usable_rect.width <= 0 or usable_rect.height <= 0:
        return None

    sizes: dict[int, tuple[int, int]] = {}
    slot_min_map: dict[int, tuple[int, int]] = {}
    for w in ordered_movable:
        opt = optimal_window_size(w, usable_rect)
        if opt is None:
            return None
        sizes[w.hwnd] = opt
        sys_min_w = w.window.min_size[0] if w.window.min_size is not None else 0
        sys_min_h = w.window.min_size[1] if w.window.min_size is not None else 0
        env = w.envelope
        slot_min_map[w.hwnd] = (
            max(1, env.min_size[0], sys_min_w, env.tiers[0].width if env.tiers else 1),
            max(1, env.min_size[1], sys_min_h, env.tiers[0].min_height if env.tiers else 1),
        )

    lead = ordered_movable[0]
    lead_w, lead_h = sizes[lead.hwnd]
    lead_area = lead_w * lead_h
    # 主角存在时，自由伸缩的后景伴随/参考窗口面积不超过主角面积（保持不低于硬最小高）
    if lead.role is WindowRole.PRIMARY:
        for w in ordered_movable[1:]:
            if w.role in (WindowRole.AMBIENT, WindowRole.EXCLUDED):
                continue
            wk, hk = sizes[w.hwnd]
            if wk * hk > lead_area and wk > 0:
                _, min_hk = slot_min_map[w.hwnd]
                capped_hk = max(min_hk, lead_area // wk)
                if capped_hk < hk:
                    sizes[w.hwnd] = (wk, capped_hk)
    step = stack_offset_px(lead.envelope.dpi)

    # 若 previous_rects 已处于合法叠放态，优先沿用已有窗口矩形以保证增删背景窗口时 M8 = 0
    prev = request.previous_rects
    use_prev_stack = _previous_rects_has_overlap(ordered_movable, prev) is True
    rects: dict[int, Rect] = {}
    if use_prev_stack and lead.hwnd in prev:
        prev_lead = prev[lead.hwnd]
        mw0, mh0 = slot_min_map[lead.hwnd]
        if (
            prev_lead.width >= mw0
            and prev_lead.height >= mh0
            and rect_contains(usable_rect, prev_lead)
        ):
            lead_rect = prev_lead
        else:
            use_prev_stack = False
            lead_rect = Rect(
                x=usable_rect.x + (usable_rect.width - lead_w) // 2,
                y=usable_rect.y + (usable_rect.height - lead_h) // 2,
                width=lead_w,
                height=lead_h,
            )
    else:
        use_prev_stack = False
        lead_rect = Rect(
            x=usable_rect.x + (usable_rect.width - lead_w) // 2,
            y=usable_rect.y + (usable_rect.height - lead_h) // 2,
            width=lead_w,
            height=lead_h,
        )

    rects[lead.hwnd] = lead_rect
    for idx, w in enumerate(ordered_movable[1:], start=1):
        mw, mh = slot_min_map[w.hwnd]
        if use_prev_stack and w.hwnd in prev:
            pr = prev[w.hwnd]
            if pr.width >= mw and pr.height >= mh and rect_contains(usable_rect, pr):
                rects[w.hwnd] = pr
                continue
        wk, hk = sizes[w.hwnd]
        rects[w.hwnd] = _stack_cascade_rect(lead_rect, idx, wk, hk, step, usable_rect)

    stack_group = tuple(w.hwnd for w in ordered_movable)
    stack_groups = (stack_group,)
    by_hwnd: dict[int, WindowPlacement] = {}
    for idx, w in enumerate(ordered_movable):
        r = rects[w.hwnd]
        if use_prev_stack and w.hwnd in prev and r == prev[w.hwnd]:
            reason = "沿用上次叠放位置"
        elif idx == 0:
            reason = "主角按最佳尺寸居中"
        else:
            reason = f"居中叠放（错开 {step}px 露边可点）"
        by_hwnd[w.hwnd] = WindowPlacement(
            hwnd=w.hwnd,
            app_id=w.app_id,
            rect=r,
            role=w.role,
            tier_index=_select_tier_index(w.envelope, r.width),
            stacked=True,
            unplaced=False,
            reason=reason,
        )

    for p_inp in pinned_inputs:
        by_hwnd[p_inp.hwnd] = WindowPlacement(
            hwnd=p_inp.hwnd,
            app_id=p_inp.app_id,
            rect=p_inp.current_rect,
            role=p_inp.role,
            tier_index=_select_tier_index(p_inp.envelope, p_inp.current_rect.width),
            stacked=False,
            unplaced=False,
            reason="已锁定原位",
        )

    for u_inp in unplaced_inputs:
        by_hwnd[u_inp.hwnd] = WindowPlacement(
            hwnd=u_inp.hwnd,
            app_id=u_inp.app_id,
            rect=u_inp.current_rect,
            role=u_inp.role,
            tier_index=-1,
            stacked=False,
            unplaced=True,
            reason="空间不足，保持原位不参与排布",
        )

    win_map = {w.hwnd: w for w in request.windows}
    placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
    if _has_hard_violation(
        placements,
        win_map,
        slot_min_map,
        request.work_area,
        request.obstacles,
        stack_groups,
    ):
        return None

    total_cost, breakdown = evaluate_candidate(placements, request, effective_area=usable_rect)
    sig = f"stacked_center({','.join(w.role.value for w in ordered_movable)})"
    explanation = (
        f"居中叠放布局；主角 {lead.app_id} 位于居中（{lead_rect.width}×{lead_rect.height}），"
        f"其余 {len(ordered_movable) - 1} 个窗口错开 {step}px 叠放在后并露边可点（松弛 0 级）。"
    )
    return LayoutCandidate(
        placements=placements,
        total_cost=total_cost,
        cost_breakdown=breakdown,
        relaxation_level=0,
        structure_signature=sig,
        explanation=explanation,
        stack_groups=stack_groups,
    )


def solve(request: ArrangeRequest) -> ArrangePlan:
    """根据排布请求求解多样化、确定性的候选布局方案。

    Args:
        request: 包含工作区、待排布窗口、包络、障碍物与权重的纯数据请求。

    Returns:
        按总代价升序排列且结构签名互异的 ``ArrangePlan``。
    """
    summary = (
        f"windows={len(request.windows)}, obstacles={len(request.obstacles)}, "
        f"strategy={request.slack_strategy.value}"
    )
    if not request.windows or request.max_candidates <= 0:
        return ArrangePlan(candidates=(), request_summary=summary)

    eff_margin = max(0, request.margin)
    eff_gap = max(0, request.gap)

    pinned_inputs = [w for w in request.windows if w.pinned]
    movable_raw = [w for w in request.windows if not w.pinned]

    all_obstacles = (*request.obstacles, *(w.current_rect for w in pinned_inputs))
    if all_obstacles:
        usable_rect = largest_free_rect(request.work_area, all_obstacles, margin=eff_margin)
    else:
        usable_rect = inset_rect(request.work_area, eff_margin)

    # 所有窗口均被锁定时直接返回原位方案
    if not movable_raw:
        placements = tuple(
            WindowPlacement(
                hwnd=w.hwnd,
                app_id=w.app_id,
                rect=w.current_rect,
                role=w.role,
                tier_index=_select_tier_index(w.envelope, w.current_rect.width),
                stacked=False,
                unplaced=False,
                reason="已锁定原位",
            )
            for w in request.windows
        )
        total_cost, breakdown = evaluate_candidate(placements, request, effective_area=usable_rect)
        cand = LayoutCandidate(
            placements=placements,
            total_cost=total_cost,
            cost_breakdown=breakdown,
            relaxation_level=0,
            structure_signature="pinned",
            explanation="所有窗口均已锁定位置，保持原位（松弛 0 级）。",
        )
        return ArrangePlan(candidates=(cand,), request_summary=summary)

    # 按权重降序、角色优先级、app_id 字典序、hwnd 确定性排序
    ordered_movable = sorted(
        movable_raw,
        key=lambda w: (-w.weight, _ROLE_SORT_ORDER.get(w.role, 9), w.app_id, w.hwnd),
    )

    stacked_cand: LayoutCandidate | None = None
    if (
        request.layout_mode is not LayoutMode.TILED
        and request.slack_strategy is not SlackStrategy.FILL
        and len(ordered_movable) >= 2
        and usable_rect.width > 0
        and usable_rect.height > 0
    ):
        stacked_cand = _centered_stacked_candidate(
            ordered_movable,
            pinned_inputs,
            (),
            request,
            usable_rect,
        )

    # 先尝试 0 -> 1 -> 2 级松弛（全员放置）
    if usable_rect.width > 0 and usable_rect.height > 0:
        candidates = _attempt_up_to_level2(
            ordered_movable,
            pinned_inputs,
            (),
            request,
            usable_rect,
            all_obstacles,
            eff_gap,
        )
        if stacked_cand is not None:
            max_k = max(1, request.max_candidates)
            if request.layout_mode is LayoutMode.STACKED:
                merged = [stacked_cand, *candidates][:max_k]
                return ArrangePlan(candidates=tuple(merged), request_summary=summary)
            # LayoutMode.AUTO：若 previous_rects 已处于平铺会话，增量候选凭低 stability 代价排第 1；
            # 否则按含 overlap 权重的总代价统一排序，并在 max_k >= 2 时保留两种模式供切换学习。
            combined = sorted(
                [stacked_cand, *candidates],
                key=lambda c: (round(c.total_cost, 12), c.structure_signature),
            )
            top = combined[:max_k]
            if max_k >= 2 and candidates and stacked_cand not in top:
                top = sorted(
                    [*top[: max_k - 1], stacked_cand],
                    key=lambda c: (round(c.total_cost, 12), c.structure_signature),
                )
            return ArrangePlan(candidates=tuple(top), request_summary=summary)
        if candidates:
            return ArrangePlan(candidates=tuple(candidates), request_summary=summary)

    # 第 3 级松弛：先剥离单独放进可用区都超限的窗口，再从最低权重起逐个标记为 unplaced
    individually_fit: list[ArrangeWindowInput] = []
    individually_unfit: list[ArrangeWindowInput] = []
    for w in ordered_movable:
        probe = _build_single_slot(w, usable_rect, soft_relax=True)
        if probe.curve:
            individually_fit.append(w)
        else:
            individually_unfit.append(w)

    if individually_fit and usable_rect.width > 0 and usable_rect.height > 0:
        start_drop = 0 if individually_unfit else 1
        for drop_k in range(start_drop, len(individually_fit)):
            kept = individually_fit[: len(individually_fit) - drop_k]
            dropped = [*individually_fit[len(individually_fit) - drop_k :], *individually_unfit]
            cands_l3 = _attempt_up_to_level2(
                kept,
                pinned_inputs,
                dropped,
                request,
                usable_rect,
                all_obstacles,
                eff_gap,
                force_min_level=3,
            )
            if cands_l3:
                return ArrangePlan(candidates=tuple(cands_l3), request_summary=summary)

    # 极端兜底：可用区连单个窗口都放不下时，所有可移动窗口均保持原位标记为 unplaced=True
    by_hwnd: dict[int, WindowPlacement] = {}
    for p_inp in pinned_inputs:
        by_hwnd[p_inp.hwnd] = WindowPlacement(
            hwnd=p_inp.hwnd,
            app_id=p_inp.app_id,
            rect=p_inp.current_rect,
            role=p_inp.role,
            tier_index=_select_tier_index(p_inp.envelope, p_inp.current_rect.width),
            stacked=False,
            unplaced=False,
            reason="已锁定原位",
        )
    for u_inp in ordered_movable:
        by_hwnd[u_inp.hwnd] = WindowPlacement(
            hwnd=u_inp.hwnd,
            app_id=u_inp.app_id,
            rect=u_inp.current_rect,
            role=u_inp.role,
            tier_index=-1,
            stacked=False,
            unplaced=True,
            reason="空间不足，保持原位不参与排布",
        )
    fallback_placements = tuple(by_hwnd[w.hwnd] for w in request.windows)
    total_cost, breakdown = evaluate_candidate(
        fallback_placements, request, effective_area=usable_rect
    )
    fallback_cand = LayoutCandidate(
        placements=fallback_placements,
        total_cost=total_cost,
        cost_breakdown=breakdown,
        relaxation_level=3,
        structure_signature="unplaced",
        explanation=_build_explanation(None, (), fallback_placements, usable_rect, 3, ()),
    )
    return ArrangePlan(candidates=(fallback_cand,), request_summary=summary)
