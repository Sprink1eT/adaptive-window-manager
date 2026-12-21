//! 契约 v1 的线缆类型：字段名以共享样例 `contract-v1.json` 为真源。
//!
//! 约定：JSON 字段驼峰、枚举值蛇形；坐标一律物理像素；字段只加不改，
//! 加字段走次版本加法变更（解析器忽略未知字段），改名或删字段必须升主版本。

use serde::{Deserialize, Serialize};

use super::error::IpcError;

/// 物理像素矩形。x/y 可为负（多显示器虚拟桌面），width/height 必须为正。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

// 本节校验方法由跨端样例测试使用，接入窗口快照后在生产路径调用。
#[allow(dead_code)]
impl Rect {
    /// 是否有实际面积；零宽高只可能是读取错误，不应进入契约。
    pub fn has_area(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

/// 窗口显示状态，由原始 showCmd 区分（对齐 75 的快照语义）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    Normal,
    Minimized,
    Maximized,
}

/// 展示给 UI 的窗口信息。不暴露裸 HWND：UI 只拿不透明的会话标识，
/// 所有写操作必须回后端执行，句柄复用也不会在前端指错窗口。
///
/// 隐私约束在类型层强制（审查 P2-4）：字段私有，只能经 [`WindowInfo::try_new`]
/// 构造并校验；反序列化入站同步抹标题，序列化再兜一层，隐私窗的 title
/// 恒输出 null——即使将来有人从别处拼出一个实例，标题也到不了线缆上。
/// Debug 手写脱敏（第二轮复审 N-1）：任何窗口的标题都不进日志输出。
#[derive(Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// 会话内不透明标识（后端按 HWND + 身份令牌生成）。同一窗口生命周期内
    /// 稳定不变、关闭后不复用、不得由 HWND 数值可逆推导（禁 `win-<hwnd>`）。
    window_id: String,
    /// 应用稳定标识（归一化后的可执行名一类，不是完整路径）。
    app_id: String,
    /// 显示名。
    app_name: String,
    /// 不透明图标引用（后端图标缓存的键），不传字节与路径。
    icon_ref: Option<String>,
    /// DWM 可见边框，物理像素；最小化时没有屏幕可见框，为 None。
    visible_bounds: Option<Rect>,
    /// 所在显示器的不透明标识；无宿主显示器时为 None。
    monitor_id: Option<String>,
    /// 显示器 DPI（物理口径，如 144），必须为正。
    dpi: u32,
    window_state: WindowState,
    /// 隐私应用标记；为 true 时 title 必须为 None。
    is_private: bool,
    /// 窗口标题（虚构于样例）。隐私窗口必须为 None。
    title: Option<String>,
}

/// `WindowInfo::try_new` 的输入包：字段全公开地拼在这一包里，
/// 真正的 `WindowInfo` 只能从它经校验产生。Debug 同样脱敏标题。
#[derive(Clone, PartialEq, Eq)]
pub struct WindowInfoInput {
    pub window_id: String,
    pub app_id: String,
    pub app_name: String,
    pub icon_ref: Option<String>,
    pub visible_bounds: Option<Rect>,
    pub monitor_id: Option<String>,
    pub dpi: u32,
    pub window_state: WindowState,
    pub is_private: bool,
    pub title: Option<String>,
}

// 构造器与 getter 供后续窗口快照接入任务在生产路径使用，本任务由样例测试驱动。
#[allow(dead_code)]
impl WindowInfo {
    /// 校验构造：隐私窗带标题、DPI 非正、可见框零面积直接拒绝。
    /// 生产路径必须从这里产生 `WindowInfo`，不能绕过校验拼对象。
    pub fn try_new(input: WindowInfoInput) -> Result<Self, IpcError> {
        let window = Self {
            window_id: input.window_id,
            app_id: input.app_id,
            app_name: input.app_name,
            icon_ref: input.icon_ref,
            visible_bounds: input.visible_bounds,
            monitor_id: input.monitor_id,
            dpi: input.dpi,
            window_state: input.window_state,
            is_private: input.is_private,
            title: input.title,
        };
        window.validate()?;
        Ok(window)
    }

