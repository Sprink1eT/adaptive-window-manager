"""界面中文文案（纯函数 + 常量），集中放在一处方便统一修改措辞。"""

from __future__ import annotations

from wm.types import Rect

DEFAULT_TIMEOUT_MS = 8000

# 设置页里没有卡片标题可借的控件：名称和占位文字同源，读屏器读的就是这些短语
A11Y_PROFILE_SEARCH = "搜索应用名、窗口类或站点规则"
A11Y_RULE_SEARCH = "搜索站点"
A11Y_RULE_KIND = "按类型筛选站点规则"

# 托盘气泡文案
MSG_PROBE_CANCELLED = "已取消探测，窗口已还原"
MSG_PROBE_NO_FEASIBLE = "没找到能装下内容的更小尺寸，窗口已还原"
MSG_PROBE_FAILED = "自动探测出错，窗口已还原，详情见日志"
MSG_PROBE_MINIMIZED = "窗口已最小化，请先还原再探测"
MSG_PROBE_PAUSED = "已暂停，恢复后才能自动探测"
MSG_CAPTURE_PRIVATE = "此窗口受隐私保护，已跳过截图"
MSG_PROBE_START_FAILED = "无法开始探测，请稍后重试"

# 微调卡片上的按键说明：方向键像拖动窗口右下角一样改尺寸。
# 卡片上画成两行键帽（``FINE_TUNE_KEYS``），这段纯文字版用作无障碍描述和日志。
FINE_TUNE_HINT = (
    "← → 调宽度  ↑ ↓ 调高度（每次 10 px，按住 Shift 每次 1 px）\n"
    "Enter 保存为我的尺寸 · Esc 返回探测结果"
)

# 键帽说明：每行若干 (键组合, 说明)。键组合按 ``+`` 拆成一排键帽（与 ``KeyCaps`` 规则一致），
# 所以 ``"←+→"`` 画成 [←][→] 两个键帽。第一行是方向键（调尺寸），第二行是修饰键和确认 / 退出；
# 这样两行宽度接近，380 px 宽的卡片里排得下，同一列的项左对齐。
FINE_TUNE_KEYS: tuple[tuple[tuple[str, str], ...], ...] = (
    (("←+→", "调宽度"), ("↑+↓", "调高度")),
    (("Shift", "每次 1 px"), ("Enter", "保存"), ("Esc", "返回")),
)

# 探测进度胶囊末尾的取消提示：键帽 + 说明
CANCEL_KEY = "Esc"
CANCEL_LABEL = "取消"
_CANCEL_SUFFIX = f" · {CANCEL_KEY} {CANCEL_LABEL}"
# 文案里各段之间的分隔符
SEP = " · "


def format_size(rect: Rect) -> str:
    """``1280×860``（物理像素，与 Ctrl+Alt+S 气泡的写法一致）。"""
    return f"{rect.width}×{rect.height}"


def format_change(original: Rect, new: Rect) -> str:
    """面积变化描述：``比原来小 23%`` / ``比原来大 5%`` / ``与原来大小相同``。"""
    from wm.prober import area_reduction_pct

    pct = round(area_reduction_pct(original, new))
    if pct > 0:
        return f"比原来小 {pct}%"
    if pct < 0:
        return f"比原来大 {-pct}%"
    return "与原来大小相同"


def format_toast_text(original: Rect, new: Rect) -> str:
    """结果提示卡片主文案，例如 ``已适配 1280×860，比原来小 23%``。"""
    return f"已适配 {format_size(new)}，{format_change(original, new)}"


def format_progress_text(step: int, rect: Rect) -> str:
    """探测浮层进度胶囊文案，例如 ``正在测量 · 第 3 步 · 1280×860 · Esc 取消``。

    不显示总步数：探测常常提前结束（找到断点 / 时长上限），写“3/30”会让人以为还要很久。
    末尾的 ``Esc 取消`` 在胶囊里画成键帽（见 ``split_progress_caption``）。
    """
    if step <= 0:
        return f"准备测量{SEP}{format_size(rect)}{_CANCEL_SUFFIX}"
    return f"正在测量{SEP}第 {step} 步{SEP}{format_size(rect)}{_CANCEL_SUFFIX}"


def split_progress_caption(caption: str) -> tuple[str, str, bool]:
    """把进度文案拆成 ``(状态, 其余信息, 是否带取消提示)``，供胶囊分层排版。

    例：``正在测量 · 第 3 步 · 1280×860 · Esc 取消`` →
    ``("正在测量", " · 第 3 步 · 1280×860", True)``。状态用强调字重，其余用次要色，
    取消提示单独画成键帽，所以正文里不再重复写一遍 ``Esc``。
    """
    has_cancel = caption.endswith(_CANCEL_SUFFIX)
    body = caption[: -len(_CANCEL_SUFFIX)] if has_cancel else caption
    lead, sep, rest = body.partition(SEP)
    return lead, (sep + rest) if sep else "", has_cancel


