"""危险区不可逆操作的后端契约、影响范围说明与内存备份回滚执行（纯 Python）。

本模块不依赖 Qt 或 Win32 API，可在 Linux 上直接测试；供设置面板危险区（任务 59）调用。
"""

from __future__ import annotations

import contextlib
import math
import os
import sqlite3
import time
from collections.abc import Callable
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path
from typing import Any

from wm.settings import Settings, default_settings_path, load_settings, save_settings
from wm.store import ProfileStore, default_db_path
from wm.types import Profile, SizeEnvelope


class DangerAction(StrEnum):
    """危险区支持的三档不可逆操作。"""

    RESET_SETTINGS = "reset_settings"
    CLEAR_LEARNING = "clear_learning"
    CLEAR_ALL_DATA = "clear_all_data"


@dataclass(frozen=True)
class DangerInfo:
    """危险区确认对话框所需的文案与影响数量。"""

    action: DangerAction
    title: str
    summary: str
    affected_count: int
    confirm_label: str


class DangerError(RuntimeError):
    """危险区操作执行失败（已尝试内存备份回滚）时抛出的异常。"""


@dataclass(frozen=True)
class DangerContext:
    """危险区默认执行上下文（通常由运行中的主程序或测试注册）。

    clear_learning_fn 是额外钩子，不能代替可备份的活跃 learner。
    clear_all_fn 若提供则接管整项操作，必须自行处理执行失败时的回滚。
    """

    settings_path: Path | None = None
    apply_settings: Callable[[Settings], Any] | None = None
    store: ProfileStore | None = None
    learner: Any | None = None
    clear_learning_fn: Callable[[], None] | None = None
    clear_all_fn: Callable[[], None] | None = None


@dataclass(frozen=True)
class _FileBackup:
    """文件在内存里的回滚快照；``data is None`` 表示原文件不存在。"""

    path: Path
    data: bytes | None


@dataclass(frozen=True)
class _LearnerBackup:
    """活跃 ``Learner`` 的库表与内存态快照，用于失败回滚。"""

    learner: Any
    conn_backup: sqlite3.Connection
    focus_state: dict[str, Any] | None
    focus_current: str | None
    focus_switch_t: float | None
    wl_history: list[Any] | None
    wl_weights: dict[str, float] | None
    recent_apps: list[Any] | None


_DEFAULT_CONTEXT: DangerContext | None = None


def set_default_context(context: DangerContext | None) -> None:
    """注册或清除危险区默认执行上下文，使无参调用能路由到活跃实例。"""
    global _DEFAULT_CONTEXT
    _DEFAULT_CONTEXT = context


def get_default_context() -> DangerContext | None:
    """返回当前注册的危险区默认执行上下文（未注册时为 ``None``）。"""
    return _DEFAULT_CONTEXT


def _count_changed_settings(
    *,
    settings: Settings | None = None,
    settings_path: Path | None = None,
) -> int:
    """统计当前设置与默认 ``Settings()`` 不同的配置项数量。"""
    if settings is not None:
        current_obj = settings.validate()
    else:
        target = settings_path if settings_path is not None else default_settings_path()
        current_obj = load_settings(target) if target.exists() else Settings()
    defaults = Settings().to_dict()
    current = current_obj.to_dict()
    return sum(1 for key, default_val in defaults.items() if current.get(key) != default_val)


def _count_learner_samples(learner: Any) -> int:
    """从学习器公开摘要统计偏好学习样本数（观察记录 + 选择历史）。"""
    summary_fn = getattr(learner, "recent_summary", None)
    if not callable(summary_fn):
        return 0
    summary = summary_fn()
    if not isinstance(summary, dict):
        return 0
    obs = int(summary.get("observations", 0))
    samples = int(summary.get("samples", 0))
    return max(0, obs) + max(0, samples)


