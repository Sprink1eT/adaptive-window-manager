//! Tauri 托盘接线（任务 84c）：动态菜单、暂停图标与防重入退出收敛。
//!
//! 线程安全红线（延续 73/74 约定）：Tauri 的 `TrayIcon` 克隆会克隆
//! 内层 `Rc<RefCell<…>>`（非原子引用计数），后台线程绝不持有、查找、
//! clone 或 drop `TrayIcon`。因此 `tray_by_id`、`set_menu`、
//! `set_tooltip`、`set_icon`、`remove_tray_by_id` 只许在主线程执行：
//! 初始化在 setup/RunEvent 回调内，刷新经 `run_on_main_thread` 投递。
//! 后台线程只持有 `AppHandle` 与输入快照片段，从类型上就碰不到图标。

pub mod icon;
mod menu_plan;

pub(crate) use menu_plan::{build_tray_menu, tray_tooltip};
pub use menu_plan::{LABEL_AUTO_FIT, MENU_ID_AUTO_FIT};

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use tauri::tray::TrayIconBuilder;
use wm_core::tray::{
    build_tray_presentation, ExitCoordinator, ExitDecision, ExitTrigger, TrayIconKind,
    TrayMenuAction, TrayPresentation,
};

use crate::runtime::tray_bridge::TrayRefreshSnapshot;
use crate::runtime::ProductionRuntime;

pub use icon::TrayIcons;

/// 托盘图标 id：后台确认只按这个静态 id 在主线程查图标，不持有图标本身。
/// 库根拆分后入口在另一 crate 退出清理时按 id 移除，故公开可见。
pub const TRAY_ID: &str = "adaptive-wm";

/// 默认退出钩子：首次触发时才执行真正的退出调用。
type ExitHook = Arc<dyn Fn(i32) + Send + Sync>;
/// 退出日志钩子：生产写本机日志文件，单测注入内存记录避免碰真实文件。
type ExitLogHook = Arc<dyn Fn(&str) + Send + Sync>;

/// 防重入退出收敛的驱动包装（收敛判定在 `wm_core::tray::ExitCoordinator`）。
///
/// 托盘菜单退出、注册确认超时与初始化失败三路并发到达时，只允许
/// 首次触发记录日志并执行退出；后续重入直接返回，绝不重复退出，
/// 也绝不把用户主动退出的退出码 0 篡改成失败路径的 1。
pub struct ExitGate {
    coordinator: Arc<Mutex<ExitCoordinator>>,
    close_admission: Box<dyn Fn() + Send + Sync>,
    exit: ExitHook,
    log: ExitLogHook,
}

impl ExitGate {
    /// 以真实 `AppHandle` 为退出执行体建立收敛门（主线程 setup 时调用）。
    pub fn from_app_handle(
        handle: tauri::AppHandle<tauri::Wry>,
        runtime: ProductionRuntime,
    ) -> Arc<Self> {
        Arc::new(Self::for_runtime(
            runtime,
            move |code| handle.exit(code),
            crate::append_log,
        ))
    }

    /// 只在运行时收尾完成后通知 Tauri 真正退出。测试替换最末端进程退出钩子。
    pub(crate) fn for_runtime<
        B: crate::runtime::demo_actions::WindowBackend + 'static,
        S: crate::runtime::StorePort + 'static,
    >(
        runtime: crate::runtime::AppRuntime<B, S>,
        exit: impl Fn(i32) + Send + Sync + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        let exit = Arc::new(exit);
        let admission = runtime.clone();
        Self::with_hooks(
            move || admission.close_shutdown_admission(),
            move |code| {
                let finish = exit.clone();
                runtime.request_shutdown(move || finish(code));
            },
            log,
        )
    }

    /// 准入钩子在协调器锁内执行，必须立即返回。
    pub(crate) fn with_hooks(
        close_admission: impl Fn() + Send + Sync + 'static,
        exit: impl Fn(i32) + Send + Sync + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            coordinator: Arc::new(Mutex::new(ExitCoordinator::new())),
            close_admission: Box::new(close_admission),
            exit: Arc::new(exit),
            log: Arc::new(log),
        }
    }

    fn lock_coordinator(&self) -> MutexGuard<'_, ExitCoordinator> {
        match self.coordinator.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// 请求退出：仅首次触发记日志并执行退出，返回被锁定的判定。
    pub fn request_exit(&self, trigger: ExitTrigger) -> ExitDecision {
        let mut coordinator = self.lock_coordinator();
        let decision = coordinator.request_exit(trigger);
        if let ExitDecision::BeginExit { exit_code } = decision {
            // 日志可能阻塞。锁定退出码后先关闭运行时的写入准入，再释放锁写日志。
            (self.close_admission)();
            drop(coordinator);
            (self.log)(&format!(
                "{} exit_code={exit_code}",
                exit_log_message(trigger)
            ));
            (self.exit)(exit_code);
        }
        decision
    }

    /// 是否已进入退出流程（注册确认线程轮询时优先检查，避免误报超时）。
    pub fn is_exiting(&self) -> bool {
        self.lock_coordinator().is_exiting()
    }
}

