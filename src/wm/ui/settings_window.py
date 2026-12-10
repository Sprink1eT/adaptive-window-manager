"""设置面板：常驻托盘程序的主界面（Windows 11 Fluent 2 风格）。

设置项通过防抖自动保存；危险操作在独立分区中要求强确认。
关闭按钮隐藏窗口，刷新计时器只在窗口可见时运行。
"""

from __future__ import annotations

import logging
import time
from collections.abc import Callable, Collection, Mapping
from dataclasses import replace
from pathlib import Path

from PySide6.QtCore import QPoint, Qt, QTimer, QVariantAnimation
from PySide6.QtGui import (
    QAccessible,
    QAccessibleEvent,
    QCloseEvent,
    QHideEvent,
    QPainter,
    QPixmap,
    QResizeEvent,
    QShowEvent,
)
from PySide6.QtWidgets import (
    QFileDialog,
    QGraphicsEffect,
    QHBoxLayout,
    QLabel,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

import wm
from wm import privacy
from wm import settings as settings_mod
from wm.hotkey import MOD_ALT, MOD_CONTROL, MOD_WIN, parse_hotkey
from wm.settings import Settings
from wm.status import (
    HotkeyProbe,
    HotkeyStatus,
    LearningBackend,
    PanelBackend,
    ProbeRecord,
    RuntimeStatus,
)
from wm.types import Anchor, Profile, ProfileKey, ProfileSource
from wm.ui import motion, texts
from wm.ui import panel_format as pf
from wm.ui.app_icon import app_icon, render_app_icon
from wm.ui.autosave import AutosaveController, SaveState
from wm.ui.danger import DangerAction, DangerError, DangerInfo, describe
from wm.ui.pages.common import TIER_WIDE, layout_tier, nav_compact
from wm.ui.pages.general import GeneralPage
from wm.ui.pages.learning import LearningPage
from wm.ui.pages.overview import OverviewPage, runtime_state
from wm.ui.pages.profiles import MSG_EMPTY_ALL, MSG_EMPTY_FILTERED, ProfilesPage
from wm.ui.pages.rules import RulesPage
from wm.ui.pages.visuals import ContentLayer, ElidedLabel, StatusDot
from wm.ui.tokens import OFFSET, SIZE, SPACE
from wm.ui.widgets import (
    ConfirmDialog,
    FluentWindow,
    NavRail,
    Page,
    text_label,
)

logger = logging.getLogger(__name__)
_SLOW_SWITCH_S = 0.04  # 换页同步部分的告警阈值
_SLOW_FRAME_S = 0.08  # 换页动画单帧间隔的告警阈值

WINDOW_TITLE = "自适应窗口管理器 · 设置"
REFRESH_INTERVAL_MS = 1000
STATUS_CLEAR_MS = 6000

# 默认 / 最小窗口尺寸（逻辑像素，4 px 栅格）
DEFAULT_SIZE = (1040, 700)
MIN_SIZE = (640, 480)

MSG_NO_WINDOW = "该应用当前没有打开的窗口"
MSG_SAVED = "已保存"
MSG_REPROBE_STARTED = "已开始重新探测"

# 导航：(key, 图标, 文字)
NAV_ITEMS: list[tuple[str, str, str]] = [
    ("overview", "overview", "概览"),
    ("profiles", "library", "配置库"),
    ("rules", "ruler", "规则与策略"),
    ("learning", "sparkle", "偏好学习"),
    ("general", "settings", "通用与快捷键"),
]

__all__ = [
    "MSG_EMPTY_ALL",
    "MSG_EMPTY_FILTERED",
    "MSG_NO_WINDOW",
    "MSG_REPROBE_STARTED",
    "MSG_SAVED",
    "SettingsWindow",
    "gallery_screens",
]


class _SlideFadeEffect(QGraphicsEffect):
    """页面进入效果：整页按进度淡入并从下方上浮（共享轴 Y）。"""

    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent)
        self._progress = 0.0
        self._snapshot: tuple[QPixmap, QPoint] | None = None  # 动画期间页面内容不变：只截一次

    def set_progress(self, value: float) -> None:
        self._progress = min(1.0, max(0.0, value))
        self.update()

    def draw(self, painter: QPainter) -> None:
        if self._snapshot is None:
            pixmap = self.sourcePixmap(Qt.CoordinateSystem.LogicalCoordinates)
            top_left = self.sourceBoundingRect(Qt.CoordinateSystem.LogicalCoordinates).topLeft()
            self._snapshot = (pixmap, top_left.toPoint())
        pixmap, offset = self._snapshot
        if pixmap.isNull():
            return
        dy = round((1.0 - self._progress) * OFFSET["enter"])
        painter.save()
        painter.setOpacity(self._progress)
        painter.drawPixmap(offset.x(), offset.y() + dy, pixmap)
        painter.restore()