def _count_learn_db_readonly(learn_file: Path) -> int:
    """只读统计学习库中的样本数，避免另建 ``Learner`` 实例。"""
    if not learn_file.exists():
        return 0
    uri = f"{learn_file.resolve().as_uri()}?mode=ro"
    try:
        conn = sqlite3.connect(uri, uri=True)
    except sqlite3.Error:
        return 0
    try:
        obs = int(conn.execute("SELECT COUNT(*) FROM observations").fetchone()[0])
        choices = int(conn.execute("SELECT COUNT(*) FROM choices").fetchone()[0])
        return max(0, obs) + max(0, choices)
    except sqlite3.Error:
        return 0
    finally:
        conn.close()


def _count_store_items(
    store: ProfileStore | None,
    profile_count: int | None,
    envelope_count: int | None,
) -> tuple[int, int]:
    """统计配置库中的尺寸记录数与尺寸包络数（只读）。"""
    if profile_count is not None and envelope_count is not None:
        return max(0, profile_count), max(0, envelope_count)
    if store is not None:
        p_val = len(store.list_all()) if profile_count is None else profile_count
        e_val = len(store.list_envelopes()) if envelope_count is None else envelope_count
        return max(0, p_val), max(0, e_val)
    db_file = Path(default_db_path())
    if not db_file.exists():
        return max(0, profile_count or 0), max(0, envelope_count or 0)
    with ProfileStore(str(db_file)) as tmp_store:
        p_val = len(tmp_store.list_all()) if profile_count is None else profile_count
        e_val = len(tmp_store.list_envelopes()) if envelope_count is None else envelope_count
    return max(0, p_val), max(0, e_val)


def _count_learning_samples(learner: Any | None, learning_count: int | None) -> int:
    """统计学习库中的偏好样本数（只读）。"""
    if learning_count is not None:
        return max(0, learning_count)
    if learner is not None:
        return _count_learner_samples(learner)
    from wm.learn import default_db_path as learn_default_db_path

    return _count_learn_db_readonly(learn_default_db_path())


def _describe_reset(settings: Settings | None, settings_path: Path | None) -> DangerInfo:
    changed = _count_changed_settings(settings=settings, settings_path=settings_path)
    return DangerInfo(
        action=DangerAction.RESET_SETTINGS,
        title="恢复默认设置",
        summary=(
            f"将把全部设置恢复为默认值（当前有 {changed} 项设置与默认不同），"
            "包括快捷键、外观与规则开关；不会删除已记住的窗口尺寸与学习数据。"
            "此操作无法撤销。"
        ),
        affected_count=changed,
        confirm_label="恢复默认设置",
    )


def _describe_clear_learning(p_count: int, e_count: int, l_count: int) -> DangerInfo:
    total = p_count + e_count + l_count
    return DangerInfo(
        action=DangerAction.CLEAR_LEARNING,
        title="清除已学习的偏好与尺寸缓存",
        summary=(
            f"将永久清空 {p_count} 条已记住的窗口尺寸、{e_count} 条尺寸包络缓存与 "
            f"{l_count} 条偏好学习样本（共 {total} 条数据），不影响当前软件设置。"
            "此操作无法撤销。"
        ),
        affected_count=total,
        confirm_label="清除学习与缓存",
    )


def _clear_all_files(settings_path: Path | None) -> tuple[list[Path], list[Path], list[Path]]:
    """枚举与只读清单一致的问卷、日志和调试图片，不创建目录。"""
    base = (settings_path if settings_path is not None else default_settings_path()).parent
    survey = [base / "survey" / "responses.jsonl", base / "survey" / "participant.txt"]
    logs = [base / "awm.log", base / "awm-hang.log"]
    debug = base / "debug"
    images = (
        sorted(path for path in debug.iterdir() if path.is_file() and path.suffix.lower() == ".png")
        if debug.is_dir()
        else []
    )
    return survey, logs, images


