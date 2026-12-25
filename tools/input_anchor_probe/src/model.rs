//! 纯数据结构模型：严格不含任何文本、名称、标题、网址或输入内容字段，从类型系统阻断内容泄露。

/// UIA 控件类型常量（仅用于非文本结构判断与匿名直方图统计）。
pub const UIA_CONTROL_EDIT: i32 = 50004;
pub const UIA_CONTROL_GROUP: i32 = 50026;
pub const UIA_CONTROL_DOCUMENT: i32 = 50030;
pub const UIA_CONTROL_PANE: i32 = 50033;

/// 像素坐标系矩形（局部坐标系相对宿主客户区左上角为 `(0, 0)`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// 矩形宽高必须为正，避免零面积或翻转矩形污染交并比计算。
    pub const fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub const fn right(&self) -> i64 {
        self.x as i64 + self.width as i64
    }

    pub const fn bottom(&self) -> i64 {
        self.y as i64 + self.height as i64
    }

    /// 使用 `i64` 避免高 DPI 或异常边界乘法溢出。
    pub const fn area(&self) -> i64 {
        if !self.is_valid() {
            return 0;
        }
        self.width as i64 * self.height as i64
    }

    /// 计算与另一矩形的交集矩形。
    pub fn intersection(&self, other: Rect) -> Option<Rect> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        let left = (self.x as i64).max(other.x as i64);
        let top = (self.y as i64).max(other.y as i64);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            return None;
        }
        let width = i32::try_from(right - left).ok()?;
        let height = i32::try_from(bottom - top).ok()?;
        let x = i32::try_from(left).ok()?;
        let y = i32::try_from(top).ok()?;
        Some(Rect {
            x,
            y,
            width,
            height,
        })
    }

    pub fn intersect_area(&self, other: Rect) -> i64 {
        self.intersection(other).map_or(0, |r| r.area())
    }

    /// 允许少量像素容差（如 DPI 取整或 1px 边框），防止合法子面板在边界处被误判越界。
    pub const fn contains_with_tolerance(&self, inner: Rect, tolerance: i32) -> bool {
        if !self.is_valid() || !inner.is_valid() {
            return false;
        }
        let tol = tolerance as i64;
        (inner.x as i64) >= (self.x as i64) - tol
            && (inner.y as i64) >= (self.y as i64) - tol
            && inner.right() <= self.right() + tol
            && inner.bottom() <= self.bottom() + tol
    }

    /// 计算 `inner` 被当前矩形覆盖的面积比例，用于折叠嵌套包裹层。
    pub fn overlap_ratio_of_inner(&self, inner: Rect) -> f64 {
        let inner_area = inner.area();
        if inner_area <= 0 {
            return 0.0;
        }
        self.intersect_area(inner) as f64 / inner_area as f64
    }

    /// 交并比（IoU），用于去重及检测结束后的离线核对。
    pub fn iou(&self, other: Rect) -> f64 {
        let inter = self.intersect_area(other);
        if inter <= 0 {
            return 0.0;
        }
        let union = self.area() + other.area() - inter;
        if union <= 0 {
            return 0.0;
        }
        inter as f64 / union as f64
    }

    /// 将屏幕坐标矩形平移为相对宿主客户区左上角的局部坐标。
    pub const fn translate_to_local(&self, origin_x: i32, origin_y: i32) -> Rect {
        Rect {
            x: self.x.saturating_sub(origin_x),
            y: self.y.saturating_sub(origin_y),
            width: self.width,
            height: self.height,
        }
    }
}

/// 匿名控件树节点：故意不设任何字符串字段，保证识别器只能看到结构、层次、几何与滚动属性。
#[derive(Clone, Debug, PartialEq)]
pub struct StructuralNode {
    pub control_type: i32,
    pub bounds: Rect,
    pub is_offscreen: bool,
    pub vertically_scrollable: bool,
    pub vertical_view_size: Option<f64>,
    pub children: Vec<StructuralNode>,
}

/// 快照采集状态：仅 `Ok` 才允许进入结构识别；截断、过期、超时与归属未证均必须立即停手。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotStatus {
    Ok,
    Truncated,
    Stale,
    QueryTimeout,
    OwnershipUnverified,
    EmptyTree,
    HostUnavailable,
}

impl SnapshotStatus {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Truncated => "truncated",
            Self::Stale => "stale",
            Self::QueryTimeout => "query_timeout",
            Self::OwnershipUnverified => "ownership_unverified",
            Self::EmptyTree => "empty_tree",
            Self::HostUnavailable => "host_unavailable",
        }
    }
}

/// 一次结构查询的完整匿名快照。
#[derive(Clone, Debug, PartialEq)]
pub struct TreeSnapshot {
    pub viewport: Rect,
    pub root: Option<StructuralNode>,
    pub status: SnapshotStatus,
    pub elapsed_ms: u64,
}

/// UIA 遍历视图来源：优先 `ControlViewWalker`，缺少文档上下文或面板结构时补充只读 `RawViewWalker`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WalkerView {
    #[default]
    Control,
    RawFallback,
}

impl WalkerView {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::RawFallback => "raw_fallback",
        }
    }
}

/// 宿主面板矩形的推导来源（仅使用树层次与几何关系，不使用左右方位或最大面积）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSource {
    AncestorContainer,
    VerticalColumnWithSibling,
    SiblingComplement,
}

