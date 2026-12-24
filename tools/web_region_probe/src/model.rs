//! 纯数据结构模型：严格不含任何文本、名称或页面内容字段，从类型系统阻断内容泄露。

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

    /// 交并比（IoU），仅在检测结束后的离线核对阶段与真值比较时使用。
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

/// 匿名控件树节点：故意不设任何字符串字段，保证识别器只能看到结构、几何与滚动属性。
#[derive(Clone, Debug, PartialEq)]
pub struct StructuralNode {
    pub control_type: i32,
    pub bounds: Rect,
    pub is_offscreen: bool,
    pub vertically_scrollable: bool,
    pub vertical_view_size: Option<f64>,
    pub children: Vec<StructuralNode>,
}

/// 无法唯一给出候选区时的明确原因；宁可返回未知，绝不猜测固定方位。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnknownReason {
    OwnershipUnverified,
    QueryTimeout,
    EmptyTree,
    NoScrollablePane,
    AmbiguousCandidates { count: usize },
    InvalidViewport,
    HostUnavailable,
}

impl UnknownReason {
    pub const fn as_code(&self) -> &'static str {
        match self {
            Self::OwnershipUnverified => "ownership_unverified",
            Self::QueryTimeout => "query_timeout",
            Self::EmptyTree => "empty_tree",
            Self::NoScrollablePane => "no_scrollable_pane",
            Self::AmbiguousCandidates { .. } => "ambiguous_candidates",
            Self::InvalidViewport => "invalid_viewport",
            Self::HostUnavailable => "host_unavailable",
        }
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::OwnershipUnverified => "ownership_unverified".to_string(),
            Self::QueryTimeout => "query_timeout".to_string(),
            Self::EmptyTree => "empty_tree".to_string(),
            Self::NoScrollablePane => "no_scrollable_pane".to_string(),
            Self::AmbiguousCandidates { count } => format!("ambiguous({count})"),
            Self::InvalidViewport => "invalid_viewport".to_string(),
            Self::HostUnavailable => "host_unavailable".to_string(),
        }
    }
}

/// 候选区所依据的纯非文本信号摘要，用于审阅与复现。
#[derive(Clone, Debug, PartialEq)]
pub struct CandidateSignals {
    pub control_type: i32,
    pub vertically_scrollable: bool,
    pub vertical_view_size: Option<f64>,
    pub visible_child_count: usize,
    pub stacked_child_rows: usize,
    pub width_ratio_pct: u32,
}

/// 识别输出：本实验只产出未验证候选（`Candidate`）或未知（`Unknown`），绝不标注生产可用结论。
#[derive(Clone, Debug, PartialEq)]
pub enum DetectionOutcome {
    Candidate {
        bounds: Rect,
        signals: CandidateSignals,
    },
    Unknown(UnknownReason),
}

/// UIA `Document` 控件类型常量（用于区分宿主原生外壳与网页文档内部节点）。
pub const UIA_CONTROL_DOCUMENT: i32 = 50030;

/// UIA 遍历视图来源：优先 `ControlViewWalker`，仅当文档子树无有效结构时只读回退到 `RawViewWalker`。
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

/// 匿名树统计：仅记录节点与类型计数，不携带任何文本或标识字符串。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeStats {
    pub total_nodes: usize,
    pub visible_nodes: usize,
    pub scrollable_nodes: usize,
    pub scrollable_subpanes: usize,
    pub document_descendants: usize,
    pub control_view_document_descendants: usize,
    pub raw_view_document_descendants: usize,
    pub walker_view: WalkerView,
    pub max_depth: usize,
    pub truncated: bool,
    pub control_type_histogram: Vec<(i32, usize)>,
}

/// 快照采集状态：将归属校验失败、超时、截断与宿主不可用显式传递到检测层。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotStatus {
    Ok,
    Truncated,
    OwnershipUnverified,
    QueryTimeout,
    EmptyTree,
    HostUnavailable,
}

impl SnapshotStatus {
    pub const fn as_code(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Truncated => "truncated",
            Self::OwnershipUnverified => "ownership_unverified",
            Self::QueryTimeout => "query_timeout",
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