def describe(
    action: DangerAction,
    *,
    settings: Settings | None = None,
    settings_path: Path | None = None,
    store: ProfileStore | None = None,
    profile_count: int | None = None,
    envelope_count: int | None = None,
    learning_count: int | None = None,
    learner: Any | None = None,
    extra_count: int | None = None,
) -> DangerInfo:
    """生成指定危险操作的中文确认文案与影响数量（纯只读）。"""
    ctx = _DEFAULT_CONTEXT
    eff_path = settings_path if settings_path is not None else (ctx.settings_path if ctx else None)
    eff_store = store if store is not None else (ctx.store if ctx else None)
    eff_learner = learner if learner is not None else (ctx.learner if ctx else None)

    if action is DangerAction.RESET_SETTINGS:
        return _describe_reset(settings, eff_path)
    p_count, e_count = _count_store_items(eff_store, profile_count, envelope_count)
    l_count = _count_learning_samples(eff_learner, learning_count)
    if action is DangerAction.CLEAR_LEARNING:
        return _describe_clear_learning(p_count, e_count, l_count)
    if action is DangerAction.CLEAR_ALL_DATA:
        changed = _count_changed_settings(settings=settings, settings_path=eff_path)
        try:
            survey, logs, images = _clear_all_files(eff_path)
            survey_count = sum(path.is_file() for path in survey)
            log_count = sum(path.is_file() for path in logs)
        except OSError as exc:
            raise DangerError(f"无法读取本地数据清单: {exc}") from exc
        extra = max(0, extra_count or 0)
        total = (
            changed + p_count + e_count + l_count + survey_count + log_count + len(images) + extra
        )
        extra_text = f"、其他 {extra} 项" if extra else ""
        return DangerInfo(
            action=action,
            title="清除全部本地数据",
            summary=(
                f"将恢复 {changed} 项已修改的设置，清除 {p_count} 条尺寸、"
                f"{e_count} 条尺寸包络、{l_count} 条学习样本；"
                f"删除 {survey_count} 个问卷文件、{len(images)} 张调试截图，"
                f"清空 {log_count} 个日志文件的内容{extra_text}（已统计 {total} 项），"
                "并清除其他学习记录。此操作无法撤销。"
            ),
            affected_count=total,
            confirm_label="清除全部数据",
        )
    raise DangerError(f"未知的危险操作: {action!r}")


def _write_bytes_atomic(target: Path, data: bytes) -> None:
    """使用临时文件原子写回备份字节，避免回滚写一半中断留下损坏文件。"""
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(target.suffix + ".bak.tmp")
    try:
        tmp.write_bytes(data)
        os.replace(tmp, target)
    finally:
        tmp.unlink(missing_ok=True)


def _snapshot_file(path: Path) -> _FileBackup:
    """在内存里备份文件字节；读取失败时抛出 ``DangerError``。"""
    try:
        data = path.read_bytes() if path.exists() else None
    except OSError as exc:
        raise DangerError(f"无法备份文件 {path}: {exc}") from exc
    return _FileBackup(path=path, data=data)


def _restore_file(backup: _FileBackup) -> None:
    """按内存快照恢复文件；原文件不存在时删除新建文件。"""
    if backup.data is None:
        backup.path.unlink(missing_ok=True)
    else:
        _write_bytes_atomic(backup.path, backup.data)


def _restore_settings(
    backup: _FileBackup,
    backup_settings: Settings,
    apply_settings: Callable[[Settings], Any] | None,
) -> None:
    """恢复设置文件，并确认运行态设置也已恢复。"""
    try:
        if apply_settings is not None:
            _apply_and_verify_settings(apply_settings, backup_settings)
    finally:
        _restore_file(backup)


def _apply_and_verify_settings(
    apply_settings: Callable[[Settings], Any],
    settings: Settings,
) -> None:
    """调用设置生效回调；若返回非空失败热键列表或 ``False`` 则视为应用失败。"""
    result = apply_settings(settings)
    if isinstance(result, (list, tuple, set, frozenset)) and result:
        failed = "、".join(str(item) for item in result)
        raise RuntimeError(f"部分默认快捷键注册失败（可能被占用）: {failed}")
    if result is False:
        raise RuntimeError("应用默认设置返回失败")


