"""共享数据结构定义。

所有模块（winapi、store、hotkey、capture、uia、scorer、prober 等）
都只从本模块导入共享类型，避免模块间循环依赖并保持契约统一。
"""

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import Enum


@dataclass(frozen=True)
class Rect:
    """窗口或显示区域的矩形坐标（物理像素，基于可见边框）。

    Windows 10/11 窗口带有 DWM 隐形阴影边框，统一使用可见边框坐标
    （通过 DWMWA_EXTENDED_FRAME_BOUNDS 获取）可避免贴边对齐时出现缝隙。

    Attributes:
        x: 左上角横坐标，单位：物理像素。
        y: 左上角纵坐标，单位：物理像素。
        width: 矩形宽度，单位：物理像素。
        height: 矩形高度，单位：物理像素。
    """

    x: int
    y: int
    width: int
    height: int


@dataclass(frozen=True)
class MonitorInfo:
    """显示器信息（物理像素坐标系）。

    Attributes:
        handle: Windows 显示器句柄（HMONITOR 的整数值）。
        work_area: 去除任务栏等系统保留区后的可用工作区，单位：物理像素。
        dpi: 当前显示器 DPI 数值（96 表示 100% 缩放，120 表示 125%，144 表示 150%）。
        resolution: 显示器完整物理分辨率 ``(width, height)``，单位：物理像素。
    """

    handle: int
    work_area: Rect
    dpi: int
    resolution: tuple[int, int]


@dataclass(frozen=True)
class WindowInfo:
    """单个顶层窗口的只读快照信息。

    设计为不可变（frozen），便于直接作为历史快照压入撤销栈或跨线程安全传递。

    Attributes:
        hwnd: 窗口句柄（HWND 的整数值）。
        process_name: 所属进程可执行文件名（例如 ``"msedge.exe"``）。
        class_name: Win32 窗口类名（通过 ``GetClassName`` 获取）。
        title: 窗口标题文本。
        rect: 窗口当前可见边框矩形，单位：物理像素。
        monitor: 窗口当前所在显示器的信息。
        min_size: 应用声明的最小允许尺寸 ``(min_width, min_height)``，单位：物理像素；
            无法获取或未限制时为 ``None``。
    """

    hwnd: int
    process_name: str
    class_name: str
    title: str
    rect: Rect
    monitor: MonitorInfo
    min_size: tuple[int, int] | None


class ProfileSource(Enum):
    """尺寸配置（Profile）的来源。

    手动偏好（MANUAL）在读取缓存时始终优先于自动探测结果（AUTO）。
    """

    AUTO = "auto"
    MANUAL = "manual"


class Anchor(Enum):
    """调整窗口尺寸时的定位锚点策略。"""

    KEEP = "keep"  # 保持窗口左上角原位不动
    CENTER = "center"  # 调整后在当前显示器工作区内居中
    LEFT = "left"  # 调整后贴靠当前显示器工作区左侧


@dataclass(frozen=True)
class ProfileKey:
    """窗口尺寸配置的唯一缓存键。

    同时包含分辨率与 DPI，确保切换缩放比例或外接不同显示器后不会误套错误尺寸。

    Attributes:
        process_name: 进程名（例如 ``"msedge.exe"``）。
        class_name: Win32 窗口类名。
        title_rule: 可选的标题匹配规则（例如浏览器按站点域名区分）；
            ``None`` 表示不按标题细分。
        resolution: 所在显示器物理分辨率 ``(width, height)``，单位：物理像素。
        dpi: 所在显示器 DPI 数值（96 表示 100% 缩放）。
    """

    process_name: str
    class_name: str
    title_rule: str | None
    resolution: tuple[int, int]
    dpi: int


@dataclass
class Profile:
    """已保存的窗口尺寸配置记录。

    Attributes:
        key: 对应的缓存键，标识适用的应用与显示环境。
        width: 目标可见边框宽度，单位：物理像素。
        height: 目标可见边框高度，单位：物理像素。
        anchor: 应用该尺寸时的窗口位置锚点策略。
        source: 配置来源（自动探测或手动保存）。
        score: 自动探测的综合评分（越大越优）；手动保存时通常为 ``None``。
        updated_at: 最后更新时间，Unix 时间戳，单位：秒。
    """

    key: ProfileKey
    width: int
    height: int
    anchor: Anchor
    source: ProfileSource
    score: float | None
    updated_at: float


# ---------------------------------------------------------------------------
# 能力 B：多窗口自动排布共享枚举与数据结构
# ---------------------------------------------------------------------------