    /// 跨端不变量校验：隐私、DPI、可见框面积。
    /// 保留给反序列化得到的数据（线缆入站）复查，与构造校验同源。
    pub fn validate(&self) -> Result<(), IpcError> {
        if self.is_private && self.title.is_some() {
            return Err(IpcError::invalid_argument("title", "private_window_title"));
        }
        if self.dpi == 0 {
            return Err(IpcError::invalid_argument("dpi", "dpi_must_be_positive"));
        }
        if matches!(&self.visible_bounds, Some(bounds) if !bounds.has_area()) {
            return Err(IpcError::invalid_argument(
                "visibleBounds",
                "bounds_must_have_area",
            ));
        }
        Ok(())
    }

    pub fn window_id(&self) -> &str {
        &self.window_id
    }
    pub fn app_id(&self) -> &str {
        &self.app_id
    }
    pub fn app_name(&self) -> &str {
        &self.app_name
    }
    pub fn icon_ref(&self) -> Option<&str> {
        self.icon_ref.as_deref()
    }
    pub fn visible_bounds(&self) -> Option<Rect> {
        self.visible_bounds
    }
    pub fn monitor_id(&self) -> Option<&str> {
        self.monitor_id.as_deref()
    }
    pub fn dpi(&self) -> u32 {
        self.dpi
    }
    pub fn window_state(&self) -> WindowState {
        self.window_state
    }
    pub fn is_private(&self) -> bool {
        self.is_private
    }
    /// 隐私窗恒返回 None：与反序列化抹除叠加防御，任何途径得到的实例都读不到标题。
    pub fn title(&self) -> Option<&str> {
        if self.is_private {
            None
        } else {
            self.title.as_deref()
        }
    }
}

/// 自定义序列化兜底：隐私窗的 title 恒为 null，不依赖调用方记得校验。
impl Serialize for WindowInfo {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire<'a> {
            window_id: &'a str,
            app_id: &'a str,
            app_name: &'a str,
            icon_ref: Option<&'a str>,
            visible_bounds: Option<Rect>,
            monitor_id: Option<&'a str>,
            dpi: u32,
            window_state: WindowState,
            is_private: bool,
            title: Option<&'a str>,
        }
        let wire = Wire {
            window_id: &self.window_id,
            app_id: &self.app_id,
            app_name: &self.app_name,
            icon_ref: self.icon_ref.as_deref(),
            visible_bounds: self.visible_bounds,
            monitor_id: self.monitor_id.as_deref(),
            dpi: self.dpi,
            window_state: self.window_state,
            is_private: self.is_private,
            title: if self.is_private {
                None
            } else {
                self.title.as_deref()
            },
        };
        wire.serialize(serializer)
    }
}

/// 手写 Debug：标题一律占位符。AGENTS 禁止标题进日志，
/// 派生 Debug 会把 Some(标题全文) 写出去，故所有窗口的 title 都脱敏，
/// 非隐私窗口也不例外。
impl std::fmt::Debug for WindowInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowInfo")
            .field("window_id", &self.window_id)
            .field("app_id", &self.app_id)
            .field("app_name", &self.app_name)
            .field("icon_ref", &self.icon_ref)
            .field("visible_bounds", &self.visible_bounds)
            .field("monitor_id", &self.monitor_id)
            .field("dpi", &self.dpi)
            .field("window_state", &self.window_state)
            .field("is_private", &self.is_private)
            .field("title", &self.title.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// 输入包同样手写 Debug（构造入参若被打印也不得带出标题）。
impl std::fmt::Debug for WindowInfoInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowInfoInput")
            .field("window_id", &self.window_id)
            .field("app_id", &self.app_id)
            .field("app_name", &self.app_name)
            .field("icon_ref", &self.icon_ref)
            .field("visible_bounds", &self.visible_bounds)
            .field("monitor_id", &self.monitor_id)
            .field("dpi", &self.dpi)
            .field("window_state", &self.window_state)
            .field("is_private", &self.is_private)
            .field("title", &self.title.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// 手写 Deserialize：入站即抹掉隐私窗标题，不让它存进实例内存。
impl<'de> Deserialize<'de> for WindowInfo {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            window_id: String,
            app_id: String,
            app_name: String,
            icon_ref: Option<String>,
            visible_bounds: Option<Rect>,
            monitor_id: Option<String>,
            dpi: u32,
            window_state: WindowState,
            is_private: bool,
            title: Option<String>,
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(Self {
            window_id: wire.window_id,
            app_id: wire.app_id,
            app_name: wire.app_name,
            icon_ref: wire.icon_ref,
            visible_bounds: wire.visible_bounds,
            monitor_id: wire.monitor_id,
            dpi: wire.dpi,
            window_state: wire.window_state,
            is_private: wire.is_private,
            title: if wire.is_private { None } else { wire.title },
        })
    }
}

/// 撤销活跃组相位，对齐 76 状态机：无活跃组 / 待决组 / 恢复逐项确认中 / 失败待重试。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoPhase {
    Idle,
    Pending,
    Restoring,
    RetryRequired,
}

