//! 后端协调器（任务 83c）：存储、热键、窗口后端与撤销服务的组合根。
//!
//! 普通启动不向系统注册任何热键；显式验收模式只注册 fit/undo 并在独立
//! 工作线程执行演示动窗。全部平台调用经注入的 trait 端口，Fake 后端可
//! 脱离 Win32 全路径单测；原子回滚、相位表与脱敏日志规则分别在
//! `hotkey_apply`/`undo_service`/`logging` 中收口。

pub mod auto_fit;
#[cfg(windows)]
pub mod auto_fit_observe;
pub mod auto_fit_toast;
pub mod auto_fit_toast_commands;
pub mod auto_fit_toast_hold;
pub mod auto_fit_toast_ipc;
mod auto_fit_toast_surface;
pub mod auto_fit_toast_sync;
pub mod demo_actions;
pub mod demo_dispatcher;
mod groups;
pub use groups::Availability as GroupAvailability;
pub mod hotkey_apply;
pub mod hotkeys;
pub mod logging;
pub mod probe_diag;
pub mod production;
pub mod store_port;
mod toast_timer;
pub mod toast_window;
pub mod tray_bridge;
pub use auto_fit_toast_ipc::launch_args_have_autostart;
pub use store_port::{RealStore, StorePort};
#[cfg(test)]
#[cfg(windows)]
mod tests;
pub mod undo_service;
#[cfg(not(windows))]
pub(crate) mod unsupported_backend;
#[cfg(windows)]
pub mod win32_backend;
pub mod window_ids;
use std::sync::{Arc, Mutex, MutexGuard};
#[cfg(not(windows))]
pub use unsupported_backend::{UnsupportedSnapshot, UnsupportedWindowBackend};

use wm_store::StoreError;

use crate::ipc::error::IpcError;
use crate::ipc::types::{
    AutoFitOnboarding as IpcAutoFitOnboarding, GetSettingsResponse, MotionLevel as IpcMotionLevel,
    SetSettingsRequest, SetSettingsResponse, Settings as IpcSettings,
    WindowBackground as IpcWindowBackground,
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
    toast_timer: toast_timer::ToastTimer,
    tray_state: Mutex<tray_bridge::TrayState>, // 暂停标志与刷新回调同锁（见 tray_bridge）
    demo_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    started: Mutex<bool>,
    restore_inflight: Mutex<()>,
    write_cutoffs: Mutex<auto_fit::manual::WriteCutoffs<B::Identity>>,
    groups: groups::Service,
    shutdown_requested: std::sync::atomic::AtomicBool,
    shutdown_complete: std::sync::OnceLock<()>,
}

/// 后端协调器（Tauri 状态）：克隆只复制 `Arc` 内核，一切状态在同一内核内。
pub struct AppRuntime<B: WindowBackend, S: StorePort> {
    inner: Arc<AppRuntimeInner<B, S>>,
}