class _NavHeader(QWidget):
    """导航栏顶部：应用图标 + 名称 + 运行状态（小圆点 + 文字）。收起时只留图标。"""

    ICON = 24

    def __init__(self) -> None:
        super().__init__()
        self._icon = QLabel()
        self._icon.setFixedSize(self.ICON, self.ICON)
        self._paused: bool | None = None
        self.name_label = text_label("自适应窗口管理器", "section")
        self.dot = StatusDot("success")
        self.state_label = text_label("运行中", "caption")
        state = QHBoxLayout()
        state.setContentsMargins(0, 0, 0, 0)
        state.setSpacing(SPACE["sm"] - SPACE["xxs"])
        state.addWidget(self.dot, 0, Qt.AlignmentFlag.AlignVCenter)
        state.addWidget(self.state_label, 1)
        self._texts = QWidget()
        texts = QVBoxLayout(self._texts)
        texts.setContentsMargins(0, 0, 0, 0)
        texts.setSpacing(0)
        texts.addWidget(self.name_label)
        texts.addLayout(state)
        self._layout = QHBoxLayout(self)
        self._layout.setSpacing(SPACE["md"])
        self._layout.addWidget(self._icon, 0, Qt.AlignmentFlag.AlignVCenter)
        self._layout.addWidget(self._texts, 1)
        self.set_compact(False)
        self.set_state("运行中", "success", paused=False)

    def set_compact(self, compact: bool) -> None:
        # 图标中心与导航项图标中心对齐：展开时导航图标中心在 14 + 9 = 23，收起时在正中
        rail_inner = SIZE["nav_width_compact"] - 2 * SPACE["sm"]
        left = (rail_inner - self.ICON) // 2 if compact else 14 + 9 - self.ICON // 2
        self._layout.setContentsMargins(left, SPACE["md"], 0, SPACE["md"])
        self._texts.setVisible(not compact)

    def set_state(self, text: str, tone: str, *, paused: bool) -> None:
        self.state_label.setText(text)
        self.dot.set_tone(tone)
        self._icon.setToolTip(f"自适应窗口管理器 · {text}")
        if paused != self._paused:
            self._paused = paused
            dpr = self.devicePixelRatioF()
            pm = render_app_icon(round(self.ICON * dpr), paused=paused)
            pm.setDevicePixelRatio(dpr)
            self._icon.setPixmap(pm)