/// 最近一次撤销失败项。reason_code 是后端稳定码，不含标题与内容。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoFailure {
    pub window_id: String,
    pub reason_code: String,
}

/// 撤销历史对外状态。76 的内部令牌不出后端，前端不驱动 begin/commit，
/// 但失败项的出口（retry/abandon）是用户决定，由命令在后端内部验轮次。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoState {
    /// 是否有可撤销的已提交组；非 idle 时必为 false（76 的 Busy 语义）。
    pub can_undo: bool,
    pub phase: UndoPhase,
    /// 已提交组数（76 默认容量 20）。
    pub history_depth: u32,
    /// 活跃组未确认项数；idle 与 retry_required 时为 0。
    pub active_item_count: u32,
    /// 当前失败集项数；仅 retry_required 时大于 0。
    pub failed_count: u32,
    /// 最近一项失败；仅 retry_required 时非 None。
    pub last_failure: Option<UndoFailure>,
}

impl UndoState {
    /// 相位不变量（两端校验器同源）：失败集只在 retry_required 出现，
    /// 非 idle 不能撤销，idle 没有活跃项。
    #[allow(dead_code)]
    pub fn validate(&self) -> Result<(), IpcError> {
        let in_retry = self.phase == UndoPhase::RetryRequired;
        if in_retry != (self.failed_count > 0) {
            return Err(IpcError::invalid_argument(
                "failedCount",
                "failed_count_phase_mismatch",
            ));
        }
        if in_retry != self.last_failure.is_some() {
            return Err(IpcError::invalid_argument(
                "lastFailure",
                "last_failure_phase_mismatch",
            ));
        }
        if self.phase == UndoPhase::Idle && self.active_item_count != 0 {
            return Err(IpcError::invalid_argument(
                "activeItemCount",
                "idle_active_items",
            ));
        }
        if self.can_undo && (self.phase != UndoPhase::Idle || self.history_depth == 0) {
            return Err(IpcError::invalid_argument(
                "canUndo",
                "can_undo_inconsistent",
            ));
        }
        if let Some(failure) = &self.last_failure {
            if !super::error::is_stable_code(&failure.reason_code) {
                return Err(IpcError::invalid_argument(
                    "lastFailure.reasonCode",
                    "invalid_reason_code",
                ));
            }
        }
        Ok(())
    }
}

/// retry_undo 响应：失败项新一轮开始后的状态。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryUndoResponse {
    pub undo_state: UndoState,
}

/// abandon_undo 响应：放弃本轮失败组后的状态，与交还的窗口标识。
/// 放弃不是成功；后端须按 76 把交还项逐窗记日志。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AbandonUndoResponse {
    pub undo_state: UndoState,
    pub abandoned_window_ids: Vec<String>,
}

/// 可绑定热键的动作，取值对齐旧版默认表与任务 78 的接口形状。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    Fit,
    Reprobe,
    Save,
    Undo,
    CycleStack,
    CycleStackBack,
    Arrange,
    VideoFit,
    ToggleCapsule,
    OpenSettings,
}

