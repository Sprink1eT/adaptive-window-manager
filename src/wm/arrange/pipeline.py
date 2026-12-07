"""多窗口自动排布空操作编排管线。

将分类器（classifier）、尺寸包络提供者（envelope_provider）、偏好学习器（learner）、
求解器（solver）与应用器（applier）通过可选插槽串联起来。
任意可选插槽缺失时都会优雅降级，确保在任务 31–38 尚未完成时端到端调用不报错。
"""

from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from typing import Protocol

from wm.arrange.apply import ApplyResult, apply_plan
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
    PrivacyLevel,
    Rect,
    SizeEnvelope,
    SizeTier,
    SlackStrategy,
    WindowInfo,
    WindowRole,
    WindowTraits,
)

# 方案 §7 定义的角色初始先验权重
_ROLE_PRIOR: dict[WindowRole, float] = {
    WindowRole.PRIMARY: 1.0,
    WindowRole.COMPANION: 0.7,
    WindowRole.REFERENCE: 0.45,
    WindowRole.AMBIENT: 0.2,
    WindowRole.EXCLUDED: 0.0,
}


class ClassifierSlot(Protocol):
    """窗口分类器插槽协议（由任务 32 / 33 实现）。"""

    def classify(self, window: WindowInfo) -> WindowTraits:
        """为单个窗口生成特征标签。"""
        ...


class EnvelopeProviderSlot(Protocol):
    """尺寸包络提供者插槽协议（由任务 31 实现）。"""

    def get_envelope(self, window: WindowInfo, traits: WindowTraits) -> SizeEnvelope:
        """为单个窗口返回尺寸包络。"""
        ...


class LearnerSlot(Protocol):
    """偏好学习层插槽协议（由任务 34 实现）。"""

    def get_weights(self) -> ArrangeWeights:
        """获取当前学习后的代价权重。"""
        ...

    def get_associations(self, app_ids: Sequence[str]) -> dict[tuple[str, str], float]:
        """获取应用对之间的切换关联度。"""
        ...

    def get_preferred_sides(self, app_ids: Sequence[str]) -> dict[str, str]:
        """获取各应用的偏好停靠侧边。"""
        ...

    def get_scene_rects(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
    ) -> dict[str, Rect]:
        """获取命中历史场景记忆时的参考矩形映射。"""
        ...


def _fallback_traits() -> WindowTraits:
    """无分类器时生成的兜底窗口特征。"""
    return WindowTraits(
        role_hint=WindowRole.REFERENCE,
        shape=ContentShape.UNKNOWN,
        interaction=InteractionMode.READING,
        privacy=PrivacyLevel.NORMAL,
        confidence=0.0,
        source="fallback",
    )


def _fallback_envelope(window: WindowInfo) -> SizeEnvelope:
    """无包络提供者时，以当前窗口尺寸构造 ``ESTIMATED`` 单档位包络。"""
    width = max(1, window.rect.width)
    height = max(1, window.rect.height)
    min_size = window.min_size if window.min_size is not None else (320, 240)
    app_id = window.process_name.lower() or f"hwnd:{window.hwnd}"
    return SizeEnvelope(
        app_id=app_id,
        tiers=(SizeTier(width=width, min_height=height, max_height=height, label="current"),),
        height_rule=HeightRule.FREE,
        source=EnvelopeSource.ESTIMATED,
        min_size=min_size,
        saturation_width=width,
        dpi=window.monitor.dpi,
    )


