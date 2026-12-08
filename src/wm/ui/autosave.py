"""设置自动保存、防抖和失败后的快照管理。"""

from __future__ import annotations

from collections.abc import Callable
from copy import deepcopy
from enum import Enum, auto
from typing import Any

from PySide6.QtCore import QObject, QTimer, Signal

from wm.settings import Settings


class SaveState(Enum):
    SAVED = auto()
    SAVING = auto()
    FAILED = auto()


class AutosaveController(QObject):
    """提交回调接收完整设置；返回 False 或非空失败列表表示失败。"""

    state_changed = Signal(SaveState)
    saved = Signal()
    failed = Signal(str)

    def __init__(
        self,
        settings: Settings,
        commit: Callable[[Settings], Any],
        *,
        rollback: Callable[[Settings], Any] | None = None,
        debounce_ms: int = 400,
        timer: QTimer | None = None,
        parent: QObject | None = None,
    ) -> None:
        super().__init__(parent)
        self._saved = deepcopy(settings)
        self._draft = deepcopy(settings)
        self._commit = commit
        self._rollback = rollback
        self._pending = False
        self._stopped = False
        self._committing = False
        self._generation = 0
        self.state = SaveState.SAVED
        self._timer = timer if timer is not None else QTimer(self)
        self._timer.setSingleShot(True)
        self._timer.setInterval(debounce_ms)
        self._timer.timeout.connect(self._on_timeout)

    @property
    def has_pending_or_failed(self) -> bool:
        return self._pending

    @property
    def saved_settings(self) -> Settings:
        return deepcopy(self._saved)

    @property
    def draft_settings(self) -> Settings:
        return deepcopy(self._draft)

    def schedule(self, key: str, value: Any) -> None:
        if not hasattr(self._draft, key):
            raise ValueError(f"未知设置项: {key}")
        draft = deepcopy(self._draft)
        setattr(draft, key, deepcopy(value))
        self.schedule_settings(draft)

    def schedule_settings(self, settings: Settings) -> None:
        if self._stopped:
            raise RuntimeError("自动保存控制器已停止")
        self._draft = deepcopy(settings)
        self._pending = True
        self._generation += 1
        self._timer.start()

    def _set_state(self, state: SaveState) -> None:
        if self.state != state:
            self.state = state
            self.state_changed.emit(state)

    def _on_timeout(self) -> None:
        # 已投递的 Qt 事件在 stop 后也可能到达。
        if not self._stopped:
            self.flush()

    @staticmethod
    def _check_result(result: Any, operation: str) -> None:
        if result is False or (isinstance(result, (list, tuple, set, frozenset)) and result):
            raise RuntimeError(f"{operation}失败: {result}")

    def _report_failure(self, exc: Exception) -> None:
        reason = str(exc) or type(exc).__name__
        if self._rollback is not None:
            try:
                self._check_result(self._rollback(deepcopy(self._saved)), "回滚")
            except Exception as rollback_exc:
                reason += f"；回滚失败: {rollback_exc}"
        self._set_state(SaveState.FAILED)
        self.failed.emit(reason)

    def flush(self) -> bool:
        if self._committing:
            return False
        self._timer.stop()
        if not self._pending:
            return True
        self._committing = True
        try:
            while self._pending:
                self._set_state(SaveState.SAVING)
                generation = self._generation
                candidate = deepcopy(self._draft)
                try:
                    self._check_result(self._commit(candidate), "保存")
                except Exception as exc:
                    self._report_failure(exc)
                    if generation != self._generation and not self._stopped:
                        self._timer.start()
                    return False
                self._saved = deepcopy(candidate)
                if generation == self._generation:
                    self._draft = deepcopy(candidate)
                    self._pending = False
                else:
                    self._timer.stop()
            self._set_state(SaveState.SAVED)
            if self._pending:
                # 状态信号的接收方也可能同步安排新变更。
                if not self._stopped:
                    self._timer.start()
                return False
            self.saved.emit()
            return not self._pending
        finally:
            self._committing = False

    def stop(self) -> None:
        """停止定时器；未提交草稿仍可通过 flush 保底保存。"""
        if self._stopped:
            return
        self._stopped = True
        self._timer.stop()
        self._timer.timeout.disconnect(self._on_timeout)