/// 一条热键绑定。chord 为后端规范化的字符串，None 即未绑定
/// （78 的表里删键、旧配置里缺席，没有单独的启用概念，不设 enabled）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBinding {
    pub action: HotkeyAction,
    pub chord: Option<String>,
}

/// 热键解析失败的稳定错误码，与 78 的 `wm_core::hotkey::HotkeyError` 变体一一对应
/// （接入层按变体映射，不解析文案）。78 本身没有线缆码，码表在此冻结、由样例锁定。
/// `unknown_modifier_bits` 与 `unsupported_virtual_key` 只来自数值构造器路径，
/// 字符串解析不产生，列全是为了映射无遗漏。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyErrorCode {
    Empty,
    EmptyToken,
    DuplicateModifier,
    UnsupportedKey,
    MultiplePrimaryKeys,
    MissingPrimaryKey,
    MissingModifier,
    NotPersistent,
    UnknownModifierBits,
    UnsupportedVirtualKey,
}

/// 目标表内部重复的一组（78 的 `DuplicateGroup` 映射后：组合为规范字符串）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyDuplicateGroup {
    pub chord: String,
    pub actions: Vec<HotkeyAction>,
}

/// 命中的保留组合一条（78 的 `ReservedConflict` 映射后）。
/// 保留组合不是动作，明细里刻意没有冲突动作字段。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyReservedHit {
    pub action: HotkeyAction,
    pub chord: String,
}

/// 整表设置的执行结果。校验拒绝走 IpcError；进入执行层后注册失败并回滚
/// 不是错误码能表达的终态，故放在响应里，并附当场回读的绑定表。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyApplyOutcome {
    /// 全部注册成功，bindings 为目标表回读。
    Applied,
    /// 某步注册失败，恢复步骤已把变更退回原键，bindings 为原表回读。
    RolledBack,
    /// 恢复步骤本身也失败，bindings 为当场回读的实际表，可能与原表不一致。
    RollbackFailed,
}

/// 窗口背景材质，对应系统材质四选一（纯色是所有平台的降级项）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBackground {
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
}

/// 动效档位。契约只传档位，时长与曲线由前端令牌决定，不在后端写死。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionLevel {
    Off,
    Reduced,
    Full,
}

/// 设置 v1。后续加字段走次版本加法变更。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub window_background: WindowBackground,
    pub motion_level: MotionLevel,
    #[serde(default, skip_serializing_if = "is_unseen_onboarding")]
    pub auto_fit_onboarding: AutoFitOnboarding,
}

fn is_unseen_onboarding(value: &AutoFitOnboarding) -> bool {
    *value == AutoFitOnboarding::Unseen
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFitOnboarding {
    #[default]
    Unseen,
    KeptOff,
    Enabled,
}

/// 握手请求：前端声明自己期望的契约版本。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandshakeRequest {
    pub requested_contract_version: String,
}

/// 握手响应：后端当前版本与是否兼容。compatible 为 false 时前端应停用业务调用。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandshakeResponse {
    pub contract_version: String,
    pub compatible: bool,
}

/// 空请求占位。Tauri 按参数名传参，空对象也要有结构体才能统一签名。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmptyRequest {}

/// list_windows 响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListWindowsResponse {
    pub windows: Vec<WindowInfo>,
    /// 采集时刻，Unix 毫秒。仅用于排序与诊断。
    pub captured_at_ms: u64,
}

/// undo_last 响应：撤销开始后的状态（真实接入 76 后填充）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoLastResponse {
    pub undo_state: UndoState,
}

/// list_hotkey_bindings 响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListHotkeyBindingsResponse {
    pub bindings: Vec<HotkeyBinding>,
}

/// set_hotkey_bindings 请求：整张目标表（78 的计划层按全表校验，单条改局部判定会打架）。
/// 缺失的动作等于解绑；同一动作重复出现是形状错误。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetHotkeyBindingsRequest {
    pub bindings: Vec<HotkeyBinding>,
}

