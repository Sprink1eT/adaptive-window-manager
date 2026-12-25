//! 新窗口自动适配的纯策略（#165 / ADR 0008 M3a）：手动几何记忆、两阶段安全门禁与结构化跳过结论。
//!
//! 本模块不查系统、不开窗口、不读时钟：平台层（后续接线）只喂入不透明应用/窗口标识、
//! 交互状态枚举、开关代次与调用方单调时间戳，绝不喂入标题、内容、网址或按键内容。
//! 接线契约：开关每次切换由调用方递增开关代次；关闭期间出现的窗口须同样喂入发现判定
//! （或重开后以已有窗口呈现），因为首次发现即登记该窗口实例，杜绝重开后追溯。
//! 所有未知态一律 Fail-Closed：只有明确可用的枚举才放行。实现见子模块 `policy`。

use crate::frame_geometry::Rect;
use crate::window_write::ShowState;

mod policy;

pub use policy::AutoFitPolicy;

/// 001-A 首次摆放允许的最大发现延迟（`observed_at_ms - appeared_at_ms`），防止迟到的发现事件触发摆放。
pub const FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS: u64 = 1_000;

/// 001-A 首次摆放从发现到写前批准/执行的最大等待预算，避免窗口打开数秒后才发生晚到移动。
pub const FIRST_PLACEMENT_MAX_WAIT_MS: u64 = 300;

/// 不透明应用标识（由平台层映射，`0` 为无效占位，不得用于记录或命中）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AppId(u64);

impl AppId {
    /// 非零原始值才构成有效标识。
    pub const fn new(raw: u64) -> Option<Self> {
        if raw == 0 {
            None
        } else {
            Some(Self(raw))
        }
    }

    /// 原始不透明数值。
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// 不透明窗口实例标识（`0` 为无效占位）；同一句柄被回收时须配合代次区分。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(u64);

impl WindowId {
    /// 非零原始值才构成有效标识。
    pub const fn new(raw: u64) -> Option<Self> {
        if raw == 0 {
            None
        } else {
            Some(Self(raw))
        }
    }

    /// 原始不透明数值。
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// 窗口显示状态（在 `window_write::ShowState` 的三种已知态上补未知态，供 Fail-Closed）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayState {
    Normal,
    Maximized,
    Minimized,
    /// 平台层无法确认显示状态。
    Unknown,
}

impl From<ShowState> for DisplayState {
    fn from(state: ShowState) -> Self {
        match state {
            ShowState::Normal => Self::Normal,
            ShowState::Maximized => Self::Maximized,
            ShowState::Minimized => Self::Minimized,
        }
    }
}

/// 一次几何变化的来源；只有明确手动且已结束才可入缓存。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GeometrySource {
    /// 用户明确手动调整且操作已经结束。
    ManualCompleted,
    /// 用户手动调整尚未结束。
    ManualInProgress,
    /// 本程序的自动适配写入。
    AutoFit,
    /// 撤销恢复写入。
    UndoRestore,
    /// 其他程序性变化。
    Programmatic,
    /// 来源不明。
    Unknown,
}

/// 窗口身份核实结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IdentityState {
    /// 身份已核实且未变。
    Verified,
    /// 身份无法核实。
    Unknown,
    /// 身份已变化（句柄回收或归属改变）。
    Changed,
}

/// 窗口有效性结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowValidity {
    Valid,
    Invalid,
    Unknown,
}

/// 隐私结论：只有明确非隐私才允许记录或调整，未知按隐私处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrivacyState {
    NotPrivate,
    Private,
    Unknown,
}

/// 提权结论：只有明确未被提权拦截才允许，未知按拦截处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ElevationState {
    NotElevated,
    /// 目标提权或被 UIPI 拦截。
    Elevated,
    Unknown,
}

/// 平台层对「是否允许调整该窗口」的结论（可见性、DWM 遮蔽等已折叠于此）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdjustPermission {
    Allowed,
    Denied,
    Unknown,
}

/// 交互状态（最小枚举，不采集任何按键内容）：只有 `Idle` 可放行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InteractionState {
    Idle,
    Dragging,
    Typing,
    /// 无法确认是否在交互。
    Unknown,
}

/// 一次发现观察中窗口的出现性质。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NewWindowOrigin {
    /// 刚出现的新窗口。
    NewlyAppeared,
    /// 已有（早已存在）窗口。
    Existing,
    /// 同一实例的重复出现事件。
    DuplicateEvent,
    /// 出现性质不明。
    Unknown,
}

/// 发现与写前复核共用的门禁快照：同一窗口在两个时点的两次快照必须独立喂入并分别判定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GateSnapshot {
    pub app_id: AppId,
    pub window_id: WindowId,
    /// 窗口实例代次：句柄回收生成新实例时变化。
    pub window_generation: u64,
    pub identity: IdentityState,
    pub validity: WindowValidity,
    pub privacy: PrivacyState,
    pub elevation: ElevationState,
    pub permission: AdjustPermission,
    pub interaction: InteractionState,
}

