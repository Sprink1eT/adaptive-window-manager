"""任务 39：能力 B 集成（runner、最大化还原、隐私闸门、开关、端到端与设置页）单元测试。"""

from __future__ import annotations

import logging
import os
import sqlite3
import time
from pathlib import Path
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest
from PySide6.QtCore import QCoreApplication
from PySide6.QtWidgets import QApplication

from wm.app import AppController
from wm.arrange import apply as apply_mod
from wm.arrange.apply import ApplyResult
from wm.arrange.runner import (
    ArrangeRunner,
    NullLearner,
    RecentMoveTracker,
    collect_arrange_windows,
)
from wm.hotkey import HotkeyManager
from wm.settings import Settings, load_settings, save_settings
from wm.status import HotkeyStatus, ProbeRecord, RuntimeStatus
from wm.store import ProfileStore
from wm.tray import TrayController
from wm.types import (
    ArrangePlan,
    ArrangeRequest,
    ArrangeWeights,
    ContentShape,
    InteractionMode,
    LayoutCandidate,
    MonitorInfo,
    PrivacyLevel,
    Profile,
    Rect,
    WindowInfo,
    WindowRole,
    WindowTraits,
)
from wm.ui.settings_window import SettingsWindow
from wm.winapi import UndoStack

WORK_AREA = Rect(0, 0, 2560, 1392)
MON_1 = MonitorInfo(handle=1, work_area=WORK_AREA, dpi=144, resolution=(2560, 1440))
MON_2 = MonitorInfo(handle=2, work_area=Rect(2560, 0, 1920, 1040), dpi=96, resolution=(1920, 1080))


@pytest.fixture(scope="module")
def qapp() -> QApplication:
    existing = QApplication.instance()
    if isinstance(existing, QApplication):
        return existing
    return QApplication([])


