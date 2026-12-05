"""设置面板主控制台（App Shell）：左侧固定导航 + 右侧页头 / 可滚动页面 / 底部动作条。

设计要点（对应 ``docs/FRONTEND_HANDOFF.md`` §2.1）：

- **布局**：左侧 ``208px`` 导航栏（品牌、运行状态、4 个导航项、数据目录入口），右侧由
  “页头（标题 + 副标题 + 页级动作）+ ``QStackedWidget`` + 底部动作条”组成；每个页面自带
  ``QScrollArea``，所以滚动行为与内边距在四个页面里完全一致。
- **主题**：颜色全部来自 ``tokens``；``_apply_theme()`` 算出 Palette 后写进
  ``tokens.set_active_palette()``（自绘控件默认从那里取色），再下发整套 QSS 并遍历调用
  ``refresh_theme()``。``is_dark_mode`` 按名导入，方便预览脚本强制亮 / 暗主题。
- **窗口边框**：按防坑清单 §4.2.4 保留系统标准边框（保住 Snap Layout、Aero 阴影与跨屏 DPI
  拖动），只尝试用 ``DwmSetWindowAttribute`` 把标题栏切成暗色，失败静默忽略。
- **兼容性**：``wm.app`` 只依赖 ``SettingsWindow(backend)`` 与 ``show_and_raise()``；旧面板的
  私有属性名（``_light_label`` / ``_profile_table`` / ``_hotkey_edits`` …）在这里保留成别名，
  现有测试与外部脚本不用改就能继续工作。
- **关闭 = 隐藏**：托盘程序要常驻；1 秒刷新 ``QTimer`` 只在窗口可见时运行。
"""

from __future__ import annotations

import ctypes
import logging
import sys
from collections.abc import Callable