/// 窗口实例键：窗口标识与实例代次的组合；句柄回收代次变化时键不同，
/// 故登记与清理都按实例而非裸句柄进行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowInstance {
    pub window_id: WindowId,
    pub generation: u64,
}

impl GateSnapshot {
    /// 本快照所属的窗口实例键。
    pub const fn instance(&self) -> WindowInstance {
        WindowInstance {
            window_id: self.window_id,
            generation: self.window_generation,
        }
    }
}

/// 手动几何记录的观察输入（仅在 [`GeometrySource::ManualCompleted`] 等全部门通过后入缓存）。
/// 手动调整几何与自动适配开关相互独立：关闭开关仅禁用自动适配，不阻止记住用户手动偏好；
/// 重开开关也绝不追溯调整已有窗口（已有窗口在发现期即被拒绝）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManualGeometryObservation {
    pub gate: GateSnapshot,
    pub rect: Rect,
    pub display_state: DisplayState,
    pub source: GeometrySource,
}

/// 发现期观察输入：窗口何时出现、何时被观察均由调用方单调时间戳给出（毫秒）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiscoveryObservation {
    pub gate: GateSnapshot,
    pub origin: NewWindowOrigin,
    pub switch_enabled: bool,
    /// 开关代次：调用方须在每次开关切换时递增。
    pub switch_generation: u64,
    pub appeared_at_ms: u64,
    pub observed_at_ms: u64,
}

/// 等待适配期间是否发生过交互（只记发生与否，不采集任何按键内容）：
/// 写前瞬间恢复空闲也不能洗白等待期的交互，`Observed` 与 `Unknown` 一律跳过。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaitInteractionState {
    NoInteraction,
    /// 等待期间观测到拖动或打字等交互。
    Observed,
    /// 等待期间是否发生过交互无法确认。
    Unknown,
}

/// 写前复核观察输入：与候选签发时的快照逐项重判，不沿用发现期结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreWriteObservation {
    pub gate: GateSnapshot,
    pub wait_interaction: WaitInteractionState,
    pub switch_enabled: bool,
    pub switch_generation: u64,
    pub now_ms: u64,
}

/// 结构化跳过/拒绝原因：命中与跳过严格分开，供接线层与 Windows 验收单列统计（ADR 0008）。
/// 手动来源、显示态与几何三项仅出现在记录结论中，其余两阶段共用。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SkipReason {
    /// 自动适配开关关闭。
    SwitchDisabled,
    /// 开关已重开但代次与候选签发时不同，旧候选失效。
    StaleSwitchGeneration,
    /// 候选非本策略实例签发、已被消费，或其窗口已关闭撤回。
    ForeignOrConsumedCandidate,
    /// 已有窗口，不是刚出现的新窗。
    ExistingWindow,
    /// 重复出现事件：同一窗口实例已被登记过。
    DuplicateWindowEvent,
    /// 出现性质不明。
    UnknownWindowOrigin,
    /// 窗口身份无法核实。
    WindowIdentityUnknown,
    /// 窗口身份已变化（应用、窗口或实例代次不一致）。
    WindowIdentityChanged,
    /// 窗口已失效。
    WindowInvalid,
    /// 窗口有效性不明。
    WindowStateUnknown,
    /// 目标为隐私窗口。
    PrivacyBlocked,
    /// 隐私结论不明。
    PrivacyUnknown,
    /// 目标提权或被 UIPI 拦截。
    ElevationBlocked,
    /// 提权结论不明。
    ElevationUnknown,
    /// 平台层拒绝调整。
    PermissionDenied,
    /// 权限结论不明。
    PermissionUnknown,
    /// 用户正在拖动或打字（含等待期间开始交互）。
    UserInteracting,
    /// 交互状态不明，无法确认安全。
    InteractionUnknown,
    /// 候选已超过宽限（时间戳早于出现时刻或晚于截止时刻）。
    CandidateExpired,
    /// 发现后该应用的手动缓存已更新，候选目标作废。
    CacheChanged,
    /// 发现后桌面/显示器拓扑已变化，首次摆放候选作废。
    DesktopChanged,
    /// 该应用尚无手动几何记录。
    NoCachedGeometry,
    /// 手动调整尚未结束。
    ManualInteractionInProgress,
    /// 几何来自自动适配，不得入缓存。
    GeometryFromAutoFit,
    /// 几何来自撤销恢复，不得入缓存。
    GeometryFromUndo,
    /// 几何来自程序性变化，不得入缓存。
    GeometryFromProgrammatic,
    /// 几何来源不明。
    GeometrySourceUnknown,
    /// 最大化/最小化态的几何不作手动记录。
    NonNormalDisplayState,
    /// 显示状态不明。
    DisplayStateUnknown,
    /// 几何非法（宽高非正或终点溢出 `i32`）。
    InvalidGeometry,
}

