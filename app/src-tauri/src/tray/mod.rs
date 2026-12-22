//! Tauri 托盘接线（任务 84c）：动态菜单、暂停图标与防重入退出收敛。
//!
//! 线程安全红线（延续 73/74 约定）：Tauri 的 `TrayIcon` 克隆会克隆
//! 内层 `Rc<RefCell<…>>`（非原子引用计数），后台线程绝不持有、查找、
//! clone 或 drop `TrayIcon`。因此 `tray_by_id`、`set_menu`、
//! `set_tooltip`、`set_icon`、`remove_tray_by_id` 只许在主线程执行：
//! 初始化在 setup/RunEvent 回调内，刷新经 `run_on_main_thread` 投递。
//! 后台线程只投递刷新请求，不持有原生图标；主线程执行时才读取状态。

pub mod icon;
mod menu_plan;

pub(crate) use menu_plan::{build_tray_menu, tray_tooltip};
pub use menu_plan::{LABEL_AUTO_FIT, MENU_ID_AUTO_FIT};

#[cfg(test)]
mod tests;

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tauri::tray::TrayIconBuilder;
use wm_core::tray::{
    build_tray_presentation, ExitCoordinator, ExitDecision, ExitTrigger, TrayIconKind,
    TrayMenuAction, TrayPresentation,
};

use crate::runtime::{spawn_shutdown_task, ProductionRuntime, ShutdownReceipt, ShutdownSpawn};

pub use icon::TrayIcons;

/// 托盘图标 id：后台确认只按这个静态 id 在主线程查图标，不持有图标本身。
/// 库根拆分后入口在另一 crate 退出清理时按 id 移除，故公开可见。
pub const TRAY_ID: &str = "adaptive-wm";

const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);
const EXIT_LOG_BUDGET: Duration = Duration::from_millis(40);

/// 首次触发的驱动钩子，接收锁定的退出码、计时起点和请求日志。
type ExitHook = Box<dyn Fn(i32, Instant, String, Arc<ExitProgress>) + Send + Sync>;
/// 退出日志钩子：生产写本机日志文件，单测注入内存记录避免碰真实文件。
type ExitLogHook = Arc<dyn Fn(&str) + Send + Sync>;

/// 防重入退出收敛的驱动包装（收敛判定在 `wm_core::tray::ExitCoordinator`）。
///
/// 托盘菜单退出、注册确认超时与初始化失败三路并发到达时，只允许
/// 首次触发记录日志并执行退出；后续重入直接返回，绝不重复退出，
/// 也绝不把用户主动退出的退出码 0 篡改成失败路径的 1。
pub struct ExitGate {
    coordinator: Arc<Mutex<ExitCoordinator>>,
    progress: Arc<ExitProgress>,
    close_admission: Box<dyn Fn() + Send + Sync>,
    start: ExitHook,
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

    /// 异步运行清理和退出等待。底层清理凭据仍由运行时提供。
    pub(crate) fn for_runtime<
        B: crate::runtime::demo_actions::WindowBackend + 'static,
        S: crate::runtime::StorePort + 'static,
    >(
        runtime: crate::runtime::AppRuntime<B, S>,
        exit: impl Fn(i32) + Send + Sync + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self::for_runtime_with_spawn(runtime, exit, log, spawn_shutdown_task)
    }

    pub(crate) fn for_runtime_with_spawn<
        B: crate::runtime::demo_actions::WindowBackend + 'static,
        S: crate::runtime::StorePort + 'static,
    >(
        runtime: crate::runtime::AppRuntime<B, S>,
        exit: impl Fn(i32) + Send + Sync + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
        spawn: ShutdownSpawn,
    ) -> Self {
        let exit = Arc::new(exit);
        let log: ExitLogHook = Arc::new(log);
        let admission = runtime.clone();
        Self::with_hooks(
            move || admission.close_shutdown_admission(),
            move |code, started_at, request_log, progress| {
                let attempt = ExitAttempt {
                    deadline: started_at + SHUTDOWN_BUDGET,
                    progress,
                    log: log.clone(),
                    spawn,
                };
                attempt.start_watch();
                let (written, request_receipt) = mpsc::channel();
                let finish = exit.clone();
                let drain = attempt.clone();
                if runtime
                    .try_request_shutdown(spawn, move |receipt| {
                        drain.finish(receipt, request_receipt, || finish(code));
                    })
                    .is_err()
                {
                    attempt.record_failure("drain_start_failed");
                }
                let _ = attempt.write_log(request_log, Some(written));
            },
        )
    }

