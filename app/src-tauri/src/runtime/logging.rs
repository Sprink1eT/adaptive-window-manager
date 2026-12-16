//! 运行时匿名日志与撤销事件发射。
//!
//! 日志只许落 `%LOCALAPPDATA%\AdaptiveWM\logs\adaptive-wm.log`，内容只有
//! 操作名、不透明 `windowId`、矩形/`showCmd`、结果与稳定码：绝无标题、
//! 完整路径、原始 HWND/PID 或密钥。事件发射前先做版本与形状双校验，
//! 违规只记匿名字段/原因、绝不发射（77 契约的发射点约定）。

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::Manager;
use wm_core::frame_geometry::Rect;

use crate::ipc::auto_fit::{
    AutoFitSnapshot, AutoFitToastSnapshot, AUTO_FIT_TOAST_LABEL, MAIN_WINDOW_LABEL,
};
use crate::ipc::error::{
    is_stable_code, validate_event_version, ContractViolationReason, CONTRACT_VERSION,
};
use crate::ipc::types::{UndoState, UndoStateChangedEvent};
use crate::ipc::{
    EVENT_AUTO_FIT_STATE_CHANGED, EVENT_AUTO_FIT_TOAST_CHANGED, EVENT_UNDO_STATE_CHANGED,
};

/// 运行时日志出口：生产实现写本机日志文件，测试实现收集到内存。
pub trait RuntimeLogger: Send + Sync {
    fn log(&self, message: &str);
}

/// 撤销事件出口：生产实现经 Tauri 发给前端，测试实现记录已发射事件。
pub trait UndoEventEmitter: Send + Sync {
    fn emit_undo_state_changed(&self, event: &UndoStateChangedEvent);
}

/// 写 `%LOCALAPPDATA%\AdaptiveWM\logs\adaptive-wm.log` 的生产日志器。
pub struct FileRuntimeLogger {
    path: Option<PathBuf>,
}

impl FileRuntimeLogger {
    pub fn new(local_app_data: &std::path::Path) -> Self {
        let mut path = wm_core::log_dir(local_app_data);
        path.push("adaptive-wm.log");
        Self { path: Some(path) }
    }
}

impl RuntimeLogger for FileRuntimeLogger {
    fn log(&self, message: &str) {
        let Some(path) = &self.path else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "[{seconds}] {message}");
        }
    }
}

/// 经 Tauri `AppHandle` 发事件的生产发射器；句柄在窗口/托盘就绪后注入。
pub struct AppHandleEmitter {
    handle: Mutex<Option<tauri::AppHandle<tauri::Wry>>>,
    logger: std::sync::Arc<dyn RuntimeLogger>,
}

impl AppHandleEmitter {
    pub fn new(logger: std::sync::Arc<dyn RuntimeLogger>) -> Self {
        Self {
            handle: Mutex::new(None),
            logger,
        }
    }

    pub fn set_handle(&self, handle: tauri::AppHandle<tauri::Wry>) {
        if let Ok(mut slot) = self.handle.lock() {
            *slot = Some(handle);
        }
    }

    /// 取回已注入句柄（M3a 定向事件与提示窗托管共用；未注入返回 None）。
    pub fn app_handle(&self) -> Option<tauri::AppHandle<tauri::Wry>> {
        self.handle.lock().map(|slot| slot.clone()).ok().flatten()
    }
}

impl UndoEventEmitter for AppHandleEmitter {
    fn emit_undo_state_changed(&self, event: &UndoStateChangedEvent) {
        let Some(handle) = self.app_handle() else {
            return;
        };
        if !PrivateEvent::Undo(event).send(&handle) {
            self.logger
                .log("undo event emit failed event=ipc://undo-state-changed");
        }
    }
}

