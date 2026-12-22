//! 生产装配工厂：打开存储并幂等导入旧版、建热键运行时与事件发射器。
//!
//! 顺序要点：分发器必须先于热键运行时存在（回调捕获它），运行时内核
//! 随后复用同一分发器；Tauri 句柄就绪后由 `main` 注入发射器句柄。

use std::path::Path;
use std::sync::Arc;

use wm_store::{SettingsStore, StoreError};

use super::demo_actions::DemoDispatcher;
use super::hotkeys::HotkeyControl;
use super::logging::{AppHandleEmitter, FileRuntimeLogger, RuntimeLogger, UndoEventEmitter};
use super::{log_store_error, LaunchMode, ProductionRuntime, RealStore};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcceptanceWrite {
    Fit,
    Undo,
}

/// 仅由受限验收装配持有。回调只能拒绝观察和写入，不能改写参数或生产判定。
pub trait AcceptanceGuard: Send + Sync {
    #[cfg(windows)]
    fn confirm_other(&self, _: &wm_win::window_observation::AcceptanceInput<'_>) -> bool {
        false
    }

    #[cfg(windows)]
    fn admit(&self, event: &wm_win::window_observation::ObservationEvent) -> bool;

    #[cfg(windows)]
    fn before_position_attempt(
        &self,
        operation: AcceptanceWrite,
        identity: &wm_win::window_snapshot::WindowIdentity,
    ) -> bool;
}

/// 生产初始化失败：只携带类别码，绝不回传路径等敏感文本。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProductionInitError {
    StoreOpen,
    StoreImport,
    HotkeyRuntime,
}

impl ProductionInitError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::StoreOpen => "store_open_failed",
            Self::StoreImport => "store_import_failed",
            Self::HotkeyRuntime => "hotkey_runtime_failed",
        }
    }
}

impl std::fmt::Display for ProductionInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for ProductionInitError {}

/// 打开 `%LOCALAPPDATA%\AdaptiveWM\adaptive-wm.db` 并完成一次性只读导入。
fn open_and_import(
    local_app_data: &Path,
    logger: &dyn RuntimeLogger,
) -> Result<SettingsStore, ProductionInitError> {
    let mut store = SettingsStore::open(&wm_store::default_db_path(local_app_data)).map_err(
        |error: StoreError| {
            log_store_error(logger, "store_open", &error);
            ProductionInitError::StoreOpen
        },
    )?;
    let report = store
        .import_legacy_if_needed(&wm_store::legacy_dir(local_app_data))
        .map_err(|error: StoreError| {
            log_store_error(logger, "legacy_import", &error);
            ProductionInitError::StoreImport
        })?;
    logger.log(&format!(
        "legacy import settings_status={} imported={} warnings={} profiles_status={} imported={} warnings={}",
        report.settings_json.status.as_str(),
        report.settings_json.imported_count,
        report.settings_json.warning_count(),
        report.profiles_db.status.as_str(),
        report.profiles_db.imported_count,
        report.profiles_db.warning_count()
    ));
    Ok(store)
}

/// 创建生产运行时（尚未注册热键；由 `AppRuntime::start` 完成）。
pub fn create_production_runtime(
    mode: LaunchMode,
    local_app_data: &Path,
) -> Result<ProductionRuntime, ProductionInitError> {
    create_runtime_inner(mode, local_app_data, None, None)
}

/// 验收装配入口（#168 返修 P1-3）：与生产运行时完全同构，仅额外允许
/// 指定被观察进程（隔离示例传本进程 PID，`None` 为生产默认全进程）。
/// 示例经此驱动真实生产逻辑，绝不另建镜像状态机。
pub fn create_acceptance_runtime(
    local_app_data: &Path,
    watched_process_id: Option<u32>,
) -> Result<ProductionRuntime, ProductionInitError> {
    create_runtime_inner(LaunchMode::Normal, local_app_data, watched_process_id, None)
}

/// 专用验收始终限定到明确的靶窗进程，生产和原示例装配不会创建验收门。
#[cfg(windows)]
pub fn create_guarded_acceptance_runtime(
    local_app_data: &Path,
    process_id: u32,
    guard: Arc<dyn AcceptanceGuard>,
) -> Result<ProductionRuntime, ProductionInitError> {
    assert_ne!(process_id, 0, "验收必须指定靶窗进程");
    create_runtime_inner(
        LaunchMode::Normal,
        local_app_data,
        Some(process_id),
        Some(guard),
    )
}