@pytest.fixture(autouse=True)
def _fast_settle(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(apply_mod, "_SETTLE_INTERVAL_S", 0.0)


def _win(
    hwnd: int,
    process: str,
    rect: Rect,
    *,
    title: str = "Window",
    class_name: str = "Cls",
    monitor: MonitorInfo = MON_1,
) -> WindowInfo:
    return WindowInfo(
        hwnd=hwnd,
        process_name=process,
        class_name=class_name,
        title=title,
        rect=rect,
        monitor=monitor,
        min_size=None,
    )


class FakeBackend:
    """支持整组撤销的假窗口后端。"""

    def __init__(self, rects: dict[int, Rect]) -> None:
        self.rects = dict(rects)
        self.undo_stack: list[dict[int, Rect]] = []

    def get_window_rect(self, hwnd: int) -> Rect:
        return self.rects[hwnd]

    def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
        self.rects[hwnd] = rect
        return True

    def push_undo(self, hwnds: list[int]) -> None:
        self.undo_stack.append({h: self.rects[h] for h in hwnds})

    def pop_undo(self) -> bool:
        if not self.undo_stack:
            return False
        self.rects.update(self.undo_stack.pop())
        return True


class RecordingLearner:
    """记录反馈调用的假学习器。"""

    def __init__(self) -> None:
        self.choices: list[tuple[LayoutCandidate, list[LayoutCandidate]]] = []
        self.scenes: list[tuple[list[str], Rect, int, dict[str, Rect]]] = []
        self.sides: list[tuple[str, str]] = []

    def get_weights(self) -> ArrangeWeights:
        return ArrangeWeights()

    def get_associations(self, app_ids: list[str]) -> dict[tuple[str, str], float]:
        del app_ids
        return {}

    def get_preferred_sides(self, app_ids: list[str]) -> dict[str, str]:
        del app_ids
        return {}

    def get_scene_rects(self, app_ids: list[str], work_area: Rect, dpi: int) -> dict[str, Rect]:
        del app_ids, work_area, dpi
        return {}

    def record_choice(self, chosen: LayoutCandidate, skipped: list[LayoutCandidate]) -> None:
        self.choices.append((chosen, list(skipped)))

    def record_scene(
        self, app_ids: list[str], work_area: Rect, dpi: int, rects: dict[str, Rect]
    ) -> None:
        self.scenes.append((list(app_ids), work_area, dpi, dict(rects)))

    def record_side(self, app_id: str, side: str) -> None:
        self.sides.append((app_id, side))


# ---------------------------------------------------------------------------
# 1. 最大化窗口还原尺寸与窗口过滤
# ---------------------------------------------------------------------------


def test_maximized_window_uses_normal_rect_and_is_placed(qapp: QApplication) -> None:
    """最大化窗口必须先以还原后的普通态矩形建请求，否则兜底包络占满整屏会被求解器跳过。"""
    del qapp
    w_max = _win(1, "customapp.exe", WORK_AREA, title="最大化自定义应用")
    w_term = _win(
        2,
        "windowsterminal.exe",
        Rect(100, 100, 900, 700),
        class_name="CASCADIA_HOSTING_WINDOW_CLASS",
        title="Terminal",
    )
    normal_rect = Rect(80, 60, 1000, 800)

    desktop = collect_arrange_windows(
        [w_max, w_term],
        foreground_hwnd=1,
        is_maximized_fn=lambda h: h == 1,
        get_normal_rect_fn=lambda h: normal_rect if h == 1 else None,
    )
    assert desktop is not None
    assert desktop.maximized_hwnds == (1,)
    max_win = next(w for w in desktop.windows if w.hwnd == 1)
    assert max_win.rect == normal_rect

    runner = ArrangeRunner(
        settings_getter=Settings,
        list_windows_fn=lambda: [w_max, w_term],
        get_foreground_fn=lambda: w_max,
        is_minimized_fn=lambda _h: False,
        is_maximized_fn=lambda h: h == 1,
        is_topmost_fn=lambda _h: False,
        is_noactivate_fn=lambda _h: False,
        get_normal_rect_fn=lambda h: normal_rect if h == 1 else None,
        learner=NullLearner(),
    )
    ready = runner.plan_sync()
    assert ready is not None
    assert ready.plan.candidates
    cand = ready.plan.candidates[0]
    p1 = next(p for p in cand.placements if p.hwnd == 1)
    p2 = next(p for p in cand.placements if p.hwnd == 2)
    assert not p1.unplaced
    assert not p2.unplaced


def test_collect_filters_minimized_topmost_fullscreen_and_elevated() -> None:
    """验证最小化/置顶/不可激活/全屏/跨屏被过滤，提权窗口转为障碍物。"""
    w_ok = _win(1, "notepad.exe", Rect(100, 100, 800, 600))
    w_min = _win(2, "notepad.exe", Rect(100, 100, 800, 600))
    w_top = _win(3, "pip.exe", Rect(100, 100, 400, 300))
    w_noact = _win(4, "overlay.exe", Rect(100, 100, 300, 200))
    w_full = _win(5, "game.exe", Rect(0, 0, 2560, 1440))
    w_elev = _win(6, "admin.exe", Rect(1800, 100, 600, 500))
    w_other_mon = _win(7, "notepad.exe", Rect(2600, 100, 800, 600), monitor=MON_2)

    desktop = collect_arrange_windows(
        [w_ok, w_min, w_top, w_noact, w_full, w_elev, w_other_mon],
        foreground_hwnd=1,
        is_minimized_fn=lambda h: h == 2,
        is_topmost_fn=lambda h: h == 3,
        is_noactivate_fn=lambda h: h == 4,
        is_elevated_fn=lambda h: h == 6,
    )
    assert desktop is not None
    assert [w.hwnd for w in desktop.windows] == [1]
    assert desktop.obstacles == (w_elev.rect,)


# ---------------------------------------------------------------------------
# 2. 隐私闸门：微信与用户配置的 local_only_apps 严格不截图、不调 VLM
# ---------------------------------------------------------------------------


def test_privacy_apps_never_capture_or_call_vlm(qapp: QApplication) -> None:
    """微信与用户自定义的 local_only_apps 绝不触发截图与 VLM，普通未知应用才允许。"""
    del qapp
    captured_hwnds: list[int] = []
    vlm_called_hwnds: list[int] = []

    class _FakeVlm:
        def label(self, win: WindowInfo, image: Any, layout_sig: str) -> WindowTraits | None:
            del image, layout_sig
            vlm_called_hwnds.append(win.hwnd)
            return WindowTraits(
                role_hint=WindowRole.REFERENCE,
                shape=ContentShape.DOCUMENT,
                interaction=InteractionMode.READING,
                privacy=PrivacyLevel.NORMAL,
                confidence=0.9,
                source="vlm",
            )

    w_wechat = _win(10, "WeChat.exe", Rect(100, 100, 800, 700), title="微信")
    w_secret = _win(11, "mysecret.exe", Rect(200, 100, 800, 700), title="机密")
    w_normal = _win(12, "unknownapp.exe", Rect(300, 100, 800, 700), title="普通应用")

    settings = Settings(vlm_enabled=True, local_only_apps=["wechat.exe", "mysecret.exe"])
    runner = ArrangeRunner(
        settings_getter=lambda: settings,
        list_windows_fn=lambda: [w_wechat, w_secret, w_normal],
        get_foreground_fn=lambda: w_normal,
        is_minimized_fn=lambda _h: False,
        is_maximized_fn=lambda _h: False,
        is_topmost_fn=lambda _h: False,
        is_noactivate_fn=lambda _h: False,
        get_normal_rect_fn=lambda _h: None,
        capture_fn=lambda h: (captured_hwnds.append(h), object())[1],
        vlm_labeler=_FakeVlm(),
        learner=NullLearner(),
    )
    ready = runner.plan_sync()
    assert ready is not None
    assert captured_hwnds == [12]
    assert vlm_called_hwnds == [12]
    secret_input = next(w for w in ready.request.windows if w.hwnd == 11)
    assert secret_input.traits.privacy is PrivacyLevel.LOCAL_ONLY


# ---------------------------------------------------------------------------
# 3. 近 30 秒手动移动保护
# ---------------------------------------------------------------------------


def test_recent_move_tracker_ignores_own_apply() -> None:
    now = [100.0]
    tracker = RecentMoveTracker(window_s=30.0, clock=lambda: now[0])
    w1 = _win(1, "a.exe", Rect(10, 10, 500, 500))
    assert tracker.observe([w1]) == set()

    # 自动排布应用后的新位置不应算作用户手动移动
    applied_rect = Rect(200, 10, 600, 500)
    tracker.record_applied({1: applied_rect})
    assert tracker.observe([_win(1, "a.exe", applied_rect)]) == set()

    # 用户手动拖走 → 进入 30 秒保护期
    now[0] = 110.0
    assert tracker.observe([_win(1, "a.exe", Rect(400, 10, 600, 500))]) == {1}

    # 31 秒后过期
    now[0] = 141.0
    assert tracker.observe([_win(1, "a.exe", Rect(400, 10, 600, 500))]) == set()


# ---------------------------------------------------------------------------
# 4. 端到端链路：热键 -> 后台求解 -> 预览回调 -> 应用 -> 学习 -> 撤销
# ---------------------------------------------------------------------------


def test_end_to_end_hotkey_preview_apply_learn_and_undo(qapp: QApplication, tmp_path: Path) -> None:
    """覆盖热键注册、后台求解、主线程预览确认、apply、学习层记录与整组撤销。"""
    del qapp
    w1 = _win(
        101,
        "windowsterminal.exe",
        Rect(100, 100, 1000, 800),
        class_name="CASCADIA_HOSTING_WINDOW_CLASS",
        title="Claude Code",
    )
    w2 = _win(
        102,
        "msedge.exe",
        Rect(200, 120, 1200, 900),
        class_name="Chrome_WidgetWin_1",
        title="GitHub",
    )
    start_rects = {101: w1.rect, 102: w2.rect}
    fake_be = FakeBackend(start_rects)
    learner = RecordingLearner()
    preview_seen: list[tuple[ArrangePlan, ArrangeRequest]] = []
    applied_seen: list[ApplyResult] = []
    notifications: list[str] = []

    def _preview(
        plan: ArrangePlan,
        req: ArrangeRequest,
        on_confirm: Any,
        on_cancel: Any,
    ) -> None:
        del on_cancel
        preview_seen.append((plan, req))
        on_confirm(plan.candidates[0])

    store = ProfileStore(str(tmp_path / "p.db"))
    try:
        hotkeys = HotkeyManager(
            register_fn=lambda _h, _i, _m, _v: True,
            unregister_fn=lambda _h, _i: True,
        )
        tray = TrayController(target_window_finder=lambda: None)
        tray.show_message = lambda _t, m, _d=3000: notifications.append(m)  # type: ignore[method-assign]

        settings = Settings(arrange_enabled=True)
        runner = ArrangeRunner(
            settings_getter=lambda: controller.settings,
            store=store,
            notify=notifications.append,
            list_windows_fn=lambda: [w1, w2],
            get_foreground_fn=lambda: w1,
            is_minimized_fn=lambda _h: False,
            is_maximized_fn=lambda _h: False,
            is_topmost_fn=lambda _h: False,
            is_noactivate_fn=lambda _h: False,
            get_normal_rect_fn=lambda _h: None,
            learner=learner,
            backend=fake_be,
            preview_handler=_preview,
            on_applied=lambda res, _cand: applied_seen.append(res),
        )
        controller = AppController(
            store=store,
            undo_stack=UndoStack(),
            tray=tray,
            hotkeys=hotkeys,
            quit_callback=lambda: None,
            arrange_runner=runner,
            settings=settings,
        )
        failed = controller.register_default_hotkeys()
        assert failed == []
        assert "arrange" in hotkeys._by_name  # noqa: SLF001

        assert controller.arrange_desktop() is True
        deadline = time.monotonic() + 5.0
        while not applied_seen and time.monotonic() < deadline:
            QCoreApplication.processEvents()
            time.sleep(0.01)

        assert len(preview_seen) == 1
        assert len(applied_seen) == 1
        res = applied_seen[0]
        assert res.undo_group_id is not None
        assert set(res.final_rects) == {101, 102}
        assert fake_be.rects == res.final_rects
        assert runner.previous_rects == res.final_rects
        assert len(learner.scenes) == 1
        assert len(learner.sides) == 2

        # 整组撤销还原到初始矩形
        assert fake_be.pop_undo() is True
        assert fake_be.rects == start_rects

        controller.shutdown()
    finally:
        store.close()


# ---------------------------------------------------------------------------
# 5. 能力 B 开关：Settings / AppController / SettingsWindow“规则与策略”页
# ---------------------------------------------------------------------------


def test_r6_runner_never_promises_undo_without_id(monkeypatch: pytest.MonkeyPatch) -> None:
    import wm.arrange.runner as runner_mod

    messages: list[str] = []
    runner = ArrangeRunner(
        settings_getter=Settings, notify=messages.append, learner=RecordingLearner()
    )
    result = ApplyResult(applied_hwnds=(1,), final_rects={1: Rect(0, 0, 100, 100)})
    monkeypatch.setattr(runner_mod, "apply_plan", lambda *args, **kwargs: result)
    candidate = LayoutCandidate((), 0.0, {}, 0, "", "")
    runner.apply_candidate(candidate, ArrangeRequest(work_area=WORK_AREA, windows=()))
    assert messages and "撤销" not in messages[-1]


def test_arrange_enabled_switch_controls_hotkey_and_trigger(
    qapp: QApplication, tmp_path: Path
) -> None:
    """关闭能力 B 开关时应注销 Ctrl+Alt+L、禁用托盘项并跳过触发。"""
    del qapp
    store = ProfileStore(str(tmp_path / "p.db"))
    try:
        hotkeys = HotkeyManager(
            register_fn=lambda _h, _i, _m, _v: True,
            unregister_fn=lambda _h, _i: True,
        )
        tray = TrayController(target_window_finder=lambda: None)
        controller = AppController(
            store=store,
            undo_stack=UndoStack(),
            tray=tray,
            hotkeys=hotkeys,
            quit_callback=lambda: None,
            settings=Settings(arrange_enabled=True),
        )
        controller.register_default_hotkeys()
        assert "arrange" in hotkeys._by_name  # noqa: SLF001
        assert tray.arrange_action.isEnabled()

        # 关闭能力 B
        failed = controller.apply_settings(Settings(arrange_enabled=False))
        assert failed == []
        assert "arrange" not in hotkeys._by_name  # noqa: SLF001
        assert not tray.arrange_action.isEnabled()
        assert controller.arrange_desktop() is False

        # 重新开启
        failed = controller.apply_settings(Settings(arrange_enabled=True))
        assert failed == []
        assert "arrange" in hotkeys._by_name  # noqa: SLF001
        assert tray.arrange_action.isEnabled()
        controller.shutdown()
    finally:
        store.close()


def test_settings_roundtrip_and_rules_page_arrange_switch(
    qapp: QApplication, tmp_path: Path
) -> None:
    """验证能力 B 设置持久化与设置面板“规则与策略”页开关联动。"""
    del qapp
    cfg_path = tmp_path / "settings.json"
    st = Settings(
        arrange_enabled=False,
        arrange_slack_strategy="fill",
        arrange_auto=True,
        vlm_enabled=True,
        vlm_allow_cloud=False,
        local_only_apps=["wechat.exe", "CustomChat.exe"],
    )
    save_settings(st, cfg_path)
    loaded = load_settings(cfg_path)
    assert loaded.arrange_enabled is False
    assert loaded.arrange_slack_strategy == "fill"
    assert loaded.arrange_auto is True
    assert loaded.vlm_enabled is True
    assert "customchat.exe" in loaded.local_only_apps
    assert "weixin.exe" in loaded.local_only_apps

    class _Backend:
        def __init__(self, initial: Settings) -> None:
            self.settings = initial
            self.applied: list[Settings] = []

        def runtime_status(self) -> RuntimeStatus:
            return RuntimeStatus(
                paused=False,
                probing=False,
                hotkeys=[HotkeyStatus("arrange", "Ctrl+Alt+L", True)],
                profile_count=0,
                uptime_s=10.0,
                db_path="p.db",
                log_path="a.log",
                autostart_enabled=False,
            )

        def recent_records(self) -> list[ProbeRecord]:
            return []

        def set_paused(self, paused: bool) -> None:
            del paused

        def list_profiles(self) -> list[Profile]:
            return []

        def delete_profile(self, profile: Profile) -> None:
            del profile

        def reprobe_profile(self, profile: Profile) -> bool:
            del profile
            return False

        def get_settings(self) -> Settings:
            return self.settings

        def apply_settings(self, settings: Settings) -> list[str]:
            self.settings = settings
            self.applied.append(settings)
            return []

        def set_autostart(self, enabled: bool) -> bool:
            del enabled
            return True

        def open_log(self) -> None:
            pass

        def open_data_dir(self) -> None:
            pass

    backend = _Backend(loaded)
    win = SettingsWindow(backend, backdrop=False)
    try:
        assert win._arrange_enabled_check.isChecked() is False  # noqa: SLF001
        assert not win.has_unapplied_changes

        # 勾选能力 B 开关 → 标记未应用 → 点击应用生效，且保留非 UI 字段
        win._arrange_enabled_check.setChecked(True)  # noqa: SLF001
        assert win.has_unapplied_changes
        win._autosave.flush()  # noqa: SLF001
        assert len(backend.applied) == 1
        assert backend.applied[0].arrange_enabled is True
        assert backend.applied[0].arrange_slack_strategy == "fill"
    finally:
        win.hide()
        win.deleteLater()


@pytest.mark.parametrize("candidate_count", [1, 2])
def test_edited_candidate_does_not_train_stale_features(
    tmp_path: Path, candidate_count: int
) -> None:
    from dataclasses import replace

    from wm.arrange.runner import ArrangePlanReady
    from wm.learn import Learner
    from wm.ui._arrange_preview_gallery import demo_plan
    from wm.ui.arrange_preview_geom import Layout, commit_user_edit

    plan, windows, area = demo_plan()
    original = plan.candidates[0]
    other = replace(original, cost_breakdown={"overlap": 1.0})
    plan = ArrangePlan((original, other)[:candidate_count])
    request = ArrangeRequest(work_area=area, windows=windows)
    layout = Layout.from_candidate(original)
    placement = original.placements[0]
    changed = replace(placement.rect, x=placement.rect.x + 10)
    commit_user_edit(layout, {placement.hwnd: changed})
    chosen = layout.candidate
    learner = Learner(tmp_path / "learn.db")
    learner.record_choice(original, [other])
    before_weights = learner.weights_learner.weights
    before_count = learner.weights_learner.history_size
    assert before_count == 1
    assert before_weights != ArrangeWeights()
    before_rows = learner._conn.execute(  # noqa: SLF001
        "SELECT chosen, skipped FROM choices ORDER BY id"
    ).fetchall()
    observed: list[tuple[LayoutCandidate, list[LayoutCandidate]]] = []

    def preview(plan: Any, request: Any, confirm: Any, cancel: Any) -> None:
        confirm(chosen)

    runner = ArrangeRunner(settings_getter=Settings, learner=learner, preview_handler=preview)

    def apply(
        candidate: LayoutCandidate, request: ArrangeRequest, *, skipped: Any = (), edited: Any = ()
    ) -> ApplyResult:
        assert edited == frozenset({placement.hwnd})
        observed.append((candidate, list(skipped)))
        return ApplyResult()

    runner.apply_candidate = apply  # type: ignore[method-assign]
    runner._handle_plan_ready(ArrangePlanReady(plan, request, 0.0))  # noqa: SLF001
    assert observed == [(chosen, [])]
    result = ApplyResult(final_rects={placement.hwnd: changed})
    runner._record_learning(chosen, request, result, skipped=observed[0][1])  # noqa: SLF001
    assert learner.weights_learner.weights == before_weights
    assert learner.weights_learner.history_size == before_count
    assert (
        learner._conn.execute(  # noqa: SLF001
            "SELECT chosen, skipped FROM choices ORDER BY id"
        ).fetchall()
        == before_rows
    )
    assert learner._conn.execute("SELECT COUNT(*) FROM scenes").fetchone()[0] == 1  # noqa: SLF001
    learner.close()


def test_record_learning_failures_are_independent() -> None:
    """choice 写入失败不能中止场景与侧边偏好写回。"""
    calls: list[str] = []

    class FlakyLearner:
        def record_choice(self, chosen: Any, skipped: Any) -> None:
            calls.append("choice")
            raise RuntimeError("boom")

        def record_scene(self, *args: Any) -> None:
            calls.append("scene")
            raise RuntimeError("boom")

        def record_side(self, app_id: str, side: str) -> None:
            calls.append("side")

    runner = ArrangeRunner(settings_getter=Settings, learner=FlakyLearner())  # type: ignore[arg-type]
    from wm.ui._arrange_preview_gallery import demo_plan

    plan, windows, area = demo_plan()
    request = ArrangeRequest(work_area=area, windows=windows)
    cand = plan.candidates[0]
    result = ApplyResult(final_rects={windows[0].hwnd: cand.placements[0].rect})
    runner._record_learning(cand, request, result, skipped=[cand])  # noqa: SLF001
    assert calls == ["choice", "scene", "side"]


def test_record_learning_locked_db_skips_remaining_stages(
    tmp_path: Path, caplog: pytest.LogCaptureFixture
) -> None:
    """学习库被占用时只等一次：记一条 warning，跳过后续阶段。"""
    from wm.learn import Learner
    from wm.ui._arrange_preview_gallery import demo_plan

    plan, windows, area = demo_plan()
    request = ArrangeRequest(work_area=area, windows=windows)
    cand = plan.candidates[0]
    result = ApplyResult(final_rects={windows[0].hwnd: cand.placements[0].rect})
    path = tmp_path / "learn.db"
    learner = Learner(path)
    learner._conn.execute("PRAGMA busy_timeout = 50")  # noqa: SLF001
    blocker = sqlite3.connect(path, isolation_level=None)
    blocker.execute("BEGIN IMMEDIATE")
    runner = ArrangeRunner(settings_getter=Settings, learner=learner)
    try:
        with caplog.at_level(logging.WARNING, logger="wm.arrange.runner"):
            runner._record_learning(cand, request, result, skipped=[cand])  # noqa: SLF001
    finally:
        blocker.execute("ROLLBACK")
        blocker.close()
    locked = [r for r in caplog.records if "学习库被占用" in r.getMessage()]
    assert len(locked) == 1
    assert "选择学习" in locked[0].getMessage()
    assert "场景布局" in locked[0].getMessage()  # 列在被跳过的阶段里
    assert len([r for r in caplog.records if r.levelno >= logging.WARNING]) == 1
    assert learner._conn.execute("SELECT COUNT(*) FROM scenes").fetchone()[0] == 0  # noqa: SLF001
    learner.close()


def test_lock_error_uses_result_code_not_text() -> None:
    """含 busy 字样的无关错误（SQLITE_ERROR）不算锁冲突，后续阶段照常执行。"""
    from wm.arrange.runner import _is_lock_error

    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE weights(name TEXT)")
    conn.execute("CREATE TRIGGER t BEFORE INSERT ON weights BEGIN SELECT * FROM busy_notes; END")
    with pytest.raises(sqlite3.OperationalError) as info:
        conn.execute("INSERT INTO weights VALUES ('x')")
    assert "busy_notes" in str(info.value)
    assert not _is_lock_error(info.value)

    calls: list[str] = []

    class Learner:
        def record_choice(self, chosen: Any, skipped: Any) -> None:
            calls.append("choice")
            raise info.value

        def record_scene(self, *args: Any) -> None:
            calls.append("scene")

        def record_side(self, app_id: str, side: str) -> None:
            calls.append("side")

    from wm.ui._arrange_preview_gallery import demo_plan

    plan, windows, area = demo_plan()
    runner = ArrangeRunner(settings_getter=Settings, learner=Learner())  # type: ignore[arg-type]
    cand = plan.candidates[0]
    result = ApplyResult(final_rects={windows[0].hwnd: cand.placements[0].rect})
    request = ArrangeRequest(work_area=area, windows=windows)
    runner._record_learning(cand, request, result, skipped=[cand])  # noqa: SLF001
    assert calls == ["choice", "scene", "side"]


def test_record_learning_bounded_when_background_holds_learner_lock(
    tmp_path: Path, caplog: pytest.LogCaptureFixture, monkeypatch: pytest.MonkeyPatch
) -> None:
    """后台线程占着 Learner 锁：主线程写回等待有上限，只记一条 warning。"""
    import threading

    from wm import learn as learn_mod
    from wm.learn import Learner
    from wm.ui._arrange_preview_gallery import demo_plan

    monkeypatch.setattr(learn_mod, "WRITEBACK_LOCK_TIMEOUT_S", 0.3)
    plan, windows, area = demo_plan()
    request = ArrangeRequest(work_area=area, windows=windows)
    cand = plan.candidates[0]
    result = ApplyResult(final_rects={windows[0].hwnd: cand.placements[0].rect})
    learner = Learner(tmp_path / "learn.db")
    runner = ArrangeRunner(settings_getter=Settings, learner=learner)
    held, release = threading.Event(), threading.Event()

    def hold() -> None:
        with learner._lock:  # noqa: SLF001
            held.set()
            release.wait(10.0)

    thread = threading.Thread(target=hold)
    thread.start()
    assert held.wait(5.0)
    try:
        with caplog.at_level(logging.WARNING, logger="wm.arrange.runner"):
            start = time.monotonic()
            runner._record_learning(cand, request, result, skipped=[cand])  # noqa: SLF001
            elapsed = time.monotonic() - start
    finally:
        release.set()
        thread.join()
    assert elapsed < 0.3 + 0.5  # 锁超时 + 余量；未再叠加 busy 超时
    assert len([r for r in caplog.records if r.levelno >= logging.WARNING]) == 1
    learner.close()


def test_preview_edit_survives_resolve_and_is_recorded_by_learner() -> None:
    from dataclasses import replace

    from wm.arrange.runner import ArrangePlanReady
    from wm.classify import compute_app_id
    from wm.ui._arrange_preview_gallery import demo_plan
    from wm.ui.arrange_preview_geom import Layout, commit_user_edit

    plan, windows, area = demo_plan()
    original = plan.candidates[0]
    placements = [p for p in original.placements if not p.unplaced]
    denied, edited = placements[:2]
    original = replace(original, placements=(denied, edited), stack_groups=())
    plan = ArrangePlan((original,))
    windows = tuple(w for w in windows if w.hwnd in {denied.hwnd, edited.hwnd})
    edited_rect = replace(edited.rect, x=edited.rect.x + 10)
    layout = Layout.from_candidate(original)
    commit_user_edit(layout, {edited.hwnd: edited_rect})

    class DeniedBackend(FakeBackend):
        def set_window_rect(self, hwnd: int, rect: Rect) -> bool:
            if hwnd == denied.hwnd:
                raise PermissionError("denied")
            return super().set_window_rect(hwnd, rect)

    backend = DeniedBackend({w.hwnd: w.current_rect for w in windows})
    # 确保拒绝窗口需要移动，触发重解。
    backend.rects[denied.hwnd] = replace(denied.rect, x=denied.rect.x + 80)
    learner = RecordingLearner()

    def preview(plan: Any, request: Any, confirm: Any, cancel: Any) -> None:
        confirm(layout.candidate)

    runner = ArrangeRunner(
        settings_getter=Settings, backend=backend, learner=learner, preview_handler=preview
    )
    request = ArrangeRequest(work_area=area, windows=windows)
    runner._handle_plan_ready(ArrangePlanReady(plan, request, 0.0))  # noqa: SLF001
    assert runner.last_result is not None and runner.last_result.re_solved
    assert runner.last_result.final_rects[edited.hwnd] == edited_rect
    assert backend.rects[edited.hwnd] == edited_rect
    app_id = compute_app_id(next(w.window for w in windows if w.hwnd == edited.hwnd))
    assert learner.scenes[-1][3][app_id] == edited_rect


# ---------------------------------------------------------------------------
# 提权窗口检测：obstacle 语义、同级放行、打不开按提权、同 pid 只查一次
# ---------------------------------------------------------------------------


def test_is_process_elevated_rules(monkeypatch: pytest.MonkeyPatch) -> None:
    from wm import _winapi_elevation as el

    class _K32:
        def __init__(self, openable: set[int]) -> None:
            self.openable = openable

        def OpenProcess(self, _access: int, _inherit: bool, pid: int) -> int:  # noqa: N802
            return pid if pid in self.openable else 0

        def CloseHandle(self, _h: int) -> bool:  # noqa: N802
            return True

    tokens = {10: False, 20: True}
    monkeypatch.setattr(el, "_libs", lambda: (_K32({10, 20}), object()))
    monkeypatch.setattr(el, "_token_is_elevated", lambda h: tokens.get(h))
    assert el.is_process_elevated(10, self_elevated=False) is False
    assert el.is_process_elevated(20, self_elevated=False) is True
    # 打不开进程 / 读不到令牌：保守当作提权
    assert el.is_process_elevated(99, self_elevated=False) is True
    assert el.is_process_elevated(0, self_elevated=False) is True
    monkeypatch.setattr(el, "_token_is_elevated", lambda _h: None)
    assert el.is_process_elevated(10, self_elevated=False) is True
    # 本进程已提权：同级可移动
    assert el.is_process_elevated(20, self_elevated=True) is False
    assert el.is_process_elevated(99, self_elevated=True) is False


def test_collect_elevated_obstacle_and_pid_cache() -> None:
    w1 = _win(1, "notepad.exe", Rect(100, 100, 800, 600))
    w2 = _win(2, "admin.exe", Rect(1000, 100, 300, 300))
    w3 = _win(3, "admin.exe", Rect(1000, 450, 300, 300))
    pids = {1: 10, 2: 20, 3: 20}
    calls: list[int] = []

    def elevated(hwnd: int) -> bool:
        calls.append(hwnd)
        return pids[hwnd] == 20

    desktop = collect_arrange_windows(
        [w1, w2, w3],
        foreground_hwnd=1,
        is_elevated_fn=elevated,
        get_pid_fn=lambda h: pids[h],
    )
    assert desktop is not None
    assert [w.hwnd for w in desktop.windows] == [1]
    assert desktop.obstacles == (w2.rect, w3.rect)
    assert calls == [1, 2]  # pid 20 只查一次
