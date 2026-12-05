"""页面 2：应用配置库（Profiles）。

Master-Detail 双栏：左侧搜索 + 来源筛选 + 列表，右侧详情与屏幕占比预览。

四态设计：

- **正常态**：默认选中首条配置，右侧同步渲染占比示意图与操作按钮；
- **空态**：配置库为空时全区引导；搜索 / 筛选无匹配时列表区提示并给出“重置筛选”；
- **加载 / 探测中态**：重新探测成功后由状态栏反馈 ``MSG_REPROBE_STARTED``；
- **异常态**：目标窗口未打开提示 ``MSG_NO_WINDOW``；删除 / 读取异常捕错提示，绝不弹窗崩溃。
"""

from __future__ import annotations

import logging
from collections.abc import Callable

from PySide6.QtCore import Qt
from PySide6.QtGui import QResizeEvent
from PySide6.QtWidgets import (
    QGridLayout,
    QHBoxLayout,
    QHeaderView,
    QLineEdit,
    QMessageBox,
    QStackedWidget,
    QWidget,
)

from wm.status import PanelBackend
from wm.types import Profile, ProfileSource
from wm.ui import panel_format as pf
from wm.ui.pages.base import PageBase
from wm.ui.tables import INDEX_ROLE, make_table, table_item
from wm.ui.tokens import SPACE_MD, SPACE_SM, TYPE_CAPTION, active_palette, make_font
from wm.ui.visuals import ScreenPreviewWidget
from wm.ui.widgets import Card, EmptyState, SegmentedControl, StatusPill, label, make_button

logger = logging.getLogger(__name__)

MSG_NO_WINDOW = "该应用当前没有打开的窗口"
MSG_REPROBE_STARTED = "已开始重新探测"
MSG_EMPTY_ALL = "还没有记住任何应用的尺寸。\n用快捷键适配一个窗口后，结果会出现在这里。"
MSG_EMPTY_FILTERED = "没有匹配的结果，换个关键词试试。"
EMPTY_ALL_TITLE = "配置库还是空的"
EMPTY_FILTERED_TITLE = "没有匹配的配置"

# 来源筛选分段控件的键
SOURCE_ALL = "all"
SOURCE_MANUAL = "manual"
SOURCE_AUTO = "auto"