impl SkipReason {
    /// 稳定码（`^[a-z0-9_]{1,48}$`），供脱敏日志与上层透传。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::SwitchDisabled => "switch_disabled",
            Self::StaleSwitchGeneration => "stale_switch_generation",
            Self::ForeignOrConsumedCandidate => "foreign_or_consumed_candidate",
            Self::ExistingWindow => "existing_window",
            Self::DuplicateWindowEvent => "duplicate_window_event",
            Self::UnknownWindowOrigin => "unknown_window_origin",
            Self::WindowIdentityUnknown => "window_identity_unknown",
            Self::WindowIdentityChanged => "window_identity_changed",
            Self::WindowInvalid => "window_invalid",
            Self::WindowStateUnknown => "window_state_unknown",
            Self::PrivacyBlocked => "privacy_blocked",
            Self::PrivacyUnknown => "privacy_unknown",
            Self::ElevationBlocked => "elevation_blocked",
            Self::ElevationUnknown => "elevation_unknown",
            Self::PermissionDenied => "permission_denied",
            Self::PermissionUnknown => "permission_unknown",
            Self::UserInteracting => "user_interacting",
            Self::InteractionUnknown => "interaction_unknown",
            Self::CandidateExpired => "candidate_expired",
            Self::CacheChanged => "cache_changed",
            Self::DesktopChanged => "desktop_changed",
            Self::NoCachedGeometry => "no_cached_geometry",
            Self::ManualInteractionInProgress => "manual_interaction_in_progress",
            Self::GeometryFromAutoFit => "geometry_from_auto_fit",
            Self::GeometryFromUndo => "geometry_from_undo",
            Self::GeometryFromProgrammatic => "geometry_from_programmatic",
            Self::GeometrySourceUnknown => "geometry_source_unknown",
            Self::NonNormalDisplayState => "non_normal_display_state",
            Self::DisplayStateUnknown => "display_state_unknown",
            Self::InvalidGeometry => "invalid_geometry",
        }
    }
}

/// 手动记录结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    /// 已入缓存，`cache_revision` 为该应用的新修订号（发现后递增即令旧候选失效）。
    Recorded { cache_revision: u64 },
    /// 未入缓存且未覆盖既有记录。
    Rejected { reason: SkipReason },
}

/// 候选令牌来源类别：防止手动缓存候选与首次摆放候选跨模式误用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CandidateKind {
    Cached { cache_revision: u64 },
    FirstPlacement { desktop_revision: u64 },
}

/// 发现期通过后签发的一次性候选令牌：不可复制，只能按值交回签发它的策略实例复核一次；
/// 无论批准或跳过都永久失效，外界无法伪造（字段私有且须在来源策略的待写集合登记）。
#[derive(Debug, PartialEq, Eq)]
pub struct Candidate {
    pub(super) policy_instance_id: u64,
    pub(super) candidate_id: u64,
    pub(super) app_id: AppId,
    pub(super) window_id: WindowId,
    pub(super) window_generation: u64,
    pub(super) switch_generation: u64,
    pub(super) target_rect: Rect,
    pub(super) kind: CandidateKind,
    pub(super) discovered_at_ms: u64,
    pub(super) deadline_ms: u64,
}

impl Candidate {
    /// 签发该候选的策略实例编号（全局单调，仅供日志与错配诊断）。
    pub const fn policy_instance_id(&self) -> u64 {
        self.policy_instance_id
    }
    /// 来源策略内单调递增的候选编号。
    pub const fn candidate_id(&self) -> u64 {
        self.candidate_id
    }
    pub const fn app_id(&self) -> AppId {
        self.app_id
    }
    pub const fn window_id(&self) -> WindowId {
        self.window_id
    }
    pub const fn window_generation(&self) -> u64 {
        self.window_generation
    }
    pub const fn switch_generation(&self) -> u64 {
        self.switch_generation
    }
    pub const fn target_rect(&self) -> Rect {
        self.target_rect
    }
    pub const fn cache_revision(&self) -> u64 {
        match self.kind {
            CandidateKind::Cached { cache_revision } => cache_revision,
            CandidateKind::FirstPlacement { .. } => 0,
        }
    }
    /// 首次摆放候选签发时的桌面/显示器拓扑修订号；手动缓存候选返回 `None`。
    pub const fn desktop_revision(&self) -> Option<u64> {
        match self.kind {
            CandidateKind::Cached { .. } => None,
            CandidateKind::FirstPlacement { desktop_revision } => Some(desktop_revision),
        }
    }
    pub const fn discovered_at_ms(&self) -> u64 {
        self.discovered_at_ms
    }
    /// 候选截止时刻（出现时刻 + 宽限）；等于该时刻仍可复核，超过即过期。
    pub const fn deadline_ms(&self) -> u64 {
        self.deadline_ms
    }
}

/// 发现期结论（候选不可复制，故本枚举也不可复制）。
#[derive(Debug, PartialEq, Eq)]
pub enum DiscoveryDecision {
    /// 命中缓存，提出目标几何；仍须经写前复核才可写入。
    Propose {
        candidate: Candidate,
        target_rect: Rect,
    },
    Skip {
        reason: SkipReason,
    },
}

/// 写前复核结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreWriteDecision {
    /// 复核通过，可按 `target_rect` 写入。
    Approved {
        target_rect: Rect,
    },
    Skip {
        reason: SkipReason,
    },
}
