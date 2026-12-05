"""AdaptiveWM 前端独立预览入口（零副作用，不依赖真实后台服务、热键或系统托盘）。

用途：
    给前端开发者 / 外部 Agent（如 Minimax M4）在修改 ``src/wm/ui/*`` 后直接肉眼检视各个页面、
    不同数据状态与亮/暗主题，无需启动托盘程序，也不会读写 SQLite、settings.json 或移动真实窗口。

示例：
    uv run python scripts/preview_ui.py --page dashboard --state populated
    uv run python scripts/preview_ui.py --page profiles --state empty
    uv run python scripts/preview_ui.py --page settings --state error --theme dark
    uv run python scripts/preview_ui.py --page toast --state populated
    uv run python scripts/preview_ui.py --page overlay --state populated
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path
from typing import Literal

# 兼容直接通过 `python scripts/preview_ui.py` 运行而未安装 editable 包的场景
_SRC_DIR = Path(__file__).resolve().parents[1] / "src"
if str(_SRC_DIR) not in sys.path:
    sys.path.insert(0, str(_SRC_DIR))

from PySide6.QtCore import QTimer  # noqa: E402
from PySide6.QtWidgets import (  # noqa: E402
    QApplication,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QVBoxLayout,
    QWidget,
)

from wm.settings import Settings  # noqa: E402
from wm.status import HotkeyStatus, ProbeRecord, RuntimeStatus  # noqa: E402
from wm.types import Anchor, Profile, ProfileKey, ProfileSource, Rect  # noqa: E402
from wm.ui import theme as theme_mod  # noqa: E402
from wm.ui.geometry import qt_screens  # noqa: E402
from wm.ui.overlay import ProbeOverlay  # noqa: E402
from wm.ui.settings_window import SettingsWindow  # noqa: E402
from wm.ui.texts import format_fine_tune_text, format_progress_text, format_toast_text  # noqa: E402
from wm.ui.toast import ResultToast  # noqa: E402

PreviewPage = Literal["dashboard", "profiles", "rules", "settings", "toast", "overlay"]
PreviewState = Literal["populated", "empty", "error"]
PreviewTheme = Literal["system", "dark", "light"]

# 现有 4 标签 SettingsWindow 的页签索引映射；重构后若实现 select_page() 会优先调用之
_LEGACY_TAB_INDEX: dict[str, int] = {
    "dashboard": 0,
    "profiles": 1,
    "settings": 2,
    "rules": 3,
}


def _build_mock_profiles(now: float) -> list[Profile]:
    """构造贴近日常 2K@150% 环境的逼真 Mock 配置数据。"""
    res = (2560, 1440)
    dpi = 144
    return [
        Profile(
            key=ProfileKey("msedge.exe", "Chrome_WidgetWin_1", "bilibili-video", res, dpi),
            width=1640,
            height=1020,
            anchor=Anchor.CENTER,
            source=ProfileSource.AUTO,
            score=0.94,
            updated_at=now - 180,
        ),
        Profile(
            key=ProfileKey("msedge.exe", "Chrome_WidgetWin_1", "github", res, dpi),
            width=1420,
            height=1320,
            anchor=Anchor.KEEP,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=now - 900,
        ),
        Profile(
            key=ProfileKey("Antigravity.exe", "Chrome_WidgetWin_1", None, res, dpi),
            width=1860,
            height=1280,
            anchor=Anchor.LEFT,
            source=ProfileSource.MANUAL,
            score=None,
            updated_at=now - 3600,
        ),
        Profile(
            key=ProfileKey("Weixin.exe", "Qt51514QWindowIcon", None, res, dpi),
            width=1040,
            height=820,
            anchor=Anchor.KEEP,
            source=ProfileSource.AUTO,
            score=0.91,
            updated_at=now - 7200,
        ),
        Profile(
            key=ProfileKey("WindowsTerminal.exe", "CASCADIA_HOSTING_WINDOW_CLASS", None, res, dpi),
            width=1320,
            height=960,
            anchor=Anchor.KEEP,
            source=ProfileSource.AUTO,
            score=0.89,
            updated_at=now - 86400,
        ),
        Profile(
            key=ProfileKey("Code.exe", "Chrome_WidgetWin_1", None, res, dpi),
            width=1720,
            height=1180,
            anchor=Anchor.CENTER,
            source=ProfileSource.AUTO,
            score=0.92,
            updated_at=now - 172800,
        ),
    ]


def _build_mock_records(state: PreviewState, now: float) -> list[ProbeRecord]:
    """按预览状态构造最近探测记录。"""
    if state == "empty":
        return []
    if state == "error":
        return [
            ProbeRecord(now - 25, "微信", "failed", (1600, 1000), None, 0.8, 1),
            ProbeRecord(now - 140, "Edge", "no_feasible", (1280, 860), None, 3.4, 12),
            ProbeRecord(now - 420, "终端", "minimized", None, None, 0.0, 0),
            ProbeRecord(now - 900, "VS Code", "cancelled", (1920, 1080), None, 1.2, 4),
        ]
    return [
        ProbeRecord(now - 65, "Edge", "ok", (2200, 1320), (1640, 1020), 2.1, 8),
        ProbeRecord(now - 340, "微信", "ok", (1580, 980), (1040, 820), 2.6, 10),
        ProbeRecord(now - 1200, "Antigravity", "ok", (2560, 1392), (1860, 1280), 3.1, 11),
        ProbeRecord(now - 2800, "记事本", "no_feasible", (720, 540), None, 1.4, 5),
        ProbeRecord(now - 5400, "终端", "cancelled", (1600, 960), None, 0.9, 3),
    ]


class MockPanelBackend:
    """严格实现 ``wm.status.PanelBackend`` 协议的内存态假后端（零磁盘/系统副作用）。"""

    def __init__(self, state: PreviewState) -> None:
        now = time.time()
        self._state = state
        self._started_at = now - (12 if state == "empty" else 5420)
        self._paused = state == "error"
        self._probing = False
        self._autostart_enabled = state == "populated"
        self._settings = Settings()
        self._profiles: list[Profile] = [] if state == "empty" else _build_mock_profiles(now)
        self._records: list[ProbeRecord] = _build_mock_records(state, now)

    def runtime_status(self) -> RuntimeStatus:
        failed_actions = {"fit", "undo"} if self._state == "error" else set()
        hotkeys = [
            HotkeyStatus(action=name, combo=combo, registered=name not in failed_actions)
            for name, combo in self._settings.hotkeys.items()
        ]
        return RuntimeStatus(
            paused=self._paused,
            probing=self._probing,
            hotkeys=hotkeys,
            profile_count=len(self._profiles),
            uptime_s=max(0.0, time.time() - self._started_at),
            db_path=r"C:\Users\Demo\AppData\Local\AdaptiveWM\profiles.db",
            log_path=r"C:\Users\Demo\AppData\Local\AdaptiveWM\awm.log",
            autostart_enabled=self._autostart_enabled,
        )

    def recent_records(self) -> list[ProbeRecord]:
        return list(self._records)

    def set_paused(self, paused: bool) -> None:
        self._paused = bool(paused)
        print(f"[preview] set_paused({self._paused})", flush=True)

    def list_profiles(self) -> list[Profile]:
        return list(self._profiles)

    def delete_profile(self, profile: Profile) -> None:
        if profile in self._profiles:
            self._profiles.remove(profile)
            print(f"[preview] delete_profile({profile.key.process_name})", flush=True)

    def reprobe_profile(self, profile: Profile) -> bool:
        ok = self._state != "error"
        print(f"[preview] reprobe_profile({profile.key.process_name}) -> {ok}", flush=True)
        return ok

    def get_settings(self) -> Settings:
        return Settings.from_dict(self._settings.to_dict())

    def apply_settings(self, settings: Settings) -> list[str]:
        self._settings = settings.validate()
        failed = ["fit", "undo"] if self._state == "error" else []
        print(
            f"[preview] apply_settings({self._settings.to_dict()}) -> failed={failed}",
            flush=True,
        )
        return failed

    def set_autostart(self, enabled: bool) -> bool:
        if self._state == "error":
            print(f"[preview] set_autostart({enabled}) -> False (模拟权限失败)", flush=True)
            return False
        self._autostart_enabled = bool(enabled)
        print(f"[preview] set_autostart({enabled}) -> True", flush=True)
        return True

    def open_log(self) -> None:
        print("[preview] open_log()（预览模式不拉起外部程序）", flush=True)

    def open_data_dir(self) -> None:
        print("[preview] open_data_dir()（预览模式不拉起资源管理器）", flush=True)


def _apply_theme_override(mode: PreviewTheme) -> None:
    """允许通过 --theme dark|light 覆盖系统主题检测，方便同屏对比亮暗配色。"""
    if mode == "system":
        return
    forced_dark = mode == "dark"

    def _forced() -> bool:
        return forced_dark

    theme_mod.is_dark_mode = _forced
    # 同步覆盖已在 UI 子模块中通过 `from wm.ui.theme import is_dark_mode` 绑定的引用
    for mod_name in ("wm.ui.settings_window", "wm.ui.overlay", "wm.ui.toast"):
        mod = sys.modules.get(mod_name)
        if mod is not None and hasattr(mod, "is_dark_mode"):
            mod.is_dark_mode = _forced  # type: ignore[attr-defined]


def _primary_physical_work_area() -> Rect:
    """获取当前主屏的物理像素矩形；无头环境（offscreen）下回退到 1920×1080。"""
    screens = qt_screens()
    if screens:
        return screens[0].physical_rect()
    return Rect(0, 0, 1920, 1080)


def _select_settings_page(window: SettingsWindow, page: str) -> None:
    """优先调用重构后的 ``select_page``；若尚未重构则回退到旧 ``_tabs`` 索引。"""
    selector = getattr(window, "select_page", None)
    if callable(selector):
        selector(page)
        return
    tabs = getattr(window, "_tabs", None)
    if tabs is not None and page in _LEGACY_TAB_INDEX:
        tabs.setCurrentIndex(_LEGACY_TAB_INDEX[page])


def _launch_toast_preview(state: PreviewState) -> list[QWidget]:
    """启动 ResultToast 独立预览，并附带轻量控制器方便切换模式与退出。"""
    work_area = _primary_physical_work_area()
    toast = ResultToast()
    original = Rect(100, 80, 1600, 1000)
    fitted = Rect(100, 80, 1280, 860)

    def _show_result() -> None:
        if state == "empty":
            text = format_toast_text(original, original)
        elif state == "error":
            text = format_toast_text(Rect(0, 0, 1000, 800), Rect(0, 0, 1120, 860))
        else:
            text = format_toast_text(original, fitted)
        toast.show_result(text, work_area, timeout_ms=60_000)

    def _show_fine_tune() -> None:
        _show_result()
        toast.show_fine_tune(format_fine_tune_text(fitted))

    toast.keep_requested.connect(lambda auto: print(f"[preview] toast keep(auto={auto})"))
    toast.undo_requested.connect(lambda: print("[preview] toast undo"))
    toast.fine_tune_requested.connect(_show_fine_tune)
    toast.save_requested.connect(lambda: print("[preview] toast save"))
    toast.back_requested.connect(_show_result)

    panel = QWidget()
    panel.setWindowTitle(f"AdaptiveWM Toast 预览控制器（state={state}）")
    layout = QVBoxLayout(panel)
    layout.addWidget(QLabel("右下角已显示 ResultToast，可点击按钮切换模式或关闭预览："))
    row = QHBoxLayout()
    btn_res = QPushButton("结果模式")
    btn_fine = QPushButton("微调模式")
    btn_quit = QPushButton("关闭预览")
    btn_res.clicked.connect(_show_result)
    btn_fine.clicked.connect(_show_fine_tune)
    btn_quit.clicked.connect(panel.close)
    row.addWidget(btn_res)
    row.addWidget(btn_fine)
    row.addWidget(btn_quit)
    layout.addLayout(row)

    orig_close = panel.closeEvent

    def _close_event(event: object) -> None:
        toast.close_toast()
        orig_close(event)  # type: ignore[arg-type]
        QApplication.quit()

    panel.closeEvent = _close_event  # type: ignore[method-assign]

    if state == "error":
        _show_fine_tune()
    else:
        _show_result()
    panel.show()
    return [toast, panel]


def _launch_overlay_preview(state: PreviewState) -> list[QWidget]:
    """启动 ProbeOverlay 独立预览，并附带轻量控制器方便切换步数与退出。"""
    work_area = _primary_physical_work_area()
    target_w = min(1280, max(480, int(work_area.width * 0.55)))
    target_h = min(820, max(360, int(work_area.height * 0.55)))
    target = Rect(
        x=work_area.x + (work_area.width - target_w) // 2,
        y=work_area.y + (work_area.height - target_h) // 2,
        width=target_w,
        height=target_h,
    )
    overlay = ProbeOverlay()

    def _show_step(step: int | None) -> None:
        caption = None if step is None else format_progress_text(step, target)
        overlay.show_target(target, caption)

    panel = QWidget()
    panel.setWindowTitle(f"AdaptiveWM Overlay 预览控制器（state={state}）")
    layout = QVBoxLayout(panel)
    layout.addWidget(QLabel("屏幕中央已显示 ProbeOverlay（鼠标穿透），可切换阶段或关闭预览："))
    row = QHBoxLayout()
    btn_prep = QPushButton("准备测量 (step=0)")
    btn_step = QPushButton("测量中 (step=3)")
    btn_fine = QPushButton("微调纯边框")
    btn_quit = QPushButton("关闭预览")
    btn_prep.clicked.connect(lambda: _show_step(0))
    btn_step.clicked.connect(lambda: _show_step(3))
    btn_fine.clicked.connect(lambda: _show_step(None))
    btn_quit.clicked.connect(panel.close)
    for btn in (btn_prep, btn_step, btn_fine, btn_quit):
        row.addWidget(btn)
    layout.addLayout(row)

    orig_close = panel.closeEvent

    def _close_event(event: object) -> None:
        overlay.hide()
        orig_close(event)  # type: ignore[arg-type]
        QApplication.quit()

    panel.closeEvent = _close_event  # type: ignore[method-assign]

    if state == "empty":
        _show_step(0)
    elif state == "error":
        _show_step(None)
    else:
        _show_step(3)
    panel.show()
    return [overlay, panel]


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="AdaptiveWM 前端独立预览工具（零副作用，不启动托盘/热键）"
    )
    parser.add_argument(
        "--page",
        choices=("dashboard", "profiles", "rules", "settings", "toast", "overlay"),
        default="dashboard",
        help="要预览的页面或浮层（默认 dashboard）",
    )
    parser.add_argument(
        "--state",
        choices=("populated", "empty", "error"),
        default="populated",
        help="Mock 数据状态（默认 populated）",
    )
    parser.add_argument(
        "--theme",
        choices=("system", "dark", "light"),
        default="system",
        help="主题覆盖：跟随系统 / 强制暗色 / 强制亮色（默认 system）",
    )
    parser.add_argument(
        "--auto-close-ms",
        type=int,
        default=0,
        help="可选：若干毫秒后自动退出（供自动化冒烟测试使用，0 表示不自动退出）",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    _apply_theme_override(args.theme)

    app = QApplication(sys.argv[:1])
    # 预览模式下关闭窗口即退出进程，区别于真实托盘常驻模式
    app.setQuitOnLastWindowClosed(True)

    refs: list[QWidget] = []
    if args.page == "toast":
        refs.extend(_launch_toast_preview(args.state))
    elif args.page == "overlay":
        refs.extend(_launch_overlay_preview(args.state))
    else:
        backend = MockPanelBackend(args.state)
        window = SettingsWindow(backend)
        # 预览窗口关闭时直接退出事件循环，而不是隐藏到托盘
        window.closeEvent = lambda event: (event.accept(), QApplication.quit())  # type: ignore[method-assign]
        _select_settings_page(window, args.page)
        if args.state == "error" and args.page == "settings":
            # 在 settings+error 下直接展示一条冲突校验提示，便于肉眼检视错误态
            window._hotkey_edits["undo"].setKeySequence(window._hotkey_edits["fit"].keySequence())
            window.validate_hotkeys()
        window.show_and_raise()
        refs.append(window)

    if args.auto_close_ms > 0:
        QTimer.singleShot(args.auto_close_ms, app.quit)

    # 保持 refs 存活直到事件循环退出
    code = int(app.exec())
    refs.clear()
    return code


if __name__ == "__main__":
    raise SystemExit(main())