class WindowRole(Enum):
    """窗口在多窗口自动排布中的角色。

    角色决定了窗口的形态倾向和屏幕位置倾向：
    - PRIMARY：当前主角，优先满足偏好档并靠近屏幕中部。
    - COMPANION：伴随窗口，与主角紧贴并尽量保持较高高度。
    - REFERENCE：参考窗口，保持可读列宽，可位于侧边或上下堆叠。
    - AMBIENT：背景窗口，只需最小可用档，倾向吸附屏幕边缘或角落。
    - EXCLUDED：排除窗口（如全屏、置顶悬浮或提权窗口），不动并视为障碍物。
    """

    PRIMARY = "primary"
    COMPANION = "companion"
    REFERENCE = "reference"
    AMBIENT = "ambient"
    EXCLUDED = "excluded"


class ContentShape(Enum):
    """窗口内容的排版形态分类。"""

    TEXT_STREAM = "text_stream"  # 终端、聊天记录等垂直滚动文本流
    DOCUMENT = "document"  # 文档、网页阅读区等按列宽阅读的内容
    MULTIPANE = "multipane"  # IDE、多栏桌面应用等有宽度塌缩门槛的界面
    MEDIA = "media"  # 视频播放器等强纵横比内容
    FIXED = "fixed"  # 固定尺寸或弱伸缩应用
    UNKNOWN = "unknown"  # 尚未识别内容形态


class InteractionMode(Enum):
    """用户与窗口的主要交互模式。"""

    TYPING = "typing"  # 持续输入（键盘焦点常驻）
    READING = "reading"  # 阅读对照（需要清晰可读）
    GLANCING = "glancing"  # 偶尔一瞥（通知、聊天列表等）


class PrivacyLevel(Enum):
    """窗口内容的隐私等级。

    标记为 LOCAL_ONLY 的应用在代码层被强制禁止截图和上传云端 VLM。
    """

    NORMAL = "normal"
    LOCAL_ONLY = "local_only"


class HeightRule(Enum):
    """尺寸包络中高度的分配规则。"""

    ASPECT = "aspect"  # 按能力 A 的协调长宽比 r(W) 计算目标高度
    FREE = "free"  # 滚动型内容，在最小高度到工作区高度间自由伸缩
    BOUND = "bound"  # 高度与播放器等特定内容绑定
    FIXED = "fixed"  # 高度基本固定，不宜随意拉伸


class EnvelopeSource(Enum):
    """尺寸包络（SizeEnvelope）的生成来源。"""

    MEASURED = "measured"  # 由能力 A 真实探测记录得到
    PRESET = "preset"  # 由内置站点规则表或终端列数公式推导
    ESTIMATED = "estimated"  # 尚无探测数据，仅以当前窗口尺寸作为单档位兜底


class SlackStrategy(Enum):
    """所有窗口满足饱和尺寸后，剩余工作区空间的处理策略。"""

    COMPACT_CENTER = "compact_center"  # 保持紧凑并整体居中，留白聚于两侧
    FILL = "fill"  # 忽略饱和宽度上限，继续扩展窗口以铺满工作区


class LayoutMode(Enum):
    """多窗口自动排布的布局模式策略。"""

    AUTO = "auto"  # 按当前窗口集合的任务类型自动选择默认优先模式（并行观看平铺、专注工作居中叠放）
    TILED = "tiled"  # 平铺切分模式（严格不重叠切分树，空间不足时按松弛阶梯降级）
    STACKED = "stacked"  # 居中叠放模式（主角按最佳尺寸居中，其余窗口错开 24–48px 叠放在后）


@dataclass(frozen=True)
class WindowTraits:
    """窗口理解层产出的静态与半静态特征标签。

    Attributes:
        role_hint: 基础角色建议（后续会结合实时前台注意力修正为最终角色）。
        shape: 窗口内容形态。
        interaction: 用户交互模式。
        privacy: 隐私等级（决定是否允许截图及云端分析）。
        confidence: 识别置信度，范围 ``0.0``–``1.0``。
        source: 特征来源标识（例如 ``"user_override"``、``"rule"``、``"cache"``、``"vlm"``）。
        pane_count: 窗口主内容栏数（如多栏 IDE 或三栏桌面应用），默认为 ``1``。
    """

    role_hint: WindowRole
    shape: ContentShape
    interaction: InteractionMode
    privacy: PrivacyLevel
    confidence: float
    source: str
    pane_count: int = 1