class ProfilesPage(PageBase):
    """应用配置库页。"""

    def __init__(
        self,
        backend: PanelBackend,
        *,
        on_message: Callable[[str], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__("应用配置库", "每个应用记住的窗口尺寸、来源与屏幕占比", parent)
        self._backend = backend
        self._on_message = on_message
        self._profiles: list[Profile] = []
        self._sorted_once = False
        self._mono = make_font(TYPE_CAPTION, mono=True)

        self._build_toolbar()
        self._build_master_detail()

    # ------------------------------------------------------------------ 构建

    def _build_toolbar(self) -> None:
        row = QHBoxLayout()
        row.setSpacing(SPACE_SM)
        self._search = QLineEdit()
        self._search.setPlaceholderText("搜索应用名、窗口类或站点规则…")
        self._search.setClearButtonEnabled(True)
        self._search.textChanged.connect(lambda _text: self.render())
        self._source_filter = SegmentedControl(
            [
                (SOURCE_ALL, "全部"),
                (SOURCE_MANUAL, "手动偏好"),
                (SOURCE_AUTO, "自动探测"),
            ]
        )
        self._source_filter.currentChanged.connect(lambda _key: self.render())
        self._refresh_btn = make_button("刷新", "secondary")
        self._refresh_btn.clicked.connect(self.refresh)
        row.addWidget(self._search, 1)
        row.addWidget(self._source_filter)
        row.addWidget(self._refresh_btn)
        self.body().addLayout(row)

    def _build_master_detail(self) -> None:
        row = QHBoxLayout()
        row.setSpacing(SPACE_MD)

        # 左：列表（占宽约 60%）
        list_card = Card()
        self._profile_table = make_table(["应用", "站点规则", "尺寸", "来源", "更新时间"])
        header = self._profile_table.horizontalHeader()
        # 两个文本列用 Stretch：宽度不够时自动省略（完整内容在 tooltip 里），永不出现横向滚动条
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.Stretch)
        # 尺寸 / 来源 / 更新时间的内容宽度是固定的，按内容取值即可
        for column in (2, 3, 4):
            header.setSectionResizeMode(column, QHeaderView.ResizeMode.ResizeToContents)
        header.setSortIndicatorShown(True)
        self._profile_table.itemSelectionChanged.connect(self._on_selection_changed)
        self._empty_state = EmptyState(
            EMPTY_ALL_TITLE,
            MSG_EMPTY_ALL,
            icon="profiles",
            action_text="重置筛选",
        )
        reset = self._empty_state.action_button()
        if reset is not None:
            reset.clicked.connect(self.reset_filters)
        self._empty_label = self._empty_state.description_label()
        self._list_stack = QStackedWidget()
        self._list_stack.addWidget(self._profile_table)
        self._list_stack.addWidget(self._empty_state)
        list_card.add(self._list_stack)

        # 右：详情与占比预览（占宽约 40%，最小 280px）
        self._detail_card = Card("配置详情")
        self._preview = ScreenPreviewWidget()
        self._detail_card.add(self._preview)
        self._source_pill = StatusPill("未选择", "neutral")
        self._meta: dict[str, QWidget] = {}
        grid = QGridLayout()
        grid.setHorizontalSpacing(SPACE_MD)
        grid.setVerticalSpacing(SPACE_SM // 2)
        for row_index, (key, title) in enumerate(
            [
                ("process", "进程名"),
                ("class", "窗口类名"),
                ("rule", "站点规则"),
                ("anchor", "锚点策略"),
                ("source", "来源"),
                ("score", "探测评分"),
                ("updated", "最后更新"),
            ]
        ):
            grid.addWidget(label(title, "caption"), row_index, 0)
            # 来源用胶囊（手动偏好 = 强调色，自动探测 = 信息色），其余用等宽数值
            value: QWidget = self._source_pill if key == "source" else label(pf.EMPTY_TEXT, "mono")
            grid.addWidget(value, row_index, 1)
            self._meta[key] = value
        grid.setColumnStretch(1, 1)
        self._detail_card.add_layout(grid)

        buttons = QHBoxLayout()
        buttons.setSpacing(SPACE_SM)
        self._reprobe_btn = make_button("重新探测", "secondary")
        self._reprobe_btn.clicked.connect(self._on_reprobe)
        self._delete_btn = make_button("删除配置", "danger")
        self._delete_btn.clicked.connect(self._on_delete)
        buttons.addWidget(self._reprobe_btn)
        buttons.addWidget(self._delete_btn)
        buttons.addStretch(1)
        self._detail_card.add_layout(buttons)
        self._detail_card.setMinimumWidth(280)

        row.addWidget(list_card, 3)
        row.addWidget(self._detail_card, 2)
        self.body().addLayout(row, 1)
        self._update_detail(None)

    # ------------------------------------------------------------------ 数据

    def set_profiles(self, profiles: list[Profile]) -> None:
        """替换数据源并重绘列表。"""
        self._profiles = list(profiles)
        self.render()

    def refresh(self) -> None:
        """重新向后端读取配置库。"""
        try:
            self._profiles = list(self._backend.list_profiles())
        except Exception:  # noqa: BLE001 - 读取失败不能崩界面
            logger.exception("读取已记住的尺寸失败")
            self._profiles = []
            self._on_message("读取配置库失败，详情见日志")
        self.render()

    def reset_filters(self) -> None:
        """清空搜索词与来源筛选（空态里的“重置筛选”）。"""
        self._search.blockSignals(True)
        self._search.setText("")
        self._search.blockSignals(False)
        self._source_filter.set_current_key(SOURCE_ALL)
        self.render()

    def filtered_profiles(self) -> list[tuple[int, Profile]]:
        """按搜索词 + 来源筛选后的 ``(原始下标, 配置)`` 列表。"""
        needle = self._search.text().strip().lower()
        source = self._source_filter.current_key()
        result: list[tuple[int, Profile]] = []
        for index, profile in enumerate(self._profiles):
            if source == SOURCE_MANUAL and profile.source is not ProfileSource.MANUAL:
                continue
            if source == SOURCE_AUTO and profile.source is not ProfileSource.AUTO:
                continue
            key = profile.key
            haystack = f"{key.process_name} {key.class_name} {key.title_rule or ''}".lower()
            if needle in haystack:
                result.append((index, profile))
        return result

    def render(self) -> None:
        """按当前筛选条件重绘列表，并尽量保住用户当前选中的配置。"""
        table = self._profile_table
        previous = self._current_index()
        shown = self.filtered_profiles()
        palette = active_palette()
        table.setSortingEnabled(False)
        table.setRowCount(len(shown))
        for row, (index, profile) in enumerate(shown):
            key = profile.key
            first = table_item(
                key.process_name,
                key.process_name.lower(),
                f"窗口类：{key.class_name}",
            )
            first.setData(INDEX_ROLE, index)
            table.setItem(row, 0, first)
            table.setItem(row, 1, table_item(key.title_rule or "通用", key.title_rule or ""))
            table.setItem(
                row,
                2,
                table_item(
                    pf.format_size((profile.width, profile.height)),
                    profile.width * profile.height,
                    font=self._mono,
                ),
            )
            manual = profile.source is ProfileSource.MANUAL
            table.setItem(
                row,
                3,
                table_item(
                    pf.format_source(profile.source.value),
                    profile.source.value,
                    color=palette.accent if manual else palette.text_secondary,
                ),
            )
            table.setItem(
                row,
                4,
                table_item(pf.format_timestamp(profile.updated_at), profile.updated_at),
            )
        table.setSortingEnabled(True)
        if not self._sorted_once and shown:
            # 默认最近更新的在最上面；之后尊重用户点的表头
            table.sortByColumn(4, Qt.SortOrder.DescendingOrder)
            self._sorted_once = True

        empty = not shown
        self._list_stack.setCurrentWidget(self._empty_state if empty else table)
        if empty:
            all_empty = not self._profiles
            self._empty_state.set_texts(
                EMPTY_ALL_TITLE if all_empty else EMPTY_FILTERED_TITLE,
                MSG_EMPTY_ALL if all_empty else MSG_EMPTY_FILTERED,
            )
            reset = self._empty_state.action_button()
            if reset is not None:
                reset.setVisible(not all_empty)
        self._restore_selection(previous)
        self._on_selection_changed()
        self._sync_columns()

    def _needed_width(self) -> int:
        """当前可见列按内容算出来的自然宽度之和。"""
        table = self._profile_table
        return sum(
            table.sizeHintForColumn(column)
            for column in range(table.columnCount())
            if not table.isColumnHidden(column)
        )

    def _sync_columns(self) -> None:
        """窄屏时按“次要 → 主要”收起列，保证列表永远不出现横向滚动条。

        更新时间在右侧详情里也有，所以先收它；还放不下再收来源。
        """
        table = self._profile_table
        viewport = table.viewport().width()
        if viewport <= 0:
            return
        table.setColumnHidden(4, False)
        table.setColumnHidden(3, False)
        if self._needed_width() > viewport:
            table.setColumnHidden(4, True)
        if self._needed_width() > viewport:
            table.setColumnHidden(3, True)

    def resizeEvent(self, event: QResizeEvent) -> None:  # noqa: N802 - Qt 命名
        super().resizeEvent(event)
        self._sync_columns()

    def _current_index(self) -> int | None:
        """当前选中行对应的原始下标（重绘前记下来，重绘后按它恢复选中）。"""
        table = self._profile_table
        row = table.currentRow()
        if row < 0 or not table.selectedItems():
            return None
        item = table.item(row, 0)
        if item is None:
            return None
        index = item.data(INDEX_ROLE)
        return index if isinstance(index, int) else None

    def _restore_selection(self, previous: int | None) -> None:
        """正常态要求默认选中首条；刷新后优先保住原先那条，找不到才回到首行。"""
        table = self._profile_table
        if table.rowCount() == 0:
            table.clearSelection()
            return
        target = 0
        if previous is not None:
            for row in range(table.rowCount()):
                item = table.item(row, 0)
                if item is not None and item.data(INDEX_ROLE) == previous:
                    target = row
                    break
        table.selectRow(target)

    # ------------------------------------------------------------------ 选中与详情

    def selected_profile(self) -> Profile | None:
        """当前选中的配置（没有选中行时为 ``None``）。"""
        table = self._profile_table
        row = table.currentRow()
        if row < 0 or not table.selectedItems():
            return None
        item = table.item(row, 0)
        if item is None:
            return None
        index = item.data(INDEX_ROLE)
        if not isinstance(index, int) or not 0 <= index < len(self._profiles):
            return None
        return self._profiles[index]

    def _on_selection_changed(self) -> None:
        profile = self.selected_profile()
        self._reprobe_btn.setEnabled(profile is not None)
        self._delete_btn.setEnabled(profile is not None)
        self._update_detail(profile)

    def _update_detail(self, profile: Profile | None) -> None:
        self._preview.set_profile(profile)
        if profile is None:
            for value in self._meta.values():
                value.setText(pf.EMPTY_TEXT)
            self._source_pill.setText("未选择")
            self._source_pill.set_tone("neutral")
            return
        key = profile.key
        self._meta["process"].setText(key.process_name)
        self._meta["class"].setText(key.class_name)
        self._meta["rule"].setText(key.title_rule or "通用")
        self._meta["anchor"].setText(pf.format_anchor(profile.anchor.value))
        self._meta["source"].setText(pf.format_source(profile.source.value))
        self._meta["score"].setText(
            pf.EMPTY_TEXT if profile.score is None else f"{profile.score:.2f}"
        )
        self._meta["updated"].setText(pf.format_timestamp(profile.updated_at))
        manual = profile.source is ProfileSource.MANUAL
        self._source_pill.setText("手动偏好" if manual else "自动探测")
        self._source_pill.set_tone("accent" if manual else "info")

    # ------------------------------------------------------------------ 操作

    def _on_reprobe(self) -> None:
        profile = self.selected_profile()
        if profile is None:
            return
        try:
            started = self._backend.reprobe_profile(profile)
        except Exception:  # noqa: BLE001 - 后端异常不能弹窗打断用户
            logger.exception("重新探测失败")
            self._on_message("重新探测失败，详情见日志")
            return
        self._on_message(MSG_REPROBE_STARTED if started else MSG_NO_WINDOW)

    def _on_delete(self) -> None:
        profile = self.selected_profile()
        if profile is None:
            return
        name = profile.key.process_name
        rule = f"（{profile.key.title_rule}）" if profile.key.title_rule else ""
        answer = QMessageBox.question(
            self,
            "删除已记住的尺寸",
            f"确定要删除“{name}”{rule}记住的尺寸吗？\n下次适配时会重新探测。",
            QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
            QMessageBox.StandardButton.No,
        )
        if answer != QMessageBox.StandardButton.Yes:
            return
        try:
            self._backend.delete_profile(profile)
        except Exception:  # noqa: BLE001 - 删除失败只提示，不崩界面
            logger.exception("删除失败")
            self._on_message("删除失败，详情见日志")
            return
        self.refresh()
        self._on_message("已删除")

    # ------------------------------------------------------------------ 兼容旧属性名

    @property
    def profiles(self) -> list[Profile]:
        """当前数据源（壳层用它同步旧属性 ``_profiles``）。"""
        return self._profiles

    def refresh_theme(self) -> None:
        """换主题后重绘：来源列颜色来自 Token，必须重新取色。"""
        self.render()

    @property
    def search(self) -> QLineEdit:
        return self._search

    @property
    def profile_table(self) -> QWidget:
        return self._profile_table

    @property
    def empty_label(self) -> QWidget:
        return self._empty_label

    @property
    def reprobe_button(self) -> QWidget:
        return self._reprobe_btn

    @property
    def delete_button(self) -> QWidget:
        return self._delete_btn

    @property
    def preview(self) -> ScreenPreviewWidget:
        return self._preview

    @property
    def source_pill(self) -> StatusPill:
        return self._source_pill
