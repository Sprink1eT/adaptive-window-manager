"""配置库页：每个应用记住的窗口尺寸（主从视图：左表格 + 右详情）。

- 工具栏：搜索（应用名 / 窗口类 / 站点规则）+ 来源筛选（全部 / 自动 / 手动）+ 刷新。
- 宽窗口左右并排；中 / 窄窗口上下排，详情卡内部也从“竖排”换成“缩略图在左、信息在右”。
- 详情卡：屏幕占比缩略图 + 元信息 + 重新探测 / 删除。删除确认由窗口弹 ``ConfirmDialog``。
- 刷新时尽量保留用户选中的那一行（按缓存键 + 来源找回），不会每次刷新都跳回顶部。
"""

from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QBoxLayout,
    QGridLayout,
    QHBoxLayout,
    QLineEdit,
    QVBoxLayout,
    QWidget,
)

from wm.types import Profile
from wm.ui import panel_format as pf
from wm.ui import texts
from wm.ui.pages.common import (
    INDEX_ROLE,
    TIER_NARROW,
    TIER_WIDE,
    make_table,
    master_detail_side_by_side,
    table_height_for_rows,
    table_item,
)
from wm.ui.pages.visuals import ElidedLabel, ScreenPreview
from wm.ui.tokens import SPACE
from wm.ui.widgets import (
    Badge,
    Button,
    Card,
    Divider,
    EmptyState,
    IconButton,
    Page,
    SegmentedControl,
    text_label,
)

MSG_EMPTY_ALL = "还没有记住任何应用的尺寸。\n用快捷键适配一个窗口后，结果会出现在这里。"
MSG_EMPTY_FILTERED = "没有匹配的结果，换个关键词试试。"

PROFILE_HEADERS = ["应用", "站点规则", "尺寸", "来源", "更新时间"]
COL_APP, COL_RULE, COL_SIZE, COL_SOURCE, COL_UPDATED = range(5)

SOURCE_FILTERS = [("all", "全部"), ("auto", "自动"), ("manual", "手动")]

# 详情卡在左右并排时的宽度（4 px 栅格；够放下缩略图和“键：值”两列）
DETAIL_WIDTH = 304
# 表格至少显示的行数（上下排时决定表格高度，详情卡紧随其后）
MIN_VISIBLE_ROWS = 5
MAX_STACKED_ROWS = 8
# Qt 的“无上限”尺寸（QWIDGETSIZE_MAX）
QWIDGETSIZE_MAX = (1 << 24) - 1

ANCHOR_TEXTS = {"keep": "保持原位", "center": "居中", "left": "贴左"}


def split_message(message: str) -> tuple[str, str]:
    """把一条提示拆成“标题 + 说明”：按第一个换行或第一个逗号切开。"""
    for sep in ("\n", "，"):
        if sep in message:
            head, _, rest = message.partition(sep)
            return head.rstrip("。"), rest
    return message, ""


def filter_profiles(
    profiles: list[Profile], needle: str, source: str = "all"
) -> list[tuple[int, Profile]]:
    """按关键词（进程名 / 窗口类 / 站点规则，忽略大小写）和来源筛选，返回 ``(原下标, 配置)``。"""
    needle = needle.strip().lower()
    result: list[tuple[int, Profile]] = []
    for index, profile in enumerate(profiles):
        if source != "all" and profile.source.value != source:
            continue
        key = profile.key
        haystack = f"{key.process_name} {key.class_name} {key.title_rule or ''}".lower()
        if needle in haystack:
            result.append((index, profile))
    return result


def format_area_ratio(width: int, height: int, resolution: tuple[int, int]) -> str:
    """窗口占屏幕面积比，例如 ``占屏 29.8%``；分辨率异常时显示破折号。"""
    area = resolution[0] * resolution[1]
    if area <= 0 or width <= 0 or height <= 0:
        return pf.EMPTY_TEXT
    return f"占屏 {width * height / area * 100:.1f}%"


def format_dpi_scale(dpi: int) -> str:
    """DPI → 缩放百分比（96 DPI 为 100%）。"""
    return f"{round(dpi / 96 * 100)}%" if dpi > 0 else pf.EMPTY_TEXT


