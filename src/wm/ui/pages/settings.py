"""页面 4：通用与快捷键（Settings）。

四态设计：

- **正常态**：四行键帽风格录制器（等宽 + 加粗下边框）+ 行内错误位，开机自启开关，路径与入口；
- **录制中态**：点击输入框后直接按下组合键，录制器即时显示新组合；
- **错误态**：空值 / 不支持的组合 / 只用 Shift / 与其它动作重复 → 行内红色提示并禁用“应用”前的保存；
- **异常态**：开机自启写入失败时静默回滚勾选，并由壳层在底部状态条说明原因。

所有校验规则与旧面板保持一致（复用 ``wm.hotkey.parse_hotkey``），因此文案与行为不变。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import (
    QGridLayout,
    QHBoxLayout,
    QKeySequenceEdit,
    QLabel,
    QPushButton,
    QWidget,
)

from wm import settings as settings_mod
from wm.hotkey import MOD_ALT, MOD_CONTROL, MOD_WIN, parse_hotkey
from wm.settings import Settings
from wm.status import PanelBackend
from wm.ui import panel_format as pf
from wm.ui.pages.base import PageBase
from wm.ui.tokens import SPACE_MD, SPACE_SM
from wm.ui.widgets import (
    Card,
    GlyphWidget,
    PathLabel,
    ToggleSwitch,
    label,
    make_button,
)

# 每个动作的一句说明（让用户知道这个热键是干什么的）；尽量短，避免把表格列撑宽
_HOTKEY_HINTS: dict[str, str] = {
    "fit": "把当前窗口缩到刚好装下内容",
    "reprobe": "忽略缓存，重新探测当前窗口",
    "save": "把当前尺寸记成手动偏好",
    "undo": "撤销上一次适配",
}


class SettingsPage(PageBase):
    """通用与快捷键页。"""

    changed = Signal()

    def __init__(
        self,
        backend: PanelBackend,
        *,
        on_message: Callable[[str], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__("通用与快捷键", "全局热键、开机自启与数据位置", parent)
        self._backend = backend
        self._on_message = on_message
        self._hotkey_edits: dict[str, QKeySequenceEdit] = {}
        self._hotkey_errors: dict[str, QLabel] = {}

        self._build_hotkeys()
        self._build_autostart()
        self._build_tray_note()
        self._build_paths()

    # ------------------------------------------------------------------ 构建

    def _build_hotkeys(self) -> None:
        card = Card("全局快捷键", "点击输入框后直接按下新的组合键")
        grid = QGridLayout()
        grid.setHorizontalSpacing(SPACE_MD)
        grid.setVerticalSpacing(SPACE_SM // 2)
        for row, (name, title) in enumerate(settings_mod.HOTKEY_LABELS.items()):
            name_label = label(title, "body")
            hint = label(_HOTKEY_HINTS.get(name, ""), "caption")
            hint.setWordWrap(True)
            grid.addWidget(name_label, row * 2, 0)
            grid.addWidget(hint, row * 2 + 1, 0)

            # 录制器外观由全局 QSS 统一成“键帽”（等宽 + 加粗下边框），这里只管行为
            edit = QKeySequenceEdit()
            # 只取一个组合：全局热键不支持“和弦”（Ctrl+K, Ctrl+C）
            set_max = getattr(edit, "setMaximumSequenceLength", None)
            if set_max is not None:
                set_max(1)
            edit.setMinimumWidth(200)
            grid.addWidget(edit, row * 2, 1)

            reset = make_button("恢复默认", "ghost")
            reset.clicked.connect(lambda _checked=False, n=name: self.reset_hotkey(n))
            grid.addWidget(reset, row * 2, 2)

            error = label("", "error")
            error.setWordWrap(True)
            error.setVisible(False)
            grid.addWidget(error, row * 2 + 1, 1, 1, 2)

            self._hotkey_edits[name] = edit
            self._hotkey_errors[name] = error
            edit.keySequenceChanged.connect(lambda _seq, n=name: self._on_sequence_changed(n))
            edit.editingFinished.connect(self.validate_hotkeys)
        grid.setColumnStretch(1, 1)
        card.add_layout(grid)
        self.body().addWidget(card)

    def _build_autostart(self) -> None:
        card = Card("开机自启")
        row = QHBoxLayout()
        row.setSpacing(SPACE_SM)
        row.addWidget(label("登录 Windows 时自动启动", "body"))
        self._autostart_check = ToggleSwitch()
        self._autostart_check.toggled.connect(lambda _checked: self.changed.emit())
        row.addWidget(self._autostart_check)
        row.addWidget(label("失败时会自动回滚并提示原因", "caption"))
        row.addStretch(1)
        card.add_layout(row)
        self.body().addWidget(card)

    def _build_tray_note(self) -> None:
        card = Card("常驻与托盘", "只读说明")
        for text in (
            "关闭窗口只会隐藏到系统托盘，程序继续常驻并响应全局热键。",
            "托盘图标可随时重新打开本面板；彻底退出请用托盘菜单。",
        ):
            row = QHBoxLayout()
            row.setSpacing(SPACE_SM)
            row.addWidget(GlyphWidget("info", 14, "text_muted"), 0, Qt.AlignmentFlag.AlignTop)
            note = label(text, "body")
            note.setWordWrap(True)
            row.addWidget(note, 1)
            card.add_layout(row)
        self.body().addWidget(card)

    def _build_paths(self) -> None:
        card = Card("数据与日志", "点击按钮在资源管理器中打开")
        grid = QGridLayout()
        grid.setHorizontalSpacing(SPACE_MD)
        grid.setVerticalSpacing(SPACE_SM)
        self._db_path = PathLabel("")
        self._log_path = PathLabel("")
        grid.addWidget(label("数据库", "caption"), 0, 0)
        grid.addWidget(self._db_path, 0, 1)
        grid.addWidget(label("日志", "caption"), 1, 0)
        grid.addWidget(self._log_path, 1, 1)
        grid.setColumnStretch(1, 1)
        card.add_layout(grid)

        buttons = QHBoxLayout()
        buttons.setSpacing(SPACE_SM)
        buttons.addStretch(1)
        self._open_log_btn = make_button("打开日志", "secondary")
        self._open_log_btn.clicked.connect(lambda: self._safe_call(self._backend.open_log))
        self._open_dir_btn = make_button("打开数据目录", "secondary")
        self._open_dir_btn.clicked.connect(lambda: self._safe_call(self._backend.open_data_dir))
        buttons.addWidget(self._open_log_btn)
        buttons.addWidget(self._open_dir_btn)
        card.add_layout(buttons)
        self.body().addWidget(card)

    # ------------------------------------------------------------------ 数据

    def load_settings(self, settings: Settings) -> None:
        """把 ``Settings`` 装进录制器（开机自启不属于 ``Settings``，由壳层单独同步）。"""
        settings = Settings.from_dict(settings.to_dict())  # 过一遍 validate，不改传入对象
        for name, edit in self._hotkey_edits.items():
            edit.setKeySequence(pf.combo_to_sequence(settings.hotkeys.get(name, "")))
            self._hotkey_errors[name].setVisible(False)

    def collect_hotkeys(self) -> dict[str, str]:
        """当前四个录制器里的组合键。"""
        return {
            name: pf.sequence_to_combo(edit.keySequence())
            for name, edit in self._hotkey_edits.items()
        }

    def reset_hotkey(self, name: str) -> None:
        """把某个动作恢复成默认组合键。"""
        edit = self._hotkey_edits.get(name)
        if edit is None:
            return
        edit.setKeySequence(pf.combo_to_sequence(settings_mod.DEFAULT_HOTKEYS[name]))
        self.validate_hotkeys()

    def validate_hotkeys(self) -> bool:
        """校验：非空、可解析、含 Ctrl/Alt/Win 之一、互不重复；错误显示在对应行下方。"""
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
            self._hotkey_errors[name].setText(error)
            self._hotkey_errors[name].setVisible(bool(error))
            ok = ok and not error
        return ok

    def set_autostart_checked(self, checked: bool) -> None:
        """程序化设置自启勾选（屏蔽信号，避免反过来触发 ``set_autostart``）。"""
        blocked = self._autostart_check.blockSignals(True)
        self._autostart_check.setChecked(checked)
        self._autostart_check.blockSignals(blocked)

    def set_paths(self, db_path: str, log_path: str) -> None:
        """同步数据 / 日志路径。"""
        self._db_path.setText(db_path)
        self._log_path.setText(log_path)

    # ------------------------------------------------------------------ 内部

    def _on_sequence_changed(self, name: str) -> None:
        """录制器内容变化：通知壳层“有未保存的修改”，并让键帽外观重新抛光。"""
        del name
        self.changed.emit()

    def _safe_call(self, func: Callable[[], None]) -> None:
        try:
            func()
        except Exception:  # noqa: BLE001 - 后端异常只提示，不崩界面
            self._on_message("操作失败，详情见日志")

    # ------------------------------------------------------------------ 兼容旧属性名

    @property
    def hotkey_edits(self) -> dict[str, QKeySequenceEdit]:
        return self._hotkey_edits

    @property
    def hotkey_errors(self) -> dict[str, QLabel]:
        return self._hotkey_errors

    @property
    def autostart_check(self) -> ToggleSwitch:
        return self._autostart_check

    @property
    def open_log_button(self) -> QPushButton:
        return self._open_log_btn

    @property
    def open_data_dir_button(self) -> QPushButton:
        return self._open_dir_btn

    @property
    def db_path_label(self) -> PathLabel:
        return self._db_path

    @property
    def log_path_label(self) -> PathLabel:
        return self._log_path
