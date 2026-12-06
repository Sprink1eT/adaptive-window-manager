"""设置面板的“后端”：把应用里的真实状态（热键、探测、缓存、自启）包装成 ``PanelBackend``。

单独成模块（不放进 ``wm.app``）有两个原因：``wm.app`` 很大；这里的逻辑能用假对象在
Linux 上直接单测。
"""

from __future__ import annotations

import logging
import os
import sys
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

from wm import autostart
from wm.settings import Settings, save_settings
from wm.status import HotkeyStatus, ProbeHistory, ProbeRecord, RuntimeStatus
from wm.store import ProfileStore, make_key
from wm.types import Profile, WindowInfo

logger = logging.getLogger(__name__)


def open_path(path: Path) -> None:
    """用系统默认程序打开文件或文件夹（Windows 的 ``os.startfile``）。"""
    if sys.platform != "win32":
        logger.info("非 Windows，忽略打开: %s", path)
        return
    try:
        os.startfile(path)  # type: ignore[attr-defined]  # noqa: S606
    except OSError:
        logger.exception("打开 %s 失败", path)


class AppPanelBackend:
    """``wm.status.PanelBackend`` 的真实实现（只在 Qt 主线程使用）。"""

    def __init__(
        self,
        *,
        store: ProfileStore,
        history: ProbeHistory,
        settings: Settings,
        db_path: str,
        log_path: Path,
        settings_path: Path | None,
        hotkey_status: Callable[[], list[HotkeyStatus]],
        is_paused: Callable[[], bool],
        is_probing: Callable[[], bool],
        set_paused: Callable[[bool], None],
        apply_settings: Callable[[Settings], list[str]],
        list_windows: Callable[[], list[WindowInfo]],
        start_reprobe: Callable[[WindowInfo], bool],
        get_learner: Callable[[], Any] | None = None,
        opener: Callable[[Path], None] = open_path,
        clock: Callable[[], float] = time.time,
    ) -> None:
        self._store = store
        self._history = history
        self._settings = settings
        self._db_path = db_path
        self._log_path = log_path
        self._settings_path = settings_path
        self._hotkey_status = hotkey_status
        self._is_paused = is_paused
        self._is_probing = is_probing
        self._set_paused = set_paused
        self._apply = apply_settings
        self._list_windows = list_windows
        self._start_reprobe = start_reprobe
        self._get_learner = get_learner
        self._opener = opener
        self._started_at = clock()
        self._clock = clock

    def runtime_status(self) -> RuntimeStatus:
        return RuntimeStatus(
            paused=self._is_paused(),
            probing=self._is_probing(),
            hotkeys=self._hotkey_status(),
            profile_count=len(self._store.list_all()),
            uptime_s=max(0.0, self._clock() - self._started_at),
            db_path=self._db_path,
            log_path=str(self._log_path),
            autostart_enabled=autostart.is_enabled(),
        )

    def recent_records(self) -> list[ProbeRecord]:
        return self._history.recent()

    def set_paused(self, paused: bool) -> None:
        self._set_paused(paused)

    def list_profiles(self) -> list[Profile]:
        return self._store.list_all()

    def delete_profile(self, profile: Profile) -> None:
        # 只删这一个来源，避免同键的手动/自动记录被一起删掉
        self._store.delete(profile.key, profile.source)

    def reprobe_profile(self, profile: Profile) -> bool:
        """找到当前已打开、缓存键相同的窗口并启动重新探测；找不到返回 ``False``。"""
        for win in self._list_windows():
            if make_key(win) == profile.key:
                return self._start_reprobe(win)
        return False

    def get_settings(self) -> Settings:
        return self._settings

    def apply_settings(self, settings: Settings) -> list[str]:
        settings = settings.validate()
        self._settings = settings
        try:
            save_settings(settings, self._settings_path)
        except OSError:
            logger.exception("保存设置文件失败")
        return self._apply(settings)

    def set_autostart(self, enabled: bool) -> bool:
        return autostart.set_enabled(enabled)

    def open_log(self) -> None:
        self._opener(self._log_path)

    def open_data_dir(self) -> None:
        self._opener(self._log_path.parent)

    # --- 偏好学习（LearningBackend） ---

    def _learner(self) -> Any:
        """真实学习器；``NullLearner`` 或未接入时抛错，窗口会显示失败提示而不是静默。"""
        learner = self._get_learner() if self._get_learner is not None else None
        if learner is None or not hasattr(learner, "recent_summary"):
            raise RuntimeError("学习器不可用")
        return learner

    def learning_summary(self) -> dict[str, Any]:
        summary: dict[str, Any] = self._learner().recent_summary()
        return summary

    def pause_learning(self, seconds: float) -> None:
        self._learner().pause(seconds)

    def clear_learning(self) -> None:
        self._learner().clear_all()

    def import_survey(self, path: str) -> int:
        return int(self._learner().import_survey_jsonl(path))
