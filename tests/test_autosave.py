from __future__ import annotations

from PySide6.QtCore import QObject, Signal

from wm.settings import Settings
from wm.ui.autosave import AutosaveController, SaveState


class Timer(QObject):
    timeout = Signal()

    def __init__(self) -> None:
        super().__init__()
        self.active = False
        self.interval = 0

    def setSingleShot(self, single: bool) -> None:
        assert single

    def setInterval(self, interval: int) -> None:
        self.interval = interval

    def start(self) -> None:
        self.active = True

    def stop(self) -> None:
        self.active = False

    def fire(self) -> None:
        assert self.active
        self.active = False
        self.timeout.emit()


def test_debounce_and_states() -> None:
    timer = Timer()
    writes = []
    controller = AutosaveController(Settings(), writes.append, timer=timer)
    states = []
    saved = []
    controller.state_changed.connect(states.append)
    controller.saved.connect(lambda: saved.append(True))
    controller.schedule("toast_timeout_s", 10)
    controller.schedule("toast_timeout_s", 12)
    controller.schedule("arrange_enabled", False)
    assert timer.interval == 400 and not writes
    timer.fire()
    assert len(writes) == 1 and writes[0].toast_timeout_s == 12
    assert not writes[0].arrange_enabled
    assert states == [SaveState.SAVING, SaveState.SAVED]
    assert saved == [True] and not controller.has_pending_or_failed
    assert controller.flush() and len(writes) == 1


def test_failure_rollback_retry_and_snapshot() -> None:
    timer = Timer()
    rollbacks = []
    failures = []
    attempts = []

    def commit(settings: Settings) -> bool:
        attempts.append(settings.toast_timeout_s)
        return len(attempts) > 1

    controller = AutosaveController(Settings(), commit, timer=timer, rollback=rollbacks.append)
    controller.failed.connect(failures.append)
    controller.schedule("toast_timeout_s", 15)
    assert not controller.flush()
    assert controller.state == SaveState.FAILED and failures
    assert controller.has_pending_or_failed and rollbacks[0].toast_timeout_s == 8
    assert controller.saved_settings.toast_timeout_s == 8
    assert controller.draft_settings.toast_timeout_s == 15
    assert controller.flush() and attempts == [15, 15]
    assert controller.saved_settings.toast_timeout_s == 15


def test_exception_and_stopped_timer() -> None:
    timer = Timer()

    def commit(settings: Settings) -> None:
        raise OSError("磁盘错误")

    controller = AutosaveController(Settings(), commit, timer=timer)
    failures = []
    controller.failed.connect(failures.append)
    controller.schedule_settings(Settings(toast_timeout_s=11))
    timer.fire()
    assert failures == ["磁盘错误"] and controller.has_pending_or_failed
    controller.schedule("toast_timeout_s", 12)
    controller.stop()
    assert not timer.active
    timer.timeout.emit()
    assert failures == ["磁盘错误"]


def test_reentrant_schedule_and_flush_do_not_lose_changes() -> None:
    timer = Timer()
    writes = []
    nested = []
    controller = None

    def commit(settings: Settings) -> None:
        writes.append(settings.toast_timeout_s)
        if len(writes) == 1:
            controller.schedule("toast_timeout_s", 12)
            nested.append(controller.flush())
            timer.timeout.emit()

    controller = AutosaveController(Settings(), commit, timer=timer)
    controller.schedule("toast_timeout_s", 11)
    assert controller.flush()
    assert nested == [False] and writes == [11, 12]
    assert controller.saved_settings.toast_timeout_s == 12
    assert not controller.has_pending_or_failed and controller.state == SaveState.SAVED


def test_rollback_failure_return_and_normalized_draft() -> None:
    timer = Timer()
    errors = []
    controller = AutosaveController(
        Settings(), lambda s: False, rollback=lambda s: ["fit"], timer=timer
    )
    controller.failed.connect(errors.append)
    controller.schedule("toast_timeout_s", 100)
    assert not controller.flush()
    assert "回滚失败" in errors[0] and "fit" in errors[0]
    assert controller.has_pending_or_failed
    controller._commit = lambda s: s.validate()
    assert controller.flush()
    assert (
        controller.saved_settings.toast_timeout_s == controller.draft_settings.toast_timeout_s == 60
    )


def test_stop_is_idempotent_and_queued_callback_is_inert() -> None:
    timer = Timer()
    writes = []
    controller = AutosaveController(Settings(), writes.append, timer=timer)
    controller.schedule("toast_timeout_s", 11)
    queued_callback = controller._on_timeout
    controller.stop()
    controller.stop()
    queued_callback()
    assert not writes and controller.has_pending_or_failed
    assert controller.flush() and len(writes) == 1


def test_reentrant_timeout_during_failed_commit_keeps_new_change_scheduled() -> None:
    timer = Timer()
    writes = []
    controller = None

    def commit(settings: Settings) -> bool:
        writes.append(settings.toast_timeout_s)
        if len(writes) == 1:
            controller.schedule("toast_timeout_s", 12)
            timer.fire()
            return False
        return True

    controller = AutosaveController(Settings(), commit, timer=timer)
    controller.schedule("toast_timeout_s", 11)
    assert not controller.flush()
    assert controller.has_pending_or_failed and timer.active
    timer.fire()
    assert writes == [11, 12] and not controller.has_pending_or_failed
