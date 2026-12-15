//! 后端协调器（任务 83c）：存储、热键、窗口后端与撤销服务的组合根。
//!
//! 普通启动不向系统注册任何热键；显式验收模式只注册 fit/undo 并在独立
//! 工作线程执行演示动窗。全部平台调用经注入的 trait 端口，Fake 后端可
//! 脱离 Win32 全路径单测；原子回滚、相位表与脱敏日志规则分别在
//! `hotkey_apply`/`undo_service`/`logging` 中收口。

pub mod auto_fit;
#[cfg(windows)]
pub mod auto_fit_observe;
pub mod demo_actions;
pub mod demo_dispatcher;
pub mod hotkey_apply;
pub mod hotkeys;
pub mod logging;
pub mod probe_diag;
pub mod production;
pub mod store_port;
pub mod tray_bridge;
pub use store_port::{RealStore, StorePort};
#[cfg(test)]
#[cfg(windows)]
mod tests;
pub mod undo_service;
#[cfg(windows)]
pub mod win32_backend;
pub mod window_ids;
use std::sync::{Arc, Mutex, MutexGuard};

use wm_store::StoreError;

use crate::ipc::error::IpcError;
use crate::ipc::types::{
    GetSettingsResponse, MotionLevel as IpcMotionLevel, SetSettingsRequest, SetSettingsResponse,
    Settings as IpcSettings, WindowBackground as IpcWindowBackground,
};
use crate::runtime::demo_actions::DemoDispatcher;

use demo_actions::WindowBackend;
use hotkeys::HotkeyControl;
use logging::{AppHandleEmitter, RuntimeLogger, UndoEventEmitter};
use undo_service::UndoService;

/// 启动模式（IC-5）：唯一显式入口 `--m1-acceptance-demo`，绝不持久化。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    Normal,
    AcceptanceDemo,
}

impl LaunchMode {
    /// 当前模式允许向系统注册的活跃动作集。
    pub fn active_hotkey_actions(&self) -> Vec<wm_store::HotkeyAction> {
        match self {
            LaunchMode::Normal => Vec::new(),
            LaunchMode::AcceptanceDemo => {
                vec![wm_store::HotkeyAction::Fit, wm_store::HotkeyAction::Undo]
            }
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            LaunchMode::Normal => "normal",
            LaunchMode::AcceptanceDemo => "acceptance_demo",
        }
    }
}

/// 解析启动模式：含 `--autostart` 时强制普通模式（验收参数绝不随自启带入）。
pub fn parse_launch_mode(args: &[String]) -> LaunchMode {
    let has_autostart = args.iter().any(|arg| arg == "--autostart");
    let has_demo = args.iter().any(|arg| arg == "--m1-acceptance-demo");
    if has_demo && !has_autostart {
        LaunchMode::AcceptanceDemo
    } else {
        LaunchMode::Normal
    }
}

struct AppRuntimeInner<B: WindowBackend, S: StorePort> {
    mode: LaunchMode,
    store: Arc<S>,
    hotkeys: Arc<dyn HotkeyControl>,
    hotkey_rebind: Mutex<()>,
    windows: Arc<B>,
    undo: Mutex<UndoService<B::Identity, B::Snapshot>>,
    logger: Arc<dyn RuntimeLogger>,
    emitter: Arc<dyn UndoEventEmitter>,
    handle_emitter: Option<Arc<AppHandleEmitter>>,
    dispatcher: Arc<DemoDispatcher>,
    auto_fit: Arc<auto_fit::AutoFitState>,
    tray_state: Mutex<tray_bridge::TrayState>, // 暂停标志与刷新回调同锁（见 tray_bridge）
    demo_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    started: Mutex<bool>,
    shutdown_done: Mutex<bool>,
}

/// 后端协调器（Tauri 状态）：克隆只复制 `Arc` 内核，一切状态在同一内核内。
pub struct AppRuntime<B: WindowBackend, S: StorePort> {
    inner: Arc<AppRuntimeInner<B, S>>,
}

impl<B: WindowBackend, S: StorePort> Clone for AppRuntime<B, S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

/// 装配参数包：避免 8 个位置参数的误传（分发器必须先于热键回调创建）。
pub(crate) struct RuntimeParts<B: WindowBackend, S: StorePort> {
    pub mode: LaunchMode,
    pub store: Arc<S>,
    pub hotkeys: Arc<dyn HotkeyControl>,
    pub windows: Arc<B>,
    pub logger: Arc<dyn RuntimeLogger>,
    pub emitter: Arc<dyn UndoEventEmitter>,
    pub dispatcher: Arc<DemoDispatcher>,
    pub handle_emitter: Option<Arc<AppHandleEmitter>>,
    /// 观察槽共享（Windows）：与窗口后端共用，使后端钩子能登记自写保护。
    #[cfg(windows)]
    pub observation_slot: Option<auto_fit::ObservationSlot>,
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    // 测试装配入口（生产走 with_parts 复用同一分发器）。
    #[allow(dead_code)]
    pub fn new(
        mode: LaunchMode,
        store: Arc<S>,
        hotkeys: Arc<dyn HotkeyControl>,
        windows: Arc<B>,
        logger: Arc<dyn RuntimeLogger>,
        emitter: Arc<dyn UndoEventEmitter>,
    ) -> Self {
        Self::with_parts(RuntimeParts {
            mode,
            store,
            hotkeys,
            windows,
            logger,
            emitter,
            dispatcher: Arc::new(DemoDispatcher::new()),
            handle_emitter: None,
            #[cfg(windows)]
            observation_slot: None,
        })
    }