fn create_runtime_inner(
    mode: LaunchMode,
    local_app_data: &Path,
    watched_process_id: Option<u32>,
    guard: Option<Arc<dyn AcceptanceGuard>>,
) -> Result<ProductionRuntime, ProductionInitError> {
    let runtime = assemble_runtime(mode, local_app_data, watched_process_id, guard.clone())?;
    #[cfg(windows)]
    runtime.bind_observer(
        Box::new(|config, sink| {
            wm_win::window_observation::WindowObservationRuntime::new(config, sink)
                .map(|observer| {
                    Box::new(observer) as Box<dyn super::auto_fit::AutoFitObservationHandle>
                })
                .map_err(|error| error.to_string())
        }),
        guard,
    );
    Ok(runtime)
}

/// 平台观察器由上层绑定；未装配时开关拒绝启用。
pub(super) fn assemble_runtime(
    mode: LaunchMode,
    local_app_data: &Path,
    watched_process_id: Option<u32>,
    _guard: Option<Arc<dyn AcceptanceGuard>>,
) -> Result<ProductionRuntime, ProductionInitError> {
    let logger: Arc<dyn RuntimeLogger> = Arc::new(FileRuntimeLogger::new(local_app_data));
    let store = Arc::new(RealStore::new(open_and_import(local_app_data, &*logger)?));
    let dispatcher = Arc::new(DemoDispatcher::new());
    let hotkeys = create_hotkey_control(mode, &dispatcher, logger.clone())?;
    let emitter_holder = Arc::new(AppHandleEmitter::new(logger.clone()));
    let emitter: Arc<dyn UndoEventEmitter> = emitter_holder.clone();
    // 观察槽先建后共享：窗口后端与自动适配状态共用同一槽（自写保护标记用）。
    #[cfg(windows)]
    let observation_slot: super::auto_fit::ObservationSlot = Arc::new(std::sync::Mutex::new(None));
    #[cfg(windows)]
    let windows = Arc::new(super::win32_backend::Win32WindowBackend::new(
        logger.clone(),
        observation_slot.clone(),
        _guard,
    ));
    #[cfg(not(windows))]
    let windows = Arc::new(super::ProductionWindowBackend);
    let runtime = ProductionRuntime::with_parts(super::RuntimeParts {
        mode,
        store,
        hotkeys,
        windows,
        logger: logger.clone(),
        emitter,
        dispatcher,
        handle_emitter: Some(emitter_holder),
        #[cfg(windows)]
        observation_slot: Some(observation_slot),
    });
    runtime.set_auto_fit_watched_pid(watched_process_id);
    // M3a 授权默认按本机环境一次置入（main 再以 --autostart 一票否决收紧）：
    // 未置 env=1 或验收演示模式恒未授权，开关与托盘自动适配项均不可见。
    runtime.set_auto_fit_authorized(
        super::auto_fit::auto_fit_dev_env_enabled() && mode == LaunchMode::Normal,
    );
    logger.log(&format!(
        "runtime created mode={} acceptance_demo={}",
        mode.as_str(),
        mode == LaunchMode::AcceptanceDemo
    ));
    Ok(runtime)
}

#[cfg(windows)]
fn create_hotkey_control(
    mode: LaunchMode,
    dispatcher: &Arc<DemoDispatcher>,
    logger: Arc<dyn RuntimeLogger>,
) -> Result<Arc<dyn HotkeyControl>, ProductionInitError> {
    // 普通启动零热键注册（IC-5）：不建 Win32 消息线程与 HWND_MESSAGE 窗口，
    // 省去常驻资源并避免无意义的热键线程初始化失败。
    if mode == LaunchMode::Normal {
        return Ok(Arc::new(super::hotkeys::NoopHotkeyControl::new()));
    }
    let callback_logger = logger.clone();
    let callback_dispatcher = dispatcher.clone();
    let callback: wm_win::hotkey::HotkeyEventCallback = Arc::new(move |action, _combo| {
        if !callback_dispatcher.request(&action) {
            callback_logger.log(&format!("demo hotkey dispatch failed action={action}"));
        }
    });
    let control = super::win32_backend::Win32HotkeyControl::new(logger, callback)
        .map_err(|_| ProductionInitError::HotkeyRuntime)?;
    Ok(Arc::new(control))
}

#[cfg(not(windows))]
fn create_hotkey_control(
    _mode: LaunchMode,
    _dispatcher: &Arc<DemoDispatcher>,
    _logger: Arc<dyn RuntimeLogger>,
) -> Result<Arc<dyn HotkeyControl>, ProductionInitError> {
    Ok(Arc::new(super::hotkeys::NoopHotkeyControl::new()))
}
