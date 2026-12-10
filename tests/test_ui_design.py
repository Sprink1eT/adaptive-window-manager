"""设计系统测试：令牌 / 主题 / 样式表 / 图标 / 动效 / 组件冒烟 / 文档一致性。

大部分是纯逻辑（不需要显示器）；组件冒烟测试用 offscreen 平台，Linux 也能跑。
"""

from __future__ import annotations

import dataclasses
import importlib.util
import os
import re
from collections.abc import Iterator
from pathlib import Path
from types import ModuleType

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtCore import Qt  # noqa: E402
from PySide6.QtGui import QImage, QImageReader  # noqa: E402
from PySide6.QtWidgets import QApplication, QLabel, QWidget  # noqa: E402

from wm.ui import app_icon, icons, motion, qss, tokens  # noqa: E402
from wm.ui.theme import (  # noqa: E402
    Theme,
    _parse,
    contrast_ratio,
    css,
    derive_accent,
    flatten,
    mix,
    with_alpha,
)
from wm.ui.theme_manager import current_theme, ensure_installed, theme_manager  # noqa: E402
from wm.ui.tokens import DARK, LIGHT, PALETTES, Palette  # noqa: E402

DOC = Path(__file__).resolve().parent.parent / "docs" / "current" / "design-system.md"

ACCENTS = ["#0078D4", "#FFB900", "#10137C", "#E3008C", "#107C10", "#FF8C00", "#000000", "#FFFFFF"]


@pytest.fixture(scope="module")
def qapp() -> Iterator[QApplication]:
    existing = QApplication.instance()
    app = existing if isinstance(existing, QApplication) else QApplication([])
    ensure_installed(app)
    yield app


@pytest.fixture
def restore_theme(qapp: QApplication) -> Iterator[None]:
    """测试里可以随意切换主题，结束后还原为“跟随系统”。"""
    yield
    theme_manager().set_override()


# --------------------------------------------------------------------------- 令牌


def _color_fields(p: Palette) -> dict[str, str]:
    return {f.name: getattr(p, f.name) for f in dataclasses.fields(p) if f.name != "name"}


@pytest.mark.parametrize("palette", [LIGHT, DARK], ids=["light", "dark"])
def test_palette_fields_nonempty_and_parseable(palette: Palette) -> None:
    fields = _color_fields(palette)
    assert len(fields) >= 30
    for name, value in fields.items():
        assert value, name
        r, g, b, a = _parse(value)
        assert all(0 <= v <= 255 for v in (r, g, b, a)), name


def test_palettes_have_same_fields_and_registry() -> None:
    assert _color_fields(LIGHT).keys() == _color_fields(DARK).keys()
    assert PALETTES == {"light": LIGHT, "dark": DARK}
    assert LIGHT.name == "light" and DARK.name == "dark"


def test_scale_tokens_are_sane() -> None:
    # 间距按 4 px 栅格（xxs=2 是唯一例外）
    for key, value in tokens.SPACE.items():
        assert value % 4 == 0 or key == "xxs", key
    # 字阶：行高不小于字号，且单调不减
    sizes = [
        tokens.TYPE[k].size
        for k in ("caption", "body", "body_large", "subtitle", "title", "display")
    ]
    assert sizes == sorted(sizes)
    for style in tokens.TYPE.values():
        assert style.line >= style.size
    # 动效时长递增，且不超过 400 ms
    durations = [tokens.MOTION[k] for k in ("faster", "fast", "normal", "slow")]
    assert durations == sorted(durations)
    assert max(durations) <= 400
    # 缓动曲线的控制点横坐标必须在 0–1 之间
    for x1, _y1, x2, _y2 in tokens.EASING.values():
        assert 0 <= x1 <= 1 and 0 <= x2 <= 1


# --------------------------------------------------------------------------- 对比度


@pytest.mark.parametrize("palette", [LIGHT, DARK], ids=["light", "dark"])
def test_text_contrast_on_window(palette: Palette) -> None:
    bg = flatten(palette.window, palette.window)
    assert contrast_ratio(flatten(palette.text, bg), bg) >= 4.5
    assert contrast_ratio(flatten(palette.text_secondary, bg), bg) >= 4.5
    assert contrast_ratio(flatten(palette.text_tertiary, bg), bg) >= 3.0


@pytest.mark.parametrize("palette", [LIGHT, DARK], ids=["light", "dark"])
def test_semantic_colors_on_their_background(palette: Palette) -> None:
    for fg, bg in (
        (palette.success, palette.success_bg),
        (palette.caution, palette.caution_bg),
        (palette.critical, palette.critical_bg),
    ):
        assert contrast_ratio(flatten(fg, bg), flatten(bg, palette.window)) >= 4.5, (fg, bg)


@pytest.mark.parametrize("dark", [False, True], ids=["light", "dark"])
@pytest.mark.parametrize("accent", ACCENTS)
def test_derive_accent_contrast(accent: str, dark: bool) -> None:
    window = PALETTES["dark" if dark else "light"].window
    a = derive_accent(accent, dark, window)
    assert a.base == accent
    assert contrast_ratio(a.on_fill, a.fill) >= 4.5, (accent, dark, a)
    assert contrast_ratio(a.text, flatten(window, window)) >= 4.5, (accent, dark, a)
    # 悬停 / 按下是在底色上混入白 / 黑，必须和 fill 不同
    assert a.fill_hover != a.fill and a.fill_pressed != a.fill
    assert _parse(a.selection)[3] < 255  # 选区色是半透明的


def test_theme_build_and_name() -> None:
    light, dark = Theme.build(False), Theme.build(True, "#E3008C")
    assert light.name == "light" and dark.name == "dark"
    assert light.p is LIGHT and dark.p is DARK
    assert dark.accent.base == "#E3008C"


