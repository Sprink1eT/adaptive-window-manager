//! 观察模块的公开类型与后端操作面：事件、跳过原因与信号结构均为脱敏值，
//! 后端 trait 只在 crate 内流转真实句柄/身份，公开事件绝不携带原始句柄。
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
};
use wm_core::auto_fit_policy::{DisplayState, GateSnapshot, GeometrySource, NewWindowOrigin};
use wm_core::frame_geometry::Rect;

use super::{AppKey, ObservedWindow};
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_snapshot::{SnapshotError, WindowIdentity, WindowSnapshot};

/// `GetGUIThreadInfo` 摘出的三枚只读信号（焦点以顶层窗口祖先口径判定）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiSignals {
    /// 正在系统移动/缩放模态循环中（`GUI_INMOVESIZE` 或 `hwndMoveSize` 指向本窗）。
    pub in_move_size: bool,
    /// 本窗（或其子控件）持有 GUI 线程焦点，或是前台窗口。
    pub focused: bool,
    /// 本窗 GUI 线程有可见插入符（`hwndCaret` 非空）。
    pub caret_visible: bool,
}

/// 一次交互判定的原始信号留痕：结论之外的原始量供调用方复核与真机排查，
/// 其中时间量只是「距最后输入的毫秒数」，不含任何按键或文本信息。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InteractionSignals {
    /// GUI 线程信号；查询失败时为 `None`（信号不完整，判定按未知）。
    pub gui: Option<GuiSignals>,
    /// `GetLastInputInfo` 时间戳距当前单调钟的毫秒差；查询失败时为 `None`。
    pub last_input_age_ms: Option<u32>,
    /// GUI 信号与输入时间戳是否都成功取得（缺一即不完整）。
    pub signals_complete: bool,
}

/// 一句话的观察跳过原因（稳定码见 `reason_code`），供上层映射到 #165 策略原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObservationSkipReason {
    /// 启动时已存在的窗口（基线种子登记或其后任何重显）。
    ExistingAtStartup,
    /// 已登记实例隐藏后再次显示：不是刚出现的新窗，绝不追溯适配。
    ReshownExistingWindow,
    /// 同一已登记实例的重复出现通知（重复 CREATE/SHOW）。
    DuplicateEvent,
    /// 出现性质不明（如未见 CREATE/SHOW 直接见位置变化或移动结束）。
    UnknownOrigin,
    /// 窗口已无效/消失（快照报窗口已关闭）。
    InvalidWindow,
    /// 身份无法核实（快照/进程查询失败或被拒，路径与标题均不外漏）。
    IdentityUnverifiable,
    /// 身份已变化（句柄槽被回收为新实例或归属漂移），按失败关闭跳过本轮。
    IdentityChanged,
    /// 命中隐私名单，跳过（不取应用键、不动窗）。
    PrivacyApp,
    /// 隐私结论不明（进程名不可核实）。
    PrivacyUnverifiable,
    /// 目标提权或被 UIPI 拦截。
    ElevationBlocked,
    /// 提权结论不明（令牌查询失败）。
    ElevationUnverifiable,
    /// 平台层不允许调整（隐藏、被 cloaked 或最小化）。
    PermissionDenied,
    /// 权限结论不明（如 cloaked 状态查询失败）。
    PermissionUnknown,
    /// 正在拖动/缩放中。
    UserInteractingDrag,
    /// 疑似正在打字（焦点 + 插入符 + 最近输入同时成立）。
    UserInteractingTyping,
    /// 交互状态不明（信号不完整或焦点窗近期有输入但无插入符佐证）。
    InteractionUnknown,
    /// 进程完整路径不可核实，无法生成稳定不透明应用键。
    UnverifiedProcessPath,
}

