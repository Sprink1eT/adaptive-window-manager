"""界面中文文案（纯函数 + 常量），集中放在一处方便统一修改措辞。"""

from __future__ import annotations

from wm.prober import area_reduction_pct
from wm.types import Rect

# 托盘气泡文案
MSG_PROBE_CANCELLED = "已取消探测，窗口已还原"
MSG_PROBE_NO_FEASIBLE = "没找到能装下内容的更小尺寸，窗口已还原"
MSG_PROBE_FAILED = "自动探测出错，窗口已还原，详情见日志"
MSG_PROBE_MINIMIZED = "窗口已最小化，请先还原再探测"
MSG_PROBE_PAUSED = "已暂停，恢复后才能自动探测"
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
