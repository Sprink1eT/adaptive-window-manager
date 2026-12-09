"""wm.ui.danger 模块的单元测试（纯 Python，Linux 可直接运行）。"""

from __future__ import annotations

from contextlib import closing
from pathlib import Path
from typing import Any

import pytest

from wm.learn import Learner, Signal
from wm.observe.store import Observation, app_set_hash
from wm.settings import Settings, load_settings, save_settings
from wm.store import ProfileStore
from wm.types import (
    Anchor,
    ArrangeWeights,
    EnvelopeSource,
    HeightRule,
    LayoutCandidate,
    Profile,
    ProfileKey,
    ProfileSource,
    Rect,
    SizeEnvelope,
    SizeTier,
    WindowPlacement,
    WindowRole,
)
from wm.ui.danger import (
    DangerAction,
    DangerContext,
    DangerError,
    DangerInfo,
    describe,
    execute,
    get_default_context,
    set_default_context,
)


@pytest.fixture(autouse=True)
def _reset_danger_context() -> Any:
    """每个测试结束后清空全局默认上下文，避免测试间互相污染。"""
    set_default_context(None)
    yield
    set_default_context(None)


def _make_profile(proc: str = "code.exe", source: ProfileSource = ProfileSource.MANUAL) -> Profile:
    key = ProfileKey(proc, "Chrome_WidgetWin_1", None, (2560, 1440), 120)
    return Profile(key, 1280, 860, Anchor.KEEP, source, 92.0, 1_700_000_000.0)


def _make_envelope(app_id: str = "code.exe") -> SizeEnvelope:
    return SizeEnvelope(
        app_id=app_id,
        tiers=(SizeTier(width=1200, min_height=700, max_height=900, label="comfort"),),
        height_rule=HeightRule.ASPECT,
        source=EnvelopeSource.MEASURED,
        min_size=(400, 300),
        saturation_width=1400,
        aspect_ratio=1.5,
        dpi=120,
        updated_at=1_700_000_000.0,
    )


def _seed_learner(learner: Learner) -> None:
    learner.record_focus("code.exe", now=100.0)
    learner.record_focus("msedge.exe", now=120.0)
    learner.record_side("code.exe", "left", now=130.0)
    learner.record_scene(
        ["code.exe"],
        Rect(0, 0, 2560, 1400),
        120,
        {"code.exe": Rect(0, 0, 1280, 1400)},
        now=140.0,
    )
    placement_a = WindowPlacement(1, "code.exe", Rect(0, 0, 1280, 1400), WindowRole.PRIMARY, 0)
    placement_b = WindowPlacement(1, "code.exe", Rect(0, 0, 900, 1000), WindowRole.PRIMARY, 0)
    cand_a = LayoutCandidate(
        placements=(placement_a,),
        total_cost=0.2,
        cost_breakdown={"underfill": 0.1, "overlap": 0.0},
        relaxation_level=0,
        structure_signature="sig-a",
        explanation="a",
    )
    cand_b = LayoutCandidate(
        placements=(placement_b,),
        total_cost=0.6,
        cost_breakdown={"underfill": 0.5, "overlap": 0.2},
        relaxation_level=0,
        structure_signature="sig-b",
        explanation="b",
    )
    learner.record_choice(cand_a, [cand_b], Signal.PREVIEW_PICK)
    learner.record_observation(
        Observation(
            ts=150.0,
            app_hash=app_set_hash(["code.exe"]),
            kind="manual",
            gain=1.0,
            chosen={"fill": 0.9},
            skipped=[{"fill": 0.3}],
            rects=((0.0, 0.0, 0.5, 1.0),),
            app_ids=("code.exe",),
        ),
        now=150.0,
    )