def _execute_reset_settings(
    *,
    settings_path: Path | None = None,
    apply_settings: Callable[[Settings], Any] | None = None,
) -> None:
    """重置为默认设置，失败时从内存备份回滚并抛 ``DangerError``。"""
    target = settings_path if settings_path is not None else default_settings_path()
    backup = _snapshot_file(target)
    backup_settings = load_settings(target) if backup.data is not None else Settings()
    defaults = Settings()
    try:
        save_settings(defaults, target)
        if apply_settings is not None:
            _apply_and_verify_settings(apply_settings, defaults)
    except Exception as exc:
        try:
            _restore_settings(backup, backup_settings, apply_settings)
        except Exception as rb_exc:
            raise DangerError(f"恢复默认设置失败: {exc}；回滚失败: {rb_exc}") from exc
        raise DangerError(f"恢复默认设置失败，已回滚原设置: {exc}") from exc


def _restore_store(
    store: ProfileStore | None,
    profiles: list[Profile],
    envelopes: list[SizeEnvelope],
) -> None:
    """将内存备份的 Profile 与 SizeEnvelope 写回配置库。"""
    if store is None:
        return
    for profile in profiles:
        store.put(profile)
    for envelope in envelopes:
        store.save_envelope(envelope)


def _clear_store_contents(
    store: ProfileStore,
    profiles: list[Profile],
    envelopes: list[SizeEnvelope],
) -> None:
    """清空配置库中的尺寸配置与尺寸包络表。"""
    for profile in profiles:
        store.delete(profile.key, profile.source)
    for envelope in envelopes:
        store.delete_envelope(envelope.app_id)


def _snapshot_learner(learner: Any) -> _LearnerBackup:
    """在内存里备份活跃 ``Learner`` 的数据库与内存追踪状态。"""
    lock = getattr(learner, "_lock", None)
    guard = lock if lock is not None else contextlib.nullcontext()
    conn_backup: sqlite3.Connection | None = None
    try:
        with guard:
            conn = getattr(learner, "_conn", None)
            if not isinstance(conn, sqlite3.Connection) or conn.in_transaction:
                raise DangerError("活跃学习器（learner）的数据库暂无法安全备份")
            conn_backup = sqlite3.connect(":memory:")
            conn.backup(conn_backup)
            focus = getattr(learner, "focus", None)
            focus_state = (
                focus.export_state()
                if focus is not None and callable(getattr(focus, "export_state", None))
                else None
            )
            wl = getattr(learner, "weights_learner", None)
            wl_history = list(wl._history) if wl is not None and hasattr(wl, "_history") else None
            wl_weights = dict(wl._w) if wl is not None and hasattr(wl, "_w") else None
            recent = getattr(learner, "_recent_apps", None)
            return _LearnerBackup(
                learner=learner,
                conn_backup=conn_backup,
                focus_state=focus_state,
                focus_current=getattr(focus, "_current", None),
                focus_switch_t=getattr(focus, "_switch_t", None),
                wl_history=wl_history,
                wl_weights=wl_weights,
                recent_apps=list(recent) if isinstance(recent, list) else None,
            )
    except Exception:
        if conn_backup is not None:
            conn_backup.close()
        raise


def _restore_learner(backup: _LearnerBackup | None) -> None:
    """从内存快照恢复活跃 ``Learner`` 的库表与内存追踪状态。"""
    if backup is None:
        return
    learner = backup.learner
    lock = getattr(learner, "_lock", None)
    guard = lock if lock is not None else contextlib.nullcontext()
    with guard:
        conn = getattr(learner, "_conn", None)
        if not isinstance(conn, sqlite3.Connection):
            raise DangerError("活跃学习器数据库连接不可用")
        # 如果删除中途报错，仍打开的事务会使 SQLite 拒绝恢复快照。
        conn.rollback()
        backup.conn_backup.backup(conn)
        focus = getattr(learner, "focus", None)
        if focus is not None and backup.focus_state is not None:
            focus.load_state(backup.focus_state)
            focus._current = backup.focus_current
            focus._switch_t = backup.focus_switch_t
        wl = getattr(learner, "weights_learner", None)
        if wl is not None:
            if backup.wl_history is not None:
                wl._history = list(backup.wl_history)
            if backup.wl_weights is not None:
                wl._w = dict(backup.wl_weights)
        recent = getattr(learner, "_recent_apps", None)
        if isinstance(recent, list) and backup.recent_apps is not None:
            recent[:] = backup.recent_apps


