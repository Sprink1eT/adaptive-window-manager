"""界面图库：把全部组件和界面渲染成 PNG（亮 / 暗两套），用来肉眼检查设计是否一致。

用法::

    uv run python scripts/ui_gallery.py                 # 输出到 ./gallery-out/
    uv run python scripts/ui_gallery.py --out D:\\tmp\\g   # 指定目录
    uv run python scripts/ui_gallery.py --accent "#E3008C"  # 换一种强调色看看

在 Linux 上也能跑（offscreen），Windows 上会用真实字体。截图不进仓库（见 .gitignore）。
"""

from __future__ import annotations

import argparse
import os
import sys
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen") if sys.platform != "win32" else None

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "src"))

from PySide6.QtCore import QRectF, Qt  # noqa: E402
from PySide6.QtGui import QColor, QPainter, QPaintEvent  # noqa: E402
from PySide6.QtWidgets import QApplication, QHBoxLayout, QLabel, QVBoxLayout, QWidget  # noqa: E402

from wm.ui import icons, tokens  # noqa: E402
from wm.ui._edge_capsule_preview import preview_capsule  # noqa: E402 - 边缘条（隐藏 / 悬停 / 展开）
from wm.ui.arrange_preview import preview_canvas  # noqa: E402 - 能力 B 排布预览（离线渲染）
from wm.ui.arrange_toast import preview_arrange_toast  # noqa: E402 - 能力 B 结果卡片
from wm.ui.edge_capsule_logic import CapsulePhase  # noqa: E402
from wm.ui.theme_manager import current_theme, ensure_installed  # noqa: E402
from wm.ui.tokens import SIZE, SPACE  # noqa: E402
from wm.ui.widgets import (  # noqa: E402
    Badge,
    Button,
    Card,
    ConfirmDialog,
    EmptyState,
    FluentWindow,
    IconButton,
    InfoBar,
    KeyCaps,
    NavRail,
    ProgressRing,
    SegmentedControl,
    SettingCard,
    ToggleSwitch,
    text_label,
)

# 能力 B 排布预览的截图档位（任务 38：640×480 与 1280×800，亮 / 暗各一张，共四张）。
# 画布尺寸是截图需求，属于本脚本；界面模块只提供渲染器，不写死尺寸。
# 四张都收着“为什么这样排”（按 ? 才展开），这样两张尺寸可比、提示面板也不会盖住幽灵框标签；
# 展开后的代价分项由 tests/test_arrange_preview.py 检查“不截断、不重叠”。
ARRANGE_PREVIEW_SHOTS: tuple[tuple[str, tuple[int, int]], ...] = (
    ("arrange-preview-640x480", (640, 480)),
    ("arrange-preview-1280x800", (1280, 800)),
)