pub(crate) type ShutdownSpawn = fn(&'static str, Box<dyn FnOnce() + Send>) -> std::io::Result<()>;
pub(crate) type ShutdownReceipt = std::thread::Result<Option<std::sync::mpsc::Receiver<()>>>;

pub(crate) fn spawn_shutdown_task(
    name: &'static str,
    task: Box<dyn FnOnce() + Send>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(task)?;
    Ok(())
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
                toast_timer: toast_timer::ToastTimer::default(),
                tray_state: Mutex::new(tray_bridge::TrayState::default()),
                demo_worker: Mutex::new(None),
                started: Mutex::new(false),
                restore_inflight: Mutex::new(()),
                write_cutoffs: Mutex::new(auto_fit::manual::WriteCutoffs::new()),
                groups: groups::Service::default(),
                shutdown_requested: std::sync::atomic::AtomicBool::new(false),
                shutdown_complete: std::sync::OnceLock::new(),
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

    pub(crate) fn shutting_down(&self) -> bool {
        self.inner
            .shutdown_requested
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn shutdown_complete(&self) -> bool {
        self.inner.shutdown_complete.get().is_some()
    }

    /// 只关闭运行时准入，可在退出协调器锁内调用；清理仍由原调用方负责。
    pub(crate) fn close_shutdown_admission(&self) {
        self.inner
            .shutdown_requested
            .store(true, std::sync::atomic::Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn request_shutdown(&self, finish: impl FnOnce() + Send + 'static)
    where
        B: 'static,
        S: 'static,
    {
        self.try_request_shutdown(spawn_shutdown_task, move |receipt| {
            receipt.expect("Fake 清理应返回");
            finish();
        })
        .expect("Fake 清理线程应启动");
    }

    /// 立刻封住新写入。清理启动失败或 panic 都由退出协调层区分。
    pub(crate) fn try_request_shutdown(
        &self,
        spawn: ShutdownSpawn,
        finish: impl FnOnce(ShutdownReceipt) + Send + 'static,
    ) -> std::io::Result<()>
    where
        B: 'static,
        S: 'static,
    {
        self.close_shutdown_admission();
        let runtime = self.clone();
        spawn(
            "runtime-shutdown",
            Box::new(move || {
                finish(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                    || runtime.shutdown_with_log_receipt(spawn),
                )));
            }),
        )
    }

    /// 同步调用者也必须等清理真正完成，不能把已请求当作已完成。
    pub fn shutdown(&self) {
        let _ = self.shutdown_with_log_receipt(spawn_shutdown_task);
    }

    fn shutdown_with_log_receipt(
        &self,
        spawn: ShutdownSpawn,
    ) -> Option<std::sync::mpsc::Receiver<()>> {
        self.close_shutdown_admission();
        let mut drained_here = false;
        self.inner.shutdown_complete.get_or_init(|| {
            self.drain_runtime();
            drained_here = true;
        });
        if !drained_here {
            return None;
        }
        // 日志文件阻塞时也须能回报 drain 已返回，且只投递一次日志。
        let log = self.inner.logger.clone();
        let (written, receipt) = std::sync::mpsc::channel();
        spawn(
            "shutdown-log",
            Box::new(move || {
                log.log("runtime shutdown drain returned");
                let _ = written.send(());
            }),
        )
        .ok()?;
        Some(receipt)
    }

    fn drain_runtime(&self) {
        self.stop_tray_toggles();
        // 让已准入的重绑完成落盘或回滚，再退出消息泵和关闭存储。
        drop(
            self.inner
                .hotkey_rebind
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        // 恢复可能由命令线程执行，不能只靠 join 自动适配线程覆盖它。
        // 已请求退出后不再准入新恢复，等当前恢复确认后立即放锁，再退订、join。
        drop(
            self.inner
                .restore_inflight
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        {
            let _guard = self
                .inner
                .auto_fit
                .lifecycle
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.change_auto_fit_locked(false);
        }
        self.inner.toast_timer.stop();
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
        self.inner.groups.join();
        self.inner.hotkeys.shutdown();
        self.inner.store.close();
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

    /// 只在普通交互启动时恢复已确认的选择。返回 true 才需要打开介绍页。
    pub(crate) fn begin_user_session(&self, autostart: bool) -> bool {
        if autostart || self.inner.mode != LaunchMode::Normal || self.auto_fit_authorized() {
            return false;
        }
        let state = &self.inner.auto_fit;
        let guard = state.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        if self.shutting_down() || state.user_session.set(()).is_err() {
            return false;
        }
        let Ok(response) = self.get_settings_ipc() else {
            // 读取暂时失败时由介绍页显示重试，不声称已经确认过。
            return true;
        };
        let choice = response.settings.auto_fit_onboarding;
        if choice == IpcAutoFitOnboarding::Unseen {
            return true;
        }
        *state.authorized.lock().unwrap_or_else(|e| e.into_inner()) = true;
        if choice == IpcAutoFitOnboarding::Enabled && !self.change_auto_fit_locked(true) {
            self.inner.logger.log("auto_fit startup unavailable");
        }
        drop(guard);
        self.refresh_user_switch();
        false
    }

    /// 启动读取失败后，主窗重试若发现已有选择，只恢复托盘入口。查询不能启动观察。
    pub(crate) fn read_main_settings(&self) -> Result<GetSettingsResponse, IpcError> {
        let state = &self.inner.auto_fit;
        let guard = state.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        let saved = self.get_settings_ipc()?;
        if !self.shutting_down()
            && state.user_session.get().is_some()
            && !self.auto_fit_authorized()
            && saved.settings.auto_fit_onboarding != IpcAutoFitOnboarding::Unseen
        {
            *state.authorized.lock().unwrap_or_else(|e| e.into_inner()) = true;
            drop(guard);
            self.refresh_user_switch();
        }
        Ok(saved)
    }

    /// UI 只能首次确认。后续更改走原生托盘，迟到的初始化响应不能覆盖更新的选择。
    pub fn set_settings_ipc(
        &self,
        request: &SetSettingsRequest,
    ) -> Result<SetSettingsResponse, IpcError> {
        let state = &self.inner.auto_fit;
        let guard = state.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        if self.shutting_down() {
            return Err(IpcError::busy("shutting_down"));
        }
        let previous = self.get_settings_ipc()?.settings.auto_fit_onboarding;
        let choice = request.settings.auto_fit_onboarding;
        if previous == choice {
            return self.save_settings(request.settings);
        }
        if previous != IpcAutoFitOnboarding::Unseen || state.user_session.get().is_none() {
            return Err(IpcError::invalid_argument(
                "autoFitOnboarding",
                "invalid_transition",
            ));
        }
        *state.authorized.lock().unwrap_or_else(|e| e.into_inner()) = true;
        let result = self.save_user_switch_locked(request.settings);
        if result.is_err() {
            *state.authorized.lock().unwrap_or_else(|e| e.into_inner()) = false;
        }
        drop(guard);
        self.refresh_user_switch();
        result
    }

    fn refresh_user_switch(&self) {
        // 保持关闭也使托盘入口首次可用，快照可能没有变。
        if !self.shutting_down() && !self.sync_auto_fit_switch_state() {
            self.refresh_tray();
        }
    }

    fn save_settings(&self, settings: IpcSettings) -> Result<SetSettingsResponse, IpcError> {
        let readback = self
            .inner
            .store
            .set_settings(ipc_settings_to_store(settings))
            .map_err(|error| self.settings_failed("set_settings", &error))?;
        Ok(SetSettingsResponse {
            settings: store_settings_to_ipc(readback),
        })
    }

    /// 与观察分发共用 lifecycle。安装失败不写偏好，落盘失败则在放行任何事件前退订。
    fn save_user_switch_locked(
        &self,
        settings: IpcSettings,
    ) -> Result<SetSettingsResponse, IpcError> {
        let enable = settings.auto_fit_onboarding == IpcAutoFitOnboarding::Enabled;
        if enable && !self.change_auto_fit_locked(true) {
            return Err(IpcError::internal());
        }
        // 用户关停时即使磁盘暂时不可写，也先停止本次会话的观察。
        if !enable {
            self.change_auto_fit_locked(false);
        }
        let result = self.save_settings(settings);
        if enable && result.is_err() {
            self.change_auto_fit_locked(false);
        }
        result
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
        auto_fit_onboarding: match settings.auto_fit_onboarding {
            wm_store::AutoFitOnboarding::Unseen => IpcAutoFitOnboarding::Unseen,
            wm_store::AutoFitOnboarding::KeptOff => IpcAutoFitOnboarding::KeptOff,
            wm_store::AutoFitOnboarding::Enabled => IpcAutoFitOnboarding::Enabled,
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
        auto_fit_onboarding: match settings.auto_fit_onboarding {
            IpcAutoFitOnboarding::Unseen => wm_store::AutoFitOnboarding::Unseen,
            IpcAutoFitOnboarding::KeptOff => wm_store::AutoFitOnboarding::KeptOff,
            IpcAutoFitOnboarding::Enabled => wm_store::AutoFitOnboarding::Enabled,
        },
    }
}
