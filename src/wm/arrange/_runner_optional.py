"""排布管线的可选学习、视觉模型与截图入口。"""

from __future__ import annotations

import logging
from collections.abc import Callable, Mapping, Sequence
from dataclasses import replace
from typing import Any

from wm.classify import (
    WindowClassifier,
    is_local_only_process,
)
from wm.settings import Settings
from wm.types import (
    ArrangeWeights,
    LayoutCandidate,
    PrivacyLevel,
    Rect,
    WindowInfo,
    WindowTraits,
)

logger = logging.getLogger("wm.arrange.runner")


class NullLearner:
    """无 ``wm.learn`` 或学习关闭时的空实现，满足 ``LearnerSlot`` 协议。"""

    def get_weights(self) -> ArrangeWeights:
        return ArrangeWeights()

    def get_associations(self, app_ids: Sequence[str]) -> dict[tuple[str, str], float]:
        del app_ids
        return {}

    def get_preferred_sides(self, app_ids: Sequence[str]) -> dict[str, str]:
        del app_ids
        return {}

    def get_scene_rects(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
    ) -> dict[str, Rect]:
        del app_ids, work_area, dpi
        return {}

    def record_choice(self, chosen: LayoutCandidate, skipped: Sequence[LayoutCandidate]) -> None:
        del chosen, skipped

    def record_scene(
        self,
        app_ids: Sequence[str],
        work_area: Rect,
        dpi: int,
        rects: Mapping[str, Rect],
    ) -> None:
        del app_ids, work_area, dpi, rects

    def record_side(self, app_id: str, side: str) -> None:
        del app_id, side

    def close(self) -> None:
        pass


class _VlmAssistedClassifier:
    """结合 ``WindowClassifier`` 与可选 ``VlmLabeler`` 的分类包装器。

    隐私硬闸门：任何匹配内置 ``LOCAL_ONLY`` 或用户配置 ``local_only_apps`` 的窗口
    都强制标记 ``PrivacyLevel.LOCAL_ONLY``，绝不触发截图与 VLM 调用。
    """

    def __init__(
        self,
        classifier: WindowClassifier,
        *,
        vlm_labeler: Any | None = None,
        vlm_enabled: bool = False,
        capture_fn: Callable[[int], Any] | None = None,
        local_only_apps: Sequence[str] = (),
    ) -> None:
        self._classifier = classifier
        self._vlm_labeler = vlm_labeler
        self._vlm_enabled = vlm_enabled
        self._capture_fn = capture_fn
        self._local_only = frozenset(p.strip().lower() for p in local_only_apps if p.strip())

    def classify(self, window: WindowInfo) -> WindowTraits:
        proc = window.process_name.strip().lower()
        base = self._classifier.classify(window)
        is_private = (
            base.privacy is PrivacyLevel.LOCAL_ONLY
            or is_local_only_process(proc)
            or proc in self._local_only
        )
        if is_private:
            if base.privacy is not PrivacyLevel.LOCAL_ONLY:
                return replace(base, privacy=PrivacyLevel.LOCAL_ONLY)
            return base

        # 仅在规则未命中（fallback）且开启 VLM 时尝试截图打标签
        if (
            self._vlm_enabled
            and self._vlm_labeler is not None
            and self._capture_fn is not None
            and base.source == "fallback"
        ):
            try:
                image = self._capture_fn(window.hwnd)
                if image is not None:
                    layout_sig = f"{window.rect.width}x{window.rect.height}@{window.monitor.dpi}"
                    labeled = self._vlm_labeler.label(window, image, layout_sig)
                    if isinstance(labeled, WindowTraits):
                        return labeled
            except Exception:
                logger.exception("VLM 辅助打标签失败，退回规则兜底 (hwnd=0x%X)", window.hwnd)

        return base


def _try_create_vlm_labeler(settings: Settings) -> Any | None:
    """延迟导入 ``wm.vlm``；未安装或不可用时返回 ``None``。"""
    if not settings.vlm_enabled:
        return None
    try:
        from wm.vlm import VlmConfig, VlmLabeler
    except ImportError:
        logger.info("wm.vlm 未安装，跳过 VLM 打标签")
        return None
    try:
        cfg = VlmConfig(allow_cloud=settings.vlm_allow_cloud)
        return VlmLabeler(cfg)
    except Exception:
        logger.exception("初始化 VlmLabeler 失败，退回纯规则分类")
        return None


def _try_create_learner() -> Any:
    """延迟导入 ``wm.learn``；不可用时退回 ``NullLearner``。"""
    try:
        from wm.learn import Learner
    except ImportError:
        logger.info("wm.learn 未安装，退回 NullLearner")
        return NullLearner()
    try:
        return Learner()
    except Exception:
        logger.exception("初始化 Learner 失败，退回 NullLearner")
        return NullLearner()


def _try_capture_window(hwnd: int) -> Any | None:
    """延迟导入 ``wm.capture`` 截取单个窗口；失败返回 ``None``。"""
    try:
        from wm.capture import capture_window
    except ImportError:
        return None
    try:
        return capture_window(hwnd)
    except Exception:
        logger.debug("窗口截图失败 (hwnd=0x%X)，跳过 VLM", hwnd)
        return None