impl SetHotkeyBindingsRequest {
    /// 形状层校验：动作不得重复（重复时后端无从知道哪条算数）。
    pub fn validate(&self) -> Result<(), IpcError> {
        let mut seen: Vec<HotkeyAction> = Vec::new();
        for binding in &self.bindings {
            if seen.contains(&binding.action) {
                return Err(IpcError::invalid_argument("bindings", "duplicate_action"));
            }
            seen.push(binding.action);
        }
        Ok(())
    }
}

/// set_hotkey_bindings 响应：执行结果与回读绑定表。
/// rolled_back / rollback_failed 时 failed_action 与 failed_chord 必填，
/// 指明注册失败的那一条（外部占用同样走这条）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetHotkeyBindingsResponse {
    pub outcome: HotkeyApplyOutcome,
    pub bindings: Vec<HotkeyBinding>,
    pub failed_action: Option<HotkeyAction>,
    pub failed_chord: Option<String>,
}

impl SetHotkeyBindingsResponse {
    /// 条件必填：applied 时失败条目必为 null，其余结果必非 null（两端同源）。
    #[allow(dead_code)]
    pub fn validate(&self) -> Result<(), IpcError> {
        let failed_present = self.failed_action.is_some() && self.failed_chord.is_some();
        let failed_absent = self.failed_action.is_none() && self.failed_chord.is_none();
        let ok = match self.outcome {
            HotkeyApplyOutcome::Applied => failed_absent,
            HotkeyApplyOutcome::RolledBack | HotkeyApplyOutcome::RollbackFailed => failed_present,
        };
        if !ok {
            return Err(IpcError::invalid_argument(
                "failedAction",
                "outcome_failed_fields_mismatch",
            ));
        }
        Ok(())
    }
}

/// get_settings 响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetSettingsResponse {
    pub settings: Settings,
}

/// set_settings 请求：整份替换，不做字段级合并，避免半更新状态难以对拍。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSettingsRequest {
    pub settings: Settings,
}

/// set_settings 响应：落盘后的回读值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSettingsResponse {
    pub settings: Settings,
}

/// 窗口集合变化事件负载。发全量快照而不是增量差异，前端无需处理乱序与缺失更新。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsChangedEvent {
    pub contract_version: String,
    pub windows: Vec<WindowInfo>,
    pub changed_at_ms: u64,
}

/// 撤销状态变化事件负载。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoStateChangedEvent {
    pub contract_version: String,
    pub undo_state: UndoState,
    pub changed_at_ms: u64,
}

/// 长操作阶段。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationPhase {
    Started,
    Running,
    Finishing,
}

/// 操作进度事件负载。detail_code 是后端稳定码，不传自由文本。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationProgressEvent {
    pub contract_version: String,
    pub operation_id: String,
    pub phase: OperationPhase,
    pub detail_code: Option<String>,
    pub changed_at_ms: u64,
}

impl OperationProgressEvent {
    /// detail_code 只能是稳定码短串，不能借它传自由文本（格式两端校验）。
    #[allow(dead_code)]
    pub fn validate(&self) -> Result<(), IpcError> {
        if let Some(code) = &self.detail_code {
            if !super::error::is_stable_code(code) {
                return Err(IpcError::invalid_argument(
                    "detailCode",
                    "invalid_detail_code",
                ));
            }
        }
        Ok(())
    }
}

/// 长操作终态。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

/// 操作结果事件负载。每项长操作恰好发一次，failed 时 error 必填。
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationFinishedEvent {
    pub contract_version: String,
    pub operation_id: String,
    pub outcome: OperationOutcome,
    pub error: Option<IpcError>,
    pub changed_at_ms: u64,
}

impl OperationFinishedEvent {
    /// 条件必填：failed 时 error 必填，其余终态必为 null（两端同源）。
    #[allow(dead_code)]
    pub fn validate(&self) -> Result<(), IpcError> {
        let is_failed = self.outcome == OperationOutcome::Failed;
        if is_failed != self.error.is_some() {
            return Err(IpcError::invalid_argument(
                "error",
                "outcome_error_mismatch",
            ));
        }
        if let Some(error) = &self.error {
            error.validate()?;
        }
        Ok(())
    }
}
