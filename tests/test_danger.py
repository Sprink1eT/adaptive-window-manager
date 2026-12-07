"""wm.ui.danger 模块的单元测试（纯 Python，Linux 可直接运行）。"""

from __future__ import annotations

from pathlib import Path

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
from wm.ui.danger import DangerAction, DangerError, DangerInfo, describe, execute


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


def test_clear_learning_uses_default_paths_when_uninjected(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """未显式传 store/learner 时，按 LOCALAPPDATA 默认路径清空数据库。"""
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    db_file = tmp_path / "AdaptiveWM" / "profiles.db"
    learn_file = tmp_path / "AdaptiveWM" / "learn.db"

    with ProfileStore(str(db_file)) as store:
        store.put(_make_profile("msedge.exe"))
        store.save_envelope(_make_envelope("msedge.exe"))

    learner = Learner(learn_file)
    _seed_learner(learner)
    learner.close()

    execute(DangerAction.CLEAR_LEARNING)

    with ProfileStore(str(db_file)) as store:
        assert store.list_all() == []
        assert store.list_envelopes() == []

    reopened = Learner(learn_file)
    try:
        assert reopened.recent_summary()["observations"] == 0
        assert reopened.recent_summary()["samples"] == 0
    finally:
        reopened.close()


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

        with pytest.raises(DangerError, match="回滚"):
            execute(DangerAction.CLEAR_LEARNING, store=store)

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

        with pytest.raises(DangerError, match="回滚"):
            execute(
                DangerAction.CLEAR_LEARNING,
                store=store,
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
        with pytest.raises(DangerError):
            execute(
                DangerAction.CLEAR_ALL_DATA,
                settings_path=settings_file,
                store=store,
                apply_settings=lambda _s: (_ for _ in ()).throw(RuntimeError("应用失败")),
            )
        assert store.list_all() == [p1]
        assert load_settings(settings_file) == original