def build_components_window() -> FluentWindow:
    """一页放下所有基础组件。"""
    win = FluentWindow(backdrop=False)
    win.resize(980, 1180)
    root = QVBoxLayout(win)
    root.setContentsMargins(36, 28, 36, 28)
    root.setSpacing(8)
    root.addWidget(text_label("组件图库", "title"))
    root.addWidget(text_label("Fluent 2 · 全部基础组件", "secondary"))

    root.addSpacing(8)
    root.addWidget(text_label("字阶", "section"))
    for role, text in [
        ("title", "页面标题 Title 28"),
        ("subtitle", "小节标题 Subtitle 20"),
        ("section", "强调正文 Body Strong 14"),
        (None, "正文 Body 14 — 窗口 1280×860，比原来小 31%"),
        ("secondary", "次要文字 Secondary"),
        ("caption", "说明文字 Caption 12"),
    ]:
        root.addWidget(text_label(text, role))

    root.addSpacing(8)
    root.addWidget(text_label("按钮", "section"))
    row = QHBoxLayout()
    row.addWidget(Button("主要按钮", "primary", "check"))
    row.addWidget(Button("标准按钮", icon="refresh"))
    row.addWidget(Button("无底按钮", "subtle", "folder"))
    row.addWidget(Button("危险操作", "danger", "trash"))
    disabled = Button("已禁用")
    disabled.setEnabled(False)
    row.addWidget(disabled)
    row.addWidget(IconButton("search", "搜索"))
    row.addStretch(1)
    root.addLayout(row)

    root.addSpacing(8)
    root.addWidget(text_label("设置卡片与控件", "section"))
    c1 = SettingCard("开机自动启动", "登录 Windows 后在托盘常驻", icon="power")
    c1.add_control(ToggleSwitch(True))
    root.addWidget(c1)
    c2 = SettingCard("窗口高度风格", "按宽度自动选择长宽比", icon="ruler")
    c2.add_control(
        SegmentedControl([("aspect", "自适应"), ("ratio", "固定比例"), ("full", "满高")])
    )
    root.addWidget(c2)
    c3 = SettingCard("探测快捷键", icon="keyboard")
    c3.add_control(KeyCaps("Ctrl+Alt+F"))
    root.addWidget(c3)

    root.addSpacing(8)
    root.addWidget(text_label("徽章 · 信息条 · 进度", "section"))
    badges = QHBoxLayout()
    for tone, text in [
        ("neutral", "未启用"),
        ("accent", "正在探测"),
        ("success", "运行中"),
        ("caution", "已暂停"),
        ("critical", "注册失败"),
    ]:
        badges.addWidget(Badge(text, tone))
    badges.addWidget(ProgressRing(16))
    badges.addStretch(1)
    root.addLayout(badges)
    root.addWidget(InfoBar("success", "已保存", "新的快捷键已生效。", closable=True))
    root.addWidget(
        InfoBar("caution", "快捷键被占用", "Ctrl+Alt+Z 已被其他程序注册，请换一个组合。")
    )
    root.addWidget(InfoBar("critical", "探测失败", "窗口已还原，详情见日志。"))

    root.addSpacing(8)
    root.addWidget(text_label("对话框", "section"))
    dialogs = QHBoxLayout()
    for danger, title, text, confirm in [
        (
            True,
            "删除这条配置？",
            "将删除“Weixin.exe”记住的尺寸。下次适配该应用时会重新探测。",
            "删除",
        ),
        (False, "保存更改？", "新的快捷键将立即生效。", "保存"),
    ]:
        dialog = ConfirmDialog(title, text, confirm, danger=danger)
        dialog.show()  # 显示后才有真实尺寸；这里只截图，不进入模态循环
        shot = QLabel()
        shot.setPixmap(dialog.grab())
        dialog.hide()
        dialog.deleteLater()
        dialogs.addWidget(shot)
    dialogs.addStretch(1)
    root.addLayout(dialogs)

    root.addSpacing(8)
    root.addWidget(text_label("导航 · 空状态", "section"))
    bottom = QHBoxLayout()
    rail = NavRail()
    rail.add_item("a", "overview", "概览")
    rail.add_item("b", "library", "已记住的尺寸")
    rail.add_item("c", "keyboard", "快捷键")
    rail.add_item("d", "settings", "设置")
    card = Card()
    card.body.addWidget(
        EmptyState("library", "还没有记住任何应用", "用快捷键适配一个窗口后，结果会出现在这里。")
    )
    bottom.addWidget(rail)
    bottom.addWidget(card, 1)
    root.addLayout(bottom)
    root.addStretch(1)
    return win


class _Swatch(QWidget):
    """一块色样：圆角矩形 + 居中文字。颜色、圆角、尺寸都由调用方从令牌 / 主题传进来。"""

    def __init__(self, text: str, *, fill: str, ink: str, radius: int, size: tuple[int, int]):
        super().__init__()
        self._text, self._fill, self._ink, self._radius = text, fill, ink, radius
        self.setFixedSize(*size)

    def paintEvent(self, event: QPaintEvent) -> None:  # noqa: N802
        del event
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setPen(Qt.PenStyle.NoPen)
        painter.setBrush(QColor(self._fill))
        painter.drawRoundedRect(
            QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5), self._radius, self._radius
        )
        painter.setPen(QColor(self._ink))
        painter.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, self._text)
        painter.end()


def _shape_row(theme: object) -> QHBoxLayout:
    """形状阶梯：每个圆角值画一块色样。"""
    row = QHBoxLayout()
    row.setSpacing(SPACE["md"])
    for key, radius in tokens.SHAPE.items():
        row.addWidget(
            _Swatch(
                f"{key}\n{radius}",
                fill=theme.p.card,  # type: ignore[attr-defined]
                ink=theme.p.text,  # type: ignore[attr-defined]
                radius=radius,
                size=(SIZE["nav_item_h"] * 2, SIZE["setting_card_h"]),
            )
        )
    row.addStretch(1)
    return row


def _spring_rows(root: QVBoxLayout) -> None:
    """三组弹簧：逐条列出 (刚度, 阻尼, 质量)。"""
    for name, table in (
        ("空间", tokens.SPRING_SPATIAL),
        ("效果", tokens.SPRING_EFFECTS),
        ("弹性", tokens.SPRING_BOUNCY),
    ):
        row = QHBoxLayout()
        row.setSpacing(SPACE["md"])
        row.addWidget(text_label(name, "caption"))
        for key, (stiffness, damping, mass) in table.items():
            row.addWidget(text_label(f"{key}  k={stiffness:g}  c={damping:.1f}  m={mass:g}"))
        row.addStretch(1)
        root.addLayout(row)