def test_describe_counts_and_copy(tmp_path: Path) -> None:
    """确认文案包含无法撤销提示与准确的影响数量。"""
    settings_file = tmp_path / "settings.json"
    modified = Settings(toast_timeout_s=18, height_style="full")
    save_settings(modified, settings_file)

    info_reset = describe(DangerAction.RESET_SETTINGS, settings_path=settings_file)
    assert isinstance(info_reset, DangerInfo)
    assert info_reset.action is DangerAction.RESET_SETTINGS
    assert info_reset.affected_count == 2
    assert "2" in info_reset.summary
    assert "无法撤销" in info_reset.summary

    info_default = describe(DangerAction.RESET_SETTINGS, settings=Settings())
    assert info_default.affected_count == 0

    with ProfileStore(":memory:") as store:
        store.put(_make_profile("code.exe"))
        store.put(_make_profile("msedge.exe"))
        store.save_envelope(_make_envelope("code.exe"))
        learner = Learner(tmp_path / "learn.db")
        try:
            _seed_learner(learner)
            info_clear = describe(DangerAction.CLEAR_LEARNING, store=store, learner=learner)
            # 2 profiles + 1 envelope + (1 observation + 2 choices in history) = 6
            assert info_clear.affected_count == 6
            assert "2 条" in info_clear.summary
            assert "1 条" in info_clear.summary
            assert "6 条" in info_clear.summary
            assert "无法撤销" in info_clear.summary
        finally:
            learner.close()

    injected = describe(
        DangerAction.CLEAR_LEARNING,
        profile_count=10,
        envelope_count=4,
        learning_count=28,
    )
    assert injected.affected_count == 42
    assert "42" in injected.summary

    info_all = describe(
        DangerAction.CLEAR_ALL_DATA,
        settings=modified,
        settings_path=tmp_path / "settings.json",
        profile_count=5,
        envelope_count=2,
        learning_count=3,
        extra_count=4,
    )
    assert info_all.affected_count == 16
    assert "16" in info_all.summary
    assert "无法撤销" in info_all.summary