/// 各触发源的首次退出日志（只含触发类别与退出码，匿名可进日志）。
fn exit_log_message(trigger: ExitTrigger) -> &'static str {
    match trigger {
        ExitTrigger::TrayMenu => "exit requested via tray menu",
        ExitTrigger::TrayRegistrationTimeout => {
            "tray registration not confirmed within timeout; exiting"
        }
        ExitTrigger::TrayInitFailed => "tray init failed; exiting",
    }
}

/// 记录一行匿名呈现日志：只含动作 id 列表、图标态、暂停标志与自动适配维度。
fn log_tray_presentation(presentation: &TrayPresentation, auto_fit_checked: Option<bool>) {
    let ids = presentation
        .items
        .iter()
        .map(|item| item.action.id())
        .collect::<Vec<_>>()
        .join(",");
    let icon = match presentation.icon {
        TrayIconKind::Active => "active",
        TrayIconKind::Paused => "paused",
    };
    let auto_fit = match auto_fit_checked {
        Some(true) => "on",
        Some(false) => "off",
        None => "hidden",
    };
    crate::append_log(&format!(
        "tray presentation items={ids} icon={icon} paused={} auto_fit={auto_fit}",
        presentation.is_effectively_paused()
    ));
}

/// 在主线程应用一份托盘呈现（菜单 + tooltip + 图标），成功后记日志。
///
/// 本函数只许在主线程调用：`tray_by_id` 与三个 `set_*` 都在同一主
/// 线程作用域内完成，`TrayIcon` 临时副本随作用域在主线程析构。
pub fn apply_tray_presentation(
    handle: &tauri::AppHandle<tauri::Wry>,
    presentation: &TrayPresentation,
    icons: &TrayIcons,
    auto_fit_checked: Option<bool>,
) -> Result<(), Box<dyn std::error::Error>> {
    let menu = build_tray_menu(handle, presentation, auto_fit_checked)?;
    let tooltip = tray_tooltip(presentation, auto_fit_checked);
    {
        let tray = handle
            .tray_by_id(TRAY_ID)
            .ok_or("tray icon not found when applying presentation")?;
        tray.set_menu(Some(menu))?;
        tray.set_tooltip(Some(tooltip.as_str()))?;
        tray.set_icon(Some(icons.icon_for(presentation.icon)))?;
    }
    log_tray_presentation(presentation, auto_fit_checked);
    Ok(())
}

/// 注册托盘刷新回调：任意线程收到输入快照后都投递回主线程应用。
///
/// 回调只捕获 `AppHandle`、图标对与快照值，不捕获运行时本身，
/// 避免「运行时持回调、回调持运行时」的环，也避免后台线程碰图标。
pub fn register_tray_refresh_callback(
    runtime: &ProductionRuntime,
    handle: tauri::AppHandle<tauri::Wry>,
    icons: Arc<TrayIcons>,
) {
    runtime.set_tray_refresh_callback(Arc::new(move |snapshot: TrayRefreshSnapshot| {
        let handle = handle.clone();
        let task_handle = handle.clone();
        let icons = icons.clone();
        let dispatched = handle.run_on_main_thread(move || {
            let presentation = build_tray_presentation(snapshot.inputs);
            if let Err(error) = apply_tray_presentation(
                &task_handle,
                &presentation,
                &icons,
                snapshot.auto_fit_checked,
            ) {
                crate::append_log(&format!("tray presentation refresh failed: {error}"));
            }
        });
        if dispatched.is_err() {
            crate::append_log("tray presentation refresh dispatch failed");
        }
    }));
}

/// 托盘事件派发目标（纯映射）：id 字符串到动作的唯一判定点，单测直接锁定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayDispatch {
    /// 自动适配勾选切换（仅授权时菜单露面）。
    AutoFitToggle,
    /// 验收模式撤销上一步。
    UndoLast,
    /// 暂停/恢复切换。
    TogglePause,
    /// 打开适窗主窗口（主线程建窗并聚焦）。
    OpenMain,
    /// 退出（经退出收敛门）。
    Quit,
    /// 未知 id：忽略，绝不猜测默认动作。
    Ignore,
}

/// 由菜单事件 id 得到派发目标：自动适配项优先于 wm-core 动作表判定。
pub(crate) fn tray_dispatch_for_id(event_id: &str) -> TrayDispatch {
    if event_id == MENU_ID_AUTO_FIT {
        return TrayDispatch::AutoFitToggle;
    }
    match TrayMenuAction::from_id(event_id) {
        Some(TrayMenuAction::UndoLast) => TrayDispatch::UndoLast,
        Some(TrayMenuAction::TogglePause) => TrayDispatch::TogglePause,
        Some(TrayMenuAction::OpenMain) => TrayDispatch::OpenMain,
        Some(TrayMenuAction::Quit) => TrayDispatch::Quit,
        None => TrayDispatch::Ignore,
    }
}