class ProfilesPage(Page):
    """配置库页。``on_reprobe`` / ``on_delete`` 收到当前选中的配置。"""

    def __init__(
        self,
        *,
        on_reprobe: Callable[[], None],
        on_delete: Callable[[], None],
        on_refresh: Callable[[], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(
            "配置库", "每个应用记住的窗口尺寸。手动保存的尺寸总是优先于自动探测。", parent
        )
        self._profiles: list[Profile] = []
        self._sorted_once = False
        self._tier = ""

        # -- 工具栏
        self.search = QLineEdit()
        self.search.setPlaceholderText(texts.A11Y_PROFILE_SEARCH)
        self.search.setAccessibleName(texts.A11Y_PROFILE_SEARCH)
        self.search.setClearButtonEnabled(True)
        self.search.textChanged.connect(lambda _t: self.render_profiles())
        self.source_filter = SegmentedControl(SOURCE_FILTERS)
        self.source_filter.currentChanged.connect(lambda _k: self.render_profiles())
        self.refresh_btn = IconButton("refresh", "刷新列表", on_click=on_refresh)
        toolbar = QHBoxLayout()
        toolbar.setSpacing(SPACE["sm"])
        toolbar.addWidget(self.search, 1)
        toolbar.addWidget(self.source_filter)
        toolbar.addWidget(self.refresh_btn)
        self.add(toolbar)
        self.spacing(SPACE["sm"])

        # -- 主：表格 + 空状态
        self.list_card = Card(padding=SPACE["xs"])
        self.table = make_table(PROFILE_HEADERS, stretch_column=COL_APP)
        self.table.setMinimumHeight(table_height_for_rows(self.table, MIN_VISIBLE_ROWS))
        self.table.horizontalHeader().setSortIndicatorShown(True)
        self.table.itemSelectionChanged.connect(self._on_selection)
        self.empty_state = EmptyState("library", "", "")
        self.empty_state.setVisible(False)
        self.list_card.body.addWidget(self.table, 1)
        self.list_card.body.addWidget(self.empty_state, 1)

        # -- 从：详情卡
        self.detail_card = self._build_detail(on_reprobe, on_delete)

        self._split_host = QWidget()
        self._split = QBoxLayout(QBoxLayout.Direction.LeftToRight, self._split_host)
        self._split.setContentsMargins(0, 0, 0, 0)
        self._split.setSpacing(SPACE["md"])
        self._split.addWidget(self.list_card, 1)
        self._split.addWidget(self.detail_card, 0)
        self._split.addStretch(0)  # 上下排时吃掉多余高度，卡片保持自然高度
        self.remove_tail_stretch()
        self.add(self._split_host, 1)
        self.show_detail(None)

    # ------------------------------------------------------------------ 详情卡

    def _build_detail(self, on_reprobe: Callable[[], None], on_delete: Callable[[], None]) -> Card:
        card = Card(padding=SPACE["lg"])
        card.body.setSpacing(SPACE["md"])

        head = QHBoxLayout()
        head.setSpacing(SPACE["sm"])
        self.detail_name = text_label("", "subtitle", wrap=True)
        head.addWidget(self.detail_name, 1)
        self.detail_source = Badge("自动", "neutral")
        head.addWidget(self.detail_source, 0, Qt.AlignmentFlag.AlignVCenter)

        self.preview = ScreenPreview()
        self.preview_caption = text_label("", "section")
        self.preview_caption.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.preview_sub = text_label("", "caption")
        self.preview_sub.setAlignment(Qt.AlignmentFlag.AlignCenter)
        preview_col = QVBoxLayout()
        preview_col.setSpacing(SPACE["xs"])
        preview_col.addWidget(self.preview)
        preview_col.addWidget(self.preview_caption)
        preview_col.addWidget(self.preview_sub)

        self.detail_values: dict[str, ElidedLabel] = {}
        meta = QGridLayout()
        meta.setHorizontalSpacing(SPACE["md"])
        meta.setVerticalSpacing(SPACE["sm"])
        rows = [
            ("rule", "站点规则"),
            ("class", "窗口类"),
            ("anchor", "锚点"),
            ("score", "探测评分"),
            ("updated", "更新于"),
        ]
        for row, (key, title) in enumerate(rows):
            meta.addWidget(text_label(title, "caption"), row, 0)
            value = ElidedLabel("", mode=Qt.TextElideMode.ElideMiddle)
            meta.addWidget(value, row, 1)
            self.detail_values[key] = value
        meta.setColumnStretch(1, 1)
        meta_host = QWidget()
        meta_host.setLayout(meta)

        self._detail_body = QBoxLayout(QBoxLayout.Direction.TopToBottom)
        self._detail_body.setSpacing(SPACE["lg"])
        self._detail_body.addLayout(preview_col, 1)
        self._detail_body.addWidget(meta_host, 1)

        self.reprobe_btn = Button("重新探测", icon="refresh", on_click=on_reprobe)
        self.delete_btn = Button("删除", "danger", icon="trash", on_click=on_delete)
        buttons = QHBoxLayout()
        buttons.setSpacing(SPACE["sm"])
        buttons.addWidget(self.reprobe_btn, 1)
        buttons.addWidget(self.delete_btn, 1)

        self._detail_content = QWidget()
        content = QVBoxLayout(self._detail_content)
        content.setContentsMargins(0, 0, 0, 0)
        content.setSpacing(SPACE["md"])
        content.addLayout(head)
        content.addLayout(self._detail_body)
        content.addWidget(Divider())

        self.detail_placeholder = EmptyState(
            "resize", "选择一个应用", "在列表里点选一项，查看它记住的尺寸和屏幕占比。"
        )
        card.body.addWidget(self._detail_content)
        card.body.addWidget(self.detail_placeholder, 1)
        card.body.addStretch(1)
        card.body.addLayout(buttons)
        return card

    def show_detail(self, profile: Profile | None) -> None:
        has = profile is not None
        self._detail_content.setVisible(has)
        self.detail_placeholder.setVisible(not has)
        self.reprobe_btn.setEnabled(has)
        self.delete_btn.setEnabled(has)
        if profile is None:
            self.preview.set_geometry_info((16, 9), None, "center")
            return
        key = profile.key
        self.detail_name.setText(key.process_name)
        manual = profile.source.value == "manual"
        self.detail_source.setText(pf.format_source(profile.source.value))
        self.detail_source.set_tone("accent" if manual else "neutral")
        self.preview.set_geometry_info(
            key.resolution, (profile.width, profile.height), profile.anchor.value
        )
        self.preview_caption.setText(
            f"{pf.format_size((profile.width, profile.height))} · "
            f"{format_area_ratio(profile.width, profile.height, key.resolution)}"
        )
        self.preview_sub.setText(
            f"显示器 {pf.format_size(key.resolution)} · 缩放 {format_dpi_scale(key.dpi)}"
        )
        values = self.detail_values
        values["rule"].setText(key.title_rule or "通用（不区分标题）")
        values["class"].setText(key.class_name or pf.EMPTY_TEXT)
        values["anchor"].setText(ANCHOR_TEXTS.get(profile.anchor.value, profile.anchor.value))
        values["score"].setText(f"{profile.score:.2f}" if profile.score is not None else "手动保存")
        values["updated"].setText(pf.format_timestamp(profile.updated_at))

    # ------------------------------------------------------------------ 响应式

    def set_tier(self, tier: str) -> None:
        if tier == self._tier:
            return
        self._tier = tier
        side = master_detail_side_by_side(tier)
        self._split.setDirection(
            QBoxLayout.Direction.LeftToRight if side else QBoxLayout.Direction.TopToBottom
        )
        if side:
            self.detail_card.setFixedWidth(DETAIL_WIDTH)
        else:
            self.detail_card.setMinimumWidth(0)
            self.detail_card.setMaximumWidth(QWIDGETSIZE_MAX)
        # 详情卡上下排时变宽：缩略图在左、信息在右，避免一张又高又空的卡
        self._detail_body.setDirection(
            QBoxLayout.Direction.TopToBottom if side else QBoxLayout.Direction.LeftToRight
        )
        # 并排时详情卡已显示来源和更新时间，表格省掉这两列，把宽度让给主列（应用名不被截断）；
        # 排序仍按“更新时间”（隐藏列也能排序），最近用过的在最上面
        # 窄窗口同理省掉“来源”（详情卡的徽章里有）；中等宽度空间足够，五列全显示
        self.table.setColumnHidden(COL_SOURCE, tier in (TIER_WIDE, TIER_NARROW))
        self.table.setColumnHidden(COL_UPDATED, tier == TIER_WIDE)
        self._fit_table_height()

    # ------------------------------------------------------------------ 数据

    def set_profiles(self, profiles: list[Profile]) -> None:
        # 表格里存的是“旧列表”的下标：必须在替换列表之前取出选中项，
        # 否则列表增删后会按旧下标错认成别的配置，选中行乱跳
        previous = self.selected_profile()
        self._profiles = list(profiles)
        self.render_profiles(previous)

    def render_profiles(self, previous: Profile | None = None) -> None:
        """按搜索框和来源筛选重画表格，尽量保留原来的选中项。

        ``previous``：要保留的选中配置；不传就取表格当前选中的那一项。
        """
        if previous is None:
            previous = self.selected_profile()
        prev_id = (previous.key, previous.source) if previous is not None else None
        table = self.table
        shown = filter_profiles(
            self._profiles, self.search.text(), self.source_filter.current_key()
        )
        table.setSortingEnabled(False)
        blocked = table.blockSignals(True)
        table.clearSelection()
        table.setRowCount(len(shown))
        reselect = -1
        for row, (index, profile) in enumerate(shown):
            key = profile.key
            first = table_item(
                key.process_name,
                key.process_name.lower(),
                f"{key.process_name}\n窗口类：{key.class_name}",
            )
            first.setData(INDEX_ROLE, index)
            size = (profile.width, profile.height)
            cells = [
                first,
                table_item(key.title_rule or "通用", key.title_rule or ""),
                table_item(pf.format_size(size), profile.width * profile.height),
                table_item(pf.format_source(profile.source.value), profile.source.value),
                table_item(pf.format_timestamp(profile.updated_at), profile.updated_at),
            ]
            for col, item in enumerate(cells):
                table.setItem(row, col, item)
            if prev_id == (key, profile.source):
                reselect = index
        table.setSortingEnabled(True)
        if not self._sorted_once:
            # 默认最近更新的在最上面；之后尊重用户点的表头
            table.sortByColumn(COL_UPDATED, Qt.SortOrder.DescendingOrder)
            self._sorted_once = True
        if reselect >= 0:
            for row in range(table.rowCount()):
                found = table.item(row, COL_APP)
                if found is not None and found.data(INDEX_ROLE) == reselect:
                    table.selectRow(row)
                    break
        else:
            # 原选中项没了：Qt 会把“当前行”挪到邻居并顺手选中，这里清掉，
            # 免得删除按钮悄悄指向另一个应用
            table.setCurrentCell(-1, -1)
            table.clearSelection()
        table.blockSignals(blocked)

        empty = not shown
        table.setVisible(not empty)
        self.empty_state.setVisible(empty)
        if empty:
            title, desc = split_message(MSG_EMPTY_FILTERED if self._profiles else MSG_EMPTY_ALL)
            self.empty_state.set_text(title, desc)
        # 一条配置都没有时详情卡没有意义，整块隐藏，让空状态居中
        self.detail_card.setVisible(bool(self._profiles))
        self._fit_table_height()
        self._on_selection()

    def _fit_table_height(self) -> None:
        """并排时表格撑满高度；上下排时表格按行数定高（5–8 行），详情卡紧跟其后不留大片空白。"""
        if master_detail_side_by_side(self._tier):
            self.table.setMinimumHeight(table_height_for_rows(self.table, MIN_VISIBLE_ROWS))
            self.table.setMaximumHeight(QWIDGETSIZE_MAX)
            self._split.setStretch(0, 1)
            self._split.setStretch(2, 0)
        else:
            rows = min(max(self.table.rowCount(), MIN_VISIBLE_ROWS), MAX_STACKED_ROWS)
            self.table.setFixedHeight(table_height_for_rows(self.table, rows))
            self._split.setStretch(0, 0)
            self._split.setStretch(2, 1)
        self._split.setStretch(1, 0)

    def selected_profile(self) -> Profile | None:
        table = self.table
        if not table.selectedItems():
            return None
        row = table.currentRow()
        if row < 0:
            row = table.selectedItems()[0].row()
        item = table.item(row, COL_APP)
        if item is None:
            return None
        index = item.data(INDEX_ROLE)
        if not isinstance(index, int) or not 0 <= index < len(self._profiles):
            return None
        return self._profiles[index]

    def select_row_by_name(self, name: str) -> bool:
        for row in range(self.table.rowCount()):
            item = self.table.item(row, COL_APP)
            if item is not None and item.text() == name:
                self.table.selectRow(row)
                return True
        return False

    def _on_selection(self) -> None:
        self.show_detail(self.selected_profile())


__all__ = [
    "COL_APP",
    "COL_SIZE",
    "COL_UPDATED",
    "MSG_EMPTY_ALL",
    "MSG_EMPTY_FILTERED",
    "ProfilesPage",
    "filter_profiles",
    "format_area_ratio",
    "format_dpi_scale",
    "split_message",
]