def test_reset_settings_keeps_profiles_and_learning(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """恢复默认设置只重置 settings.json，绝不动 profiles.db 与 learn.db。"""
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    settings_file = tmp_path / "AdaptiveWM" / "settings.json"
    custom = Settings(
        toast_timeout_s=24,
        height_style="ratio",
        custom_ratio=1.75,
        show_progress_overlay=False,
    )
    save_settings(custom, settings_file)

    db_path = tmp_path / "AdaptiveWM" / "profiles.db"
    with ProfileStore(str(db_path)) as store:
        store.put(_make_profile("code.exe"))
        store.save_envelope(_make_envelope("code.exe"))

    learn_path = tmp_path / "AdaptiveWM" / "learn.db"
    learner = Learner(learn_path)
    _seed_learner(learner)
    learner.close()

    applied: list[Settings] = []
    execute(
        DangerAction.RESET_SETTINGS,
        settings_path=settings_file,
        apply_settings=applied.append,
    )

    assert load_settings(settings_file) == Settings()
    assert applied == [Settings()]

    with ProfileStore(str(db_path)) as store:
        assert len(store.list_all()) == 1
        assert len(store.list_envelopes()) == 1

    reopened = Learner(learn_path)
    try:
        summary = reopened.recent_summary()
        assert summary["observations"] == 1
        assert summary["samples"] == 2
    finally:
        reopened.close()


def test_reset_settings_rollback_on_failure(tmp_path: Path) -> None:
    """恢复默认设置失败时必须回滚原 settings.json 并抛出 DangerError。"""
    settings_file = tmp_path / "settings.json"
    original = Settings(toast_timeout_s=33, height_style="full")
    save_settings(original, settings_file)

    def fail_apply(new_settings: Settings) -> None:
        if new_settings == Settings():
            raise RuntimeError("模拟应用设置失败")

    with pytest.raises(DangerError, match="回滚"):
        execute(
            DangerAction.RESET_SETTINGS,
            settings_path=settings_file,
            apply_settings=fail_apply,
        )

    assert load_settings(settings_file) == original

    # 原本不存在 settings.json 时失败也应清理新建的文件
    missing_file = tmp_path / "missing" / "settings.json"
    with pytest.raises(DangerError):
        execute(
            DangerAction.RESET_SETTINGS,
            settings_path=missing_file,
            apply_settings=fail_apply,
        )
    assert not missing_file.exists()


def test_clear_learning_clears_profiles_envelopes_and_learner(tmp_path: Path) -> None:
    """清除学习与缓存应清空 profiles、envelopes 与全部学习数据，且不动 settings。"""
    settings_file = tmp_path / "settings.json"
    custom = Settings(toast_timeout_s=22)
    save_settings(custom, settings_file)

    with ProfileStore(str(tmp_path / "profiles.db")) as store:
        store.put(_make_profile("code.exe", ProfileSource.MANUAL))
        store.put(_make_profile("code.exe", ProfileSource.AUTO))
        store.save_envelope(_make_envelope("code.exe"))

        learner = Learner(tmp_path / "learn.db")
        try:
            _seed_learner(learner)
            extra_cleared: list[bool] = []

            execute(
                DangerAction.CLEAR_LEARNING,
                store=store,
                learner=learner,
                clear_learning_fn=lambda: extra_cleared.append(True),
            )

            assert store.list_all() == []
            assert store.list_envelopes() == []
            assert learner.recent_summary()["observations"] == 0
            assert learner.recent_summary()["samples"] == 0
            assert learner.get_weights() == ArrangeWeights()
            assert learner.get_preferred_sides(["code.exe"]) == {}
            assert learner.get_scene_rects(["code.exe"], Rect(0, 0, 2560, 1400), 120) == {}
            assert learner.get_associations(["code.exe", "msedge.exe"]) == {}
            assert extra_cleared == [True]
        finally:
            learner.close()

    assert load_settings(settings_file) == custom


def test_clear_learning_routes_through_registered_context(tmp_path: Path) -> None:
    """通过 DangerContext 注册活跃实例后，无参 execute 会同步清空活跃 Learner 内存态。"""
    db_file = tmp_path / "profiles.db"
    learn_file = tmp_path / "learn.db"

    with ProfileStore(str(db_file)) as store:
        store.put(_make_profile("msedge.exe"))
        store.save_envelope(_make_envelope("msedge.exe"))
        active_learner = Learner(learn_file)
        try:
            _seed_learner(active_learner)
            set_default_context(DangerContext(store=store, learner=active_learner))
            assert get_default_context() is not None

            info = describe(DangerAction.CLEAR_LEARNING)
            assert info.affected_count == 5

            execute(DangerAction.CLEAR_LEARNING)

            assert store.list_all() == []
            assert store.list_envelopes() == []
            assert active_learner.recent_summary()["observations"] == 0
            assert active_learner.recent_summary()["samples"] == 0
            # 回归：活跃 Learner 后续再次 record_focus 时，旧应用关联不会复活写回数据库
            active_learner.record_focus("notepad.exe", now=500.0)
            assert active_learner.focus.known_apps() == {"notepad.exe"}
            assert active_learner.get_associations(["code.exe", "msedge.exe"]) == {}
        finally:
            active_learner.close()


def test_clear_learning_requires_context_or_injection(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """缺少任一端（store 或 learner）时必须拒绝执行并抛 DangerError。"""
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    with pytest.raises(DangerError, match="store"):
        execute(DangerAction.CLEAR_LEARNING)

    # 仅传 learner 而缺少 store 时，绝不能跳过已存在的配置库并假装成功
    with ProfileStore(str(tmp_path / "AdaptiveWM" / "profiles.db")) as default_store:
        default_store.put(_make_profile("code.exe"))
    learner = Learner(tmp_path / "learn.db")
    try:
        _seed_learner(learner)
        assert describe(DangerAction.CLEAR_LEARNING, learner=learner).affected_count == 4
        with pytest.raises(DangerError, match="store"):
            execute(DangerAction.CLEAR_LEARNING, learner=learner)
        with pytest.raises(DangerError, match="store"):
            execute(DangerAction.CLEAR_ALL_DATA, learner=learner)
        # 未执行半截：learner 保持原样
        assert learner.recent_summary()["observations"] == 1
    finally:
        learner.close()

    # 仅传 store 而缺少 learner 时同样拒绝执行
    with ProfileStore(":memory:") as mem_store:
        with pytest.raises(DangerError, match="learner"):
            execute(DangerAction.CLEAR_LEARNING, store=mem_store)
        with pytest.raises(DangerError, match="learner"):
            execute(DangerAction.CLEAR_ALL_DATA, store=mem_store)


def test_clear_learning_rollback_on_partial_store_failure(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """配置库清空半途失败时，已删掉的 profiles 必须从内存备份回滚并抛 DangerError。"""
    p1 = _make_profile("code.exe")
    p2 = _make_profile("msedge.exe")
    env = _make_envelope("code.exe")

    with ProfileStore(str(tmp_path / "profiles.db")) as store:
        store.put(p1)
        store.put(p2)
        store.save_envelope(env)

        def broken_delete_envelope(_app_id: str) -> bool:
            raise OSError("磁盘写入失败")

        monkeypatch.setattr(store, "delete_envelope", broken_delete_envelope)

        with (
            closing(Learner(tmp_path / "learn.db")) as learner,
            pytest.raises(DangerError, match="回滚"),
        ):
            execute(DangerAction.CLEAR_LEARNING, store=store, learner=learner)

        assert store.list_all() == [p1, p2]
        assert store.list_envelopes() == [env]


def test_clear_learning_rollback_when_learning_clear_fails(tmp_path: Path) -> None:
    """学习器清空失败时，已清空的 profiles 与 envelopes 必须回滚并抛 DangerError。"""
    p1 = _make_profile("code.exe")
    env = _make_envelope("code.exe")

    with ProfileStore(str(tmp_path / "profiles.db")) as store:
        store.put(p1)
        store.save_envelope(env)

        def fail_clear() -> None:
            raise RuntimeError("学习库被占用")

        with (
            closing(Learner(tmp_path / "learn.db")) as learner,
            pytest.raises(DangerError, match="回滚"),
        ):
            execute(
                DangerAction.CLEAR_LEARNING,
                store=store,
                learner=learner,
                clear_learning_fn=fail_clear,
            )

        assert store.list_all() == [p1]
        assert store.list_envelopes() == [env]


def test_clear_all_data_hook_and_fallback_rollback(tmp_path: Path) -> None:
    """CLEAR_ALL_DATA 支持注入钩子，未注入时组合执行并支持跨步回滚。"""
    called: list[str] = []
    execute(DangerAction.CLEAR_ALL_DATA, clear_all_fn=lambda: called.append("all"))
    assert called == ["all"]

    with pytest.raises(DangerError):
        execute(
            DangerAction.CLEAR_ALL_DATA,
            clear_all_fn=lambda: (_ for _ in ()).throw(OSError("失败")),
        )

    settings_file = tmp_path / "settings.json"
    original = Settings(toast_timeout_s=28)
    save_settings(original, settings_file)
    p1 = _make_profile("code.exe")
    with ProfileStore(str(tmp_path / "profiles.db")) as store:
        store.put(p1)
        with (
            closing(Learner(tmp_path / "learn.db")) as learner,
            pytest.raises(DangerError, match="应用失败"),
        ):
            execute(
                DangerAction.CLEAR_ALL_DATA,
                settings_path=settings_file,
                store=store,
                learner=learner,
                apply_settings=lambda _s: (_ for _ in ()).throw(RuntimeError("应用失败")),
            )
        assert store.list_all() == [p1]
        assert load_settings(settings_file) == original


def test_reset_settings_rollback_when_apply_returns_failed_hotkeys(tmp_path: Path) -> None:
    """apply_settings 返回非空失败快捷键列表（如默认键被占用）时必须回滚并抛 DangerError。"""
    settings_file = tmp_path / "settings.json"
    original = Settings(toast_timeout_s=26)
    original.hotkeys["fit"] = "Ctrl+Alt+G"
    save_settings(original, settings_file)

    applied_calls: list[Settings] = []

    def apply_with_conflict(new_settings: Settings) -> list[str]:
        applied_calls.append(new_settings)
        if new_settings == Settings():
            return ["fit"]
        return []

    with pytest.raises(DangerError, match="fit"):
        execute(
            DangerAction.RESET_SETTINGS,
            settings_path=settings_file,
            apply_settings=apply_with_conflict,
        )

    assert load_settings(settings_file) == original
    assert applied_calls == [Settings(), original]

    # 返回空列表表示全部热键注册成功，应正常保存默认设置
    execute(
        DangerAction.RESET_SETTINGS,
        settings_path=settings_file,
        apply_settings=lambda _s: [],
    )
    assert load_settings(settings_file) == Settings()


def test_injected_learner_state_and_db_rollback_on_failure(tmp_path: Path) -> None:
    """注入真实 Learner 后任一后续步骤失败，库表与内存态（权重/焦点/场景）均完整回滚。"""
    settings_file = tmp_path / "settings.json"
    original = Settings(toast_timeout_s=31)
    save_settings(original, settings_file)
    p1 = _make_profile("code.exe")
    env = _make_envelope("code.exe")

    with ProfileStore(str(tmp_path / "profiles.db")) as store:
        store.put(p1)
        store.save_envelope(env)
        learner = Learner(tmp_path / "learn.db")
        try:
            _seed_learner(learner)
            expected_weights = learner.get_weights()
            expected_summary = learner.recent_summary()

            # 1) CLEAR_LEARNING 中 clear_learning_fn 在 learner.clear_all() 之后失败
            with pytest.raises(DangerError, match="回滚"):
                execute(
                    DangerAction.CLEAR_LEARNING,
                    store=store,
                    learner=learner,
                    clear_learning_fn=lambda: (_ for _ in ()).throw(RuntimeError("回调失败")),
                )

            assert store.list_all() == [p1]
            assert store.list_envelopes() == [env]
            assert learner.get_weights() == expected_weights
            assert learner.recent_summary()["observations"] == expected_summary["observations"]
            assert learner.recent_summary()["samples"] == expected_summary["samples"]
            assert learner.focus.known_apps() == {"code.exe", "msedge.exe"}
            assert learner.get_scene_rects(["code.exe"], Rect(0, 0, 2560, 1400), 120)

            # 2) CLEAR_ALL_DATA 中 apply_settings 在 learner.clear_all() 之后返回冲突热键
            with pytest.raises(DangerError, match="fit"):
                execute(
                    DangerAction.CLEAR_ALL_DATA,
                    settings_path=settings_file,
                    store=store,
                    learner=learner,
                    apply_settings=lambda s: ["fit"] if s == Settings() else [],
                )

            assert load_settings(settings_file) == original
            assert store.list_all() == [p1]
            assert learner.get_weights() == expected_weights
            assert learner.recent_summary()["observations"] == 1
            assert learner.recent_summary()["samples"] == 2
        finally:
            learner.close()

        # 重开学习库校验持久化表也已完整恢复
        reopened = Learner(tmp_path / "learn.db")
        try:
            assert reopened.recent_summary()["observations"] == 1
            assert reopened.recent_summary()["samples"] == 2
            assert reopened.get_weights() == expected_weights
        finally:
            reopened.close()


@pytest.mark.parametrize("action", [DangerAction.CLEAR_LEARNING, DangerAction.CLEAR_ALL_DATA])
def test_clear_rejects_callback_only_without_touching_state(
    tmp_path: Path, action: DangerAction
) -> None:
    """回调不能替代可备份的活跃学习器；依赖不足时不得执行任何删除。"""
    settings_file = tmp_path / "settings.json"
    original = Settings(toast_timeout_s=32)
    save_settings(original, settings_file)
    profile = _make_profile("code.exe")
    learn_path = tmp_path / "learn.db"
    learner = Learner(learn_path)
    try:
        _seed_learner(learner)
        with ProfileStore(str(tmp_path / "profiles.db")) as store:
            store.put(profile)
            with pytest.raises(DangerError, match="learner"):
                execute(
                    action,
                    store=store,
                    clear_learning_fn=learner.clear_all,
                    settings_path=settings_file,
                    apply_settings=lambda s: ["fit"] if s == Settings() else [],
                )
            assert store.list_all() == [profile]
            assert load_settings(settings_file) == original
            assert learner.focus.known_apps() == {"code.exe", "msedge.exe"}
    finally:
        learner.close()
    reopened = Learner(learn_path)
    try:
        assert reopened.recent_summary()["observations"] == 1
        assert reopened.recent_summary()["samples"] == 2
    finally:
        reopened.close()


def test_clear_learning_rolls_back_partial_sqlite_delete(tmp_path: Path) -> None:
    """学习库的删除事务未提交就报错时，应先回滚事务再恢复快照。"""
    with (
        ProfileStore(str(tmp_path / "profiles.db")) as store,
        closing(Learner(tmp_path / "learn.db")) as learner,
    ):
        _seed_learner(learner)
        learner._conn.execute(
            "CREATE TRIGGER fail_delete BEFORE DELETE ON observations "
            "BEGIN SELECT RAISE(ABORT, '模拟学习库写入失败'); END"
        )
        with pytest.raises(DangerError, match="已回滚原数据"):
            execute(DangerAction.CLEAR_LEARNING, store=store, learner=learner)
        assert not learner._conn.in_transaction
        assert learner.recent_summary()["observations"] == 1
        assert learner.recent_summary()["samples"] == 2
        assert learner.focus.known_apps() == {"code.exe", "msedge.exe"}


def test_clear_all_attempts_learning_rollback_if_profile_restore_fails(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """配置库无法回滚时仍要恢复学习器，并明确报告没有完全恢复。"""
    settings_file = tmp_path / "settings.json"
    original = Settings(toast_timeout_s=27)
    save_settings(original, settings_file)
    with (
        ProfileStore(str(tmp_path / "profiles.db")) as store,
        closing(Learner(tmp_path / "learn.db")) as learner,
    ):
        store.put(_make_profile("code.exe"))
        _seed_learner(learner)

        def fail_put(_profile: Profile) -> None:
            raise OSError("模拟配置库回写失败")

        monkeypatch.setattr(store, "put", fail_put)
        with pytest.raises(DangerError, match="回滚失败.*配置库"):
            execute(
                DangerAction.CLEAR_ALL_DATA,
                settings_path=settings_file,
                store=store,
                learner=learner,
                apply_settings=lambda s: ["fit"] if s == Settings() else [],
            )
        assert load_settings(settings_file) == original
        assert learner.focus.known_apps() == {"code.exe", "msedge.exe"}
        assert learner.recent_summary()["observations"] == 1


def test_hold_confirm_timing_and_reset() -> None:
    from wm.ui.danger import HoldConfirm

    hold = HoldConfirm()
    hold.press(0.0)
    assert not hold.tick(1.9)
    assert hold.progress == 0.95 and hold.holding
    hold.release()
    assert hold.progress == 0 and not hold.confirmed
    hold.press(3.0)
    assert hold.tick(5.0)
    assert hold.confirmed and hold.progress == 1 and not hold.holding
    assert not hold.tick(6.0)
    hold.release()
    assert hold.confirmed
    hold.reset()
    assert not hold.confirmed and hold.progress == 0 and not hold.holding


@pytest.mark.parametrize("value", [float("nan"), float("inf"), -float("inf")])
def test_hold_confirm_rejects_nonfinite_time(value: float) -> None:
    from wm.ui.danger import HoldConfirm

    hold = HoldConfirm()
    with pytest.raises(ValueError):
        hold.press(value)
    hold.press(0)
    with pytest.raises(ValueError):
        hold.tick(value)
    assert hold.progress == 0


def test_hold_confirm_clock_does_not_reverse_progress() -> None:
    from wm.ui.danger import HoldConfirm

    hold = HoldConfirm()
    hold.press(10)
    hold.tick(11)
    hold.tick(10.5)
    assert hold.progress == 0.5
    assert hold.tick(12)


@pytest.mark.parametrize("existing", [True, False])
def test_reset_restores_exact_file_after_callback_writes(tmp_path: Path, existing: bool) -> None:
    path = tmp_path / "settings.json"
    original = b'{ "toast_timeout_s": 24 }\n'
    if existing:
        path.write_bytes(original)
    calls = 0

    def apply(_settings: Settings) -> None:
        nonlocal calls
        calls += 1
        path.write_bytes(b"modified by callback")
        if calls == 1:
            raise RuntimeError("failure")

    with pytest.raises(DangerError):
        execute(DangerAction.RESET_SETTINGS, settings_path=path, apply_settings=apply)
    assert path.read_bytes() == original if existing else not path.exists()


@pytest.mark.parametrize("fail", [False, True])
def test_clear_all_survey_and_logs_transaction(tmp_path: Path, fail: bool) -> None:
    survey = tmp_path / "survey"
    survey.mkdir()
    paths = [
        survey / "responses.jsonl",
        survey / "participant.txt",
        tmp_path / "awm.log",
        tmp_path / "awm-hang.log",
    ]
    for path in paths:
        path.write_bytes(b"private data")
    debug = tmp_path / "debug"
    debug.mkdir()
    images = [debug / "one.png", debug / "two.PNG"]
    for image in images:
        image.write_bytes(b"screenshot")
    other = debug / "notes.txt"
    other.write_bytes(b"keep")
    settings_path = tmp_path / "settings.json"
    save_settings(Settings(toast_timeout_s=22), settings_path)
    info = describe(
        DangerAction.CLEAR_ALL_DATA,
        settings_path=settings_path,
        profile_count=0,
        envelope_count=0,
        learning_count=0,
    )
    assert info.affected_count == 7
    assert "2 张调试截图" in info.summary
    assert "2 个问卷文件" in info.summary
    assert "2 个日志文件" in info.summary
    with (
        ProfileStore(str(tmp_path / "profiles.db")) as store,
        closing(Learner(tmp_path / "learn.db")) as learner,
    ):

        def apply(settings: Settings) -> list[str]:
            return ["fit"] if fail and settings == Settings() else []

        if fail:
            with pytest.raises(DangerError):
                execute(
                    DangerAction.CLEAR_ALL_DATA,
                    settings_path=settings_path,
                    store=store,
                    learner=learner,
                    apply_settings=apply,
                )
        else:
            execute(
                DangerAction.CLEAR_ALL_DATA,
                settings_path=settings_path,
                store=store,
                learner=learner,
                apply_settings=apply,
            )
    if fail:
        assert all(path.read_bytes() == b"private data" for path in paths)
        assert all(path.read_bytes() == b"screenshot" for path in images)
        assert load_settings(settings_path).toast_timeout_s == 22
    else:
        assert all(not path.exists() for path in paths[:2])
        assert all(path.read_bytes() == b"" for path in paths[2:])
        assert all(not image.exists() for image in images)
    assert other.read_bytes() == b"keep"


def test_failed_atomic_restore_does_not_leave_temporary_file(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from wm.ui import danger

    target = tmp_path / "settings.json"

    def fail_replace(_source: Any, _target: Any) -> None:
        raise OSError("replace failed")

    monkeypatch.setattr(danger.os, "replace", fail_replace)
    with pytest.raises(OSError):
        danger._write_bytes_atomic(target, b"backup")
    assert not (tmp_path / "settings.json.bak.tmp").exists()


def test_clear_all_allows_concurrent_debug_cleanup(tmp_path: Path) -> None:
    debug = tmp_path / "debug"
    debug.mkdir()
    image = debug / "expired.png"
    image.write_bytes(b"old")
    with (
        ProfileStore(str(tmp_path / "profiles.db")) as store,
        closing(Learner(tmp_path / "learn.db")) as learner,
    ):
        execute(
            DangerAction.CLEAR_ALL_DATA,
            settings_path=tmp_path / "settings.json",
            store=store,
            learner=learner,
            clear_learning_fn=image.unlink,
        )
    assert not image.exists()


def test_expired_debug_image_is_not_restored_after_later_failure(tmp_path: Path) -> None:
    debug = tmp_path / "debug"
    debug.mkdir()
    image = debug / "expired.png"
    image.write_bytes(b"old")
    with (
        ProfileStore(str(tmp_path / "profiles.db")) as store,
        closing(Learner(tmp_path / "learn.db")) as learner,
        pytest.raises(DangerError),
    ):
        execute(
            DangerAction.CLEAR_ALL_DATA,
            settings_path=tmp_path / "settings.json",
            store=store,
            learner=learner,
            clear_learning_fn=image.unlink,
            apply_settings=lambda settings: ["fit"] if settings == Settings() else [],
        )
    assert not image.exists()