/// 分发托盘菜单事件：按纯映射转发到运行时或退出收敛，未知 id 忽略。
fn dispatch_tray_menu_event(runtime: &ProductionRuntime, gate: &ExitGate, event_id: &str) {
    match tray_dispatch_for_id(event_id) {
        TrayDispatch::AutoFitToggle => {
            // 托盘切换即时启停（未授权在运行时方法内再拒一层，菜单本就不露面）。
            runtime.toggle_auto_fit_from_tray();
            runtime.refresh_tray();
        }
        TrayDispatch::UndoLast => {
            runtime.request_tray_undo();
        }
        TrayDispatch::TogglePause => {
            runtime.toggle_pause();
        }
        TrayDispatch::OpenMain => {
            // 用户主动点击：本回调已在主线程，直接建窗（若不存在）并聚焦，
            // 与失败提示 open_main_for_undo 共用同一原生开窗核心；不走退出门。
            runtime.open_main_window_direct();
        }
        TrayDispatch::Quit => {
            gate.request_exit(ExitTrigger::TrayMenu);
        }
        TrayDispatch::Ignore => {}
    }
}

/// 在主线程建立托盘图标与动态菜单，并立即应用一次初始呈现记日志。
/// 返回后不再交出图标句柄；注册确认见 `spawn_tray_registration_watcher`。
pub fn setup_tray(
    app: &tauri::App,
    runtime: ProductionRuntime,
    gate: Arc<ExitGate>,
    icons: Arc<TrayIcons>,
    presentation: &TrayPresentation,
    auto_fit_checked: Option<bool>,
) -> Result<(), Box<dyn std::error::Error>> {
    let menu = build_tray_menu(app.handle(), presentation, auto_fit_checked)?;
    TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(presentation.tooltip)
        // 图标复用打包嵌入的应用图标，经图标对保证与刷新时同一像素源。
        .icon(icons.active())
        // 左键不弹菜单：菜单只由右键打开（左键弹菜单易误解为点了就动窗）。
        .show_menu_on_left_click(false)
        .on_menu_event(move |_app, event| {
            dispatch_tray_menu_event(&runtime, &gate, event.id().as_ref());
        })
        .build(app)?;
    apply_tray_presentation(app.handle(), presentation, &icons, auto_fit_checked)?;
    Ok(())
}

/// 在主线程查一次托盘是否真实注册，只回传布尔状态。
///
/// 线程边界（同 73/74 约定）：源码核实 `TrayIcon` 克隆会克隆内层
/// `Rc<RefCell<…>>`，且其派发宏会先在调用线程 clone——若由后台
/// 线程持有/克隆/析构图标副本，可能与主线程的资源表清理交错成
/// 数据竞争。所以本函数把 `tray_by_id` 与 `rect()` 全部放进
/// `run_on_main_thread` 闭包，在主线程内执行（含临时副本析构），
/// 只把布尔结果经通道送回后台。等待用 `recv_timeout`，绝不无限等。
fn tray_registration_confirmed(app_handle: &tauri::AppHandle<tauri::Wry>) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let task_handle = app_handle.clone();
    let dispatched = app_handle.run_on_main_thread(move || {
        let registered = task_handle
            .tray_by_id(TRAY_ID)
            .map(|tray| matches!(tray.rect(), Ok(Some(_))))
            .unwrap_or(false);
        let _ = tx.send(registered);
    });
    dispatched.is_ok()
        && rx
            .recv_timeout(wm_core::TRAY_CONFIRM_INTERVAL)
            .unwrap_or(false)
}

/// 在后台短期确认托盘图标真实注册；确认前绝不记「就绪」。
///
/// 每轮轮询前后都先查退出收敛：用户已从菜单退出时立即跳出线程，
/// 不记误报超时、也不与手动退出的退出码 0 竞争 `exit(1)`。
/// 本函数只接收 `AppHandle` 与收敛门，从类型上禁止后台线程碰图标。
pub fn spawn_tray_registration_watcher(
    app_handle: tauri::AppHandle<tauri::Wry>,
    gate: Arc<ExitGate>,
) {
    std::thread::spawn(move || {
        let mut watch = wm_core::TrayRegistrationWatch::new(wm_core::TRAY_CONFIRM_TIMEOUT);
        let started = Instant::now();
        loop {
            if gate.is_exiting() {
                break;
            }
            std::thread::sleep(wm_core::TRAY_CONFIRM_INTERVAL);
            if gate.is_exiting() {
                break;
            }
            let registered = tray_registration_confirmed(&app_handle);
            if gate.is_exiting() {
                break;
            }
            match watch.observe(started.elapsed(), registered) {
                wm_core::TrayRegistrationState::Ready => {
                    crate::append_log("tray ready: registration confirmed");
                    break;
                }
                wm_core::TrayRegistrationState::Failed => {
                    gate.request_exit(ExitTrigger::TrayRegistrationTimeout);
                    break;
                }
                wm_core::TrayRegistrationState::Pending => {}
            }
        }
    });
}