class SettingsWindow(FluentWindow):
    """设置面板顶层窗口。"""

    def __init__(self, backend: PanelBackend, *, backdrop: bool = True) -> None:
        super().__init__(backdrop=backdrop)
        self._backend = backend
        self._paused = False
        self._profiles: list[Profile] = []
        self._records_signature: object = None
        self._autostart_state = False  # 开机自启的“最后一次已知状态”，失败回滚时用
        self._last_failed_hotkeys: list[str] = []
        self._loading = False
        self._base_settings = Settings()
        self._tier = ""
        self._fade_anim: object = None
        self._fade_page: QWidget | None = None

        self.setObjectName("SettingsWindow")
        self.setWindowTitle(WINDOW_TITLE)
        self.setWindowIcon(app_icon())
        self.setMinimumSize(*MIN_SIZE)
        self.resize(*DEFAULT_SIZE)

        # -- 页面
        self._overview = OverviewPage(
            on_toggle_pause=self._on_toggle_pause, on_navigate=self.navigate
        )
        self._profiles_page = ProfilesPage(
            on_reprobe=self._on_reprobe, on_delete=self._on_delete, on_refresh=self.refresh_profiles
        )
        self._rules = RulesPage(on_changed=self._mark_dirty)
        self._learning = LearningPage(
            on_changed=self._mark_dirty,
            on_pause=self._on_learn_pause,
            on_import=self._on_learn_import,
            on_clear=self._on_learn_clear,
        )
        self._general = GeneralPage(
            on_hotkey_changed=self._on_hotkey_changed,
            on_reset_hotkey=self._reset_hotkey,
            on_open_log=lambda: self._safe_call(self._backend.open_log),
            on_open_data_dir=lambda: self._safe_call(self._backend.open_data_dir),
            on_changed=self._mark_dirty,
            on_inventory=self._show_inventory,
            on_danger=self._run_danger,
            on_begin_recording=self._prepare_recording,
        )
        for card in self._general.hotkey_cards.values():
            card.configure(
                self._probe_hotkey,
                self._suggest_hotkeys,
                self._swap_hotkey,
                lambda: self._backend.suspend_for_recording(),
                lambda: self._backend.resume_after_recording(),
                self.show_message,
            )
        self._general.keyboard_preset.currentChanged.connect(self._mark_preset_dirty)
        self._general.reset_all_btn.clicked.connect(self._reset_all_hotkeys)
        self._pages: dict[str, Page] = {
            "overview": self._overview,
            "profiles": self._profiles_page,
            "rules": self._rules,
            "learning": self._learning,
            "general": self._general,
        }
        self._stack = QStackedWidget()
        for page in self._pages.values():
            self._stack.addWidget(page)

        # -- 导航栏
        self._nav = NavRail()
        self._nav_header = _NavHeader()
        self._nav.add_widget(self._nav_header)
        self._nav.layout().addSpacing(SPACE["xs"])  # type: ignore[union-attr]
        for key, icon, text in NAV_ITEMS:
            self._nav.add_item(key, icon, text)
        self._nav.add_stretch()
        self._version_label = text_label(f"v{wm.__version__}", "caption")
        self._version_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._nav.add_widget(self._version_label)
        self._nav.currentChanged.connect(self._on_nav_changed)

        # 状态显示在内容标题区，不占据底部操作栏。
        self._status_bar = ElidedLabel("", "secondary")
        self._status_bar.setObjectName("settings.save_status")
        status = QHBoxLayout()
        status.setContentsMargins(SPACE["xl"], SPACE["sm"], SPACE["xl"], 0)
        status.addStretch(1)
        status.addWidget(self._status_bar)
        self._content = ContentLayer()
        content = QVBoxLayout(self._content)
        content.setContentsMargins(0, 0, 0, 0)
        content.setSpacing(0)
        content.addLayout(status)
        content.addWidget(self._stack, 1)

        root = QHBoxLayout(self)
        root.setContentsMargins(0, 0, 0, 0)
        root.setSpacing(0)
        root.addWidget(self._nav)
        root.addWidget(self._content, 1)

        # -- 兼容旧测试 / 调用方的内部属性名
        self._hotkey_edits = {n: c.edit for n, c in self._general.hotkey_cards.items()}
        self._hotkey_errors = {n: c.error_label for n, c in self._general.hotkey_cards.items()}
        self._profile_table = self._profiles_page.table
        self._search = self._profiles_page.search
        self._reprobe_btn = self._profiles_page.reprobe_btn
        self._delete_btn = self._profiles_page.delete_btn
        self._empty_label = self._profiles_page.empty_state.title_label
        self._records_table = self._overview.records_table
        self._light_label = self._overview.light_label
        self._pause_btn = self._overview.pause_btn
        self._ratio_spin = self._rules.ratio_spin
        self._timeout_spin = self._rules.timeout_spin
        self._overlay_check = self._rules.overlay_check
        self._video_hint_check = self._rules.video_hint_check
        self._arrange_enabled_check = self._rules.arrange_enabled_check
        self._autostart_check = self._general.autostart_check
        self._info_labels: dict[str, QLabel] = {
            **self._overview.info_labels,
            "db": self._general.db_label,
            "log": self._general.log_label,
        }
        self._autostart_check.toggled.connect(self._on_autostart_toggled)

        # -- 定时器
        self._status_clear_timer = QTimer(self)
        self._status_clear_timer.setSingleShot(True)
        self._status_clear_timer.timeout.connect(lambda: self._status_bar.setText(""))
        # 只在可见时运行，隐藏到托盘后不占 CPU
        self._timer = QTimer(self)
        self._timer.setInterval(REFRESH_INTERVAL_MS)
        self._timer.timeout.connect(self.refresh_status)

        self._apply_tier(layout_tier(self.width()))
        self._load_settings_into_widgets(self._backend.get_settings())
        self._create_autosave()
        self.refresh_status()
        self.refresh_profiles()
        # 开机自启只在启动时从后端读一次；之后以用户操作为准，避免定时刷新冲掉开关
        self._autostart_state = self._backend.runtime_status().autostart_enabled
        self._set_autostart_checked(self._autostart_state)

    # ------------------------------------------------------------------ 公共 API

    def show_and_raise(self) -> None:
        """显示、取消最小化并置前（托盘“打开设置”调用）。"""
        self.refresh_profiles()
        if self.isMinimized():
            self.setWindowState(self.windowState() & ~Qt.WindowState.WindowMinimized)
        self.show()
        self.raise_()
        self.activateWindow()
        self.refresh_status()

    def refresh_status(self) -> None:
        """刷新运行状态（概览、导航栏状态、快捷键徽章、路径）；内容没变就不重建。"""
        try:
            status = self._backend.runtime_status()
            records = self._backend.recent_records()
        except Exception:  # 刷新失败不能让定时器弹异常框
            logger.exception("刷新运行状态失败")
            return
        self._update_status(status)
        self._overview.update_records(records)
        self.refresh_learning()

    def _learning_backend(self) -> LearningBackend | None:
        """后端实现了 ``LearningBackend`` 才返回它（假后端 / 无学习器时为 ``None``）。"""
        need = ("learning_summary", "pause_learning", "clear_learning", "import_survey")
        if all(callable(getattr(self._backend, n, None)) for n in need):
            return self._backend  # type: ignore[return-value]
        return None

    def refresh_learning(self) -> None:
        """刷新“偏好学习”页的统计；页面不可见时跳过，避免每秒查库。"""
        backend = self._learning_backend()
        self._learning.set_available(backend is not None)
        if backend is None or self._stack.currentWidget() is not self._learning:
            return
        try:
            summary = backend.learning_summary()
        except Exception:
            logger.exception("读取学习摘要失败")
            return
        self._learning.set_summary(summary, time.time())

    def _on_learn_pause(self) -> None:
        backend = self._learning_backend()
        if backend is None:
            return
        seconds = 0.0 if self._learning.paused else float(texts.LEARN_PAUSE_SECONDS)
        self._safe_call(lambda: backend.pause_learning(seconds))
        self.refresh_learning()

    def _on_learn_import(self) -> None:
        backend = self._learning_backend()
        if backend is None:
            return
        path, _ = QFileDialog.getOpenFileName(
            self, texts.LEARN_IMPORT_TITLE, "", texts.LEARN_IMPORT_FILTER
        )
        if not path:
            return
        try:
            count = backend.import_survey(path)
        except Exception:
            logger.exception("导入问卷结果失败")
            self.show_message(texts.LEARN_IMPORT_FAILED)
            return
        self.show_message(f"已导入 {count} 条样本")
        self.refresh_learning()

    def _on_learn_clear(self) -> None:
        backend = self._learning_backend()
        if backend is None:
            return
        if not ConfirmDialog.ask(
            self,
            texts.LEARN_CLEAR_CONFIRM_TITLE,
            texts.LEARN_CLEAR_CONFIRM_TEXT,
            texts.LEARN_CLEAR_BTN,
            danger=True,
        ):
            return
        try:
            backend.clear_learning()
        except Exception:
            logger.exception("清除学习数据失败")
            self.show_message("清除失败，详情见日志")
            return
        self.show_message(texts.LEARN_CLEARED)
        self.refresh_learning()

    def refresh_profiles(self) -> None:
        """重新读取已记住的尺寸并按搜索框 / 来源筛选显示。"""
        try:
            self._profiles = list(self._backend.list_profiles())
        except Exception:
            logger.exception("读取已记住的尺寸失败")
            self._profiles = []
        self._profiles_page.set_profiles(self._profiles)
        manual = sum(1 for p in self._profiles if p.source is ProfileSource.MANUAL)
        self._overview.set_profile_stats(len(self._profiles), manual)

    def show_message(self, text: str) -> None:
        """在底部命令栏显示一条几秒后自动消失的提示。"""
        self._status_bar.setText(text)
        self._status_clear_timer.start(STATUS_CLEAR_MS)

    def collect_settings(self) -> Settings:
        """把快捷键 + 规则页的控件内容收集成 ``Settings``。"""
        hotkeys = {
            name: pf.sequence_to_combo(edit.keySequence())
            for name, edit in self._hotkey_edits.items()
        }
        # 边缘条的开关 / 位置不在设置页表单里，运行中会被托盘、快捷键、拖动改掉；
        # 必须取最新值，否则“应用”会用打开页面时的旧快照把它们回滚。
        latest = self._backend.get_settings()
        return replace(
            self._base_settings,
            hotkeys=hotkeys,
            keyboard_preset=self._general.keyboard_preset.current_key(),
            motion_style=self._general.motion_style.current_key(),
            motion_style_speed=self._general.motion_style_speed.current_key(),
            launch_animation_always=self._general.launch_animation_check.isChecked(),
            height_style=self._rules.height_style(),
            custom_ratio=round(self._ratio_spin.value(), 2),
            toast_timeout_s=self._timeout_spin.value(),
            show_progress_overlay=self._overlay_check.isChecked(),
            video_hint_enabled=self._video_hint_check.isChecked(),
            arrange_enabled=self._arrange_enabled_check.isChecked(),
            observe_enabled=self._learning.observe_check.isChecked(),
            learning_retention_days=int(self._general.retention.current_key()),
            floating_capsule_enabled=latest.floating_capsule_enabled,
            floating_capsule_edge=latest.floating_capsule_edge,
            floating_capsule_y_ratio=latest.floating_capsule_y_ratio,
        )

    def validate_hotkeys(self) -> bool:
        """校验快捷键：合法、带修饰键、互不重复；错误显示在对应行的说明位置。"""
        seen: dict[tuple[int, int], str] = {}
        ok = True
        for name, edit in self._hotkey_edits.items():
            combo = pf.sequence_to_combo(edit.keySequence())
            error = ""
            if not combo:
                error = "请设置一个快捷键"
            else:
                try:
                    parsed = parse_hotkey(combo)
                except ValueError as exc:
                    error = f"不能使用这个组合：{exc}"
                else:
                    if not parsed[0] & (MOD_CONTROL | MOD_ALT | MOD_WIN):
                        error = (
                            "必须包含 Ctrl、Alt 或 Win 之一（只用 Shift 会让该字母无法正常输入）"
                        )
                    elif parsed in seen:
                        other = settings_mod.HOTKEY_LABELS.get(seen[parsed], seen[parsed])
                        error = f"与“{other}”重复，请换一个组合"
                    else:
                        seen[parsed] = name
            self._general.hotkey_cards[name].set_error(error)
            ok = ok and not error
        return ok

    # ------------------------------------------------------------------ 导航

    def navigate(self, key: str, *, animate: bool = True) -> None:
        """切到某一页（``overview`` / ``profiles`` / ``rules`` / ``general``）。"""
        if key not in self._pages:
            return
        if self._nav.current_key() != key:
            # 屏蔽信号：这里自己决定要不要动画，不走 currentChanged 的默认（有动画）路径
            blocked = self._nav.blockSignals(True)
            self._nav.set_current(key)
            self._nav.blockSignals(blocked)
        self._show_page(key, animate=animate)

    def current_page_key(self) -> str:
        return self._nav.current_key()

    def _on_nav_changed(self, key: str) -> None:
        self._show_page(key, animate=True)

    def _show_page(self, key: str, *, animate: bool) -> None:
        page = self._pages[key]
        if key == "general":
            self._show_migration_notice()
        else:
            self._general.migration_notice.hide()
        if self._stack.currentWidget() is page:
            return
        t0 = time.perf_counter()
        self._stack.setCurrentWidget(page)
        t1 = time.perf_counter()
        if page is self._learning:
            self.refresh_learning()
        t2 = time.perf_counter()
        if t2 - t0 > _SLOW_SWITCH_S:  # 换页同步部分超过 40 ms 才记，便于定位“偶发卡顿”
            logger.warning(
                "设置页换页偏慢: %s 切换 %.0f ms，刷新学习页 %.0f ms",
                key,
                (t1 - t0) * 1000,
                (t2 - t1) * 1000,
            )
        duration = motion.duration("normal") if animate else 0
        if duration <= 0 or not self.isVisible():
            return
        # 上一次淡入还没结束就切页：先收尾，否则它的 step 回调会去操作已被替换（销毁）的效果对象
        self._finish_fade()
        # 新页淡入（Fluent 的“页面进入”）；结束后去掉效果，避免一直离屏渲染
        effect = _SlideFadeEffect(page)
        effect.set_progress(0.0)
        page.setGraphicsEffect(effect)
        # 共享轴 Y：新页从下方 8 px 上浮并淡入（强调减速，250 ms）
        anim = motion.make_animation(page, 0.0, 1.0, speed="normal", curve="emphasized_decel")

        last = [time.perf_counter()]

        def step(value: object) -> None:
            if isinstance(value, float):
                now = time.perf_counter()
                if now - last[0] > _SLOW_FRAME_S:
                    logger.warning(
                        "设置页换页动画掉帧: %s 帧间隔 %.0f ms", key, (now - last[0]) * 1000
                    )
                last[0] = now
                effect.set_progress(value)

        anim.valueChanged.connect(step)
        anim.finished.connect(self._finish_fade)
        anim.start()
        self._fade_anim = anim
        self._fade_page = page

    def _finish_fade(self) -> None:
        anim, page = self._fade_anim, self._fade_page
        self._fade_anim = self._fade_page = None
        if isinstance(anim, QVariantAnimation):
            anim.stop()
            anim.deleteLater()
        if page is not None:
            page.setGraphicsEffect(None)  # type: ignore[arg-type]

    # ------------------------------------------------------------------ 响应式

    @property
    def layout_tier(self) -> str:
        return self._tier

    def resizeEvent(self, event: QResizeEvent) -> None:  # noqa: N802
        super().resizeEvent(event)
        self._apply_tier(layout_tier(event.size().width()))

    def _apply_tier(self, tier: str) -> None:
        if tier == self._tier:
            return
        self._tier = tier
        compact = nav_compact(tier)
        self._nav.set_compact(compact)
        self._nav_header.set_compact(compact)
        self._version_label.setVisible(tier == TIER_WIDE)
        for page in (self._overview, self._profiles_page, self._rules, self._general):
            page.set_tier(tier)

    # ------------------------------------------------------------------ 窗口事件

    def closeEvent(self, event: QCloseEvent) -> None:  # noqa: N802
        """关闭 = 隐藏：托盘程序要常驻。"""
        event.ignore()
        self._finish_recording()
        self._autosave.flush()
        if self._autosave.has_pending_or_failed and not ConfirmDialog.ask(
            self, "设置尚未保存", "保存失败或仍有未写入的更改，仍要关闭吗？", "关闭", danger=True
        ):
            return
        self.hide()

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802
        super().showEvent(event)
        self._timer.start()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802
        self._finish_recording()
        self._general.migration_notice.hide()
        super().hideEvent(event)
        self._timer.stop()

    # ------------------------------------------------------------------ 运行状态

    def _safe_call(self, func: Callable[[], None]) -> None:
        try:
            func()
        except Exception:
            logger.exception("调用失败")
            self.show_message("操作失败，详情见日志")

    def _update_status(self, status: RuntimeStatus) -> None:
        self._paused = status.paused
        text, tone, _title = runtime_state(status)
        self._nav_header.set_state(text, tone, paused=status.paused)
        self._overview.update_status(status)
        self._general.set_paths(status.db_path, status.log_path)
        self._general.set_hotkey_statuses(status.hotkeys)

    def _on_toggle_pause(self) -> None:
        self._safe_call(lambda: self._backend.set_paused(not self._paused))
        self.refresh_status()

    # ------------------------------------------------------------------ 配置库

    def _selected_profile(self) -> Profile | None:
        return self._profiles_page.selected_profile()

    def _on_reprobe(self) -> None:
        profile = self._selected_profile()
        if profile is None:
            return
        try:
            started = self._backend.reprobe_profile(profile)
        except Exception:
            logger.exception("重新探测失败")
            self.show_message("重新探测失败，详情见日志")
            return
        self.show_message(MSG_REPROBE_STARTED if started else MSG_NO_WINDOW)

    def _on_delete(self) -> None:
        profile = self._selected_profile()
        if profile is None:
            return
        name = profile.key.process_name
        rule = f"（{profile.key.title_rule}）" if profile.key.title_rule else ""
        if not ConfirmDialog.ask(
            self,
            "删除这条配置？",
            f"将删除“{name}”{rule}记住的尺寸。下次适配该应用时会重新探测。",
            "删除",
            danger=True,
        ):
            return
        try:
            self._backend.delete_profile(profile)
        except Exception:
            logger.exception("删除失败")
            self.show_message("删除失败，详情见日志")
            return
        self.refresh_profiles()
        self.show_message("已删除")

    # ------------------------------------------------------------------ 快捷键 / 设置

    def _on_hotkey_changed(self, name: str) -> None:
        self._general.refresh_badges()
        if self._loading or not self.validate_hotkeys():
            return
        self._autosave.schedule_settings(self.collect_settings())
        if not self._autosave.flush():
            saved = self._autosave.saved_settings
            for action, card in self._general.hotkey_cards.items():
                card.set_combo(saved.hotkeys.get(action, ""))
            failed_names = self._last_failed_hotkeys or [name]
            for failed_name in failed_names:
                if failed_name in self._general.hotkey_cards:
                    self._general.hotkey_cards[failed_name].set_error(
                        "快捷键注册或保存失败，已恢复原值"
                    )
            self._general.refresh_badges()
            self._autosave.stop()
            self._create_autosave()
            self._autosave.state = SaveState.FAILED
            draft = self.collect_settings()
            if draft != self._autosave.saved_settings:
                self._autosave.schedule_settings(draft)

    def _draft_hotkeys(self) -> dict[str, str]:
        return {name: card.combo() for name, card in self._general.hotkey_cards.items()}

    def _probe_hotkey(self, combo: str, action: str) -> HotkeyProbe:
        return self._backend.probe_combo(combo, ignore=action, draft_hotkeys=self._draft_hotkeys())

    def _suggest_hotkeys(self, combo: str, action: str) -> list[str]:
        return self._backend.suggest_alternatives(
            combo, ignore=action, draft_hotkeys=self._draft_hotkeys()
        )

    def _swap_hotkey(self, action: str, combo: str) -> None:
        self._finish_recording()
        self._clear_hotkey_candidates()
        try:
            key = parse_hotkey(combo)
            other = next(
                name
                for name, value in self._draft_hotkeys().items()
                if name != action and parse_hotkey(value) == key
            )
        except (ValueError, StopIteration):
            self.show_message("未找到冲突的快捷键，请重新录制")
            return
        card = self._general.hotkey_cards[action]
        old = card.combo()
        card.set_combo(combo)
        self._general.hotkey_cards[other].set_combo(old)
        card.set_error("")
        self._on_hotkey_changed(action)

    def _reset_hotkey(self, name: str) -> None:
        self._reset_hotkeys([name])

    def _reset_all_hotkeys(self) -> None:
        self._reset_hotkeys(None)

    def _finish_recording(self) -> None:
        for card in self._general.hotkey_cards.values():
            card.edit.finish(cancel=True)

    def _clear_hotkey_candidates(self) -> None:
        for card in self._general.hotkey_cards.values():
            card._clear_candidate()

    def _reset_hotkeys(self, names: list[str] | None) -> None:
        self._finish_recording()
        self._clear_hotkey_candidates()
        targets = set(names if names is not None else settings_mod.DEFAULT_HOTKEYS)
        updated = dict(self._backend.get_settings().hotkeys)
        updated.update({name: settings_mod.DEFAULT_HOTKEYS[name] for name in targets})
        try:
            draft = self._draft_hotkeys()
            draft.update({name: settings_mod.DEFAULT_HOTKEYS[name] for name in targets})
            for bindings in (updated, draft):
                keys = [parse_hotkey(combo) for combo in bindings.values()]
                if len(keys) != len(set(keys)):
                    self.show_message("默认快捷键与其他动作冲突，请先调整后重试")
                    return
            for name in targets:
                self._general.hotkey_cards[name].set_combo(updated[name])
            self._on_hotkey_changed(next(iter(targets)))
        except Exception:
            logger.exception("重置快捷键失败")
            self.show_message("重置快捷键失败，请重试")

    def _mark_preset_dirty(self, _preset: str) -> None:
        self._mark_dirty()

    def _show_migration_notice(self) -> None:
        if not self._base_settings.hotkey_migration_notice:
            return
        self._general.migration_notice.show()
        QAccessible.updateAccessibility(
            QAccessibleEvent(self._general.migration_notice, QAccessible.Event.Alert)
        )
        try:
            saved = self._backend.get_settings()
            failed = self._backend.apply_settings(replace(saved, hotkey_migration_notice=False))
            self._base_settings = replace(self._base_settings, hotkey_migration_notice=False)
            if failed:
                self.show_message("快捷键注册失败：" + "、".join(failed))
        except Exception:
            logger.exception("保存迁移提示状态失败")
            self.show_message("保存提示状态失败")

    def _mark_dirty(self) -> None:
        if self._loading:
            return
        if hasattr(self, "_autosave"):
            self._autosave.schedule_settings(self.collect_settings())

    @property
    def has_unapplied_changes(self) -> bool:
        return self._autosave.has_pending_or_failed

    def _set_autostart_checked(self, checked: bool) -> None:
        # 程序改开关时屏蔽信号，否则会反过来触发 set_autostart
        blocked = self._autostart_check.blockSignals(True)
        self._autostart_check.setChecked(checked)
        self._autostart_check.blockSignals(blocked)

    def _on_autostart_toggled(self, checked: bool) -> None:
        try:
            ok = self._backend.set_autostart(checked)
        except Exception:
            logger.exception("设置开机自启失败")
            ok = False
        if ok:
            self._autostart_state = checked
            return
        self._set_autostart_checked(self._autostart_state)
        self.show_message("设置开机自启失败，请检查权限或杀毒软件拦截")

    def _load_settings_into_widgets(self, settings: Settings) -> None:
        """把 Settings 放进控件（不包含开机自启，它不属于 Settings）；不会标记“未应用”。"""
        settings = Settings.from_dict(settings.to_dict())  # 过一遍 validate，不改传入对象
        self._base_settings = settings
        self._loading = True
        try:
            self._general.keyboard_preset.set_current(settings.keyboard_preset, animate=False)
            self._general.motion_style.set_current(settings.motion_style, animate=False)
            self._general.motion_style_speed.set_current(settings.motion_style_speed, animate=False)
            self._general.launch_animation_check.setChecked(settings.launch_animation_always)
            self._general.retention.set_current(
                str(settings.learning_retention_days), animate=False
            )
            for name, card in self._general.hotkey_cards.items():
                card.set_combo(settings.hotkeys.get(name, ""))
                card.set_error("")
            self._rules.set_height_style(settings.height_style)
            self._ratio_spin.setValue(settings.custom_ratio)
            self._timeout_spin.setValue(settings.toast_timeout_s)
            self._overlay_check.setChecked(settings.show_progress_overlay)
            self._video_hint_check.setChecked(settings.video_hint_enabled)
            self._arrange_enabled_check.setChecked(settings.arrange_enabled)
            self._learning.observe_check.setChecked(settings.observe_enabled)
        finally:
            self._loading = False
        self._general.refresh_badges()

    def _create_autosave(self) -> None:
        self._autosave = AutosaveController(
            self._backend.get_settings(), self._commit_autosave, parent=self
        )
        self._autosave.state_changed.connect(self._save_state_changed)
        self._autosave.saved.connect(self._saved)
        self._autosave.failed.connect(self._save_failed)

    def _prepare_recording(self) -> bool:
        # 必须先提交，避免录制期间重绑已暂挂的系统热键。
        return self._autosave.flush()

    def _commit_autosave(self, candidate: Settings) -> None:
        latest = self._backend.get_settings()
        candidate = replace(
            candidate,
            floating_capsule_enabled=latest.floating_capsule_enabled,
            floating_capsule_edge=latest.floating_capsule_edge,
            floating_capsule_y_ratio=latest.floating_capsule_y_ratio,
        )
        self._last_failed_hotkeys = []
        failed = self._backend.apply_settings(candidate)
        self._last_failed_hotkeys = list(failed)
        if failed:
            names = "、".join(settings_mod.HOTKEY_LABELS.get(name, name) for name in failed)
            raise RuntimeError(f"快捷键注册失败（可能被占用）：{names}")

    def _save_state_changed(self, state: SaveState) -> None:
        if state is SaveState.SAVING:
            self._status_clear_timer.stop()
            self._status_bar.setText("正在保存…")

    def _saved(self) -> None:
        self._base_settings = self._backend.get_settings()
        self.show_message(MSG_SAVED)
        self.refresh_status()

    def _save_failed(self, reason: str) -> None:
        self._status_clear_timer.stop()
        self._status_bar.setText("保存失败：" + reason)
        self._general.refresh_badges()
        saved = self._autosave.saved_settings
        if self._general.keyboard_preset.current_key() != saved.keyboard_preset:
            self._loading = True
            try:
                self._general.keyboard_preset.set_current(saved.keyboard_preset, animate=False)
            finally:
                self._loading = False
            self._autosave.schedule_settings(self.collect_settings())

    def _show_inventory(self) -> None:
        try:
            items = self._backend.privacy_inventory()
            details = "\n".join(
                f"{i.name}：{i.count} {i.count_unit}，"
                f"{privacy.format_bytes(i.size_bytes)}；{i.retention}"
                for i in items
            )
        except Exception as exc:
            self.show_message(f"读取数据清单失败：{exc}")
            return
        ConfirmDialog.ask(
            self,
            privacy.PRIVACY_DIALOG_TITLE,
            details or privacy.PRIVACY_DIALOG_EMPTY,
            "关闭",
            danger=False,
            single=True,
        )

    def _run_danger(self, action: DangerAction) -> None:
        if not self._autosave.flush():
            self._save_failed("请先处理未保存的设置")
            return
        try:
            info = self._backend.describe_danger(action)
            if not ConfirmDialog.ask(
                self, info.title, info.summary, info.confirm_label, danger=True, hold=True
            ):
                return
            self._backend.execute_danger(action)
        except DangerError as exc:
            self._status_clear_timer.stop()
            self._status_bar.setText(f"操作失败：{exc}")
            return
        except Exception as exc:
            self._status_clear_timer.stop()
            self._status_bar.setText(f"操作失败：{exc}")
            return
        self._autosave.stop()
        self._load_settings_into_widgets(self._backend.get_settings())
        self._create_autosave()
        self.refresh_profiles()
        self.refresh_status()
        self.show_message("操作已完成")