/// Tauri 2.13.0 的 manager/mod.rs:630–662 和 event/listener.rs:328–364
/// 按页面自报的 target 过滤，Any 还绕过过滤。即使过滤后没有 id，其他
/// WebView 仍可能收到带完整载荷的脚本。必须在生成脚本前选定唯一接收者。
pub(super) enum PrivateEvent<'a> {
    Undo(&'a UndoStateChangedEvent),
    Switch(&'a AutoFitSnapshot),
    Toast(&'a AutoFitToastSnapshot),
}

impl PrivateEvent<'_> {
    fn send(&self, handle: &tauri::AppHandle) -> bool {
        self.deliver(
            |label| handle.get_webview_window(label),
            |view, script| view.eval(script).is_ok(),
        )
    }

    pub(super) fn deliver<V>(
        &self,
        lookup: impl FnOnce(&str) -> Option<V>,
        eval: impl FnOnce(V, String) -> bool,
    ) -> bool {
        let (label, event) = match self {
            Self::Undo(_) => (MAIN_WINDOW_LABEL, EVENT_UNDO_STATE_CHANGED),
            Self::Switch(_) => (MAIN_WINDOW_LABEL, EVENT_AUTO_FIT_STATE_CHANGED),
            Self::Toast(_) => (AUTO_FIT_TOAST_LABEL, EVENT_AUTO_FIT_TOAST_CHANGED),
        };
        // 托盘常驻时主窗可尚未创建，之后走首次拉取。
        let Some(view) = lookup(label) else {
            return true;
        };
        let payload = match self {
            Self::Undo(value) => serde_json::to_string(value),
            Self::Switch(value) => serde_json::to_string(value),
            Self::Toast(value) => serde_json::to_string(value),
        };
        let Ok(payload) = payload else { return false };
        // 兼容现有 listen/unlisten。锁定版本 event/listener.rs:83–84 与
        // event/mod.rs:167–244 用不可枚举属性登记 id，升级时必须复核。
        // 只插入编译期事件名、标签和 serde 编码的 JSON，绝不回退广播。
        let script = format!(
            r#"(() => {{
            const event = '{event}';
            const listeners = window.__internal_unstable_listeners_object_id__?.[event];
            if (!listeners) return;
            const ids = Object.getOwnPropertyNames(listeners).filter(id => {{
                const {{target, handlerId}} = listeners[id];
                // unlisten 只注销回调，旧条目仍可能留在监听表中。
                const callbacks = window.__TAURI_INTERNALS__?.callbacks;
                if (callbacks && !callbacks.has(handlerId)) return false;
                return target.kind === 'Any' || target.label === '{label}';
            }}).map(Number);
            window.__internal_unstable_listeners_function_id__?.({{event, payload: {payload}}}, ids);
        }})()"#
        );
        eval(view, script)
    }
}

/// 当前 Unix 毫秒；时钟异常退回 0，不 panic。
pub fn now_ms() -> u64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    u64::try_from(millis).unwrap_or(u64::MAX)
}

/// 校验通过才发射撤销状态事件；违规只记字段与稳定原因码并返回 `false`。
pub fn emit_undo_state_validated(
    state: &UndoState,
    emitter: &dyn UndoEventEmitter,
    logger: &dyn RuntimeLogger,
) -> bool {
    if let Err(violation) = validate_event_version(EVENT_UNDO_STATE_CHANGED, CONTRACT_VERSION) {
        logger.log(&format!(
            "undo event violation event={} field={} reason={}",
            violation.event_name,
            violation.field,
            reason_name(violation.reason_code)
        ));
        return false;
    }
    if let Err(error) = state.validate() {
        logger.log(&format!(
            "undo event violation event={EVENT_UNDO_STATE_CHANGED} field=undoState error={}",
            crate::runtime::ipc_error_code(&error)
        ));
        return false;
    }
    emitter.emit_undo_state_changed(&UndoStateChangedEvent {
        contract_version: CONTRACT_VERSION.to_owned(),
        undo_state: state.clone(),
        changed_at_ms: now_ms(),
    });
    true
}

/// 校验通过才定向发射开关状态事件（只到 main）；违规只记匿名字段不发射。
pub fn emit_auto_fit_state_validated(
    handle: &tauri::AppHandle<tauri::Wry>,
    snapshot: &AutoFitSnapshot,
    logger: &dyn RuntimeLogger,
) -> bool {
    if snapshot.validate().is_err() {
        logger.log(&format!(
            "auto fit event violation event={EVENT_AUTO_FIT_STATE_CHANGED} field=autoFitState"
        ));
        return false;
    }
    PrivateEvent::Switch(snapshot).send(handle)
}

/// 校验通过才定向发射提示事件（只到 auto-fit-toast）：提示快照本身无
/// windowId/reasonCode 字段（类型保证），这里再过一遍形状不变量兜底。
pub fn emit_auto_fit_toast_validated(
    handle: &tauri::AppHandle<tauri::Wry>,
    snapshot: &AutoFitToastSnapshot,
    logger: &dyn RuntimeLogger,
) -> bool {
    if snapshot.validate().is_err() {
        logger.log(&format!(
            "auto fit toast violation event={EVENT_AUTO_FIT_TOAST_CHANGED} field=toast"
        ));
        return false;
    }
    PrivateEvent::Toast(snapshot).send(handle)
}

fn reason_name(reason: ContractViolationReason) -> &'static str {
    match reason {
        ContractViolationReason::IncompatibleVersion => "incompatible_version",
        ContractViolationReason::InvalidPayload => "invalid_payload",
    }
}

/// 矩形格式化为 `x,y,width,height`；无矩形输出 `none`（只含数字，安全进日志）。
pub fn format_rect(rect: Option<Rect>) -> String {
    match rect {
        Some(rect) => format!("{},{},{},{}", rect.x, rect.y, rect.width, rect.height),
        None => "none".to_owned(),
    }
}

/// 只保留合法稳定码文本，其余降级为通用码，绝不把自由文本带进日志/事件。
pub fn sanitize_code(code: &str) -> String {
    if is_stable_code(code) {
        code.to_owned()
    } else {
        "restore_failed".to_owned()
    }
}