class ArrangePipeline:
    """多窗口自动排布的可插拔编排管线。

    所有外部依赖（分类、包络、学习、求解、应用）均为可选参数；
    未传入时自动退化为“兜底规则 + 估计包络 + 默认权重 + 骨架求解/应用”，
    保证管线随时可实例化、可调用、可测试。
    """

    def __init__(
        self,
        *,
        classifier: ClassifierSlot | None = None,
        envelope_provider: EnvelopeProviderSlot | None = None,
        learner: LearnerSlot | None = None,
        solver: Callable[[ArrangeRequest], ArrangePlan] | None = None,
        applier: Callable[[LayoutCandidate, ArrangeRequest | None], ApplyResult] | None = None,
    ) -> None:
        self._classifier = classifier
        self._envelope_provider = envelope_provider
        self._learner = learner
        self._solver: Callable[[ArrangeRequest], ArrangePlan] | None = solver
        self._applier = applier if applier is not None else apply_plan

    def _get_solver(self) -> Callable[[ArrangeRequest], ArrangePlan]:
        if self._solver is None:
            from wm.arrange.search import solve

            self._solver = solve
        return self._solver

    def build_request(
        self,
        windows: Sequence[WindowInfo],
        work_area: Rect,
        *,
        obstacles: Sequence[Rect] = (),
        margin: int = 8,
        gap: int = 8,
        slack_strategy: SlackStrategy = SlackStrategy.COMPACT_CENTER,
        layout_mode: LayoutMode = LayoutMode.AUTO,
        max_candidates: int = 3,
        previous_rects: Mapping[int, Rect] | None = None,
    ) -> ArrangeRequest:
        """收集并组装求解器所需的纯数据 ``ArrangeRequest``。

        标记为 ``WindowRole.EXCLUDED`` 的窗口会自动转入 ``obstacles``，不参与移动。
        """
        window_inputs: list[ArrangeWindowInput] = []
        merged_obstacles: list[Rect] = list(obstacles)

        for win in windows:
            traits = (
                self._classifier.classify(win)
                if self._classifier is not None
                else _fallback_traits()
            )
            if traits.role_hint is WindowRole.EXCLUDED:
                merged_obstacles.append(win.rect)
                continue

            envelope = (
                self._envelope_provider.get_envelope(win, traits)
                if self._envelope_provider is not None
                else _fallback_envelope(win)
            )
            role = traits.role_hint
            weight = _ROLE_PRIOR.get(role, 0.45)
            window_inputs.append(
                ArrangeWindowInput(
                    window=win,
                    traits=traits,
                    envelope=envelope,
                    role=role,
                    weight=weight,
                    current_rect=win.rect,
                )
            )

        app_ids = [item.app_id for item in window_inputs]
        dpi = windows[0].monitor.dpi if windows else 96

        if self._learner is not None:
            weights = self._learner.get_weights()
            associations = self._learner.get_associations(app_ids)
            preferred_sides = self._learner.get_preferred_sides(app_ids)
            scene_rects = self._learner.get_scene_rects(app_ids, work_area, dpi)
        else:
            weights = ArrangeWeights()
            associations = {}
            preferred_sides = {}
            scene_rects = {}

        return ArrangeRequest(
            work_area=work_area,
            windows=tuple(window_inputs),
            obstacles=tuple(merged_obstacles),
            associations=associations,
            weights=weights,
            margin=margin,
            gap=gap,
            slack_strategy=slack_strategy,
            max_candidates=max_candidates,
            previous_rects=dict(previous_rects) if previous_rects is not None else {},
            preferred_sides=preferred_sides,
            scene_rects=scene_rects,
            layout_mode=layout_mode,
        )

    def plan(
        self,
        windows: Sequence[WindowInfo],
        work_area: Rect,
        *,
        obstacles: Sequence[Rect] = (),
        margin: int = 8,
        gap: int = 8,
        slack_strategy: SlackStrategy = SlackStrategy.COMPACT_CENTER,
        layout_mode: LayoutMode = LayoutMode.AUTO,
        max_candidates: int = 3,
        previous_rects: Mapping[int, Rect] | None = None,
    ) -> ArrangePlan:
        """构建请求并调用求解器生成候选排布方案。"""
        request = self.build_request(
            windows,
            work_area,
            obstacles=obstacles,
            margin=margin,
            gap=gap,
            slack_strategy=slack_strategy,
            layout_mode=layout_mode,
            max_candidates=max_candidates,
            previous_rects=previous_rects,
        )
        return self._get_solver()(request)

    def apply(
        self,
        candidate: LayoutCandidate,
        request: ArrangeRequest | None = None,
    ) -> ApplyResult:
        """将单个候选布局方案交给应用器执行。"""
        return self._applier(candidate, request)

    def run(
        self,
        windows: Sequence[WindowInfo],
        work_area: Rect,
        *,
        auto_apply: bool = False,
        obstacles: Sequence[Rect] = (),
        margin: int = 8,
        gap: int = 8,
        slack_strategy: SlackStrategy = SlackStrategy.COMPACT_CENTER,
        layout_mode: LayoutMode = LayoutMode.AUTO,
        max_candidates: int = 3,
        previous_rects: Mapping[int, Rect] | None = None,
    ) -> tuple[ArrangePlan, ApplyResult | None]:
        """端到端运行一次排布流程。

        默认仅返回方案不触碰窗口；仅当 ``auto_apply=True`` 且存在候选方案时
        才会应用排名第一的候选方案。
        """
        request = self.build_request(
            windows,
            work_area,
            obstacles=obstacles,
            margin=margin,
            gap=gap,
            slack_strategy=slack_strategy,
            layout_mode=layout_mode,
            max_candidates=max_candidates,
            previous_rects=previous_rects,
        )
        arrange_plan = self._get_solver()(request)
        if auto_apply and arrange_plan.candidates:
            result = self._applier(arrange_plan.candidates[0], request)
            return arrange_plan, result
        return arrange_plan, None