def _container_row(theme: object) -> QHBoxLayout:
    """强调色容器色对：容器底 + 压在上面的文字色，各画一块。"""
    pair = tokens.derive_containers(theme.accent.base, theme.dark)  # type: ignore[attr-defined]
    row = QHBoxLayout()
    row.setSpacing(SPACE["md"])
    size = (SIZE["nav_width"], SIZE["control_h"] * 2)
    row.addWidget(
        _Swatch(
            f"container {pair.container}",
            fill=pair.container,
            ink=pair.on_container,
            radius=tokens.SHAPE["full"],
            size=size,
        )
    )
    row.addWidget(
        _Swatch(
            f"on_container {pair.on_container}",
            fill=pair.on_container,
            ink=pair.container,
            radius=tokens.SHAPE["md"],
            size=size,
        )
    )
    row.addStretch(1)
    return row


def build_tokens_window() -> QWidget:
    """v0.3 新增令牌展示：形状阶梯、三组弹簧、强调色容器色对（任务 50b 的验收图）。"""
    theme = current_theme()
    win = FluentWindow(backdrop=False)
    win.resize(980, 640)
    root = QVBoxLayout(win)
    root.setContentsMargins(SPACE["xxl"], SPACE["xl"], SPACE["xxl"], SPACE["xl"])
    root.setSpacing(SPACE["sm"])
    root.addWidget(text_label("设计令牌 · v0.3 新增", "title"))
    root.addWidget(text_label("M3 Expressive 叠在 Fluent 2 上：形状、弹簧、容器色", "secondary"))
    root.addWidget(text_label("形状阶梯 SHAPE", "section"))
    root.addLayout(_shape_row(theme))
    root.addWidget(text_label("弹簧 SPRING_*（刚度 k / 阻尼 c / 质量 m）", "section"))
    _spring_rows(root)
    root.addWidget(text_label("容器色对 derive_containers", "section"))
    root.addLayout(_container_row(theme))
    root.addStretch(1)
    return win


def build_icons_window() -> QWidget:
    win = FluentWindow(backdrop=False)
    from PySide6.QtWidgets import QGridLayout, QLabel

    grid = QGridLayout(win)
    grid.setContentsMargins(24, 24, 24, 24)
    grid.setSpacing(16)
    theme_color = "#E4000000"
    from wm.ui.theme_manager import current_theme

    theme_color = current_theme().p.text
    for i, name in enumerate(icons.icon_names()):
        cell = QVBoxLayout()
        pix = QLabel()
        pix.setPixmap(icons.pixmap(name, theme_color, 28, dpr=2.0))
        cap = text_label(name, "caption")
        cell.addWidget(pix)
        cell.addWidget(cap)
        host = QWidget()
        host.setLayout(cell)
        grid.addWidget(host, i // 8, i % 8)
    return win


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawTextHelpFormatter
    )
    parser.add_argument("--out", default="gallery-out", help="输出目录")
    parser.add_argument("--accent", default=None, help="强调色，如 #0078D4")
    args = parser.parse_args(argv)

    app = QApplication.instance() or QApplication(sys.argv[:1])
    assert isinstance(app, QApplication)
    manager = ensure_installed(app)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)

    from wm.ui.gallery_screens import collect_screens  # 各界面模块登记的离线渲染器

    builders = {
        "components": build_components_window,
        "icons": build_icons_window,
        "tokens": build_tokens_window,
        **collect_screens(),
        # 能力 B：排布预览两档尺寸 + 排布结果卡片（同样亮 / 暗各出一张）
        # unmeasured=True：把一个窗口标成“未测量”，截图里能看到右上角的角标
        **{
            name: (lambda size=size: preview_canvas(size, unmeasured=True))
            for name, size in ARRANGE_PREVIEW_SHOTS
        },
        "arrange-toast": preview_arrange_toast,
        # 边缘条三种静止外观；窗口带透明背景，PNG 的圆角外圈应是透明而不是黑色
        "edge-capsule-hidden": lambda: preview_capsule(CapsulePhase.HIDDEN),
        "edge-capsule-hover": lambda: preview_capsule(CapsulePhase.HOVER),
        "edge-capsule-expanded": lambda: preview_capsule(CapsulePhase.EXPANDED),
    }
    for dark in (False, True):
        manager.set_override(dark=dark, accent=args.accent)
        for name, build in builders.items():
            widget = build()
            widget.show()
            app.processEvents()
            path = out / f"{name}-{'dark' if dark else 'light'}.png"
            widget.grab().save(str(path))
            widget.close()
            print(path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