impl ObservationSkipReason {
    /// 稳定码（`^[a-z0-9_]{1,48}$`），供日志与上层透传。
    pub fn reason_code(&self) -> &'static str {
        match self {
            Self::ExistingAtStartup => "existing_at_startup",
            Self::ReshownExistingWindow => "reshown_existing_window",
            Self::DuplicateEvent => "duplicate_event",
            Self::UnknownOrigin => "unknown_origin",
            Self::InvalidWindow => "invalid_window",
            Self::IdentityUnverifiable => "identity_unverifiable",
            Self::IdentityChanged => "identity_changed",
            Self::PrivacyApp => "privacy_app",
            Self::PrivacyUnverifiable => "privacy_unverifiable",
            Self::ElevationBlocked => "elevation_blocked",
            Self::ElevationUnverifiable => "elevation_unverifiable",
            Self::PermissionDenied => "permission_denied",
            Self::PermissionUnknown => "permission_unknown",
            Self::UserInteractingDrag => "user_interacting_drag",
            Self::UserInteractingTyping => "user_interacting_typing",
            Self::InteractionUnknown => "interaction_unknown",
            Self::UnverifiedProcessPath => "unverified_process_path",
        }
    }
}

/// WinEvent 事件族的归一kind；对象/子对象非窗口自身的通知已在入口过滤。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WinEventKind {
    Created,
    Destroyed,
    Shown,
    Hidden,
    /// Z 序变化：仅记录语义保留，本模块不据它判定新窗（避免把堆叠变化误判为出现）。
    Reordered,
    LocationChanged,
    MoveSizeStart,
    MoveSizeEnd,
    Other,
}

impl WinEventKind {
    /// 由系统事件号归一；未订阅或不关心的事件号落 `Other`。
    pub fn from_event_id(event_id: u32) -> Self {
        match event_id {
            x if x == EVENT_OBJECT_CREATE => Self::Created,
            x if x == EVENT_OBJECT_DESTROY => Self::Destroyed,
            x if x == EVENT_OBJECT_SHOW => Self::Shown,
            x if x == EVENT_OBJECT_HIDE => Self::Hidden,
            x if x == EVENT_OBJECT_REORDER => Self::Reordered,
            x if x == EVENT_OBJECT_LOCATIONCHANGE => Self::LocationChanged,
            x if x == EVENT_SYSTEM_MOVESIZESTART => Self::MoveSizeStart,
            x if x == EVENT_SYSTEM_MOVESIZEEND => Self::MoveSizeEnd,
            _ => Self::Other,
        }
    }
}

/// 结构化观察事件：窗口引用、门禁快照与几何上下文齐备，可直接组装
/// `wm_core::auto_fit_policy` 的发现/手动记录/写前复核输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObservationEvent {
    /// 刚出现且全部门禁通过的新窗；`gate` 可直接喂发现期判定。
    NewWindowAppeared {
        window: ObservedWindow,
        /// 已核实身份令牌（字段私有、不对外暴露裸句柄），供上层写前复核与写入对接。
        identity: WindowIdentity,
        /// 稳定不透明应用键（哈希文本），供上层精确匹配手动几何存储。
        app_key: Option<AppKey>,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        /// 当前可见边框（物理像素）；最小化时为正常位置矩形。
        rect: Option<Rect>,
        /// 所在显示器工作区；查询不可得时为 `None`，由上层决定是否放行。
        work_area: Option<Rect>,
        display_state: DisplayState,
        signals: InteractionSignals,
        /// 事件进入观察队列的单调时刻（毫秒）。
        appeared_at_ms: u64,
        /// 完成核实并产出本事件的单调时刻（毫秒）。
        observed_at_ms: u64,
    },
    /// 真实手动 move/size 周期自然结束（有开始事件、无程序性写入重叠）；
    /// `gate` 与 `source=ManualCompleted` 可直接喂手动几何记录判定。
    ManualMoveSizeEnded {
        window: ObservedWindow,
        /// 已核实身份令牌（同新窗事件口径），供上层记录手动几何时核对显示器。
        identity: WindowIdentity,
        /// 稳定不透明应用键（哈希文本），供上层写入手动几何存储。
        app_key: Option<AppKey>,
        gate: GateSnapshot,
        source: GeometrySource,
        rect: Option<Rect>,
        work_area: Option<Rect>,
        display_state: DisplayState,
        signals: InteractionSignals,
        /// 与结束时刻同源，用于排除排队期间才完成的写入。
        started_at_ms: u64,
        ended_at_ms: u64,
    },
    /// 几何变化及其来源归类（拖动进行中/程序性/不明）；不满足手动完成条件时
    /// 绝不升级为 `ManualMoveSizeEnded`，`Unknown` 即失败关闭。
    GeometryChanged {
        window: ObservedWindow,
        /// 原实例身份仅用于终止已有归因，不能据此发起写入。
        identity: Option<WindowIdentity>,
        observed_at_ms: u64,
        source: GeometrySource,
        rect: Option<Rect>,
        work_area: Option<Rect>,
        display_state: DisplayState,
    },
    /// 窗口实例已销毁：上层应据此清理登记（句柄槽未来重建生成新代次）。
    WindowDestroyed { window: ObservedWindow },
    /// 本次出现/变化被安全跳过；`window` 在身份可核实时给出引用，否则为 `None`。
    Skipped {
        window: Option<ObservedWindow>,
        reason: ObservationSkipReason,
    },
}