    pub(crate) fn with_parts(parts: RuntimeParts<B, S>) -> Self {
        Self {
            inner: Arc::new(AppRuntimeInner {
                mode: parts.mode,
                store: parts.store,
                hotkeys: parts.hotkeys,
                hotkey_rebind: Mutex::new(()),
                windows: parts.windows,
                undo: Mutex::new(UndoService::new()),
                logger: parts.logger,
                emitter: parts.emitter,
                handle_emitter: parts.handle_emitter,
                dispatcher: parts.dispatcher,
                #[cfg(windows)]
                auto_fit: Arc::new(auto_fit::AutoFitState::with_observation_slot(
                    parts.observation_slot,
                )),
                #[cfg(not(windows))]
                auto_fit: Arc::new(auto_fit::AutoFitState::new()),
                tray_state: Mutex::new(tray_bridge::TrayState::default()),
                demo_worker: Mutex::new(None),
                started: Mutex::new(false),
                shutdown_done: Mutex::new(false),
            }),
        }
    }

    /// Tauri 句柄就绪后注入事件发射器（setup 阶段调用一次）。
    pub fn set_app_handle(&self, handle: tauri::AppHandle<tauri::Wry>) {
        if let Some(emitter) = &self.inner.handle_emitter {
            emitter.set_handle(handle);
        }
    }

    pub(crate) fn lock_undo(&self) -> MutexGuard<'_, UndoService<B::Identity, B::Snapshot>> {
        match self.inner.undo.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// 启动注册：读已保存表，只注册当前模式的活跃子集（幂等）。
    pub fn start(&self) -> Result<(), IpcError> {
        {
            let mut started = match self.inner.started.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if *started {
                return Ok(());
            }
            *started = true;
        }
        self.register_startup_hotkeys()
    }

    /// 优雅退出：停演示线程并 join、注销全部热键、关闭存储（幂等）。
    pub fn shutdown(&self) {
        {
            let mut done = match self.inner.shutdown_done.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            if *done {
                return;
            }
            *done = true;
        }
        self.stop_auto_fit_local();
        self.inner.dispatcher.stop();
        let worker = self
            .inner
            .demo_worker
            .lock()
            .map(|mut slot| slot.take())
            .ok()
            .flatten();
        if let Some(handle) = worker {
            let _ = handle.join();
        }
        self.inner.hotkeys.shutdown();
        self.inner.store.close();
        self.inner.logger.log("runtime shutdown complete");
    }

    /// 读取落盘设置并转契约形状。
    pub fn get_settings_ipc(&self) -> Result<GetSettingsResponse, IpcError> {
        let settings = self
            .inner
            .store
            .get_settings()
            .map_err(|error| self.settings_failed("get_settings", &error))?;
        Ok(GetSettingsResponse {
            settings: store_settings_to_ipc(settings),
        })
    }

    /// 整份写入设置并回读落盘值。
    pub fn set_settings_ipc(
        &self,
        request: &SetSettingsRequest,
    ) -> Result<SetSettingsResponse, IpcError> {
        let readback = self
            .inner
            .store
            .set_settings(ipc_settings_to_store(request.settings))
            .map_err(|error| self.settings_failed("set_settings", &error))?;
        Ok(SetSettingsResponse {
            settings: store_settings_to_ipc(readback),
        })
    }

    fn settings_failed(&self, context: &str, error: &StoreError) -> IpcError {
        log_store_error(&*self.inner.logger, context, error);
        IpcError::internal()
    }
}

/// 生产装配的运行时类型别名（命令层 `State` 与工厂共用）。
#[cfg(windows)]
pub type ProductionWindowBackend = win32_backend::Win32WindowBackend;
#[cfg(not(windows))]
pub type ProductionWindowBackend = UnsupportedWindowBackend;

/// 生产运行时：真实窗口后端（Windows）或不支持平台占位后端。
pub type ProductionRuntime = AppRuntime<ProductionWindowBackend, RealStore>;

/// 非 Windows 占位窗口后端：所有动窗路径 Fail-Closed（本产品仅支持 Windows）。
#[cfg(not(windows))]
pub struct UnsupportedWindowBackend;

#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsupportedSnapshot {
    pub key: u64,
}

#[cfg(not(windows))]
impl demo_actions::WindowBackend for UnsupportedWindowBackend {
    type Identity = u64;
    type Snapshot = UnsupportedSnapshot;