from PySide6.QtCore import QEasingCurve, QPropertyAnimation, Qt, QTimer
from PySide6.QtGui import QCloseEvent, QHideEvent, QShowEvent
from PySide6.QtWidgets import (
    QGraphicsOpacityEffect,
    QHBoxLayout,
    QLabel,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from wm import settings as settings_mod
from wm.settings import Settings
from wm.status import PanelBackend, ProbeRecord, RuntimeStatus
from wm.types import Profile
from wm.ui.pages.dashboard import DashboardPage
from wm.ui.pages.profiles import (
    MSG_EMPTY_ALL,
    MSG_EMPTY_FILTERED,
    MSG_NO_WINDOW,
    MSG_REPROBE_STARTED,
    ProfilesPage,
)
from wm.ui.pages.rules import RulesPage
from wm.ui.pages.settings import SettingsPage
from wm.ui.theme import DEFAULT_ACCENT, is_dark_mode, read_accent_color
from wm.ui.tokens import (
    CONTENT_PAD_X,
    MOTION_FAST_MS,
    SIDEBAR_WIDTH,
    SPACE_MD,
    SPACE_SM,
    SPACE_XL,
    WINDOW_DEFAULT_SIZE,
    WINDOW_MIN_SIZE,
    animations_enabled,
    build_palette,
    build_qss,
    set_active_palette,
)
from wm.ui.widgets import (
    Divider,
    GlyphWidget,
    NavItem,
    StatusDot,
    StatusPill,
    label,
    make_button,
    refresh_theme_tree,
)

logger = logging.getLogger(__name__)

WINDOW_TITLE = "自适应窗口管理器 · 设置"
REFRESH_INTERVAL_MS = 1000
STATUS_CLEAR_MS = 6000

MSG_SAVED = "已保存"
MSG_DEFAULTS_LOADED = "已恢复默认值，点击“应用”后生效"
MSG_FIX_HOTKEYS = "快捷键有问题，请先在“通用与快捷键”页修正"

# 页面键顺序 = 侧边栏导航顺序
PAGE_KEYS: tuple[str, ...] = ("dashboard", "profiles", "rules", "settings")
# (页面键, 导航文案, 图标名)
_NAV_ITEMS: tuple[tuple[str, str, str], ...] = (
    ("dashboard", "概览与状态", "dashboard"),
    ("profiles", "应用配置库", "profiles"),
    ("rules", "规则与策略", "rules"),
    ("settings", "通用与快捷键", "settings"),
)

# DWMWA_USE_IMMERSIVE_DARK_MODE（Win10 20H1+ / Win11）
_DWMWA_USE_IMMERSIVE_DARK_MODE = 20

__all__ = [
    "MSG_DEFAULTS_LOADED",
    "MSG_EMPTY_ALL",
    "MSG_EMPTY_FILTERED",
    "MSG_FIX_HOTKEYS",
    "MSG_NO_WINDOW",
    "MSG_REPROBE_STARTED",
    "MSG_SAVED",
    "PAGE_KEYS",
    "REFRESH_INTERVAL_MS",
    "STATUS_CLEAR_MS",
    "WINDOW_TITLE",
    "SettingsWindow",
    "build_stylesheet",
]


def build_stylesheet(dark: bool, accent: str) -> str:
    """按主题生成整套 QSS（兼容旧入口，现在委托给 ``tokens``）。"""
    return build_qss(build_palette(dark, accent))


class SettingsWindow(QWidget):
    """设置面板顶层窗口。"""

    def __init__(self, backend: PanelBackend) -> None:
        super().__init__()
        self._backend = backend
        self._paused = False
        self._profiles: list[Profile] = []
        # 开机自启的“最后一次已知状态”，失败回滚时用它还原勾选
        self._autostart_state = False
        # 后端当前生效的设置：与控件内容比较即可得到“有没有未保存的更改”
        self._saved_settings = Settings()
        self._current_page = "dashboard"
        self._page_anim: QPropertyAnimation | None = None
        self._page_anim_target: QWidget | None = None

        self.setObjectName("SettingsWindow")
        self.setWindowTitle(WINDOW_TITLE)
        self.resize(*WINDOW_DEFAULT_SIZE)
        self.setMinimumSize(*WINDOW_MIN_SIZE)

        self._build_shell()
        self._build_pages()
        self._bind_legacy_aliases()

        self._defaults_btn.clicked.connect(self._on_restore_defaults)
        self._apply_btn.clicked.connect(self._on_apply)

        self._status_clear_timer = QTimer(self)
        self._status_clear_timer.setSingleShot(True)
        self._status_clear_timer.timeout.connect(lambda: self._status_bar.setText(""))

        # 只在可见时运行，隐藏到托盘后不占 CPU
        self._timer = QTimer(self)
        self._timer.setInterval(REFRESH_INTERVAL_MS)
        self._timer.timeout.connect(self.refresh_status)

        self._load_settings_into_widgets(self._backend.get_settings())
        self._apply_theme()
        self.refresh_status()
        self.refresh_profiles()
        # 开机自启只在启动时从后端读一次；之后以用户操作为准，避免定时刷新冲掉勾选
        self._autostart_state = self._backend.runtime_status().autostart_enabled
        self._settings_page.set_autostart_checked(self._autostart_state)
        self.select_page("dashboard")

    # ------------------------------------------------------------------ 公共 API

    def show_and_raise(self) -> None:
        """显示、取消最小化并置前（托盘“打开设置”调用）。"""
        self._apply_theme()
        self.refresh_profiles()
        if self.isMinimized():
            self.setWindowState(self.windowState() & ~Qt.WindowState.WindowMinimized)
        self.show()
        self.raise_()
        self.activateWindow()
        self.refresh_status()

    def select_page(self, page: str) -> None:
        """切到指定页面（``dashboard`` / ``profiles`` / ``rules`` / ``settings``）。"""
        key = page if page in self._pages else "dashboard"
        target = self._pages[key]
        if self._stack.currentWidget() is not target:
            self._stack.setCurrentWidget(target)
            self._animate_page_switch(target)
        for name, item in self._nav_items.items():
            item.setChecked(name == key)
        self._header_title.setText(target.title)
        self._header_subtitle.setText(target.subtitle)
        self._rebuild_header_actions(target)
        self._current_page = key

    def current_page(self) -> str:
        """当前页面键。"""
        return self._current_page

    def refresh_status(self) -> None:
        """刷新概览页与侧边栏状态；内容没变就不重建表格。"""
        try:
            status = self._backend.runtime_status()
            records = self._backend.recent_records()
        except Exception:  # 刷新失败不能让定时器弹异常框
            logger.exception("刷新运行状态失败")
            return
        self._update_status(status)
        self._update_records(records)

    def refresh_profiles(self) -> None:
        """重新读取配置库（渲染由 Profiles 页负责）。"""
        self._profiles_page.refresh()
        self._profiles = self._profiles_page.profiles

    def show_message(self, text: str) -> None:
        """在底部状态条显示一条几秒后自动消失的提示。"""
        self._status_bar.setText(text)
        self._status_clear_timer.start(STATUS_CLEAR_MS)

    def collect_settings(self) -> Settings:
        """把规则页 + 快捷键页的控件内容收集成 ``Settings``。"""
        height_style, custom_ratio, timeout_s, show_overlay = self._rules_page.preferences()
        return Settings(
            hotkeys=self._settings_page.collect_hotkeys(),
            height_style=height_style,
            custom_ratio=custom_ratio,
            toast_timeout_s=timeout_s,
            show_progress_overlay=show_overlay,
        )

    def validate_hotkeys(self) -> bool:
        """校验快捷键：合法、带修饰键、互不重复；错误显示在对应行下方。"""
        return self._settings_page.validate_hotkeys()

    # ------------------------------------------------------------------ 窗口事件

    def closeEvent(self, event: QCloseEvent) -> None:  # noqa: N802 - Qt 命名
        """关闭 = 隐藏：托盘程序要常驻。"""
        event.ignore()
        self.hide()

    def showEvent(self, event: QShowEvent) -> None:  # noqa: N802 - Qt 命名
        super().showEvent(event)
        self._timer.start()

    def hideEvent(self, event: QHideEvent) -> None:  # noqa: N802 - Qt 命名
        super().hideEvent(event)
        self._timer.stop()

    # ------------------------------------------------------------------ 构建

    def _build_shell(self) -> None:
        root = QHBoxLayout(self)
        root.setContentsMargins(0, 0, 0, 0)
        root.setSpacing(0)
        root.addWidget(self._build_sidebar())

        right = QVBoxLayout()
        right.setContentsMargins(0, 0, 0, 0)
        right.setSpacing(0)
        right.addWidget(self._build_header())
        self._stack = QStackedWidget()
        self._stack.setObjectName("ContentArea")
        right.addWidget(self._stack, 1)
        right.addWidget(self._build_footer())
        root.addLayout(right, 1)

    def _build_sidebar(self) -> QWidget:
        sidebar = QWidget()
        sidebar.setObjectName("Sidebar")
        sidebar.setFixedWidth(SIDEBAR_WIDTH)
        layout = QVBoxLayout(sidebar)
        layout.setContentsMargins(SPACE_MD, SPACE_XL, SPACE_MD, SPACE_MD)
        layout.setSpacing(SPACE_SM)

        brand = QHBoxLayout()
        brand.setSpacing(SPACE_SM)
        brand.addWidget(GlyphWidget("settings", 22, "accent"))
        titles = QVBoxLayout()
        titles.setSpacing(0)
        titles.addWidget(label("AdaptiveWM", "section_title"))
        titles.addWidget(label("窗口管理器", "caption"))
        brand.addLayout(titles)
        brand.addStretch(1)
        layout.addLayout(brand)

        status_row = QHBoxLayout()
        status_row.setSpacing(SPACE_SM)
        self._sidebar_dot = StatusDot("success", 8)
        self._sidebar_status = label("运行中", "caption")
        status_row.addWidget(self._sidebar_dot)
        status_row.addWidget(self._sidebar_status)
        status_row.addStretch(1)
        layout.addLayout(status_row)

        layout.addWidget(Divider())
        layout.addSpacing(SPACE_SM)

        self._nav_items: dict[str, NavItem] = {}
        for key, text, icon in _NAV_ITEMS:
            item = NavItem(key, text, icon)
            item.clicked.connect(lambda _checked=False, k=key: self.select_page(k))
            layout.addWidget(item)
            self._nav_items[key] = item

        layout.addStretch(1)
        layout.addWidget(Divider())
        open_dir = make_button("打开数据目录 ↗", "ghost")
        open_dir.clicked.connect(lambda: self._safe_call(self._backend.open_data_dir))
        layout.addWidget(open_dir)
        return sidebar

    def _build_header(self) -> QWidget:
        header = QWidget()
        header.setObjectName("PageHeader")
        layout = QHBoxLayout(header)
        layout.setContentsMargins(CONTENT_PAD_X, SPACE_XL, CONTENT_PAD_X, SPACE_SM)
        layout.setSpacing(SPACE_MD)
        titles = QVBoxLayout()
        titles.setSpacing(2)
        self._header_title = label("", "page_title")
        self._header_subtitle = label("", "caption")
        titles.addWidget(self._header_title)
        titles.addWidget(self._header_subtitle)
        layout.addLayout(titles)
        layout.addStretch(1)
        self._header_actions = QHBoxLayout()
        self._header_actions.setSpacing(SPACE_SM)
        layout.addLayout(self._header_actions)
        return header

    def _build_footer(self) -> QWidget:
        footer = QWidget()
        footer.setObjectName("FooterBar")
        layout = QHBoxLayout(footer)
        layout.setContentsMargins(CONTENT_PAD_X, SPACE_MD, CONTENT_PAD_X, SPACE_MD)
        layout.setSpacing(SPACE_SM)
        self._status_bar = QLabel("")
        self._status_bar.setProperty("role", "caption")
        layout.addWidget(self._status_bar, 1)
        self._dirty_pill = StatusPill("● 有未保存的更改", "warning")
        self._dirty_pill.setVisible(False)
        layout.addWidget(self._dirty_pill)
        self._defaults_btn = make_button("恢复默认设置", "secondary")
        layout.addWidget(self._defaults_btn)
        self._apply_btn = make_button("应用", "primary")
        layout.addWidget(self._apply_btn)
        return footer

    def _build_pages(self) -> None:
        self._dashboard_page = DashboardPage(
            self._backend,
            on_open_page=self.select_page,
            on_message=self.show_message,
            on_refresh=self.refresh_status,
        )
        self._profiles_page = ProfilesPage(self._backend, on_message=self.show_message)
        self._rules_page = RulesPage()
        self._settings_page = SettingsPage(self._backend, on_message=self.show_message)
        self._pages: dict[str, QWidget] = {
            "dashboard": self._dashboard_page,
            "profiles": self._profiles_page,
            "rules": self._rules_page,
            "settings": self._settings_page,
        }
        for page in self._pages.values():
            self._stack.addWidget(page)
        # 规则页与快捷键页的任意修改都要刷新“未保存更改”提示
        self._rules_page.changed.connect(self._update_dirty)
        self._settings_page.changed.connect(self._update_dirty)
        self._settings_page.autostart_check.toggled.connect(self._on_autostart_toggled)

    def _bind_legacy_aliases(self) -> None:
        """保留旧面板的私有属性名（测试与外部脚本仍在引用），指向新页面里的控件。"""
        dash = self._dashboard_page
        prof = self._profiles_page
        rules = self._rules_page
        sett = self._settings_page
        self._light_label = dash.light_label
        self._pause_btn = dash.pause_button
        self._hotkey_status_table = dash.hotkey_status_table
        self._info_labels = dash.info_labels
        self._records_table = dash.records_table
        self._profile_table = prof.profile_table
        self._search = prof.search
        self._empty_label = prof.empty_label
        self._reprobe_btn = prof.reprobe_button
        self._delete_btn = prof.delete_button
        self._selected_profile = prof.selected_profile
        self._ratio_spin = rules.ratio_spin
        self._timeout_spin = rules.timeout_spin
        self._overlay_check = rules.overlay_check
        self._hotkey_edits = sett.hotkey_edits
        self._hotkey_errors = sett.hotkey_errors
        self._autostart_check = sett.autostart_check
        self._reset_hotkey = sett.reset_hotkey

    # ------------------------------------------------------------------ 页头 / 动效

    def _rebuild_header_actions(self, page: QWidget) -> None:
        """页级动作由壳层接管：切页时把上一页的动作撤掉，再挂上当前页的。"""
        while self._header_actions.count():
            item = self._header_actions.takeAt(0)
            widget = item.widget()
            if widget is not None:
                widget.setParent(None)
        actions = getattr(page, "header_actions", None)
        if not callable(actions):
            return
        for widget in actions():
            self._header_actions.addWidget(widget)

    def _animate_page_switch(self, page: QWidget) -> None:
        """切页 120ms 淡入（OutCubic）；无动画模式或平台不支持时静默跳过。"""
        if not animations_enabled():
            return
        try:
            self._stop_page_anim()
            effect = QGraphicsOpacityEffect(page)
            page.setGraphicsEffect(effect)
            anim = QPropertyAnimation(effect, b"opacity", self)
            anim.setDuration(MOTION_FAST_MS)
            anim.setStartValue(0.0)
            anim.setEndValue(1.0)
            anim.setEasingCurve(QEasingCurve.Type.OutCubic)
            anim.finished.connect(lambda: self._clear_page_effect(page, anim))
            self._page_anim = anim
            self._page_anim_target = page
            anim.start()
            # 兜底：万一动画没机会跑（例如没有事件循环在转），也必须保证页面最终完全可见
            QTimer.singleShot(MOTION_FAST_MS + 80, lambda: self._clear_page_effect(page, anim))
        except Exception:  # noqa: BLE001 - 动效只是锦上添花，绝不能影响功能
            logger.debug("页面切换动效不可用", exc_info=True)
            page.setGraphicsEffect(None)

    def _clear_page_effect(self, page: QWidget, anim: QPropertyAnimation) -> None:
        """摘掉页面的透明度特效。

        常驻的透明度特效会让整页走离屏渲染、白白掉帧，所以动效一结束就摘掉。
        只有仍是同一个动画时才动手，避免连续快速切页时误伤新动画。
        """
        if self._page_anim is not anim:
            return
        self._page_anim = None
        self._page_anim_target = None
        page.setGraphicsEffect(None)

    def _stop_page_anim(self) -> None:
        """停掉上一次切页动效并恢复它的可见性。"""
        anim, target = self._page_anim, self._page_anim_target
        self._page_anim = None
        self._page_anim_target = None
        if anim is not None:
            anim.stop()
        if target is not None:
            target.setGraphicsEffect(None)

    # ------------------------------------------------------------------ 主题

    def _apply_theme(self) -> None:
        try:
            dark = is_dark_mode()
            accent = read_accent_color()
        except Exception:
            dark, accent = False, DEFAULT_ACCENT
        self._accent = accent
        palette = build_palette(dark, accent)
        set_active_palette(palette)
        self.setStyleSheet(build_qss(palette))
        refresh_theme_tree(self)
        self._apply_dark_titlebar(dark)

    def _apply_dark_titlebar(self, dark: bool) -> None:
        """Windows 上把系统标题栏切成暗色；非 Windows / 失败时静默忽略。"""
        if sys.platform != "win32":
            return
        try:
            hwnd = int(self.winId())
            value = ctypes.c_int(1 if dark else 0)
            ctypes.windll.dwmapi.DwmSetWindowAttribute(  # type: ignore[attr-defined]
                hwnd,
                _DWMWA_USE_IMMERSIVE_DARK_MODE,
                ctypes.byref(value),
                ctypes.sizeof(value),
            )
        except Exception:  # noqa: BLE001 - 旧系统没有这个属性，忽略即可
            logger.debug("设置暗色标题栏失败", exc_info=True)

    # ------------------------------------------------------------------ 状态刷新

    def _safe_call(self, func: Callable[[], None]) -> None:
        try:
            func()
        except Exception:  # noqa: BLE001 - 后端异常只提示，不弹窗打断用户
            logger.exception("调用失败")
            self.show_message("操作失败，详情见日志")

    def _update_status(self, status: RuntimeStatus) -> None:
        self._paused = status.paused
        self._dashboard_page.update_status(status)
        self._rules_page.set_probing(status.probing)
        self._settings_page.set_paths(status.db_path, status.log_path)
        if status.paused:
            text, tone = "已暂停", "warning"
        elif status.probing:
            text, tone = "正在探测", "accent"
        else:
            text, tone = "运行中", "success"
        self._sidebar_status.setText(text)
        self._sidebar_dot.set_tone(tone)
        self._sidebar_dot.set_pulse(status.probing)

    def _update_records(self, records: list[ProbeRecord]) -> None:
        self._dashboard_page.update_records(records)

    # ------------------------------------------------------------------ 设置读写

    def _load_settings_into_widgets(self, settings: Settings) -> None:
        """把 ``Settings`` 放进控件（不包含开机自启，它不属于 ``Settings``）。"""
        self._settings_page.load_settings(settings)
        self._rules_page.load_preferences(settings)
        self._saved_settings = Settings.from_dict(settings.to_dict())
        self._sync_hotkey_hints()
        self._update_dirty()

    def _sync_hotkey_hints(self) -> None:
        """空态引导与说明卡片里的键帽跟随当前录制器内容。"""
        hotkeys = self._settings_page.collect_hotkeys()
        self._dashboard_page.set_fit_hotkey(hotkeys.get("fit", ""))
        self._rules_page.set_save_hotkey(hotkeys.get("save", ""))

    def _update_dirty(self) -> None:
        """比较控件内容与后端生效值，底部给出“有未保存的更改”提示。"""
        try:
            dirty = self.collect_settings() != self._saved_settings
        except Exception:  # noqa: BLE001 - 比较失败不要影响交互
            dirty = False
        self._dirty_pill.setVisible(dirty)

    def _select_height_style(self, key: str) -> None:
        """选中高度风格卡片（旧面板用下拉框，这里留一个等价入口）。"""
        self._rules_page.set_style(key)

    def _on_autostart_toggled(self, checked: bool) -> None:
        try:
            ok = self._backend.set_autostart(checked)
        except Exception:  # noqa: BLE001 - 失败要回滚，不能让勾选状态骗人
            logger.exception("设置开机自启失败")
            ok = False
        if ok:
            self._autostart_state = checked
            return
        self._settings_page.set_autostart_checked(self._autostart_state)
        self.show_message("设置开机自启失败，请检查权限或杀毒软件拦截")

    def _on_restore_defaults(self) -> None:
        self._load_settings_into_widgets(Settings())
        self.show_message(MSG_DEFAULTS_LOADED)

    def _on_apply(self) -> None:
        if not self.validate_hotkeys():
            self.select_page("settings")
            self.show_message(MSG_FIX_HOTKEYS)
            return
        try:
            failed = self._backend.apply_settings(self.collect_settings())
        except Exception:  # noqa: BLE001 - 保存失败只提示
            logger.exception("应用设置失败")
            self.show_message("保存失败，详情见日志")
            return
        if failed:
            names = "、".join(settings_mod.HOTKEY_LABELS.get(n, n) for n in failed)
            self.show_message(f"以下快捷键注册失败（可能被占用）：{names}")
        else:
            self.show_message(MSG_SAVED)
        self._saved_settings = Settings.from_dict(self.collect_settings().to_dict())
        self._sync_hotkey_hints()
        self._update_dirty()
        self.refresh_status()

    # ------------------------------------------------------------------ 只读访问

    @property
    def nav_items(self) -> dict[str, NavItem]:
        """侧边栏导航项（键 = 页面键）。"""
        return self._nav_items

    @property
    def pages(self) -> dict[str, QWidget]:
        """页面键 → 页面控件。"""
        return self._pages

    @property
    def dashboard_page(self) -> DashboardPage:
        return self._dashboard_page

    @property
    def profiles_page(self) -> ProfilesPage:
        return self._profiles_page

    @property
    def rules_page(self) -> RulesPage:
        return self._rules_page

    @property
    def settings_page(self) -> SettingsPage:
        return self._settings_page