@dataclass(frozen=True)
class SizeTier:
    """尺寸包络中的单个离散宽度档位。

    Attributes:
        width: 该档位对应的可见边框宽度，单位：物理像素。
        min_height: 该宽度下内容不塌缩所需的最小高度，单位：物理像素。
        max_height: 该宽度下的推荐最大高度，单位：物理像素。
        label: 人类可读的档位标签（例如 ``"三栏"``、``"120列"``）。
        quality: 该档位的内容舒适度评分，范围 ``0.0``–``1.0``，默认 ``1.0``。
    """

    width: int
    min_height: int
    max_height: int
    label: str = ""
    quality: float = 1.0


@dataclass(frozen=True)
class SizeEnvelope:
    """单个应用的可选尺寸包络，作为多窗口求解器的几何约束。

    Attributes:
        app_id: 稳定应用标识（通常由进程名、类名或站点规则组合而成）。
        tiers: 按宽度升序排列的离散档位元组；第一档为不塌缩硬门槛。
        height_rule: 高度分配规则。
        source: 包络数据来源。
        min_size: 窗口最小允许尺寸 ``(min_width, min_height)``，单位：物理像素。
        saturation_width: 内容饱和宽度上限，超过此宽度不再带来可读性收益；
            为 ``None`` 时默认取最高档位宽度。
        aspect_ratio: 期望长宽比 ``width / height``；无特定要求时为 ``None``。
        dpi: 生成该包络时的显示器 DPI，用于跨缩放失效判定。
        updated_at: 最后更新时间，Unix 时间戳，单位：秒。
    """

    app_id: str
    tiers: tuple[SizeTier, ...]
    height_rule: HeightRule
    source: EnvelopeSource
    min_size: tuple[int, int] = (320, 240)
    saturation_width: int | None = None
    aspect_ratio: float | None = None
    dpi: int = 96
    updated_at: float = 0.0


@dataclass(frozen=True)
class ArrangeWeights:
    """多窗口布局求解器的 12 项归一化代价权重（含可学习的窗口重叠/遮挡惩罚项）。

    所有权重均可序列化与持久化，供偏好学习层微调及“为什么这样排”面板展示。
    """

    shortfall: float = 5.0
    growth: float = 1.0
    role_order: float = 3.0
    aspect: float = 1.0
    eccentricity: float = 0.8
    adjacency: float = 1.0
    free_space: float = 1.0
    edge_dock: float = 0.5
    alignment: float = 0.5
    stability: float = 2.0
    preference: float = 2.0
    overlap: float = 2.5

    def to_dict(self) -> dict[str, float]:
        """将权重序列化为纯浮点数字典，便于 JSON 或 SQLite 存储。"""
        return {
            "shortfall": self.shortfall,
            "growth": self.growth,
            "role_order": self.role_order,
            "aspect": self.aspect,
            "eccentricity": self.eccentricity,
            "adjacency": self.adjacency,
            "free_space": self.free_space,
            "edge_dock": self.edge_dock,
            "alignment": self.alignment,
            "stability": self.stability,
            "preference": self.preference,
            "overlap": self.overlap,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, float]) -> ArrangeWeights:
        """从字典反序列化权重对象，缺失字段自动回退到默认值。"""
        defaults = cls()
        return cls(
            shortfall=float(data.get("shortfall", defaults.shortfall)),
            growth=float(data.get("growth", defaults.growth)),
            role_order=float(data.get("role_order", defaults.role_order)),
            aspect=float(data.get("aspect", defaults.aspect)),
            eccentricity=float(data.get("eccentricity", defaults.eccentricity)),
            adjacency=float(data.get("adjacency", defaults.adjacency)),
            free_space=float(data.get("free_space", defaults.free_space)),
            edge_dock=float(data.get("edge_dock", defaults.edge_dock)),
            alignment=float(data.get("alignment", defaults.alignment)),
            stability=float(data.get("stability", defaults.stability)),
            preference=float(data.get("preference", defaults.preference)),
            overlap=float(data.get("overlap", defaults.overlap)),
        )


@dataclass(frozen=True)
class ArrangeWindowInput:
    """求解器接收的单个待排布窗口完整输入。

    Attributes:
        window: 窗口只读快照。
        traits: 窗口内容与角色特征标签。
        envelope: 窗口可选尺寸包络。
        role: 经当前前台注意力修正后的最终角色。
        weight: 窗口重要性权重（0.0–1.0），用于空间竞争排序。
        current_rect: 排布前窗口当前的可见边框矩形，单位：物理像素。
        pinned: 用户是否已锁定该窗口位置（锁定时视为不可移动障碍物）。
        recently_moved: 用户是否在近 30 秒内手动调整过该窗口（提高位移代价）。
    """

    window: WindowInfo
    traits: WindowTraits
    envelope: SizeEnvelope
    role: WindowRole
    weight: float
    current_rect: Rect
    pinned: bool = False
    recently_moved: bool = False

    @property
    def hwnd(self) -> int:
        """便捷访问窗口句柄。"""
        return self.window.hwnd

    @property
    def app_id(self) -> str:
        """便捷访问应用标识。"""
        return self.envelope.app_id