def _restore_learning_state(
    store: ProfileStore,
    profiles: list[Profile],
    envelopes: list[SizeEnvelope],
    learner_backup: _LearnerBackup,
) -> list[str]:
    """分别尝试恢复两个数据源，不能因其中一个失败而跳过另一个。"""
    errors: list[str] = []
    try:
        _restore_store(store, profiles, envelopes)
    except Exception as exc:
        errors.append(f"配置库：{exc}")
    try:
        _restore_learner(learner_backup)
    except Exception as exc:
        errors.append(f"学习器：{exc}")
    return errors


def _require_clear_learning_deps(
    store: ProfileStore | None,
    learner: Any | None,
) -> ProfileStore:
    """确认两个活跃数据源都可用于清空和失败回滚。"""
    if store is None:
        raise DangerError("未配置或注入活跃配置库（store），无法完整清空尺寸缓存")
    if learner is None:
        raise DangerError("必须提供可回滚的活跃学习器（learner）；清理回调不能代替学习器")
    return store


def _execute_clear_learning(
    *,
    store: ProfileStore | None,
    learner: Any | None,
    clear_learning_fn: Callable[[], None] | None,
    after_clear: Callable[[], None] | None = None,
) -> None:
    """配置库和活跃学习器在任何删除前先备份，后续步骤失败时也要恢复。"""
    active_store = _require_clear_learning_deps(store, learner)
    try:
        backup_profiles = active_store.list_all()
        backup_envelopes = active_store.list_envelopes()
        learner_backup = _snapshot_learner(learner)
    except Exception as exc:
        raise DangerError(f"无法备份尺寸缓存或学习数据，未执行清除: {exc}") from exc

    try:
        _clear_store_contents(active_store, backup_profiles, backup_envelopes)
        learner_backup.learner.clear_all()
        if clear_learning_fn is not None:
            clear_learning_fn()
        if after_clear is not None:
            after_clear()
    except Exception as exc:
        errors = _restore_learning_state(
            active_store, backup_profiles, backup_envelopes, learner_backup
        )
        if errors:
            raise DangerError(f"{exc}；回滚失败: {'；'.join(errors)}") from exc
        if isinstance(exc, DangerError):
            raise
        raise DangerError(f"清除学习与尺寸缓存失败，已回滚原数据: {exc}") from exc
    finally:
        learner_backup.conn_backup.close()


def _execute_clear_all(
    *,
    settings_path: Path | None = None,
    apply_settings: Callable[[Settings], Any] | None = None,
    store: ProfileStore | None = None,
    learner: Any | None = None,
    clear_learning_fn: Callable[[], None] | None = None,
    clear_all_fn: Callable[[], None] | None = None,
) -> None:
    """清除全部本地数据；默认路径复用设置、尺寸缓存与学习数据的回滚。"""
    if clear_all_fn is not None:
        try:
            clear_all_fn()
        except Exception as exc:
            raise DangerError(f"清除全部本地数据失败: {exc}") from exc
        return

    try:
        survey, logs, images = _clear_all_files(settings_path)
        backups = [_snapshot_file(path) for path in (*survey, *logs, *images)]
    except Exception as exc:
        raise DangerError(f"无法备份问卷、日志或调试截图，未执行清除: {exc}") from exc

    touched: list[_FileBackup] = []

    def clear_files_and_reset() -> None:
        for backup in backups:
            if backup.data is None:
                continue
            if backup.path in logs:
                # 截断可能部分写入，必须先登记以便失败时恢复。
                touched.append(backup)
                backup.path.write_bytes(b"")
            elif backup.path.exists():
                backup.path.unlink(missing_ok=True)
                touched.append(backup)
        _execute_reset_settings(settings_path=settings_path, apply_settings=apply_settings)

    try:
        _execute_clear_learning(
            store=store,
            learner=learner,
            clear_learning_fn=clear_learning_fn,
            after_clear=clear_files_and_reset,
        )
    except Exception as exc:
        errors = []
        for backup in touched:
            try:
                if backup.path in logs and backup.data is not None:
                    backup.path.write_bytes(backup.data)
                else:
                    _restore_file(backup)
            except Exception as rollback_exc:
                errors.append(str(rollback_exc))
        if errors:
            raise DangerError(f"{exc}；文件回滚失败: {'；'.join(errors)}") from exc
        raise