# --------------------------------------------------------------------------- 图库


class _DemoBackend:
    """图库用的假后端：8 条配置、5 条探测记录、4 个快捷键（1 个注册失败）。"""

    def __init__(self, *, empty: bool = False) -> None:
        import time

        now = time.time()
        res, dpi = (2560, 1440), 144

        def prof(
            name: str, cls: str, rule: str | None, w: int, h: int, manual: bool, age_h: float
        ) -> Profile:
            source = ProfileSource.MANUAL if manual else ProfileSource.AUTO
            score = None if manual else 0.82 + (w % 13) / 100
            anchor = Anchor.CENTER if rule else Anchor.KEEP
            return Profile(
                ProfileKey(name, cls, rule, res, dpi),
                w,
                h,
                anchor,
                source,
                score,
                now - age_h * 3600,
            )

        self.profiles: list[Profile] = (
            []
            if empty
            else [
                prof("msedge.exe", "Chrome_WidgetWin_1", "bilibili-video", 1640, 1020, False, 0.2),
                prof("msedge.exe", "Chrome_WidgetWin_1", "github", 1420, 1320, True, 1.5),
                prof("Weixin.exe", "WeChatMainWndForPC", None, 1040, 820, False, 3),
                prof("Code.exe", "Chrome_WidgetWin_1", None, 1720, 1180, False, 26),
                prof(
                    "WindowsTerminal.exe",
                    "CASCADIA_HOSTING_WINDOW_CLASS",
                    None,
                    1180,
                    760,
                    True,
                    30,
                ),
                prof("explorer.exe", "CabinetWClass", None, 1320, 900, False, 50),
                prof("chrome.exe", "Chrome_WidgetWin_1", "youtube-watch", 1600, 960, False, 72),
                prof("Notion.exe", "Chrome_WidgetWin_1", None, 1280, 1100, False, 120),
            ]
        )
        self.records: list[ProbeRecord] = (
            []
            if empty
            else [
                ProbeRecord(now - 60, "Microsoft Edge", "ok", (2200, 1300), (1640, 1020), 2.4, 9),
                ProbeRecord(now - 900, "微信", "ok", (1600, 1000), (1040, 820), 1.8, 7),
                ProbeRecord(now - 3600, "记事本", "cancelled", (800, 600), None, 0.6, 2),
                ProbeRecord(
                    now - 7200, "Visual Studio Code", "no_feasible", (1720, 1180), None, 3.1, 12
                ),
                ProbeRecord(now - 9000, "文件资源管理器", "ok", (1900, 1200), (1320, 900), 2.0, 8),
            ]
        )
        self.hotkeys = [
            HotkeyStatus("fit", "Ctrl+Alt+F", True),
            HotkeyStatus("reprobe", "Ctrl+Alt+Shift+F", True),
            HotkeyStatus("save", "Ctrl+Alt+S", True),
            HotkeyStatus("undo", "Ctrl+Alt+Z", empty),
        ]
        self.settings = Settings()
        self.paused = False

    def runtime_status(self) -> RuntimeStatus:
        return RuntimeStatus(
            paused=self.paused,
            probing=False,
            hotkeys=list(self.hotkeys),
            profile_count=len(self.profiles),
            uptime_s=3 * 3600 + 25 * 60,
            db_path=r"C:\Users\demo\AppData\Local\AdaptiveWM\profiles.db",
            log_path=r"C:\Users\demo\AppData\Local\AdaptiveWM\logs\app.log",
            autostart_enabled=True,
        )

    def recent_records(self) -> list[ProbeRecord]:
        return list(self.records)

    def set_paused(self, paused: bool) -> None:
        self.paused = paused

    def list_profiles(self) -> list[Profile]:
        return list(self.profiles)

    def delete_profile(self, profile: Profile) -> None:
        self.profiles.remove(profile)

    def reprobe_profile(self, profile: Profile) -> bool:
        del profile
        return True

    def get_settings(self) -> Settings:
        return self.settings

    def apply_settings(self, settings: Settings) -> list[str]:
        self.settings = settings
        return []

    def describe_danger(self, action: DangerAction) -> DangerInfo:
        return describe(
            action,
            settings=self.settings,
            profile_count=len(self.profiles),
            envelope_count=0,
            learning_count=0,
            settings_path=Path("__gallery__") / "settings.json",
        )

    def execute_danger(self, action: DangerAction) -> None:
        if action in (DangerAction.RESET_SETTINGS, DangerAction.CLEAR_ALL_DATA):
            self.settings = Settings()
        if action in (DangerAction.CLEAR_LEARNING, DangerAction.CLEAR_ALL_DATA):
            self.profiles.clear()

    def privacy_inventory(self) -> list[privacy.StoredDataItem]:
        return []

    def suspend_for_recording(self) -> None:
        pass

    def resume_after_recording(self) -> list[str]:
        return []

    def probe_combo(
        self,
        combo: str,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> HotkeyProbe:
        del ignore, draft_hotkeys

        try:
            parse_hotkey(combo)
        except ValueError:
            return HotkeyProbe.INVALID
        return HotkeyProbe.OK

    def suggest_alternatives(
        self,
        combo: str,
        limit: int = 3,
        *,
        ignore: str | None = None,
        draft_hotkeys: Mapping[str, str] | None = None,
    ) -> list[str]:
        del combo, limit, ignore, draft_hotkeys
        return []

    def reset_hotkeys(self, names: Collection[str] | None = None) -> list[str]:
        hotkeys = dict(self.settings.hotkeys)
        for name in names if names is not None else hotkeys:
            hotkeys[name] = settings_mod.DEFAULT_HOTKEYS[name]
        self.settings = replace(self.settings, hotkeys=hotkeys)
        return []

    def set_autostart(self, enabled: bool) -> bool:
        del enabled
        return True

    def open_log(self) -> None:
        pass

    def open_data_dir(self) -> None:
        pass


def _demo_window(
    page: str, *, width: int = DEFAULT_SIZE[0], empty: bool = False, select: str | None = None
) -> SettingsWindow:
    win = SettingsWindow(_DemoBackend(empty=empty), backdrop=False)
    win.resize(width, DEFAULT_SIZE[1])
    # 隐藏窗口的 resize 要等 show 时才发 resizeEvent；图库 / 测试里先把布局档位定好
    win._apply_tier(layout_tier(width))  # noqa: SLF001
    win.navigate(page, animate=False)
    if select is not None:
        win._profiles_page.select_row_by_name(select)  # noqa: SLF001
    return win


def gallery_screens() -> dict[str, Callable[[], QWidget]]:
    """图库渲染器（假数据，不依赖 Windows）。"""

    def general() -> QWidget:
        win = _demo_window("general")
        win.show_message("已保存")
        return win

    def general_conflict() -> QWidget:
        from wm.status import HotkeyProbe

        win = _demo_window("general")
        card = win._general.hotkey_cards["fit"]  # noqa: SLF001
        card.configure(
            lambda _combo, _name: HotkeyProbe.EXTERNAL,
            lambda _combo, _name: ["Ctrl+Alt+G", "Ctrl+Alt+H", "Ctrl+Alt+J"],
            lambda _name, _combo: None,
            lambda: None,
            lambda: [],
            lambda _text: None,
        )
        card.edit.start()
        card.edit.setKeySequence(pf.combo_to_sequence("Ctrl+Alt+K"))
        return win

    def danger_section() -> QWidget:
        win = _demo_window("general")
        QTimer.singleShot(
            0,
            lambda: win._general.verticalScrollBar().setValue(  # noqa: SLF001
                win._general.verticalScrollBar().maximum()  # noqa: SLF001
            ),
        )
        return win

    return {
        "settings-danger": danger_section,
        "settings-hold-confirm": lambda: ConfirmDialog(
            "清除全部本地数据",
            "将永久清除全部本地数据，此操作无法撤销。",
            "清除全部数据",
            danger=True,
            hold=True,
        ),
        "settings-hotkey-conflict": general_conflict,
        "settings-overview": lambda: _demo_window("overview"),
        "settings-profiles": lambda: _demo_window("profiles", select="Weixin.exe"),
        "settings-rules": lambda: _demo_window("rules"),
        "settings-general": general,
        "settings-empty": lambda: _demo_window("profiles", empty=True),
        "settings-narrow": lambda: _demo_window("overview", width=720),
    }
