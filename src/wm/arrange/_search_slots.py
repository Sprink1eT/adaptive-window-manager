"""排布求解的窗口槽位、尺寸规则与形状曲线。"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from wm.arrange.cost import (
    harmonious_ratio,
    is_simultaneous_view_task,
    preferred_tier_index,
    target_aspect_ratio,
)
from wm.arrange.geom import clamp
from wm.types import (
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    LayoutMode,
    Rect,
    SizeEnvelope,
    WindowRole,
)

# 交替多叉切分树节点类型：叶子用槽位整数索引表示，内部节点为 ("LR" | "TB", children_tuple)
TreeNode = int | tuple[str, tuple["TreeNode", ...]]

# Stockmeyer 帕累托前沿：按 width 严格递增、min_height 严格递减排列的 (width, min_height) 元组
ParetoCurve = tuple[tuple[int, int], ...]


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
