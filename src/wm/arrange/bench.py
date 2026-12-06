"""能力 B 离线基准测试、场景语料加载器与纯 Python SVG 布局图导出器。

支持以 ``python -m wm.arrange.bench`` 方式一键运行全部或指定 JSON 场景，
统计方案 §12 定义的 M1–M10 指标，输出 Markdown 指标表并为每个场景生成 SVG 布局图。
本模块严格保持纯 Python，不依赖任何 Windows API 或 PySide6。
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, replace
from pathlib import Path
from typing import Any
from xml.sax.saxutils import escape

from wm.arrange.geom import inset_rect
from wm.arrange.metrics import (
    BenchmarkReport,
    ScenarioMetrics,
    ScenarioReport,
    aggregate_reports,
    evaluate_plan,
    irrelevant_change_displacement,
    percentile,
)
from wm.arrange.search import solve as default_solve
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWeights,
    ArrangeWindowInput,
    ContentShape,
    EnvelopeSource,
    HeightRule,
    InteractionMode,
    LayoutCandidate,
    LayoutMode,
    MonitorInfo,
    PrivacyLevel,
    Rect,
    SizeEnvelope,
    SizeTier,
    SlackStrategy,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

SolverFn = Callable[[ArrangeRequest], ArrangePlan]

DEFAULT_SCENARIOS_DIR = Path(__file__).resolve().parent / "scenarios"

# 角色配色方案：(边框色, 填充色, 标题文字色)
_ROLE_COLORS: dict[WindowRole, tuple[str, str, str]] = {
    WindowRole.PRIMARY: ("#2563EB", "#DBEAFE", "#1E3A8A"),
    WindowRole.COMPANION: ("#059669", "#D1FAE5", "#064E3B"),
    WindowRole.REFERENCE: ("#D97706", "#FEF3C7", "#78350F"),
    WindowRole.AMBIENT: ("#6B7280", "#E5E7EB", "#1F2937"),
    WindowRole.EXCLUDED: ("#DC2626", "#FEE2E2", "#7F1D1D"),
}


@dataclass(frozen=True)
class ScenarioExpectations:
    """场景期望断言元信息，用于基准回归校验。"""

    max_hard_violations: int = 0
    expected_relaxation_level: int | None = None
    min_preferred_tier_rate: float | None = None
    min_space_utilization: float | None = None
    min_free_space_continuity: float | None = None
    min_primary_area_share: float | None = None
    max_aspect_deviation: float | None = None
    min_edge_alignment_rate: float | None = None
    max_stability_shift_px: float | None = None
    max_p95_solve_ms: float | None = None
    notes: str = ""


@dataclass(frozen=True)
class ScenarioSequenceInfo:
    """稳定性序列（M8）配对元信息。"""

    group: str
    step: int
    ignored_hwnds: tuple[int, ...] = ()


@dataclass(frozen=True)
class ScenarioSpec:
    """从 JSON 语料反序列化得到的完整基准场景。"""

    name: str
    title: str
    description: str
    tags: tuple[str, ...]
    request: ArrangeRequest
    expectations: ScenarioExpectations = ScenarioExpectations()
    sequence: ScenarioSequenceInfo | None = None


def _parse_rect(data: Mapping[str, Any]) -> Rect:
    """将 JSON 字典解析为 ``Rect``。"""
    return Rect(
        x=int(data["x"]),
        y=int(data["y"]),
        width=int(data["width"]),
        height=int(data["height"]),
    )


def _parse_size_pair(data: Sequence[Any], default: tuple[int, int] = (320, 240)) -> tuple[int, int]:
    """将两元素数组解析为 ``(width, height)`` 整数元组。"""
    if len(data) != 2:
        return default
    return (int(data[0]), int(data[1]))


def _parse_window_input(
    raw: Mapping[str, Any],
    monitor: MonitorInfo,
) -> ArrangeWindowInput:
    """将 JSON 中的单个窗口条目反序列化为 ``ArrangeWindowInput``。"""
    current_rect = _parse_rect(raw["current_rect"])
    raw_min = raw.get("min_size")
    min_size = _parse_size_pair(raw_min) if isinstance(raw_min, list) else None

    window = WindowInfo(
        hwnd=int(raw["hwnd"]),
        process_name=str(raw["process_name"]),
        class_name=str(raw.get("class_name", "")),
        title=str(raw.get("title", "")),
        rect=current_rect,
        monitor=monitor,
        min_size=min_size,
    )

    raw_traits = raw["traits"]
    traits = WindowTraits(
        role_hint=WindowRole(str(raw_traits["role_hint"])),
        shape=ContentShape(str(raw_traits["shape"])),
        interaction=InteractionMode(str(raw_traits["interaction"])),
        privacy=PrivacyLevel(str(raw_traits.get("privacy", "normal"))),
        confidence=float(raw_traits.get("confidence", 1.0)),
        source=str(raw_traits.get("source", "rule")),
        pane_count=int(raw_traits.get("pane_count", 1)),
    )

    raw_env = raw["envelope"]
    tiers = tuple(
        SizeTier(
            width=int(t["width"]),
            min_height=int(t["min_height"]),
            max_height=int(t["max_height"]),
            label=str(t.get("label", "")),
            quality=float(t.get("quality", 1.0)),
        )
        for t in raw_env["tiers"]
    )
    env_min_raw = raw_env.get("min_size")
    env_min = _parse_size_pair(env_min_raw) if isinstance(env_min_raw, list) else (320, 240)
    sat_raw = raw_env.get("saturation_width")
    ar_raw = raw_env.get("aspect_ratio")
    envelope = SizeEnvelope(
        app_id=str(raw["app_id"]),
        tiers=tiers,
        height_rule=HeightRule(str(raw_env["height_rule"])),
        source=EnvelopeSource(str(raw_env["source"])),
        min_size=env_min,
        saturation_width=int(sat_raw) if sat_raw is not None else None,
        aspect_ratio=float(ar_raw) if ar_raw is not None else None,
        dpi=int(raw_env.get("dpi", monitor.dpi)),
        updated_at=float(raw_env.get("updated_at", 0.0)),
    )

    return ArrangeWindowInput(
        window=window,
        traits=traits,
        envelope=envelope,
        role=WindowRole(str(raw["role"])),
        weight=float(raw["weight"]),
        current_rect=current_rect,
        pinned=bool(raw.get("pinned", False)),
        recently_moved=bool(raw.get("recently_moved", False)),
    )


def _parse_expectations(raw: Mapping[str, Any] | None) -> ScenarioExpectations:
    """解析可选的场景期望断言配置。"""
    if not raw:
        return ScenarioExpectations()

    def _opt_float(key: str) -> float | None:
        val = raw.get(key)
        return float(val) if val is not None else None

    exp_relax = raw.get("expected_relaxation_level")
    return ScenarioExpectations(
        max_hard_violations=int(raw.get("max_hard_violations", 0)),
        expected_relaxation_level=int(exp_relax) if exp_relax is not None else None,
        min_preferred_tier_rate=_opt_float("min_preferred_tier_rate"),
        min_space_utilization=_opt_float("min_space_utilization"),
        min_free_space_continuity=_opt_float("min_free_space_continuity"),
        min_primary_area_share=_opt_float("min_primary_area_share"),
        max_aspect_deviation=_opt_float("max_aspect_deviation"),
        min_edge_alignment_rate=_opt_float("min_edge_alignment_rate"),
        max_stability_shift_px=_opt_float("max_stability_shift_px"),
        max_p95_solve_ms=_opt_float("max_p95_solve_ms"),
        notes=str(raw.get("notes", "")),
    )


def load_scenario(path: Path) -> ScenarioSpec:
    """从单个 JSON 文件加载并反序列化 ``ScenarioSpec``。"""
    data: dict[str, Any] = json.loads(path.read_text(encoding="utf-8"))
    work_area = _parse_rect(data["work_area"])
    dpi = int(data.get("dpi", 120))
    res_raw = data.get("resolution", [work_area.width, work_area.height])
    resolution = _parse_size_pair(res_raw, default=(work_area.width, work_area.height))
    monitor = MonitorInfo(handle=1, work_area=work_area, dpi=dpi, resolution=resolution)

    windows = tuple(_parse_window_input(w, monitor) for w in data["windows"])
    obstacles = tuple(_parse_rect(obs) for obs in data.get("obstacles", []))

    associations: dict[tuple[str, str], float] = {}
    for entry in data.get("associations", []):
        if isinstance(entry, list) and len(entry) == 3:
            associations[(str(entry[0]), str(entry[1]))] = float(entry[2])

    raw_weights = data.get("weights")
    weights = (
        ArrangeWeights.from_dict(raw_weights) if isinstance(raw_weights, dict) else ArrangeWeights()
    )

    previous_rects = {int(k): _parse_rect(v) for k, v in data.get("previous_rects", {}).items()}
    preferred_sides = {str(k): str(v) for k, v in data.get("preferred_sides", {}).items()}
    scene_rects = {str(k): _parse_rect(v) for k, v in data.get("scene_rects", {}).items()}
    layout_mode = LayoutMode(str(data.get("layout_mode", "auto")))

    request = ArrangeRequest(
        work_area=work_area,
        windows=windows,
        obstacles=obstacles,
        associations=associations,
        weights=weights,
        margin=int(data.get("margin", 8)),
        gap=int(data.get("gap", 8)),
        slack_strategy=SlackStrategy(str(data.get("slack_strategy", "compact_center"))),
        max_candidates=int(data.get("max_candidates", 3)),
        previous_rects=previous_rects,
        preferred_sides=preferred_sides,
        scene_rects=scene_rects,
        layout_mode=layout_mode,
    )

    seq_raw = data.get("sequence")
    sequence: ScenarioSequenceInfo | None = None
    if isinstance(seq_raw, dict):
        sequence = ScenarioSequenceInfo(
            group=str(seq_raw["group"]),
            step=int(seq_raw["step"]),
            ignored_hwnds=tuple(int(h) for h in seq_raw.get("ignored_hwnds", [])),
        )

    return ScenarioSpec(
        name=str(data.get("name", path.stem)),
        title=str(data.get("title", path.stem)),
        description=str(data.get("description", "")),
        tags=tuple(str(t) for t in data.get("tags", [])),
        request=request,
        expectations=_parse_expectations(data.get("expectations")),
        sequence=sequence,
    )


def load_scenarios(
    directory: Path | None = None,
    *,
    names: Sequence[str] | None = None,
) -> list[ScenarioSpec]:
    """加载目录下全部（或按名称过滤的）JSON 场景语料。

    Args:
        directory: 场景目录，默认使用内置 ``src/wm/arrange/scenarios/``。
        names: 可选的场景名过滤列表（精确匹配或子串匹配）。
    """
    target_dir = directory or DEFAULT_SCENARIOS_DIR
    files = sorted(target_dir.glob("*.json"))
    specs = [load_scenario(p) for p in files]
    if not names:
        return specs

    wanted = [n.strip().lower() for n in names if n.strip()]
    return [s for s in specs if any(w == s.name.lower() or w in s.name.lower() for w in wanted)]


def render_svg(
    request: ArrangeRequest,
    candidate: LayoutCandidate | None,
    *,
    title: str = "",
    metrics: ScenarioMetrics | None = None,
    scale: float = 0.4,
) -> str:
    """将排布请求与候选布局导出为直观的纯文本 SVG 布局图。

    图中展示工作区、外边距可用区、障碍物矩形、各窗口矩形、应用名、
    角色配色、档位标签、尺寸与松弛等级；当 ``candidate`` 为空时输出空状态提示图。
    """
    wa = request.work_area
    pad_x = 24
    header_h = 56
    footer_h = 34
    canvas_w = max(320, round(wa.width * scale))
    canvas_h = max(180, round(wa.height * scale))
    svg_w = canvas_w + pad_x * 2
    svg_h = header_h + canvas_h + footer_h

    def _sx(x: int) -> float:
        return pad_x + (x - wa.x) * scale

    def _sy(y: int) -> float:
        return header_h + (y - wa.y) * scale

    def _sw(w: int) -> float:
        return max(1.0, w * scale)

    def _sh(h: int) -> float:
        return max(1.0, h * scale)

    input_by_hwnd = {w.hwnd: w for w in request.windows}
    relax_str = f"L{candidate.relaxation_level}" if candidate is not None else "N/A"
    cost_str = f"{candidate.total_cost:.2f}" if candidate is not None else "-"
    header_title = title or "Arrange Layout"
    subtitle_parts = [
        f"WorkArea {wa.width}x{wa.height}",
        f"Slack={request.slack_strategy.value}",
        f"Relax={relax_str}",
        f"Cost={cost_str}",
    ]
    if metrics is not None:
        subtitle_parts.append(
            f"M1={metrics.hard_violations} "
            f"M2={metrics.preferred_tier_rate:.0%} "
            f"M3={metrics.space_utilization:.0%} "
            f"M4={metrics.free_space_continuity:.2f} "
            f"M7={metrics.edge_alignment_rate:.0%}"
        )

    lines: list[str] = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{svg_w}" height="{svg_h}" '
        f'viewBox="0 0 {svg_w} {svg_h}">',
        "  <style>",
        "    text { font-family: 'Segoe UI', 'Microsoft YaHei', sans-serif; }",
        "    .title { font-size: 16px; font-weight: 700; fill: #111827; }",
        "    .sub { font-size: 11px; fill: #4B5563; }",
        "    .win-app { font-size: 12px; font-weight: 700; }",
        "    .win-meta { font-size: 10px; fill: #374151; }",
        "    .legend { font-size: 10px; fill: #374151; }",
        "  </style>",
        f'  <rect x="0" y="0" width="{svg_w}" height="{svg_h}" fill="#F9FAFB" />',
        f'  <text x="{pad_x}" y="22" class="title">{escape(header_title)}</text>',
        f'  <text x="{pad_x}" y="42" class="sub">{escape(" | ".join(subtitle_parts))}</text>',
        # 工作区外框
        f'  <rect x="{pad_x}" y="{header_h}" width="{canvas_w}" height="{canvas_h}" '
        f'fill="#F3F4F6" stroke="#9CA3AF" stroke-width="1.5" />',
    ]

    # 绘制扣除 margin 后的可用区参考虚线框
    if request.margin > 0:
        inner = inset_rect(wa, request.margin)
        lines.append(
            f'  <rect x="{_sx(inner.x):.1f}" y="{_sy(inner.y):.1f}" '
            f'width="{_sw(inner.width):.1f}" height="{_sh(inner.height):.1f}" '
            f'fill="none" stroke="#CBD5E1" stroke-width="1" stroke-dasharray="4 4" />'
        )

    # 绘制障碍物
    for idx, obs in enumerate(request.obstacles):
        ox, oy, ow, oh = _sx(obs.x), _sy(obs.y), _sw(obs.width), _sh(obs.height)
        lines.append(
            f'  <rect x="{ox:.1f}" y="{oy:.1f}" width="{ow:.1f}" height="{oh:.1f}" '
            f'fill="#FECACA" fill-opacity="0.7" stroke="#DC2626" stroke-width="1.5" '
            f'stroke-dasharray="6 3" />'
        )
        lines.append(
            f'  <text x="{ox + 6:.1f}" y="{oy + 16:.1f}" class="win-meta" fill="#991B1B">'
            f"OBSTACLE #{idx + 1} ({obs.width}x{obs.height})</text>"
        )

    if candidate is None or not candidate.placements:
        cx = pad_x + canvas_w / 2.0
        cy = header_h + canvas_h / 2.0
        lines.append(
            f'  <text x="{cx:.1f}" y="{cy:.1f}" text-anchor="middle" '
            f'font-size="15" fill="#6B7280">No candidate produced</text>'
        )
    else:
        # 追踪相同矩形上的叠放计数，使叠放窗口标签纵向错开以免遮挡
        rect_stack_offset: dict[Rect, int] = {}
        for p in candidate.placements:
            stroke, fill, text_color = _ROLE_COLORS.get(p.role, ("#4B5563", "#E5E7EB", "#111827"))
            rx, ry, rw, rh = _sx(p.rect.x), _sy(p.rect.y), _sw(p.rect.width), _sh(p.rect.height)
            dash = ' stroke-dasharray="5 3"' if p.unplaced else ""
            opacity = "0.45" if p.unplaced else "0.85"

            lines.append(
                f'  <rect x="{rx:.1f}" y="{ry:.1f}" width="{rw:.1f}" height="{rh:.1f}" '
                f'rx="4" ry="4" fill="{fill}" fill-opacity="{opacity}" '
                f'stroke="{stroke}" stroke-width="2"{dash} />'
            )

            win_input = input_by_hwnd.get(p.hwnd)
            tier_label = f"T{p.tier_index}"
            if (
                win_input is not None
                and 0 <= p.tier_index < len(win_input.envelope.tiers)
                and win_input.envelope.tiers[p.tier_index].label
            ):
                tier_label = f"T{p.tier_index}:{win_input.envelope.tiers[p.tier_index].label}"

            flags: list[str] = []
            if win_input is not None and win_input.pinned:
                flags.append("PINNED")
            if p.stacked:
                flags.append("STACK")
            if p.unplaced:
                flags.append("UNPLACED")
            flag_suffix = f" [{' '.join(flags)}]" if flags else ""

            slot_idx = rect_stack_offset.get(p.rect, 0)
            rect_stack_offset[p.rect] = slot_idx + 1
            y_base = ry + 18 + slot_idx * 30

            lines.append(
                f'  <text x="{rx + 8:.1f}" y="{y_base:.1f}" class="win-app" '
                f'fill="{text_color}">{escape(p.app_id)}{escape(flag_suffix)}</text>'
            )
            meta_line = (
                f"{p.role.value.upper()} | {tier_label} | "
                f"{p.rect.width}x{p.rect.height} @ ({p.rect.x},{p.rect.y})"
            )
            lines.append(
                f'  <text x="{rx + 8:.1f}" y="{y_base + 14:.1f}" class="win-meta">'
                f"{escape(meta_line)}</text>"
            )

    # 底部角色图例
    legend_y = header_h + canvas_h + 22
    cursor_x = float(pad_x)
    for role in (
        WindowRole.PRIMARY,
        WindowRole.COMPANION,
        WindowRole.REFERENCE,
        WindowRole.AMBIENT,
        WindowRole.EXCLUDED,
    ):
        stroke, fill, _ = _ROLE_COLORS[role]
        lines.append(
            f'  <rect x="{cursor_x:.1f}" y="{legend_y - 10:.1f}" width="12" height="12" '
            f'rx="2" fill="{fill}" stroke="{stroke}" stroke-width="1.5" />'
        )
        lines.append(
            f'  <text x="{cursor_x + 17:.1f}" y="{legend_y:.1f}" class="legend">{role.value}</text>'
        )
        cursor_x += 92.0

    lines.append("</svg>")
    return "\n".join(lines) + "\n"


def _check_expectations(
    spec: ScenarioSpec,
    plan: ArrangePlan,
    metrics: ScenarioMetrics,
    p95_ms: float,
) -> tuple[bool, tuple[str, ...]]:
    """根据场景期望元信息校验评测结果，返回 ``(是否通过, 说明列表)``。"""
    if not plan.candidates:
        return False, ("无候选方案",)

    exp = spec.expectations
    cand = plan.candidates[0]
    notes: list[str] = []

    if metrics.hard_violations > exp.max_hard_violations:
        notes.append(f"M1={metrics.hard_violations} > {exp.max_hard_violations}")
    if (
        exp.expected_relaxation_level is not None
        and cand.relaxation_level != exp.expected_relaxation_level
    ):
        notes.append(f"Relax=L{cand.relaxation_level} != L{exp.expected_relaxation_level}")
    if (
        exp.min_preferred_tier_rate is not None
        and metrics.preferred_tier_rate < exp.min_preferred_tier_rate
    ):
        notes.append(f"M2={metrics.preferred_tier_rate:.2f} < {exp.min_preferred_tier_rate:.2f}")
    if (
        exp.min_space_utilization is not None
        and metrics.space_utilization < exp.min_space_utilization
    ):
        notes.append(f"M3={metrics.space_utilization:.2f} < {exp.min_space_utilization:.2f}")
    if (
        exp.min_free_space_continuity is not None
        and metrics.free_space_continuity < exp.min_free_space_continuity
    ):
        notes.append(
            f"M4={metrics.free_space_continuity:.2f} < {exp.min_free_space_continuity:.2f}"
        )
    if (
        exp.min_primary_area_share is not None
        and metrics.primary_area_share < exp.min_primary_area_share
    ):
        notes.append(f"M5={metrics.primary_area_share:.2f} < {exp.min_primary_area_share:.2f}")
    if exp.max_aspect_deviation is not None and metrics.aspect_deviation > exp.max_aspect_deviation:
        notes.append(f"M6={metrics.aspect_deviation:.3f} > {exp.max_aspect_deviation:.3f}")
    if (
        exp.min_edge_alignment_rate is not None
        and metrics.edge_alignment_rate < exp.min_edge_alignment_rate
    ):
        notes.append(f"M7={metrics.edge_alignment_rate:.2f} < {exp.min_edge_alignment_rate:.2f}")
    if (
        exp.max_stability_shift_px is not None
        and metrics.stability_shift_px > exp.max_stability_shift_px
    ):
        notes.append(f"M8={metrics.stability_shift_px:.1f}px > {exp.max_stability_shift_px:.1f}px")
    if exp.max_p95_solve_ms is not None and p95_ms > exp.max_p95_solve_ms:
        notes.append(f"M10={p95_ms:.1f}ms > {exp.max_p95_solve_ms:.1f}ms")

    return len(notes) == 0, tuple(notes)


def run_benchmark(
    scenarios: Sequence[ScenarioSpec],
    *,
    solver: SolverFn | None = None,
    determinism_runs: int = 5,
    out_dir: Path | None = None,
) -> BenchmarkReport:
    """运行所有场景的基准测试，计算 M1–M10 指标并可选导出 SVG 与 Markdown 报告。"""
    solve_fn = solver or default_solve
    runs = max(1, determinism_runs)

    if out_dir is not None:
        out_dir.mkdir(parents=True, exist_ok=True)

    raw_plans: dict[str, ArrangePlan] = {}
    raw_metrics: dict[str, ScenarioMetrics] = {}
    raw_det: dict[str, bool] = {}
    raw_p95: dict[str, float] = {}

    for spec in scenarios:
        timings_ms: list[float] = []
        first_plan: ArrangePlan | None = None
        deterministic = True

        for _ in range(runs):
            t0 = time.perf_counter()
            plan = solve_fn(spec.request)
            elapsed_ms = (time.perf_counter() - t0) * 1000.0
            timings_ms.append(elapsed_ms)
            if first_plan is None:
                first_plan = plan
            elif plan != first_plan:
                deterministic = False

        assert first_plan is not None
        p95_ms = percentile(timings_ms, 95.0)
        metrics = evaluate_plan(spec.request, first_plan, solve_ms=p95_ms)
        raw_plans[spec.name] = first_plan
        raw_metrics[spec.name] = metrics
        raw_det[spec.name] = deterministic
        raw_p95[spec.name] = p95_ms

    # 对带有稳定性序列标记的场景自动配对计算 M8 无关变化位移
    seq_groups: dict[str, list[ScenarioSpec]] = {}
    for spec in scenarios:
        if spec.sequence is not None:
            seq_groups.setdefault(spec.sequence.group, []).append(spec)

    seq_shifts: list[float] = []
    for group_specs in seq_groups.values():
        ordered = sorted(group_specs, key=lambda s: s.sequence.step if s.sequence else 0)
        for prev_spec, cur_spec in zip(ordered, ordered[1:], strict=False):
            prev_plan = raw_plans[prev_spec.name]
            cur_plan = raw_plans[cur_spec.name]
            if not prev_plan.candidates or not cur_plan.candidates:
                continue
            ignored = cur_spec.sequence.ignored_hwnds if cur_spec.sequence else ()
            shift = irrelevant_change_displacement(
                prev_plan.candidates[0].placements,
                cur_plan.candidates[0].placements,
                ignored_hwnds=ignored,
            )
            seq_shifts.append(shift)
            raw_metrics[cur_spec.name] = replace(
                raw_metrics[cur_spec.name],
                stability_shift_px=shift,
            )

    reports: list[ScenarioReport] = []
    for spec in scenarios:
        plan = raw_plans[spec.name]
        metrics = raw_metrics[spec.name]
        p95_ms = raw_p95[spec.name]
        passed, notes = _check_expectations(spec, plan, metrics, p95_ms)
        cand = plan.candidates[0] if plan.candidates else None

        reports.append(
            ScenarioReport(
                name=spec.name,
                title=spec.title,
                window_count=len(spec.request.windows),
                candidate_count=len(plan.candidates),
                relaxation_level=cand.relaxation_level if cand is not None else None,
                metrics=metrics,
                deterministic=raw_det[spec.name],
                p95_solve_ms=p95_ms,
                passed_expectations=passed,
                expectation_notes=notes,
            )
        )

        if out_dir is not None:
            svg_text = render_svg(
                spec.request,
                cand,
                title=f"{spec.name} — {spec.title}",
                metrics=metrics,
            )
            (out_dir / f"{spec.name}.svg").write_text(svg_text, encoding="utf-8")

    overall_m8 = sum(seq_shifts) / len(seq_shifts) if seq_shifts else None
    summary = aggregate_reports(reports, stability_shift_px=overall_m8)

    if out_dir is not None:
        (out_dir / "report.md").write_text(
            format_markdown_table(summary),
            encoding="utf-8",
        )
    return summary


def format_markdown_table(report: BenchmarkReport) -> str:
    """将 ``BenchmarkReport`` 格式化为对齐的 Markdown 指标表。"""
    header = (
        "| Scenario | Win | Cand | Relax | M1 Viol | M2 Pref | M3 Util | "
        "M4 Cont | M5 Prim | M6 Asp | M7 Align | M8 Shift | M9 Det | M10 p95(ms) | Status |"
    )
    sep = (
        "| --- | ---: | ---: | :---: | ---: | ---: | ---: | "
        "---: | ---: | ---: | ---: | ---: | :---: | ---: | --- |"
    )
    rows = [header, sep]

    for item in report.scenarios:
        m = item.metrics
        relax = f"L{item.relaxation_level}" if item.relaxation_level is not None else "-"
        det = "OK" if item.deterministic else "DIFF"
        status = "PASS" if item.passed_expectations else "; ".join(item.expectation_notes)
        rows.append(
            f"| {item.name} | {item.window_count} | {item.candidate_count} | {relax} | "
            f"{m.hard_violations} | {m.preferred_tier_rate:.0%} | {m.space_utilization:.0%} | "
            f"{m.free_space_continuity:.2f} | {m.primary_area_share:.0%} | "
            f"{m.aspect_deviation:.3f} | {m.edge_alignment_rate:.0%} | "
            f"{m.stability_shift_px:.1f}px | {det} | {item.p95_solve_ms:.2f} | {status} |"
        )

    m8_text = f"{report.stability_shift_px:.1f}px" if report.stability_shift_px is not None else "-"
    rows.append(
        f"| **SUMMARY ({report.solved_scenarios}/{report.total_scenarios})** | - | - | - | "
        f"**{report.total_hard_violations}** | **{report.mean_preferred_tier_rate:.0%}** | "
        f"**{report.mean_space_utilization:.0%}** | **{report.mean_free_space_continuity:.2f}** | "
        f"**{report.mean_primary_area_share:.0%}** | **{report.mean_aspect_deviation:.3f}** | "
        f"**{report.mean_edge_alignment_rate:.0%}** | **{m8_text}** | "
        f"**{report.determinism_rate:.0%}** | **{report.p95_solve_ms:.2f}** | - |"
    )
    return "\n".join(rows) + "\n"


def _build_arg_parser() -> argparse.ArgumentParser:
    """构建 ``python -m wm.arrange.bench`` 命令行参数解析器。"""
    parser = argparse.ArgumentParser(
        prog="python -m wm.arrange.bench",
        description="能力 B 多窗口排布基准测试与 SVG 布局图导出工具",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=None,
        help="可选输出目录；指定后为每个场景生成 <name>.svg 与 report.md",
    )
    parser.add_argument(
        "--scenario",
        action="append",
        default=[],
        help="只运行指定场景名（可多次传参或使用逗号分隔，支持子串匹配）",
    )
    parser.add_argument(
        "--determinism-runs",
        type=int,
        default=5,
        help="每个场景重复求解次数，用于 M9 确定性与 M10 p95 延迟统计（默认 5）",
    )
    parser.add_argument(
        "--scenarios-dir",
        type=Path,
        default=None,
        help="自定义场景 JSON 目录（默认使用内置语料库）",
    )
    return parser


def main(
    argv: Sequence[str] | None = None,
    *,
    solver: SolverFn | None = None,
) -> int:
    """基准测试命令行入口。"""
    parser = _build_arg_parser()
    args = parser.parse_args(list(argv) if argv is not None else None)

    filter_names: list[str] = []
    for raw in args.scenario:
        filter_names.extend(part.strip() for part in str(raw).split(",") if part.strip())

    scenarios = load_scenarios(args.scenarios_dir, names=filter_names or None)
    if not scenarios:
        print("未找到匹配的场景语料。", file=sys.stderr)
        return 1

    report = run_benchmark(
        scenarios,
        solver=solver,
        determinism_runs=max(1, int(args.determinism_runs)),
        out_dir=args.out_dir,
    )
    print(format_markdown_table(report), end="")
    if args.out_dir is not None:
        print(f"SVG 与报告已输出到: {args.out_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