# --------------------------------------------------------------------------- 颜色工具


def test_css_converts_argb_to_rgba() -> None:
    assert css("#80FF0000") == "rgba(255, 0, 0, 128)"
    assert css("#FF102030") == "rgba(16, 32, 48, 255)"
    assert css("#0078D4") == "rgba(0, 120, 212, 255)"
    assert css("#00FFFFFF") == "rgba(255, 255, 255, 0)"
    with pytest.raises(ValueError):
        css("#12345")


def test_mix_with_alpha_flatten() -> None:
    assert mix("#000000", "#FFFFFF", 0.0) == "#000000"
    assert mix("#000000", "#FFFFFF", 1.0) == "#FFFFFF"
    assert mix("#000000", "#FFFFFF", 0.5) in {"#7F7F7F", "#808080"}
    assert with_alpha("#FF336699", 0x80) == "#80336699"
    assert with_alpha("#336699", 255) == "#336699"
    assert flatten("#FFFF0000", "#FF0000FF") == "#FF0000"  # 不透明前景直接覆盖
    assert flatten("#00FF0000", "#FF0000FF") == "#0000FF"  # 全透明前景留下背景
    half = _parse(flatten("#80FFFFFF", "#000000"))
    assert 126 <= half[0] <= 130 and half[3] == 255
    assert contrast_ratio("#000000", "#FFFFFF") == pytest.approx(21.0)
    assert contrast_ratio("#777777", "#777777") == pytest.approx(1.0)


# --------------------------------------------------------------------------- 样式表


@pytest.mark.parametrize("dark", [False, True], ids=["light", "dark"])
def test_stylesheet_has_no_unconverted_argb(dark: bool, qapp: QApplication) -> None:
    sheet = qss.build_stylesheet(Theme.build(dark))
    assert len(sheet) > 4000
    assert not re.search(r"#[0-9A-Fa-f]{8}", sheet)
    for selector in (
        "QPushButton",
        "QLineEdit",
        "QMenu",
        "QFrame#SettingCard",
        'QLabel[role="title"]',
    ):
        assert selector in sheet


def test_stylesheet_uses_token_values() -> None:
    sheet = qss.build_stylesheet(Theme.build(False))
    assert f"border-radius: {tokens.RADIUS['card']}px" in sheet
    assert css(LIGHT.card_stroke) in sheet


# --------------------------------------------------------------------------- 图标


def test_every_icon_renders(qapp: QApplication) -> None:
    names = icons.icon_names()
    assert len(names) >= 30
    for name in names:
        pm = icons.pixmap(name, "#202020", 24)
        assert not pm.isNull(), name
        image = pm.toImage()
        alphas = [
            image.pixelColor(x, y).alpha()
            for x in range(image.width())
            for y in range(image.height())
        ]
        assert max(alphas) > 0, f"{name} 渲染结果全透明"


def test_icon_url_writes_file_and_is_cached(qapp: QApplication) -> None:
    for name in icons.icon_names():
        path = Path(icons.icon_url(name, "#112233"))
        assert path.exists() and path.read_text(encoding="utf-8").startswith("<svg"), name
    assert icons.icon_url("check", "#112233") == icons.icon_url("check", "#112233")
    # 半透明色写进 stroke-opacity
    assert "stroke-opacity" in Path(icons.icon_url("check", "#80112233")).read_text(
        encoding="utf-8"
    )
    assert not icons.icon("check", "#112233", 16).isNull()


def test_icon_svg_markup_follows_spec() -> None:
    markup = icons.svg_markup("check", "#000000")
    assert 'viewBox="0 0 24 24"' in markup and 'stroke-width="1.5"' in markup


# --------------------------------------------------------------------------- 应用图标 / 动效


@pytest.mark.parametrize("paused", [False, True])
def test_app_icon_sizes(paused: bool, qapp: QApplication) -> None:
    for size in (16, 20, 24, 32, 48, 64, 128, 256):
        image = app_icon.render_app_icon(size, paused=paused).toImage()
        assert image.width() == size
        assert any(image.pixelColor(x, y).alpha() > 0 for x in range(size) for y in range(size)), (
            size
        )
    assert not app_icon.app_icon(paused=paused).isNull()


@pytest.mark.parametrize(
    ("size", "grid", "expected"),
    [
        (16, 16, [(2, 2, 12), (2, 6, 8), (2, 9, 5)]),
        (20, 20, [(3, 3, 14), (3, 7, 10), (3, 11, 6)]),
        (24, 24, [(3, 3, 18), (3, 8, 13), (3, 13, 8)]),
        (48, 48, [(8, 8, 32), (8, 17, 23), (8, 25, 15)]),
    ],
)
def test_app_icon_matches_final_design(
    size: int, grid: int, expected: list[tuple[int, int, int]]
) -> None:
    normal = app_icon.svg_markup(size)
    paused = app_icon.svg_markup(size, paused=True)
    assert f'viewBox="0 0 {grid} {grid}"' in normal
    assert normal.startswith("<svg") and normal.endswith("</svg>")
    assert "currentColor" not in normal and "href" not in normal
    paths = re.findall(r'<path d="([^"]+)"', normal)
    assert len(paths) == 6  # 底板、三个窗口、两处缝
    assert paths == re.findall(r'<path d="([^"]+)"', paused)
    assert len(re.findall(r"<circle [^>]*/>", normal)) == (0 if size <= 20 else 3)
    assert "#6D6BF5" in normal and "#3F37C9" in normal
    assert "#A3A8B4" in paused and "#5F6573" in paused

    def bounds(path: str) -> tuple[float, float, float, float]:
        coords = re.findall(r"[ML]([\d.]+) ([\d.]+)", path)
        xs = [float(x) for x, _ in coords]
        ys = [float(y) for _, y in coords]
        return min(xs), min(ys), max(xs), max(ys)

    for path, (x, y, side) in zip(paths[1::2], expected, strict=True):
        assert bounds(path) == (x, y, x + side, y + side)
        assert path.count(" L") == 99  # 四个超椭圆角，每角 24 段
    gap = 1 if size <= 24 else 0.8
    for outline, (x, y, side) in zip(paths[2::2], expected[1:], strict=True):
        assert bounds(outline) == pytest.approx((x - gap, y - gap, x + side + gap, y + side + gap))