def execute(
    action: DangerAction,
    *,
    settings_path: Path | None = None,
    apply_settings: Callable[[Settings], Any] | None = None,
    store: ProfileStore | None = None,
    learner: Any | None = None,
    clear_learning_fn: Callable[[], None] | None = None,
    clear_all_fn: Callable[[], None] | None = None,
) -> None:
    """执行指定危险操作；优先用显式参数，缺省时复用已注册上下文，失败回滚并抛 ``DangerError``。"""
    ctx = _DEFAULT_CONTEXT
    eff_path = settings_path if settings_path is not None else (ctx.settings_path if ctx else None)
    eff_apply = (
        apply_settings if apply_settings is not None else (ctx.apply_settings if ctx else None)
    )
    eff_store = store if store is not None else (ctx.store if ctx else None)
    eff_learner = learner if learner is not None else (ctx.learner if ctx else None)
    eff_clear_learning = (
        clear_learning_fn
        if clear_learning_fn is not None
        else (ctx.clear_learning_fn if ctx else None)
    )
    eff_clear_all = (
        clear_all_fn if clear_all_fn is not None else (ctx.clear_all_fn if ctx else None)
    )

    if action is DangerAction.RESET_SETTINGS:
        _execute_reset_settings(settings_path=eff_path, apply_settings=eff_apply)
        return
    if action is DangerAction.CLEAR_LEARNING:
        _execute_clear_learning(
            store=eff_store, learner=eff_learner, clear_learning_fn=eff_clear_learning
        )
        return
    if action is DangerAction.CLEAR_ALL_DATA:
        _execute_clear_all(
            settings_path=eff_path,
            apply_settings=eff_apply,
            store=eff_store,
            learner=eff_learner,
            clear_learning_fn=eff_clear_learning,
            clear_all_fn=eff_clear_all,
        )
        return
    raise DangerError(f"未知的危险操作: {action!r}")


class HoldConfirm:
    """按住指定时长后确认；松手前必须由调用方持续 tick。"""

    def __init__(
        self, duration: float = 2.0, *, clock: Callable[[], float] = time.monotonic
    ) -> None:
        if not math.isfinite(duration) or duration <= 0:
            raise ValueError("确认时长必须大于零")
        self.duration = duration
        self._clock = clock
        self.confirmed: bool
        self.holding: bool
        self.reset()

    def _time(self, now: float | None) -> float:
        value = self._clock() if now is None else now
        if not math.isfinite(value):
            raise ValueError("时间必须是有限数值")
        return value

    def press(self, now: float | None = None) -> None:
        current = self._time(now)
        if not self.confirmed and not self.holding:
            self.holding = True
            self._started = current
            self._last = current

    def tick(self, now: float | None = None) -> bool:
        current = self._time(now)
        if self.holding and not self.confirmed:
            current = max(self._last, current)
            self._last = current
            self.progress = min(1.0, max(0.0, (current - self._started) / self.duration))
            if self.progress >= 1.0:
                self.confirmed = True
                self.holding = False
                return True
        return False

    def release(self) -> None:
        self.holding = False
        if not self.confirmed:
            self.progress = 0.0

    def reset(self) -> None:
        self.progress = 0.0
        self.confirmed = False
        self.holding = False
        self._started = 0.0
        self._last = 0.0


__all__ = [
    "DangerAction",
    "DangerContext",
    "DangerError",
    "DangerInfo",
    "HoldConfirm",
    "describe",
    "execute",
    "get_default_context",
    "set_default_context",
]