    /// 准入钩子在协调器锁内执行，必须立即返回。
    fn with_hooks(
        close_admission: impl Fn() + Send + Sync + 'static,
        start: impl Fn(i32, Instant, String, Arc<ExitProgress>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            coordinator: Arc::new(Mutex::new(ExitCoordinator::new())),
            progress: Arc::new(ExitProgress::default()),
            close_admission: Box::new(close_admission),
            start: Box::new(start),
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
        let started_at = Instant::now();
        let mut coordinator = self.lock_coordinator();
        let decision = coordinator.request_exit(trigger);
        if let ExitDecision::BeginExit { exit_code } = decision {
            // 首次判定一并关闭写入准入，计时、清理和日志都在锁外启动。
            (self.close_admission)();
            drop(coordinator);
            (self.start)(
                exit_code,
                started_at,
                format!("{} exit_code={exit_code}", exit_log_message(trigger)),
                self.progress.clone(),
            );
        }
        decision
    }

    /// 是否已进入退出流程（注册确认线程轮询时优先检查，避免误报超时）。
    pub fn is_exiting(&self) -> bool {
        self.lock_coordinator().is_exiting()
    }
}

#[derive(Default)]
struct ExitState {
    drained_at: Option<Instant>,
    deadline_reported_at: Option<Instant>,
    deadline_log: Option<DeadlineLog>,
    first_failure: Option<(&'static str, Instant)>,
}

enum DeadlineLog {
    Submitted(Option<Receiver<()>>),
    StartFailed,
    Acknowledged,
    Unacknowledged,
}

impl ExitState {
    fn record_deadline(&mut self, deadline: Instant, now: Instant) -> bool {
        if now < deadline
            || self.deadline_reported_at.is_some()
            || self.drained_at.is_some_and(|at| at < deadline)
        {
            return false;
        }
        self.deadline_reported_at = Some(now);
        true
    }
}

#[derive(Default)]
struct ExitProgress {
    state: Mutex<ExitState>,
    changed: Condvar,
}

#[derive(Clone)]
struct ExitAttempt {
    deadline: Instant,
    progress: Arc<ExitProgress>,
    log: ExitLogHook,
    spawn: ShutdownSpawn,
}

impl ExitAttempt {
    fn start_watch(&self) {
        let attempt = self.clone();
        if (self.spawn)("exit-deadline", Box::new(move || attempt.watch())).is_err() {
            self.record_failure("monitor_start_failed");
        }
    }

    fn watch(&self) {
        let state = self
            .progress
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (mut state, _) = self
            .progress
            .changed
            .wait_timeout_while(
                state,
                self.deadline.saturating_duration_since(Instant::now()),
                |state| state.drained_at.is_none(),
            )
            .unwrap_or_else(|e| e.into_inner());
        self.submit_deadline_log(&mut state, Instant::now());
    }

    fn finish(&self, receipt: ShutdownReceipt, request_log: Receiver<()>, exit: impl FnOnce()) {
        let Ok(drain_log) = receipt else {
            self.record_failure("drain_failed");
            return;
        };
        let deadline_log = {
            let mut state = self
                .progress
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            state.drained_at = Some(now);
            self.submit_deadline_log(&mut state, now);
            self.progress.changed.notify_one();
            match state.deadline_log.as_mut() {
                Some(DeadlineLog::Submitted(receipt)) => receipt.take(),
                _ => None,
            }
        };
        // 只有 drain 的返回能驱动退出。截止日志优先，所有收据合用一次等待。
        if let Some(acknowledged) =
            wait_for_exit_logs(self.deadline, deadline_log, request_log, drain_log)
        {
            let mut state = self
                .progress
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.deadline_log = Some(if acknowledged {
                DeadlineLog::Acknowledged
            } else {
                DeadlineLog::Unacknowledged
            });
        }
        exit();
    }

    fn submit_deadline_log(&self, state: &mut ExitState, now: Instant) {
        if !state.record_deadline(self.deadline, now) {
            return;
        }
        // 记账、启动投递和保存收据共用状态锁。实际日志写入及收据等待在锁外。
        let (written, receipt) = mpsc::channel();
        state.deadline_log = Some(
            match self.write_log(
                "runtime shutdown outcome=unconfirmed reason=deadline".to_owned(),
                Some(written),
            ) {
                Ok(()) => DeadlineLog::Submitted(Some(receipt)),
                Err(_) => DeadlineLog::StartFailed,
            },
        );
    }

    fn record_failure(&self, reason: &'static str) {
        {
            let mut state = self
                .progress
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.first_failure.get_or_insert((reason, Instant::now()));
        }
        self.log_unconfirmed(reason);
    }

    fn log_unconfirmed(&self, reason: &str) {
        let _ = self.write_log(
            format!("runtime shutdown outcome=unconfirmed reason={reason}"),
            None,
        );
    }