    fn is_pm_v2(&self) -> bool {
        false
    }
    fn snapshot_foreground(&self) -> demo_actions::ForegroundRt<Self::Snapshot> {
        demo_actions::ForegroundRt::NoForeground
    }
    fn identity_of(&self, snapshot: &Self::Snapshot) -> Self::Identity {
        snapshot.key
    }
    fn snapshot_info(&self, _snapshot: &Self::Snapshot) -> demo_actions::SnapshotInfo {
        demo_actions::SnapshotInfo {
            pre_visible: None,
            show_cmd: 0,
        }
    }
    fn check_privacy(
        &self,
        _snapshot: &Self::Snapshot,
        _local_only: &[String],
    ) -> demo_actions::PrivacyRt {
        demo_actions::PrivacyRt::RefusedUnverifiable {
            reason_code: "unsupported_platform".to_owned(),
        }
    }
    fn check_elevation(&self, _snapshot: &Self::Snapshot) -> demo_actions::ElevationRt {
        demo_actions::ElevationRt::Blocked {
            reason_code: "unsupported_platform".to_owned(),
        }
    }
    fn work_area(
        &self,
        _snapshot: &Self::Snapshot,
    ) -> Result<wm_core::frame_geometry::Rect, String> {
        Err("unsupported_platform".to_owned())
    }
    fn write_snapshot(
        &self,
        _snapshot: &Self::Snapshot,
        _target: wm_core::frame_geometry::Rect,
    ) -> demo_actions::WriteSummary {
        demo_actions::WriteSummary {
            counts_as_affected: false,
            outcome_kind: "unsupported".to_owned(),
            reason_code: "unsupported_platform".to_owned(),
            actual: None,
        }
    }
    fn restore_snapshot(&self, _snapshot: &Self::Snapshot) -> demo_actions::RestoreSummary {
        demo_actions::RestoreSummary {
            succeeded: false,
            reason_code: "unsupported_platform".to_owned(),
        }
    }
}

/// 错误码映射（只进匿名日志）：按变体而非文案。
pub fn ipc_error_code(error: &IpcError) -> &'static str {
    match error {
        IpcError::NotImplemented { .. } => "not_implemented",
        IpcError::IncompatibleContract { .. } => "incompatible_contract",
        IpcError::InvalidArgument { .. } => "invalid_argument",
        IpcError::WindowNotFound { .. } => "window_not_found",
        IpcError::Busy { .. } => "busy",
        IpcError::UndoEmpty { .. } => "undo_empty",
        IpcError::HotkeyInvalidChord { .. } => "hotkey_invalid_chord",
        IpcError::HotkeyTargetDuplicates { .. } => "hotkey_target_duplicates",
        IpcError::HotkeyTargetReserved { .. } => "hotkey_target_reserved",
        IpcError::Internal { .. } => "internal",
    }
}

/// 存储失败的匿名日志（只记操作与类别码，不带底层文本）。
pub(crate) fn log_store_error(logger: &dyn RuntimeLogger, context: &str, error: &StoreError) {
    logger.log(&format!(
        "store operation failed context={context} error={}",
        store_error_kind(error)
    ));
}

/// 存储错误类别码（与 `hotkey_apply` 的落盘日志共用口径）。
pub(crate) fn store_error_kind(error: &StoreError) -> &'static str {
    match error {
        StoreError::UnsupportedSchemaVersion { .. } => "unsupported_schema_version",
        StoreError::CorruptData { .. } => "corrupt_data",
        StoreError::HotkeyNotPersistent { .. } => "hotkey_not_persistent",
        StoreError::HotkeyConflict { .. } => "hotkey_conflict",
        StoreError::HotkeyReserved { .. } => "hotkey_reserved",
        StoreError::Sqlite(_) => "sqlite",
        StoreError::Io(_) => "io",
    }
}

fn store_settings_to_ipc(settings: wm_store::AppSettings) -> IpcSettings {
    IpcSettings {
        window_background: match settings.window_background {
            wm_store::WindowBackground::Mica => IpcWindowBackground::Mica,
            wm_store::WindowBackground::MicaAlt => IpcWindowBackground::MicaAlt,
            wm_store::WindowBackground::Acrylic => IpcWindowBackground::Acrylic,
            wm_store::WindowBackground::Solid => IpcWindowBackground::Solid,
        },
        motion_level: match settings.motion_level {
            wm_store::MotionLevel::Off => IpcMotionLevel::Off,
            wm_store::MotionLevel::Reduced => IpcMotionLevel::Reduced,
            wm_store::MotionLevel::Full => IpcMotionLevel::Full,
        },
    }
}

fn ipc_settings_to_store(settings: IpcSettings) -> wm_store::AppSettings {
    wm_store::AppSettings {
        window_background: match settings.window_background {
            IpcWindowBackground::Mica => wm_store::WindowBackground::Mica,
            IpcWindowBackground::MicaAlt => wm_store::WindowBackground::MicaAlt,
            IpcWindowBackground::Acrylic => wm_store::WindowBackground::Acrylic,
            IpcWindowBackground::Solid => wm_store::WindowBackground::Solid,
        },
        motion_level: match settings.motion_level {
            IpcMotionLevel::Off => wm_store::MotionLevel::Off,
            IpcMotionLevel::Reduced => wm_store::MotionLevel::Reduced,
            IpcMotionLevel::Full => wm_store::MotionLevel::Full,
        },
    }
}