impl ObservationEvent {
    /// 粗粒度种类码，供日志与真机验收单列统计（命中与跳过严格分开）。
    pub fn kind_code(&self) -> &'static str {
        match self {
            Self::NewWindowAppeared { .. } => "new_window_appeared",
            Self::ManualMoveSizeEnded { .. } => "manual_move_size_ended",
            Self::GeometryChanged { .. } => "geometry_changed",
            Self::WindowDestroyed { .. } => "window_destroyed",
            Self::Skipped { .. } => "skipped",
        }
    }
}

/// 观察后端操作面：真实实现见 `native`（Win32 只读调用），测试用 fake 替身。
/// 方法只在本 crate 内流转真实句柄与身份令牌；产物中的公开类型均为脱敏值。
pub trait ObservationApi {
    /// 快照后核实独立顶层角色及同一身份，缺少证据一律拒绝。
    fn independent_top_level(&self, _hwnd: HWND, _identity: &WindowIdentity) -> Option<bool> {
        None
    }
    /// 按句柄只读采样窗口身份与几何（内部前后复核身份）。
    fn snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError>;
    /// 窗口所属进程 ID（`0` 表示取不到/窗口已消失），仅供过滤与门禁内部使用。
    fn owner_pid(&self, hwnd: HWND) -> u32;
    /// 隐私结论：内部复核身份后查进程名再与（内置 + 调用方）名单比较。
    fn privacy_verdict(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
        local_only_apps: &[String],
    ) -> PrivacyCheckVerdict;
    /// 稳定不透明应用键：内部复核身份、取完整路径并当场哈希丢弃；不可核实返回 `None`。
    fn app_key(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<AppKey>;
    /// 提权/UIPI 结论；身份复核失败经 `Err` 上带，不误报为提权。
    fn elevation(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Result<ElevationCheck, SnapshotError>;
    /// 窗口当前是否可见（样式层）。
    fn is_visible(&self, hwnd: HWND) -> bool;
    /// DWM cloaked 状态；查询失败返回 `None`（按权限不明失败关闭，不猜测）。
    fn is_cloaked(&self, hwnd: HWND) -> Option<bool>;
    /// 所在显示器工作区；身份复核或查询失败返回 `None`。
    fn work_area(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<Rect>;
    /// 显式采样必须核实拖动对象，不能只看整个 GUI 线程的拖动标志。
    fn is_manual_drag_target(&self, _hwnd: HWND) -> bool {
        false
    }
    /// 仅显式请求手调样本时调用。后端须核实 PMv2 和同一窗口身份。
    fn manual_monitor(
        &self,
        _hwnd: HWND,
        _identity: &WindowIdentity,
    ) -> Option<crate::monitor::MonitorInfo> {
        None
    }
    /// 系统最后输入时间戳（`GetLastInputInfo.dwTime`，仅时间戳、仅毫秒）。
    fn last_input_tick(&self) -> Option<u32>;
    /// 单调毫秒时钟（与 `dwTime` 同源 `GetTickCount64`，低 32 位可同口径作差）。
    fn tick_ms(&self) -> u64;
    /// GUI 线程三信号；查询失败返回 `None`。
    fn gui_signals(&self, hwnd: HWND) -> Option<GuiSignals>;
    /// 枚举顶层窗口句柄（种子基线用；生产全进程模式才需全量，其余模式仍全量后过滤）。
    fn top_level_windows(&self) -> Vec<HWND>;
}
