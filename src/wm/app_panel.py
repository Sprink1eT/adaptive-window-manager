"""设置面板的“后端”：把应用里的真实状态（热键、探测、缓存、自启）包装成 ``PanelBackend``。

单独成模块（不放进 ``wm.app``）有两个原因：``wm.app`` 很大；这里的逻辑能用假对象在
Linux 上直接单测。
"""

from __future__ import annotations

import logging
import os
import sys
import time
from collections.abc import Callable, Collection, Mapping
from dataclasses import replace
from pathlib import Path
from typing import Any

from wm import autostart
from wm._hotkey_probe import (
    HotkeyProbe,
    candidate_combos,
    find_internal_conflict,
    parse_persistent_hotkey,
)
from wm.settings import DEFAULT_HOTKEYS, Settings, save_settings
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
        probe_combo_fn: Callable[[str, str | None, Mapping[str, str] | None], HotkeyProbe]
        | None = None,
        suggest_alternatives_fn: Callable[
            [str, int, str | None, Mapping[str, str] | None], list[str]
        ]
        | None = None,
        suspend_for_recording: Callable[[], None] | None = None,
        resume_after_recording: Callable[[], list[str]] | None = None,
        apply_transaction: Callable[[Settings, Callable[[], None]], list[str]] | None = None,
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
        self._apply_transaction = apply_transaction
        self._list_windows = list_windows
        self._start_reprobe = start_reprobe
        self._get_learner = get_learner
        self._probe_combo_fn = probe_combo_fn
        self._suggest_alternatives_fn = suggest_alternatives_fn
        self._suspend_for_recording_fn = suspend_for_recording
        self._resume_after_recording_fn = resume_after_recording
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
        if self._apply_transaction is not None:
            failed = self._apply_transaction(
                settings, lambda: save_settings(settings, self._settings_path)
            )
            if not failed:
                self._settings = settings
            return failed
        failed = self._apply(settings)
        if failed:
            return failed
        try:
            save_settings(settings, self._settings_path)
        except OSError as exc:
            logger.exception("保存设置文件失败")
            rollback_failed = self._apply(self._settings)
            if rollback_failed:
                raise RuntimeError(f"保存设置失败，热键回滚失败: {rollback_failed}") from exc
            raise
        self._settings = settings
        return []

    def describe_danger(self, action: Any) -> Any:
        from wm.ui.danger import describe

        learner = self._get_learner() if self._get_learner is not None else None
        return describe(
            action,
            settings=self._settings,
            settings_path=self._settings_path,
            store=self._store,
            learner=learner,
        )

    def execute_danger(self, action: Any) -> None:
        from wm.ui.danger import DangerAction, execute

        learner = self._get_learner() if self._get_learner is not None else None
        applied: Settings | None = None

        def apply_and_remember(settings: Settings) -> list[str]:
            nonlocal applied
            result = self._apply(settings)
            if not result:
                applied = settings
            return result

        try:
            execute(
                action,
                settings_path=self._settings_path,
                apply_settings=apply_and_remember,
                store=self._store,
                learner=learner,
            )
        finally:
            # 回滚同样会应用新对象；持有最后一次成功对象才能跟随边缘条变更。
            if applied is not None and action in (
                DangerAction.RESET_SETTINGS,
                DangerAction.CLEAR_ALL_DATA,
            ):
                self._settings = applied

    def privacy_inventory(self) -> list[Any]:
        from wm.privacy import inspect_stored_data

        base = (
            self._settings_path.parent if self._settings_path is not None else self._log_path.parent
        )
        return inspect_stored_data(
            settings_path=self._settings_path,
            profiles_db_path=Path(self._db_path),
            learn_db_path=base / "learn.db",
            log_path=self._log_path,
            debug_directory=base / "debug",
            survey_path=base / "survey" / "responses.jsonl",
            retention_days=self._settings.learning_retention_days,
        )

    def set_autostart(self, enabled: bool) -> bool:
        return autostart.set_enabled(enabled)

    def open_log(self) -> None:
        self._opener(self._log_path)

    def open_data_dir(self) -> None:
        self._opener(self._log_path.parent)

    # --- 快捷键探测 / 暂挂 / 重置（52a） ---

    def probe_combo(
        self,
        combo: str,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> HotkeyProbe:
        """探测组合键是否可用；未注入热键管理器时退化为仅校验格式与内部冲突。"""
        if self._probe_combo_fn is not None:
            return self._probe_combo_fn(combo, ignore, draft_hotkeys)
        parsed = parse_persistent_hotkey(combo)
        if parsed is None:
            return HotkeyProbe.INVALID
        draft = draft_hotkeys if draft_hotkeys is not None else self._settings.hotkeys
        if find_internal_conflict(
            parsed[0],
            parsed[1],
            ignore=ignore,
            active_entries={},
            suspended_entries={},
            draft_hotkeys=draft,
        ):
            return HotkeyProbe.INTERNAL
        return HotkeyProbe.OK

    def suggest_alternatives(
        self,
        combo: str,
        limit: int = 3,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> list[str]:
        """给出至多 ``limit`` 个就近、75% 键盘安全的可用替代组合。"""
        if self._suggest_alternatives_fn is not None:
            return self._suggest_alternatives_fn(combo, limit, ignore, draft_hotkeys)
        if limit <= 0:
            return []
        suggestions: list[str] = []
        for candidate in candidate_combos(combo):
            if (
                self.probe_combo(candidate, ignore=ignore, draft_hotkeys=draft_hotkeys)
                is HotkeyProbe.OK
            ):
                suggestions.append(candidate)
                if len(suggestions) >= limit:
                    break
        return suggestions

    def suspend_for_recording(self) -> None:
        """录制开始时暂挂持久热键。"""
        if self._suspend_for_recording_fn is not None:
            self._suspend_for_recording_fn()

    def resume_after_recording(self) -> list[str]:
        """录制结束后恢复持久热键，返回失败动作名列表。"""
        if self._resume_after_recording_fn is not None:
            return self._resume_after_recording_fn()
        return []

    def reset_hotkeys(self, names: Collection[str] | None = None) -> list[str]:
        """把指定或全部快捷键恢复到默认值，保存设置并重新注册。"""
        targets = (
            list(DEFAULT_HOTKEYS)
            if names is None
            else [name for name in names if name in DEFAULT_HOTKEYS]
        )
        if names is not None and not targets:
            return []
        updated = dict(self._settings.hotkeys)
        for name in targets:
            updated[name] = DEFAULT_HOTKEYS[name]
        return self.apply_settings(replace(self._settings, hotkeys=updated))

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
