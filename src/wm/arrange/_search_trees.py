"""穷举与束搜索：生成可行的切分树结构及其形状曲线。"""

from __future__ import annotations

import math
from collections.abc import Sequence

from wm.arrange._search_allocate import (
    _allocate_partial_tree,
    _gather_node_stats,
    _NodeStats,
)
from wm.arrange._search_scoring import _fast_score_tuples
from wm.arrange._search_slots import (
    ParetoCurve,
    TreeNode,
    _merge_lr,
    _merge_tb,
    _SlotSpec,
)
from wm.types import (
    ArrangeRequest,
    Rect,
    SlackStrategy,
    WindowRole,
)

_BEAM_WIDTH = 64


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