def test_tray_icon_returns_exact_raster_for_each_windows_scale(qapp: QApplication) -> None:
    for paused in (False, True):
        icon = app_icon.app_icon(paused=paused)
        for size in (16, 20, 24):
            assert (
                icon.pixmap(size).toImage()
                == app_icon.render_app_icon(size, paused=paused).toImage()
            )
    assert (
        app_icon.render_app_icon(16).toImage()
        != app_icon.render_app_icon(16, paused=True).toImage()
    )


def _export_script() -> ModuleType:
    """按路径加载 ``scripts/export_icons.py``（脚本不是包，不能直接 import）。"""
    path = Path(__file__).resolve().parent.parent / "scripts" / "export_icons.py"
    spec = importlib.util.spec_from_file_location("export_icons", path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_export_writes_svg_png_and_multi_size_ico(tmp_path: Path, qapp: QApplication) -> None:
    script = _export_script()
    written = script.export_icon(tmp_path)
    for stem, size in (("app-icon", 48), ("tray-16", 16), ("tray-20", 20), ("tray-24", 24)):
        assert (tmp_path / f"{stem}.svg").read_text(encoding="utf-8") == app_icon.svg_markup(size)
        assert (tmp_path / f"{stem}-paused.svg").read_text(encoding="utf-8") == app_icon.svg_markup(
            size, paused=True
        )
    assert {path.name for path in written} >= {
        "app-icon.ico",
        *(f"app-icon-{size}.png" for size in script.ICO_SIZES),
    }
    # 打包出来的 .ico 必须能被读回去，且每个尺寸都在
    reader = QImageReader(str(tmp_path / "app-icon.ico"))
    assert bytes(reader.format()).decode() == "ico"
    assert reader.imageCount() == len(script.ICO_SIZES)
    sizes = []
    for index in range(reader.imageCount()):
        reader.jumpToImage(index)
        sizes.append(reader.size().width())
    assert sizes == list(script.ICO_SIZES)


@pytest.mark.usefixtures("enable_animations")
def test_motion_easing_and_duration(qapp: QApplication) -> None:
    for kind in tokens.EASING:
        curve = motion.easing(kind)
        assert curve.valueForProgress(0.0) == pytest.approx(0.0, abs=1e-3)
        assert curve.valueForProgress(1.0) == pytest.approx(1.0, abs=1e-3)
        assert 0.0 <= curve.valueForProgress(0.5) <= 1.0
    for name, ms in tokens.MOTION.items():
        assert motion.duration(name) == ms
    host = QWidget()
    anim = motion.make_animation(host, 0, 1, speed="fast")
    assert anim.duration() == tokens.MOTION["fast"]


# --------------------------------------------------------------------------- 组件冒烟


def test_widgets_smoke(qapp: QApplication, restore_theme: None) -> None:
    from wm.ui.widgets import (
        Badge,
        Button,
        Card,
        EmptyState,
        FluentWindow,
        FlyoutSurface,
        HotkeyRecorder,
        IconButton,
        InfoBar,
        KeyCaps,
        NavRail,
        Page,
        ProgressRing,
        SegmentedControl,
        SettingCard,
        ToggleSwitch,
        repolish,
        set_props,
        text_label,
    )

    win = FluentWindow(backdrop=False)
    assert win.backdrop_active is False
    win.resize(600, 400)

    # 按钮
    clicks: list[int] = []
    for variant in ("standard", "primary", "subtle", "danger"):
        btn = Button("按钮", variant, "check", on_click=lambda: clicks.append(1))
        btn.click()
    assert len(clicks) == 4
    btn.set_variant("primary")
    assert btn.property("variant") == "primary"
    assert btn.focusPolicy() == Qt.FocusPolicy.TabFocus
    assert IconButton("close", "关闭").accessibleName() == "关闭"

    # 开关
    toggle = ToggleSwitch(False)
    seen: list[bool] = []
    toggle.toggled.connect(seen.append)
    toggle.toggle()
    assert toggle.isChecked() and seen == [True]
    toggle.setChecked(False)
    assert seen == [True, False]
    toggle.grab()

    # 分段选择器
    seg = SegmentedControl([("a", "甲"), ("b", "乙"), ("c", "丙")])
    keys: list[str] = []
    seg.currentChanged.connect(keys.append)
    seg.set_current("b")
    seg.set_current("c", animate=False)
    assert keys == ["b", "c"] and seg.current_key() == "c"
    seg.grab()
    with pytest.raises(ValueError):
        SegmentedControl([])

    # 导航栏
    rail = NavRail()
    rail.add_item("one", "overview", "概览")
    rail.add_item("two", "settings", "设置")
    rail.add_stretch()
    changed: list[str] = []
    rail.currentChanged.connect(changed.append)
    assert rail.current_key() == "one"
    rail.set_current("two")
    assert rail.current_key() == "two" and changed == ["two"]
    rail.set_current("two")  # 重复切换不重复发信号
    assert changed == ["two"]
    rail.grab()

    # 键帽：三个键 -> 三个 KeyCap
    caps = KeyCaps("Ctrl+Alt+F")
    assert [c.text() for c in caps.findChildren(QLabel) if c.objectName() == "KeyCap"] == [
        "Ctrl",
        "Alt",
        "F",
    ]
    caps.set_combo("Win+Shift+S")
    qapp.processEvents()  # 让 deleteLater 的旧键帽真正销毁
    assert caps.combo == "Win+Shift+S"

    # 快捷键录制控件有独立的输入名称，并在结束时恢复热键。
    recorder = HotkeyRecorder("fit", "一键适配当前窗口")
    calls: list[str] = []
    recorder.configure(lambda: calls.append("suspend"), lambda: calls.append("resume") or [], print)
    assert recorder.accessibleName() == "录制一键适配当前窗口快捷键"
    assert recorder.start()
    recorder.finish(cancel=True)
    assert calls == ["suspend", "resume"]

    # 设置卡片
    card = SettingCard("标题", "说明", icon="power")
    card.add_control(ToggleSwitch())
    card.add_control(Button("操作"))
    card.set_description("")
    assert card.description_label.isHidden()
    card.set_title("新标题")
    assert card.title_label.text() == "新标题"

    # 信息条 / 徽章
    bar = InfoBar("neutral", "标题", "消息", closable=True)
    bar.add_action(Button("重试"))
    for tone in ("success", "caution", "critical", "accent", "neutral"):
        bar.set_tone(tone)
        assert bar.property("tone") == tone
    bar.set_text("", "")
    badge = Badge("运行中", "success")
    badge.set_tone("critical")
    assert badge.property("tone") == "critical"

    # 页面
    page = Page("标题", "副标题")
    page.section("小节")
    page.add(card)
    page.add(bar)
    page.spacing(8)
    page.remove_tail_stretch()
    page.resize(800, 500)
    page.grab()

    # 空状态 / 进度环 / 卡片
    empty = EmptyState("library", "没有数据", "说明")
    empty.add_action(Button("新建", "primary"))
    empty.set_text("别的标题")
    assert empty.title_label.text() == "别的标题"
    ring = ProgressRing(16)
    ring.set_value(0.5)
    ring.set_value(None)
    ring.set_value(None)
    ring.grab()
    ring.set_value(2.0)  # 越界被夹到 1
    plain = Card()
    plain.body.addWidget(text_label("内容", "secondary"))

    # 浮出层
    fly = FlyoutSurface(Qt.WindowType.ToolTip)
    fly.resize(200, 100)
    fly.grab()
    assert fly.surface_rect().width() < fly.width()

    # 属性 / 重新套样式
    label = text_label("x")
    set_props(label, role="title")
    repolish(label)

    # 主题切换不崩，且组件拿到新主题
    for dark in (True, False, True):
        theme_manager().set_override(dark=dark, accent="#E3008C")
        assert current_theme().dark is dark
        for w in (toggle, seg, rail, card, bar, empty, ring, fly, win):
            w.grab()


def test_confirm_dialog_smoke(qapp: QApplication, restore_theme: None) -> None:
    from wm.ui.widgets import ConfirmDialog

    dlg = ConfirmDialog("删除这条配置？", "将删除记住的尺寸。", "删除", danger=True)
    dlg.show()
    assert dlg.confirm_button.property("variant") == "danger"
    assert dlg.cancel_button.isDefault()  # 危险操作默认落在“取消”
    dlg.grab()
    dlg.confirm_button.click()
    assert dlg.result() == dlg.DialogCode.Accepted
    safe = ConfirmDialog("保存？", "", "保存", danger=False)
    assert safe.confirm_button.isDefault() and safe.message_label.isHidden()
    theme_manager().set_override(dark=True)
    dlg.grab()
    cancelled = ConfirmDialog("x")
    cancelled.cancel_button.click()
    assert cancelled.result() == cancelled.DialogCode.Rejected


@pytest.mark.usefixtures("enable_animations")
def test_progress_ring_spins_only_when_visible(qapp: QApplication) -> None:
    from PySide6.QtCore import QVariantAnimation

    from wm.ui.widgets import ProgressRing

    host = QWidget()
    ring = ProgressRing(16, host)
    running = QVariantAnimation.State.Running
    ring.set_value(None)
    assert ring._spin.state() != running  # 还没显示：不转
    assert ring._spin.duration() % tokens.MOTION["slow"] != 1  # 时长来自动效令牌
    assert ring._spin.duration() == tokens.MOTION["slow"] * 11 // 4
    host.show()
    assert ring._spin.state() == running
    host.hide()
    assert ring._spin.state() != running
    host.show()
    ring.set_value(0.5)
    assert ring._spin.state() != running
    host.close()


def test_progress_ring_respects_animation_switch(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    from PySide6.QtCore import QVariantAnimation

    from wm.ui.widgets import ProgressRing

    monkeypatch.setattr(motion, "animations_enabled", lambda: False)
    host = QWidget()
    ring = ProgressRing(16, host)
    host.show()
    ring.set_value(None)
    assert ring._spin.state() != QVariantAnimation.State.Running
    host.close()


def test_flyout_hides_immediately_without_animations(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    from wm.ui.widgets import FlyoutSurface

    monkeypatch.setattr(motion, "animations_enabled", lambda: False)
    fly = FlyoutSurface(Qt.WindowType.ToolTip)
    fly.show_animated()
    fly.hide_animated()
    assert not fly.isVisible()


def test_neutral_badge_and_table_header_style(qapp: QApplication) -> None:
    for dark in (False, True):
        sheet = qss.build_stylesheet(Theme.build(dark))
        assert 'QLabel#Badge[tone="neutral"]' in sheet  # 中性徽章在卡片上也要看得见
        assert f"8px 12px 8px {12 + qss._ITEM_TEXT_MARGIN}px" in sheet  # 表头与单元格文字左对齐


def test_style_menu_does_not_leak_connections(qapp: QApplication) -> None:
    import gc

    from PySide6.QtWidgets import QMenu

    from wm.ui.tray_menu import style_menu

    signal = "2changed(PyObject)"
    # 先回收其它测试留下的控件，基准值只衡量本例创建的菜单。
    gc.collect()
    before = theme_manager().receivers(signal)
    menu = QMenu()
    style_menu(menu)
    assert theme_manager().receivers(signal) == before + 1
    del menu
    gc.collect()
    assert theme_manager().receivers(signal) == before


def test_style_menu_sets_translucent_frameless_flags(qapp: QApplication) -> None:
    from PySide6.QtWidgets import QMenu

    from wm.ui.tray_menu import style_menu

    menu = QMenu()
    style_menu(menu)
    flags = menu.windowFlags()
    assert flags & Qt.WindowType.Popup
    assert flags & Qt.WindowType.FramelessWindowHint
    assert flags & Qt.WindowType.NoDropShadowWindowHint
    assert menu.testAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
    assert menu.separatorsCollapsible() is True

    # 重复调用保持幂等
    style_menu(menu)
    assert menu.windowFlags() & Qt.WindowType.FramelessWindowHint
    assert menu.windowFlags() & Qt.WindowType.NoDropShadowWindowHint


@pytest.mark.parametrize("dark", [False, True], ids=["light", "dark"])
def test_style_menu_renders_transparent_rounded_corners(
    dark: bool, qapp: QApplication, restore_theme: None
) -> None:
    from PySide6.QtWidgets import QMenu

    from wm.ui.tray_menu import set_action_icon, style_menu

    theme_manager().set_override(dark=dark)
    menu = QMenu()
    style_menu(menu)
    action = menu.addAction("一键适配当前窗口")
    set_action_icon(action, "resize")
    menu.addSeparator()
    menu.addAction("退出")
    menu.ensurePolished()
    menu.resize(menu.sizeHint())

    image = menu.grab().toImage()
    w, h = image.width(), image.height()
    assert w > 20 and h > 20
    # 四个外角必须在圆角外完全透明，不能出现直角黑框
    for x, y in ((0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)):
        assert image.pixelColor(x, y).alpha() == 0
    assert image.pixelColor(w // 2, h // 2).alpha() == 255


@pytest.mark.parametrize("dark", [False, True], ids=["light", "dark"])
def test_qmenu_stylesheet_has_rounded_and_transparent_rules(dark: bool, qapp: QApplication) -> None:
    theme = Theme.build(dark)
    sheet = qss.build_stylesheet(theme)
    qmenu_match = re.search(r"QMenu\s*\{([^}]*)\}", sheet)
    item_match = re.search(r"QMenu::item\s*\{([^}]*)\}", sheet)
    assert qmenu_match is not None
    assert item_match is not None

    qmenu_body = qmenu_match.group(1)
    item_body = item_match.group(1)
    assert f"border-radius: {tokens.RADIUS['flyout']}px" in qmenu_body
    assert f"border: {tokens.SIZE['stroke']}px solid {css(theme.p.flyout_stroke)}" in qmenu_body
    assert f"background: {css(flatten(theme.p.flyout, theme.p.window))}" in qmenu_body
    assert "background: transparent" in item_body
    assert f"border-radius: {tokens.RADIUS['control']}px" in item_body


def test_apply_dwm_round_corner_fallback_guards(
    qapp: QApplication, monkeypatch: pytest.MonkeyPatch
) -> None:
    import sys

    from PySide6.QtWidgets import QMenu

    from wm.ui import effects, tray_menu

    menu = QMenu()
    monkeypatch.setattr(sys, "platform", "linux")
    assert tray_menu._apply_dwm_round_corner(menu) is False

    # 模拟 Win11 已创建句柄的场景：验证会透传 hwnd 到 DWM 调用
    seen: list[int] = []

    def _fake_set_dwm(hwnd: int) -> bool:
        seen.append(hwnd)
        return True

    monkeypatch.setattr(sys, "platform", "win32")
    monkeypatch.setattr(effects, "mica_supported", lambda: True)
    monkeypatch.setattr(menu, "testAttribute", lambda _attr: True)
    monkeypatch.setattr(menu, "winId", lambda: 0x1234)
    monkeypatch.setattr(tray_menu, "_set_dwm_round_corner", _fake_set_dwm)
    assert tray_menu._apply_dwm_round_corner(menu) is True
    assert seen == [0x1234]


def test_theme_manager_override_roundtrip(qapp: QApplication, restore_theme: None) -> None:
    mgr = theme_manager()
    seen: list[Theme] = []
    mgr.changed.connect(seen.append)
    mgr.set_override(dark=True, accent="#FFB900")
    assert mgr.theme.dark and mgr.theme.accent.base == "#FFB900"
    assert seen and seen[-1] is mgr.theme
    assert qapp.styleSheet() == qss.build_stylesheet(mgr.theme)
    mgr.set_override()  # 还原为跟随系统
    mgr.changed.disconnect(seen.append)


# --------------------------------------------------------------------------- 文档一致性


def test_design_doc_mentions_every_token_key() -> None:
    assert DOC.exists(), "缺少 docs/current/design-system.md"
    text = DOC.read_text(encoding="utf-8")
    for table_name, table in (
        ("TYPE", tokens.TYPE),
        ("SPACE", tokens.SPACE),
        ("RADIUS", tokens.RADIUS),
        ("MOTION", tokens.MOTION),
        ("SIZE", tokens.SIZE),
    ):
        for key in table:
            assert f"`{key}`" in text, f"设计文档没有提到 {table_name}[{key!r}]"


def test_design_doc_mentions_every_palette_field() -> None:
    text = DOC.read_text(encoding="utf-8")
    for name in _color_fields(LIGHT):
        assert f"`{name}`" in text, f"设计文档没有提到颜色令牌 {name}"


def test_design_doc_mentions_every_icon() -> None:
    """图标总表要和 icons._PATHS 同步：新增图标必须同时更新文档。"""
    text = DOC.read_text(encoding="utf-8")
    for name in icons.icon_names():
        assert f"`{name}`" in text, f"设计文档没有列出图标 {name}"


def test_page_and_cards_do_not_show_unparented_labels_during_construction(
    qapp: QApplication,
) -> None:
    from PySide6.QtCore import QEvent, QObject
    from PySide6.QtWidgets import QLabel

    from wm.ui.widgets import EmptyState, InfoBar, Page, SettingCard

    shown: list[str] = []

    class LabelShows(QObject):
        def eventFilter(self, watched: QObject, event: QEvent) -> bool:  # noqa: N802
            if (
                event.type() == QEvent.Type.Show
                and isinstance(watched, QLabel)
                and watched.isWindow()
            ):
                shown.append(watched.text())
            return False

    events = LabelShows()
    qapp.installEventFilter(events)
    try:
        page = Page("测试", "标题说明")
        card = SettingCard("设置", "说明", icon="info")
        info = InfoBar(title="标题", message="信息")
        empty = EmptyState("info", "空状态", "说明")
        assert not shown

        for widget in (card, info, empty):
            page.add(widget)
        page.show()
        assert page.subtitle_label.isVisible()
        assert card.description_label.isVisible()
        assert info._title.isVisible() and info._message.isVisible()
        assert empty.description_label.isVisible()
        page.close()
    finally:
        qapp.removeEventFilter(events)


# --------------------------------------------------------------------------- v0.3 新增令牌


def test_shape_ladder_is_monotonic() -> None:
    keys = ("xs", "sm", "md", "lg", "xl")
    values = [tokens.SHAPE[k] for k in keys]
    assert values == sorted(values)
    assert tokens.SHAPE["xs"] == 4 and tokens.SHAPE["full"] == tokens.RADIUS_PILL
    assert tokens.SHAPE_HOVER_BUMP == 4


@pytest.mark.parametrize(
    "table",
    [tokens.SPRING_SPATIAL, tokens.SPRING_EFFECTS, tokens.SPRING_BOUNCY],
    ids=["spatial", "effects", "bouncy"],
)
def test_m3_springs_are_stiffness_damping_mass_triples(
    table: dict[str, tuple[float, float, float]],
) -> None:
    """M3 的表给“刚度 / 阻尼比”，落地必须换算成 ``motion.Spring`` 用的三元组。"""
    for key, (stiffness, damping, mass) in table.items():
        assert mass == 1.0, key
        assert stiffness > 0 and damping > 0, key
        zeta = damping / (2 * (stiffness * mass) ** 0.5)
        assert 0.5 < zeta <= 1.0, (key, zeta)  # 效果弹簧不过冲（ζ=1），弹性弹簧 0.6–0.75


def test_m3_spring_tables_have_expected_entries() -> None:
    assert set(tokens.SPRING_SPATIAL) == {"fast", "default", "slow"}
    assert set(tokens.SPRING_EFFECTS) == {"fast", "default", "slow"}
    assert set(tokens.SPRING_BOUNCY) == {"soft", "strong"}
    # 空间弹簧越慢越软；效果弹簧全部临界阻尼
    assert tokens.SPRING_SPATIAL["fast"][0] > tokens.SPRING_SPATIAL["slow"][0]
    for stiffness, damping, _mass in tokens.SPRING_EFFECTS.values():
        assert damping == pytest.approx(2 * stiffness**0.5)


@pytest.mark.parametrize("dark", [False, True], ids=["light", "dark"])
@pytest.mark.parametrize("accent", ACCENTS)
def test_container_pair_contrast(accent: str, dark: bool) -> None:
    """容器色对：压在容器上的文字必须 ≥ 4.5；容器底不能和窗口底是同一个颜色。"""
    window = flatten(
        PALETTES["dark" if dark else "light"].window, PALETTES["dark" if dark else "light"].window
    )
    pair = tokens.derive_containers(accent, dark)
    assert _parse(pair.container)[3] == 255 and _parse(pair.on_container)[3] == 255
    assert contrast_ratio(pair.on_container, pair.container) >= 4.5, (accent, dark, pair)
    assert pair.container != window


def test_container_pair_rejects_garbage() -> None:
    with pytest.raises(ValueError):
        tokens.derive_containers("#12345", False)


# --------------------------------------------------------------------------- 组件无障碍（任务 50b）


def _interface(widget: QWidget) -> object:
    from PySide6.QtGui import QAccessible

    interface = QAccessible.queryAccessibleInterface(widget)
    assert interface is not None, f"{widget.objectName()} 在无障碍树里不存在"
    return interface


def test_button_and_icon_button_names(qapp: QApplication) -> None:
    from PySide6.QtGui import QAccessible

    from wm.ui.widgets import Button, IconButton

    # 有文字的按钮：Qt 把按钮文字当成无障碍名称（属性本身是空的，别去读属性）
    assert _interface(Button("保存")).text(QAccessible.Text.Name) == "保存"
    # 纯图标：必须自己给名字，否则读屏器只读出“按钮”
    assert _interface(Button(icon="refresh")).text(QAccessible.Text.Name) == ""
    assert _interface(Button(icon="refresh", label="刷新")).text(QAccessible.Text.Name) == "刷新"
    assert Button().objectName() == "Button"
    assert IconButton("close", "关闭").accessibleName() == "关闭"
    assert IconButton("close", "关闭").objectName() == "IconButton"


def test_setting_card_lends_its_title_to_unnamed_controls(qapp: QApplication) -> None:
    from PySide6.QtGui import QAccessible

    from wm.ui.widgets import Button, KeyCaps, SettingCard, ToggleSwitch

    card = SettingCard("开机自动启动", "登录后常驻")
    toggle = ToggleSwitch(False)
    named = Button("更改")
    caps = KeyCaps("Ctrl+Alt+F")
    for widget in (toggle, named, caps):
        card.add_control(widget)
    assert toggle.accessibleName() == "开机自动启动"  # 开关自己没名字 → 借卡片标题
    assert named.accessibleName() == ""  # 按钮有文字 → 不借标题（Qt 会用按钮文字当名字）
    assert _interface(named).text(QAccessible.Text.Name) == "更改"
    assert caps.accessibleName() == "Ctrl+Alt+F"  # 键帽的名字是组合键本身
    card.set_title("随系统启动")
    assert toggle.accessibleName() == "随系统启动"


def test_toggle_switch_exposes_checkbox_role_and_state(qapp: QApplication) -> None:
    from PySide6.QtGui import QAccessible

    from wm.ui.widgets import ToggleSwitch

    toggle = ToggleSwitch(False)
    toggle.setAccessibleName("开机自动启动")
    interface = _interface(toggle)
    assert interface.role() == QAccessible.Role.CheckBox
    assert interface.text(QAccessible.Text.Name) == "开机自动启动"
    assert not interface.state().checked
    toggle.toggle()
    assert _interface(toggle).state().checked


def test_segmented_control_exposes_radio_group(qapp: QApplication) -> None:
    from PySide6.QtGui import QAccessible

    from wm.ui.widgets import SegmentedControl

    seg = SegmentedControl([("aspect", "自适应"), ("ratio", "固定比例"), ("full", "满高")])
    seg.setAccessibleName("窗口高度风格")
    seg.resize(360, 32)
    group = _interface(seg)
    assert group.role() == QAccessible.Role.Grouping
    assert group.text(QAccessible.Text.Name) == "窗口高度风格"
    assert group.childCount() == 3

    options = [
        _interface(child)
        for child in seg.findChildren(QWidget)
        if child.objectName() == "SegmentOption"
    ]
    assert [o.text(QAccessible.Text.Name) for o in options] == ["自适应", "固定比例", "满高"]
    assert all(o.role() == QAccessible.Role.RadioButton for o in options)
    assert [bool(o.state().checked) for o in options] == [True, False, False]

    # UIA 的 Invoke 不需要焦点：点第二项应当真的切换过去
    second = next(
        c
        for c in seg.findChildren(QWidget)
        if c.objectName() == "SegmentOption" and c.text() == "固定比例"
    )
    second.click()
    assert seg.current_key() == "ratio"
    assert [bool(o.state().checked) for o in options] == [False, True, False]

    seg.set_current("full", animate=False)
    assert [bool(o.state().checked) for o in options] == [False, False, True]


def test_segmented_control_follows_accessible_toggle_action(qapp: QApplication) -> None:
    """无障碍 Toggle 动作只发 toggled 不发 clicked，父控件也必须跟着切换。"""
    from wm.ui.widgets import SegmentedControl

    seg = SegmentedControl([("aspect", "自适应"), ("ratio", "固定比例"), ("full", "满高")])
    seg.resize(360, 32)
    options = [c for c in seg.findChildren(QWidget) if c.objectName() == "SegmentOption"]
    second = next(c for c in options if c.text() == "固定比例")

    # Qt 的无障碍 Toggle 动作就是 QAbstractButton.toggle()
    second.toggle()
    assert seg.current_key() == "ratio"
    assert second.isChecked()

    # 当前项被取消勾选时要把选中态补回来，否则父控件与无障碍树会不一致
    second.setChecked(False)
    assert seg.current_key() == "ratio"
    assert second.isChecked()
    assert [bool(_interface(o).state().checked) for o in options] == [False, True, False]


def test_state_change_events_carry_changed_state(qapp: QApplication) -> None:
    """状态通知必须是带状态掩码的 QAccessibleStateChangeEvent，不能只发基类事件。"""
    from PySide6.QtGui import QAccessible, QAccessibleStateChangeEvent

    from wm.ui.widgets import ToggleSwitch

    events: list[object] = []
    original = QAccessible.updateAccessibility
    QAccessible.updateAccessibility = lambda event: events.append(event)  # type: ignore[assignment]
    try:
        switch = ToggleSwitch()
        switch.setChecked(True)
    finally:
        QAccessible.updateAccessibility = original  # type: ignore[assignment]

    assert events, "切换开关后应当发出状态事件"
    assert all(isinstance(e, QAccessibleStateChangeEvent) for e in events)
    assert all(e.changedStates().checked for e in events)


def test_keycaps_and_badge_expose_text(qapp: QApplication) -> None:
    from PySide6.QtGui import QAccessible

    from wm.ui.widgets import Badge, KeyCaps

    caps = KeyCaps("Ctrl+Alt+F")
    assert _interface(caps).text(QAccessible.Text.Name) == "Ctrl+Alt+F"
    caps.set_combo("Win+Shift+S")
    assert _interface(caps).text(QAccessible.Text.Name) == "Win+Shift+S"
    badge = Badge("运行中", "success")
    assert _interface(badge).role() == QAccessible.Role.StaticText
    assert _interface(badge).text(QAccessible.Text.Name) == "运行中"


def test_nav_button_exposes_checkbox_role_and_state(qapp: QApplication) -> None:
    from PySide6.QtGui import QAccessible

    from wm.ui.widgets import NavRail

    rail = NavRail()
    rail.add_item("one", "overview", "概览")
    rail.add_item("two", "settings", "设置")
    first, second = rail.button("one"), rail.button("two")
    assert _interface(first).role() == QAccessible.Role.CheckBox
    assert _interface(first).text(QAccessible.Text.Name) == "概览"
    assert _interface(first).state().checked and not _interface(second).state().checked
    rail.set_current("two")
    assert not _interface(first).state().checked and _interface(second).state().checked


def test_segment_options_do_not_cover_parent_painting(qapp: QApplication) -> None:
    """分段里的隐形单选按钮不能盖住父控件画好的分段：把它们隐藏后，整排渲染结果不变。"""
    from wm.ui.widgets import SegmentedControl

    seg = SegmentedControl([("aspect", "自适应"), ("ratio", "固定比例")])
    seg.resize(240, 32)
    with_options = seg.grab().toImage()
    options = [c for c in seg.findChildren(QWidget) if c.objectName() == "SegmentOption"]
    assert len(options) == 2
    for option in options:
        option.hide()
    assert seg.grab().toImage() == with_options


def test_setting_card_lends_title_to_value_controls(qapp: QApplication) -> None:
    """数值框的 ``text()`` 是“值”不是名字，所以它也要借卡片标题。"""
    from PySide6.QtWidgets import QSpinBox

    from wm.ui.widgets import SettingCard

    card = SettingCard("结果卡片停留时间")
    spin = QSpinBox()
    spin.setValue(3)
    card.add_control(spin)
    assert spin.accessibleName() == "结果卡片停留时间"


def test_setting_card_keeps_names_set_after_add_control(qapp: QApplication) -> None:
    """先加进卡片、后自己起名的控件（键帽），改标题不能把它的名字冲掉。"""
    from wm.ui.widgets import KeyCaps, SettingCard

    card = SettingCard("探测快捷键")
    caps = KeyCaps("")
    card.add_control(caps)
    assert caps.accessibleName() == "探测快捷键"
    caps.set_combo("Ctrl+Alt+F")
    card.set_title("适配快捷键")
    assert caps.accessibleName() == "Ctrl+Alt+F"


def test_icon_url_makes_fill_transparent_too(qapp: QApplication) -> None:
    """半透明色走样式表时，实心图标（record）的填充也要跟着变透明。"""
    markup = Path(icons.icon_url("record", "#80112233")).read_text(encoding="utf-8")
    assert 'stroke-opacity="0.502"' in markup and 'fill-opacity="0.502"' in markup


def test_app_icon_has_exact_bitmaps_for_scaled_tray_sizes(qapp: QApplication) -> None:
    """托盘在 125% / 150% / 200% 下要的是“逻辑尺寸 × 缩放”的位图，必须能命中精确尺寸。"""
    from PySide6.QtCore import QSize

    icon = app_icon.app_icon()
    for logical in (16, 20, 24):
        for scale in (1.25, 1.5, 2.0):
            pixmap = icon.pixmap(QSize(logical, logical), scale)
            assert pixmap.width() == round(logical * scale), (logical, scale)
            assert pixmap.devicePixelRatio() == pytest.approx(scale), (logical, scale)
    # 1.0 的请求不能被缩放档顶掉（tests/test_tray.py 依赖这一点）
    for size in (16, 20, 24, 32, 48, 64):
        assert icon.pixmap(QSize(size, size)).toImage() == app_icon.render_app_icon(size).toImage()


def test_toolbar_controls_have_accessible_names(qapp: QApplication) -> None:
    """工具栏里没有卡片标题可借的控件（搜索框、类型下拉）要有自己的名称。"""
    from wm.ui import texts
    from wm.ui.settings_window import gallery_screens

    screens = gallery_screens()
    profiles = screens["settings-profiles"]()
    assert profiles._profiles_page.search.accessibleName() == texts.A11Y_PROFILE_SEARCH
    rules = screens["settings-rules"]()
    assert rules._rules.rule_search.accessibleName() == texts.A11Y_RULE_SEARCH
    assert rules._rules.kind_combo.accessibleName() == texts.A11Y_RULE_KIND


def test_committed_app_ico_matches_brand_artwork(qapp: QApplication) -> None:
    """已提交的 scripts/assets/app.ico 必须含全部尺寸，且像素与 app_icon 当前图形一致。"""
    root = Path(__file__).resolve().parent.parent / "scripts"
    path = root / "make_app_ico.py"
    spec = importlib.util.spec_from_file_location("make_app_ico", path)
    assert spec is not None and spec.loader is not None
    script = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(script)
    reader = QImageReader(str(script.APP_ICO_PATH))
    assert bytes(reader.format()).decode() == "ico"
    assert reader.imageCount() == len(script.APP_ICO_SIZES)
    for index, size in enumerate(script.APP_ICO_SIZES):
        reader.jumpToImage(index)
        expected = (
            app_icon.render_app_icon(size).toImage().convertToFormat(QImage.Format.Format_ARGB32)
        )
        actual = reader.read().convertToFormat(QImage.Format.Format_ARGB32)
        assert actual.size() == expected.size(), size
        # 不同机器的 SVG 抗锯齿结果会有细微差别（CI 上 20 px 曾出现逐像素不等），
        # 所以按通道容差比较：能抓住“图形改了没重新生成”，又不被渲染噪声误伤。
        worst, mean = _channel_diff(actual, expected)
        assert worst <= _ICO_MAX_DIFF and mean <= _ICO_MEAN_DIFF, (size, worst, mean)


# 0–255 通道值。抗锯齿噪声只出现在边缘个别像素；改了颜色或几何会让平均差远超阈值。
_ICO_MAX_DIFF = 64
_ICO_MEAN_DIFF = 4.0


def _channel_diff(a: QImage, b: QImage) -> tuple[int, float]:
    """两张同尺寸 ARGB32 图像逐通道的（最大差, 平均差）。"""
    raw_a = bytes(a.constBits())[: a.sizeInBytes()]
    raw_b = bytes(b.constBits())[: b.sizeInBytes()]
    diffs = [abs(x - y) for x, y in zip(raw_a, raw_b, strict=True)]
    return max(diffs, default=0), sum(diffs) / max(len(diffs), 1)
