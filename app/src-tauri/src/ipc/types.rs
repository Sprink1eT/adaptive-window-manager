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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    /// 会话内不透明标识，进程内唯一（后端按 HWND + 身份令牌生成）。
    pub window_id: String,
    /// 应用稳定标识（归一化后的可执行名一类，不是完整路径）。
    pub app_id: String,
    /// 显示名。
    pub app_name: String,
    /// 不透明图标引用（后端图标缓存的键），不传字节与路径。
    pub icon_ref: Option<String>,
    /// DWM 可见边框，物理像素；最小化时没有屏幕可见框，为 None。
    pub visible_bounds: Option<Rect>,
    /// 所在显示器的不透明标识；无宿主显示器时为 None。
    pub monitor_id: Option<String>,
    /// 显示器 DPI（物理口径，如 144），必须为正。
    pub dpi: u32,
    pub window_state: WindowState,
    /// 隐私应用标记；为 true 时 title 必须为 None。
    pub is_private: bool,
    /// 窗口标题（虚构于样例）。隐私窗口必须为 None，校验器在两端都强制。
    pub title: Option<String>,
}

#[allow(dead_code)]
impl WindowInfo {
    /// 跨端不变量校验：隐私、DPI、可见框面积。
    /// 放在类型上而不是只在构造点做，是因为反序列化得来的数据同样要过这一关。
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

/// 撤销历史对外状态。76 的内部令牌不出后端，前端只观察、不驱动待决组。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoState {
    /// 是否有可撤销的已提交组；待决或恢复中为 false（对齐 76 的 Busy）。
    pub can_undo: bool,
    pub phase: UndoPhase,
    /// 已提交组数（76 默认容量 20）。
    pub history_depth: u32,
    /// 活跃组未确认项数；idle 时为 0。
    pub active_item_count: u32,
    pub last_failure: Option<UndoFailure>,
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

/// 一条热键绑定。chord 为后端规范化的字符串，None 表示未绑定。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBinding {
    pub action: HotkeyAction,
    pub chord: Option<String>,
    pub enabled: bool,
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

/// set_hotkey_binding 请求。chord 为 None 表示解绑。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetHotkeyBindingRequest {
    pub action: HotkeyAction,
    pub chord: Option<String>,
}

/// set_hotkey_binding 响应：落盘后的绑定回读。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetHotkeyBindingResponse {
    pub binding: HotkeyBinding,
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