def split_toast_text(text: str) -> tuple[str, str]:
    """结果文案拆成 ``(标题, 补充)``：``已适配 1280×860，比原来小 23%`` →
    ``("已适配 1280×860", "比原来小 23%")``。没有逗号时补充为空。"""
    head, _sep, tail = text.partition("，")
    return head.strip(), tail.strip()


def format_countdown(remaining_ms: int) -> str:
    """倒计时文案，例如 ``8 秒后自动保留``（向上取整，避免显示 0 秒）。"""
    seconds = max(0, (remaining_ms + 999) // 1000)
    return f"{seconds} 秒后自动保留"


def format_fine_tune_text(rect: Rect) -> str:
    """微调卡片主文案，例如 ``微调中 1280×860``。"""
    return f"微调中 {format_size(rect)}"


# ---- 偏好学习页 ----
LEARN_PAGE_TITLE = "偏好学习"
LEARN_PAGE_SUBTITLE = "根据你日常摆放窗口的习惯，让自动排布越用越顺手。"
LEARN_PRIVACY = "只在本机记录应用名和窗口位置的数字，不记录窗口标题、网址和截图，也不会上传。"
LEARN_TOGGLE_TITLE = "在日常使用中学习我的摆放习惯"
LEARN_TOGGLE_DESC = "你手动调整窗口后，软件会悄悄记下偏好；关闭后不再记录，已学到的内容保留"
LEARN_PAUSE_TITLE = "暂停观察"
LEARN_PAUSE_IDLE = "临时不想被记录时使用，到时间自动恢复"
LEARN_PAUSE_BTN = "暂停观察 1 小时"
LEARN_PAUSE_RESUME_BTN = "立即恢复"
LEARN_PAUSE_SECONDS = 3600
LEARN_COUNT_TITLE = "已观察样本"
LEARN_RECENT_TITLE = "最近学到了什么"
LEARN_RECENT_EMPTY = "还没有学到内容。正常使用并手动调整窗口后，这里会出现记录。"
LEARN_IMPORT_TITLE = "导入问卷结果"
LEARN_IMPORT_DESC = "用之前问卷的结果作为起点，让新装的软件更快摸清你的喜好"
LEARN_IMPORT_BTN = "选择文件…"
LEARN_IMPORT_FILTER = "问卷结果 (*.jsonl);;所有文件 (*)"
LEARN_CLEAR_TITLE = "清除学习数据"
LEARN_CLEAR_DESC = "删除全部已观察的样本和学到的权重，排布恢复到默认偏好"
LEARN_CLEAR_BTN = "一键清除"
LEARN_CLEAR_CONFIRM_TITLE = "清除全部学习数据？"
LEARN_CLEAR_CONFIRM_TEXT = "将删除已观察的样本和学到的偏好，无法恢复。不影响已记住的窗口尺寸。"
LEARN_CLEARED = "学习数据已清除"
LEARN_UNAVAILABLE = "学习功能当前不可用"
LEARN_IMPORT_FAILED = "导入失败，请确认选择的是问卷结果文件"

_LEARN_KIND_LABELS = {
    "auto_adjust": "微调了自动排布",
    "from_scratch": "自己摆放",
    "undo": "撤销了自动排布",
}


def format_learn_count(observations: int, alpha: float, samples: int | None = None) -> str:
    """``12 条 · 问卷等其他样本 30 条 · 已采信 100%``。

    ``observations`` 是日常摆放观察到的条数；``samples`` 是学习器里用于拟合的样本总数，
    多出来的部分来自导入的问卷等。采信度随样本增多升到 100%（冷启动平滑）。
    """
    parts = [f"{observations} 条"]
    if samples is not None and samples > observations:
        parts.append(f"问卷等其他样本 {samples - observations} 条")
    parts.append(f"已采信 {round(alpha * 100)}%")
    return SEP.join(parts)


def format_learn_item(kind: str, gain: float, app_ids: list[str] | tuple[str, ...]) -> str:
    """一条最近样本：``chrome.exe、code.exe · 自己摆放 · 强度 1.0``，只含应用名与数字。"""
    apps = "、".join(app_ids[:3]) + ("等" if len(app_ids) > 3 else "")
    label = _LEARN_KIND_LABELS.get(kind, kind)
    return f"{apps or '未知应用'}{SEP}{label}{SEP}强度 {gain:.1f}"


def format_pause_until(paused_until: float, now: float) -> str:
    """暂停状态说明；未暂停返回空串。"""
    remaining = paused_until - now
    if remaining <= 0:
        return ""
    return f"已暂停，约 {max(1, round(remaining / 60))} 分钟后自动恢复"