impl PanelSource {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::AncestorContainer => "ancestor_container",
            Self::VerticalColumnWithSibling => "vertical_column_with_sibling",
            Self::SiblingComplement => "sibling_complement",
        }
    }
}

/// 编辑控件相对所属面板的纵向锚定类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAnchorKind {
    BottomAnchored,
    TopAnchored,
    UnclearPosition,
}

impl EditAnchorKind {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::BottomAnchored => "bottom_anchored",
            Self::TopAnchored => "top_anchored",
            Self::UnclearPosition => "unclear_position",
        }
    }
}

/// 无法唯一给出输入锚定面板候选时的明确原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnknownReason {
    OwnershipUnverified,
    QueryTimeout,
    TreeTruncated,
    EvidenceStale,
    EmptyTree,
    HostUnavailable,
    InvalidViewport,
    NoInputControl,
    TopOnlyInputPossibleSearch { top_edit_count: usize },
    NoDistinctHostPanel { edit_count: usize },
    NoAnchoredInputPane { edit_count: usize },
    AmbiguousInputPanels { count: usize },
}

impl UnknownReason {
    pub const fn as_code(&self) -> &'static str {
        match self {
            Self::OwnershipUnverified => "ownership_unverified",
            Self::QueryTimeout => "query_timeout",
            Self::TreeTruncated => "tree_truncated",
            Self::EvidenceStale => "evidence_stale",
            Self::EmptyTree => "empty_tree",
            Self::HostUnavailable => "host_unavailable",
            Self::InvalidViewport => "invalid_viewport",
            Self::NoInputControl => "no_input_control",
            Self::TopOnlyInputPossibleSearch { .. } => "top_only_input_possible_search",
            Self::NoDistinctHostPanel { .. } => "no_distinct_host_panel",
            Self::NoAnchoredInputPane { .. } => "no_anchored_input_pane",
            Self::AmbiguousInputPanels { .. } => "ambiguous_input_panels",
        }
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::OwnershipUnverified => "ownership_unverified".to_string(),
            Self::QueryTimeout => "query_timeout".to_string(),
            Self::TreeTruncated => "tree_truncated".to_string(),
            Self::EvidenceStale => "evidence_stale".to_string(),
            Self::EmptyTree => "empty_tree".to_string(),
            Self::HostUnavailable => "host_unavailable".to_string(),
            Self::InvalidViewport => "invalid_viewport".to_string(),
            Self::NoInputControl => "no_input_control".to_string(),
            Self::TopOnlyInputPossibleSearch { top_edit_count } => {
                format!("top_only_search({top_edit_count})")
            }
            Self::NoDistinctHostPanel { edit_count } => format!("no_host_panel({edit_count})"),
            Self::NoAnchoredInputPane { edit_count } => format!("no_anchored_pane({edit_count})"),
            Self::AmbiguousInputPanels { count } => format!("ambiguous_input_panels({count})"),
        }
    }
}

/// 候选判定所依据的纯非文本信号摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputAnchorSignals {
    pub edit_control_type: i32,
    pub panel_source: PanelSource,
    pub edit_center_y_pct: u32,
    pub above_height_px: i32,
    pub below_height_px: i32,
    pub total_edit_count: usize,
    pub bottom_edit_count: usize,
    pub top_edit_count: usize,
    pub scrollable_sibling_count: usize,
}

/// 识别输出：始终是未核实候选（`Candidate`）或未知（`Unknown`），绝不标注生产 `Verified`。
/// 其中 `Unknown` 可单独保留 `located_input_bounds`，用以显式区分“找到输入框”与“找到对话区”。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetectionOutcome {
    Candidate {
        panel_bounds: Rect,
        input_bounds: Rect,
        upper_adjacent_bounds: Rect,
        signals: InputAnchorSignals,
    },
    Unknown {
        reason: UnknownReason,
        located_input_bounds: Option<Rect>,
    },
}

impl DetectionOutcome {
    pub const fn input_located(&self) -> bool {
        match self {
            Self::Candidate { .. } => true,
            Self::Unknown {
                located_input_bounds,
                ..
            } => located_input_bounds.is_some(),
        }
    }

    pub const fn panel_located(&self) -> bool {
        matches!(self, Self::Candidate { .. })
    }

    /// 纯结构识别永远无法证明“看见最新回复”。
    pub const fn latest_reply_visible(&self) -> bool {
        false
    }
}

/// 匿名树统计：仅记录节点与类型计数，不携带任何文本或标识字符串。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeStats {
    pub total_nodes: usize,
    pub visible_nodes: usize,
    pub document_descendants: usize,
    pub control_view_document_descendants: usize,
    pub raw_view_document_descendants: usize,
    pub edit_nodes: usize,
    pub control_view_edit_nodes: usize,
    pub raw_view_edit_nodes: usize,
    pub scrollable_nodes: usize,
    pub subpane_nodes: usize,
    pub max_depth: usize,
    pub truncated: bool,
    pub walker_view: WalkerView,
    pub control_type_histogram: Vec<(i32, usize)>,
}

/// 分段计时：明确拆开页面等待、结构读取、重试等待与纯逻辑判断耗时。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimingBreakdown {
    pub page_wait_ms: u64,
    pub structure_read_ms: u64,
    pub retry_wait_ms: u64,
    pub detect_us: u64,
    pub detect_ms: u64,
    pub total_ms: u64,
}