@dataclass(frozen=True)
class ArrangeRequest:
    """多窗口布局求解器的完整纯数据输入请求。

    Attributes:
        work_area: 目标显示器可用工作区（物理像素，不含任务栏）。
        windows: 参与排布的窗口输入元组。
        obstacles: 不可占用的障碍物矩形（如排除窗口、锁定窗口、悬浮窗）。
        associations: 应用对 ``(app_id_a, app_id_b)`` 之间的切换关联度（0.0–1.0）。
        weights: 代价函数各项权重。
        margin: 工作区四周外边距，单位：物理像素，默认 ``8``。
        gap: 相邻窗口之间的间距，单位：物理像素，默认 ``8``。
        slack_strategy: 剩余空白的处理策略。
        max_candidates: 返回的最大多样化候选方案数量，默认 ``3``。
        previous_rects: 上一次排布时的窗口矩形映射（按 ``hwnd`` 索引），用于稳定性惩罚。
        preferred_sides: 应用偏好停靠侧边映射（``app_id -> "left" | "center" | "right"``）。
        scene_rects: 命中历史场景记忆时的参考矩形映射（按 ``app_id`` 索引）。
        layout_mode: 布局模式策略（默认 ``LayoutMode.AUTO`` 按任务类型自动选择默认优先模式）。
    """

    work_area: Rect
    windows: tuple[ArrangeWindowInput, ...]
    obstacles: tuple[Rect, ...] = ()
    associations: dict[tuple[str, str], float] = field(default_factory=dict)
    weights: ArrangeWeights = field(default_factory=ArrangeWeights)
    margin: int = 8
    gap: int = 8
    slack_strategy: SlackStrategy = SlackStrategy.COMPACT_CENTER
    max_candidates: int = 3
    previous_rects: dict[int, Rect] = field(default_factory=dict)
    preferred_sides: dict[str, str] = field(default_factory=dict)
    scene_rects: dict[str, Rect] = field(default_factory=dict)
    layout_mode: LayoutMode = LayoutMode.AUTO


@dataclass(frozen=True)
class WindowPlacement:
    """求解器为单个窗口生成的目标放置结果。

    Attributes:
        hwnd: 窗口句柄。
        app_id: 应用标识。
        rect: 目标可见边框矩形，单位：物理像素。
        role: 该窗口在本次排布中的角色。
        tier_index: 所选尺寸档位在 ``SizeEnvelope.tiers`` 中的索引；未放置时可为 ``-1``。
        stacked: 是否被归入叠放格与其他窗口共享同一矩形。
        unplaced: 是否因空间不足被留在原位未参与排布。
        reason: 面向用户的简短说明（例如退级原因或未放置原因）。
    """

    hwnd: int
    app_id: str
    rect: Rect
    role: WindowRole
    tier_index: int
    stacked: bool = False
    unplaced: bool = False
    reason: str = ""


@dataclass(frozen=True)
class LayoutCandidate:
    """单个完整的多窗口候选布局方案。

    Attributes:
        placements: 所有参与窗口的放置结果元组。
        total_cost: 综合加权总代价（越小越优）。
        cost_breakdown: 各分项代价明细字典（键名与 ``ArrangeWeights`` 字段对应）。
        relaxation_level: 触发的松弛阶梯等级（0=正常，1=放宽软门槛，2=叠放格，3=部分未放置）。
        structure_signature: 用于候选多样性去重和确定性平局打破的结构签名。
        explanation: 面向用户的一句话排布理由。
        stack_groups: 叠放格分组列表，每组为共享同一矩形的 ``hwnd`` 元组。
    """

    placements: tuple[WindowPlacement, ...]
    total_cost: float
    cost_breakdown: dict[str, float]
    relaxation_level: int
    structure_signature: str
    explanation: str
    stack_groups: tuple[tuple[int, ...], ...] = ()


@dataclass(frozen=True)
class ArrangePlan:
    """求解器输出的排布方案集合。

    Attributes:
        candidates: 按总代价升序排列且结构互异的候选布局元组。
        request_summary: 本次求解请求的简要摘要，便于日志与调试展示。
    """

    candidates: tuple[LayoutCandidate, ...]
    request_summary: str = ""