    fn write_log(&self, message: String, written: Option<Sender<()>>) -> std::io::Result<()> {
        let log = self.log.clone();
        (self.spawn)(
            "exit-log",
            Box::new(move || {
                log(&message);
                if let Some(written) = written {
                    let _ = written.send(());
                }
            }),
        )
    }
}

fn wait_for_exit_logs(
    deadline: Instant,
    deadline_log: Option<Receiver<()>>,
    request_log: Receiver<()>,
    drain_log: Option<Receiver<()>>,
) -> Option<bool> {
    let log_budget_end = Instant::now() + EXIT_LOG_BUDGET;
    // 截止已报告且 drain 已返回时，只给截止日志保留这次短等待。
    let deadline_acknowledged = deadline_log.map(|log| {
        log.recv_timeout(log_budget_end.saturating_duration_since(Instant::now()))
            .is_ok()
    });
    let log_deadline = deadline.min(log_budget_end);
    for log in [Some(request_log), drain_log].into_iter().flatten() {
        let _ = log.recv_timeout(log_deadline.saturating_duration_since(Instant::now()));
    }
    deadline_acknowledged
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
    retry_disable: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let menu = build_tray_menu(handle, presentation, auto_fit_checked, retry_disable)?;
    let tooltip = if retry_disable {
        "自动适配仅本次关闭，请在托盘菜单重试保存".to_owned()
    } else {
        tray_tooltip(presentation, auto_fit_checked)
    };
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

/// 任意线程只通知主线程刷新，执行时通过弱引用读最新状态。
/// 后台投递可能晚于主线程暂停操作，不能把旧快照重新画到菜单上。
pub fn register_tray_refresh_callback(
    runtime: &ProductionRuntime,
    handle: tauri::AppHandle<tauri::Wry>,
    icons: Arc<TrayIcons>,
) {
    runtime.set_deferred_tray_refresh(move |read| {
        let handle = handle.clone();
        let task_handle = handle.clone();
        let icons = icons.clone();
        let dispatched = handle.run_on_main_thread(move || {
            let Some(snapshot) = read() else {
                return;
            };
            let presentation = build_tray_presentation(snapshot.inputs);
            if let Err(error) = apply_tray_presentation(
                &task_handle,
                &presentation,
                &icons,
                snapshot.auto_fit_checked,
                snapshot.retry_disable,
            ) {
                crate::append_log(&format!("tray presentation refresh failed: {error}"));
            }
        });
        if dispatched.is_err() {
            crate::append_log("tray presentation refresh dispatch failed");
        }
    });
}

/// 托盘事件派发目标（纯映射）：id 字符串到动作的唯一判定点，单测直接锁定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayDispatch {
    /// 自动适配勾选切换（仅授权时菜单露面）。
    AutoFitToggle,
    RetryDisable,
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
    if event_id == menu_plan::MENU_ID_RETRY_DISABLE {
        return TrayDispatch::RetryDisable;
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
pub(crate) fn dispatch_tray_menu_event(
    runtime: &ProductionRuntime,
    gate: &ExitGate,
    event_id: &str,
) {
    match tray_dispatch_for_id(event_id) {
        TrayDispatch::AutoFitToggle => {
            // 写窗收尾可能正在等本线程托管提示，不能在此同步等待生命周期锁。
            runtime.request_auto_fit_toggle();
        }
        TrayDispatch::RetryDisable => runtime.request_disable_retry(),
        TrayDispatch::UndoLast => {
            runtime.request_tray_undo();
        }
        TrayDispatch::TogglePause => {
            // 恢复要等已准入的旧键迁移落库（可能遇数据库忙等），主线程只登记意图（#232）。
            runtime.request_pause_toggle();
        }
        TrayDispatch::OpenMain => {
            // 用户主动点击：本回调已在主线程，直接建窗（若不存在）并聚焦，
            // 与失败提示 open_main_for_undo 共用同一原生开窗核心；不走退出门。
            if runtime.can_open_main_now() {
                runtime.open_main_window_direct();
            }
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
    let menu = build_tray_menu(app.handle(), presentation, auto_fit_checked, false)?;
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
    apply_tray_presentation(app.handle(), presentation, &icons, auto_fit_checked, false)?;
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
    autostart: bool,
) {
    use tauri::Manager;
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
                    // 用户必须先能从托盘关闭适配。存储读取和启动观察都留在后台。
                    let runtime = app_handle.state::<ProductionRuntime>();
                    runtime.start_groups();
                    let welcome = runtime.begin_user_session(autostart);
                    let requested = runtime.finish_menu_setup();
                    if (welcome || requested) && !gate.is_exiting() {
                        runtime.open_main_window();
                    }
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
