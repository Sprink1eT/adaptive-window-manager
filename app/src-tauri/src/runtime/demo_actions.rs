//! 演示动作与窗口后端抽象（任务 83c 显式验收模式）。
//!
//! `fit`/`undo` 只在验收模式注册、且由独立工作线程执行：Win32 调用期间
//! 不持有运行时锁，锁内只做撤销状态机的短步进。隐私或提权无法确认、
//! 无前台窗口、前台是自身进程时一律 Fail-Closed 跳过，绝不入撤销栈。

use std::sync::{MutexGuard, TryLockError};
use wm_core::frame_geometry::Rect;

use crate::ipc::error::IpcError;
use crate::ipc::types::{UndoPhase, UndoState};

use super::logging::{emit_undo_state_validated, format_rect, sanitize_code};
use super::{ipc_error_code, AppRuntime, StorePort};

/// 前台快照结论（真实实现见 `win32_backend`，测试用 Fake）。
pub enum ForegroundRt<S> {
    Captured(S),
    NoForeground,
    SelfProcess,
    Error(String),
}

/// 隐私结论：无法确认与命中名单都拒绝动窗，只是日志码不同。
pub enum PrivacyRt {
    Allowed,
    SkippedPrivacyApp,
    RefusedUnverifiable { reason_code: String },
}

/// 提权结论：只有确认 `Writable` 才放行。
pub enum ElevationRt {
    Writable,
    Blocked { reason_code: String },
}

/// 写前快照的日志字段（可见框 + `showCmd`，不含标题/句柄）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotInfo {
    pub pre_visible: Option<Rect>,
    pub show_cmd: u32,
}

/// 一次写入的摘要：计数决定是否入撤销栈，码与种类只进匿名日志。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteSummary {
    pub counts_as_affected: bool,
    pub outcome_kind: String,
    pub reason_code: String,
    pub actual: Option<Rect>,
}

/// 一次恢复的摘要：成败与真实原因码决定进重试相位还是确认成功。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreSummary {
    pub succeeded: bool,
    pub reason_code: String,
}

/// 显示器只读信息（自动适配写前复核用）：不透明键 + 工作区 + DPI。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorRt {
    pub monitor_key: String,
    pub work_area: Rect,
    pub dpi: Option<i32>,
}

/// 桌面窗口只读快照（001-A 首次摆放预计算与写前复核用，不含标题/路径）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopWindowRt<I> {
    pub identity: I,
    pub monitor_key: String,
    pub work_area: Rect,
    pub visible_frame: Rect,
    pub display_state: wm_core::auto_fit_policy::DisplayState,
}

/// 写前探针失败载体（#168 L2）：定义在 `probe_diag`，此处转发与通过材料并列。
pub use super::probe_diag::{AutoFitInteractionDiag, AutoFitProbeError};

/// 写前门禁探针通过材料（#168）：上层据此组装完整门禁快照复核。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoFitProbeRt {
    pub app_id: wm_core::auto_fit_policy::AppId,
    pub app_key_text: Option<String>,
    pub rect: Option<Rect>,
    pub display_state: wm_core::auto_fit_policy::DisplayState,
}

/// 窗口平台面（trait-object 安全的前提下由泛型后端实现，Fake 可替换）。
pub trait WindowBackend: Send + Sync {
    type Identity: Clone + Eq + Send + Sync;
    type Snapshot: Clone + Send + Sync;

    fn is_pm_v2(&self) -> bool;
    fn snapshot_foreground(&self) -> ForegroundRt<Self::Snapshot>;
    fn identity_of(&self, snapshot: &Self::Snapshot) -> Self::Identity;
    fn snapshot_info(&self, snapshot: &Self::Snapshot) -> SnapshotInfo;
    fn check_privacy(&self, snapshot: &Self::Snapshot, local_only: &[String]) -> PrivacyRt;
    fn check_elevation(&self, snapshot: &Self::Snapshot) -> ElevationRt;
    fn work_area(&self, snapshot: &Self::Snapshot) -> Result<Rect, String>;
    fn write_snapshot(&self, snapshot: &Self::Snapshot, target: Rect) -> WriteSummary;
    fn restore_snapshot(&self, snapshot: &Self::Snapshot) -> RestoreSummary;

    // 自动适配扩展面（#168）：默认全部失败关闭，生产后端覆盖真实实现，
    // 既有 Fake 替身无需改动即可继续编译运行演示路径。
    /// 按已核实身份现查快照；身份漂移返回 `None`。
    fn snapshot_by_identity(&self, _identity: &Self::Identity) -> Option<Self::Snapshot> {
        None
    }
    /// 写前全套门禁探针；未通过返回原因码与可选同次交互诊断。
    fn probe_auto_fit(
        &self,
        _identity: &Self::Identity,
        _local_only: &[String],
    ) -> Result<AutoFitProbeRt, AutoFitProbeError> {
        Err(AutoFitProbeError::unsupported())
    }
    /// 快照所属显示器信息；无法核实返回 `None`。
    fn monitor_of_snapshot(&self, _snapshot: &Self::Snapshot) -> Option<MonitorRt> {
        None
    }
    /// 快照是否来自可信 DWM 可见框且四边不可见边距非负（001-A 拒绝外框回退边界）。
    fn snapshot_has_trusted_dwm_frame(&self, _snapshot: &Self::Snapshot) -> bool {
        true
    }
    /// 全部在线显示器信息；无法枚举返回空表。
    fn enumerate_monitors(&self) -> Vec<MonitorRt> {
        Vec::new()
    }
    /// 只读枚举桌面独立普通/最大化窗口；非 PMv2 或任一窗口不可核实时返回 `None`。
    fn enumerate_desktop_windows(&self) -> Option<Vec<DesktopWindowRt<Self::Identity>>> {
        None
    }
    /// 不还原写入：非普通态直接拒绝，正常窗不激活设矩形。
    fn write_snapshot_no_restore(&self, _snapshot: &Self::Snapshot, _target: Rect) -> WriteSummary {
        WriteSummary {
            counts_as_affected: false,
            outcome_kind: "unsupported".to_owned(),
            reason_code: "unsupported_platform".to_owned(),
            actual: None,
        }
    }
    /// 不还原恢复（自动适配撤销）：非普通态原快照拒绝恢复。
    fn restore_snapshot_no_restore(&self, _snapshot: &Self::Snapshot) -> RestoreSummary {
        RestoreSummary {
            succeeded: false,
            reason_code: "unsupported_platform".to_owned(),
        }
    }
    /// 单调毫秒时钟（候选期限与事件到回读耗时口径）。
    fn tick_ms(&self) -> u64 {
        0
    }
    /// 程序性写入自保护标记（#168 返修）：真实后端据此让观察层把本次
    /// 几何变化归程序性，默认空操作（Fake 替身计数验证）。
    fn mark_programmatic_identity(&self, _identity: &Self::Identity) -> bool {
        false
    }
}

pub use super::demo_dispatcher::{DemoDispatcher, DemoRequest};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 当前撤销状态（commands 与事件回读共用，恒满足契约校验）。
    pub fn undo_state_ipc(&self) -> Result<UndoState, IpcError> {
        let state = self.lock_undo().undo_state();
        state.validate()?;
        Ok(state)
    }

    pub(crate) fn emit_undo_state(&self, state: &UndoState) {
        emit_undo_state_validated(state, &*self.inner.emitter, &*self.inner.logger);
        // 撤销相位变化直接决定托盘「撤销上一步」是否出现，顺带刷新托盘。
        self.refresh_tray();
    }

    /// 启动演示工作线程（幂等）：`fit`/`undo` 都在此线程串行执行。
    pub fn start_demo_worker(&self) {
        {
            let mut slot = match self.inner.demo_worker.lock() {
                Ok(slot) => slot,
                Err(poisoned) => poisoned.into_inner(),
            };
            if slot.is_some() {
                return;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            self.inner.dispatcher.attach(tx);
            let runtime = self.clone();
            *slot = Some(std::thread::spawn(move || {
                while let Ok(request) = rx.recv() {
                    match request {
                        DemoRequest::Fit => runtime.execute_demo_fit(),
                        DemoRequest::Undo => {
                            if let Err(error) = runtime.execute_undo_last() {
                                runtime.inner.logger.log(&format!(
                                    "demo undo skipped error={}",
                                    ipc_error_code(&error)
                                ));
                            }
                        }
                        DemoRequest::Stop => break,
                    }
                }
            }));
        }
    }

    /// 热键回调入口：只投递到工作线程，立即返回，绝不阻塞消息泵。
    // 生产回调直接捕获分发器；本入口供测试与后续接线共用，保留为公开面。
    #[allow(dead_code)]
    pub fn request_demo_action(&self, action: &str) -> bool {
        self.inner.dispatcher.request(action)
    }

    /// 演示 `fit`：前台 → 隐私 → 提权 → 工作区居中 75% → 写前入待决组 → 写 → 提交/取消。
    pub fn execute_demo_fit(&self) {
        if self.shutting_down() {
            return;
        }
        if !self.inner.windows.is_pm_v2() {
            self.inner.logger.log("demo fit skipped reason=dpi_context");
            return;
        }
        let snapshot = match self.inner.windows.snapshot_foreground() {
            ForegroundRt::Captured(snapshot) => snapshot,
            ForegroundRt::NoForeground => {
                self.inner
                    .logger
                    .log("demo fit skipped reason=no_foreground");
                return;
            }
            ForegroundRt::SelfProcess => {
                self.inner
                    .logger
                    .log("demo fit skipped reason=self_process");
                return;
            }
            ForegroundRt::Error(code) => {
                self.inner
                    .logger
                    .log(&format!("demo fit skipped reason={}", sanitize_code(&code)));
                return;
            }
        };
        if !self.demo_fit_privacy_and_elevation_ok(&snapshot) {
            return;
        }
        let target = match self.demo_fit_target(&snapshot) {
            Some(target) => target,
            None => return,
        };
        let identity = self.inner.windows.identity_of(&snapshot);
        let info = self.inner.windows.snapshot_info(&snapshot);
        let (token, window_id) = match self.begin_fit_pending(&identity, &snapshot) {
            Some(pair) => pair,
            None => return,
        };
        let Some(outcome) = self.with_programmatic_write(&identity, || {
            self.inner.windows.write_snapshot(&snapshot, target)
        }) else {
            let _ = self.lock_undo().finish_fit(&token, &identity, false);
            return;
        };
        let state = {
            let mut undo = self.lock_undo();
            if let Err(error) = undo.finish_fit(&token, &identity, outcome.counts_as_affected) {
                self.inner.logger.log(&format!(
                    "demo fit undo finish failed window={window_id} error={error:?}"
                ));
            }
            undo.undo_state()
        };
        self.emit_undo_state(&state);
        // 非提示路径新提交若使既有提示绑定组不再最新，旧 shown 推 superseded（#170）。
        if outcome.counts_as_affected {
            self.toast_supersede_if_stale();
        }
        self.inner.logger.log(&format!(
            "demo fit window={window_id} pre_visible={} show_cmd={} target={} actual={} outcome={} reason={}",
            format_rect(info.pre_visible),
            info.show_cmd,
            format_rect(Some(target)),
            format_rect(outcome.actual),
            sanitize_code(&outcome.outcome_kind),
            sanitize_code(&outcome.reason_code)
        ));
    }

    /// 隐私与提权双 Fail-Closed 预检；任一不过即记匿名日志并拒绝动窗。
    fn demo_fit_privacy_and_elevation_ok(&self, snapshot: &B::Snapshot) -> bool {
        let local_only = match self.inner.store.get_local_only_apps() {
            Ok(apps) => apps,
            Err(error) => {
                self.inner.logger.log(&format!(
                    "demo fit skipped reason=privacy_unverifiable error={}",
                    store_error_log_kind(&error)
                ));
                return false;
            }
        };
        let identity = self.inner.windows.identity_of(snapshot);
        match self.inner.windows.check_privacy(snapshot, &local_only) {
            PrivacyRt::Allowed => {}
            PrivacyRt::SkippedPrivacyApp => {
                let window_id = self.lock_undo().window_id_for(&identity);
                self.inner.logger.log(&format!(
                    "demo fit skipped window={window_id} reason=skipped_privacy_app"
                ));
                return false;
            }
            PrivacyRt::RefusedUnverifiable { reason_code } => {
                let window_id = self.lock_undo().window_id_for(&identity);
                self.inner.logger.log(&format!(
                    "demo fit skipped window={window_id} reason={}",
                    sanitize_code(&reason_code)
                ));
                return false;
            }
        }
        match self.inner.windows.check_elevation(snapshot) {
            ElevationRt::Writable => true,
            ElevationRt::Blocked { reason_code } => {
                let window_id = self.lock_undo().window_id_for(&identity);
                self.inner.logger.log(&format!(
                    "demo fit skipped window={window_id} reason=elevation_{}",
                    sanitize_code(&reason_code)
                ));
                false
            }
        }
    }

    /// 工作区查询失败同样 Fail-Closed；成功则算居中 75% 目标矩形。
    fn demo_fit_target(&self, snapshot: &B::Snapshot) -> Option<Rect> {
        let work_area = match self.inner.windows.work_area(snapshot) {
            Ok(area) => area,
            Err(code) => {
                self.inner.logger.log(&format!(
                    "demo fit skipped reason=work_area_{}",
                    sanitize_code(&code)
                ));
                return None;
            }
        };
        match wm_core::window_write::demo_fit_target_rect(work_area) {
            Some(target) => Some(target),
            None => {
                self.inner
                    .logger
                    .log("demo fit skipped reason=invalid_work_area");
                None
            }
        }
    }

    /// 写前先入待决组并登记快照；撤销忙时拒绝动窗（绝不裸写）。
    fn begin_fit_pending(
        &self,
        identity: &B::Identity,
        snapshot: &B::Snapshot,
    ) -> Option<(wm_core::undo_history::Token, String)> {
        let mut undo = self.lock_undo();
        let token = match undo.begin() {
            Ok(token) => token,
            Err(error) => {
                self.inner
                    .logger
                    .log(&format!("demo fit skipped reason=undo_{error:?}"));
                return None;
            }
        };
        match undo.record(&token, identity.clone(), snapshot.clone()) {
            Ok(window_id) => Some((token, window_id)),
            Err(error) => {
                let _ = undo.finish_fit(&token, identity, false);
                self.inner
                    .logger
                    .log(&format!("demo fit skipped reason=undo_record_{error:?}"));
                None
            }
        }
    }

    /// 在推进撤销相位前占用在途门。调用方可能持撤销锁，必须非阻塞。
    pub(super) fn try_admit_undo_operation(&self) -> Result<MutexGuard<'_, ()>, IpcError> {
        let guard = match self.inner.restore_inflight.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err(IpcError::busy(super::undo_service::BUSY_REASON));
            }
        };
        if self.shutting_down() {
            return Err(IpcError::internal());
        }
        Ok(guard)
    }

    /// 恢复循环：取项（锁内）→ 恢复（锁外）→ 确认（锁内）→ 发事件，逐项进行。
    /// 直接返回末次 `confirm_restore` 产出的终态，避免间隙新 `Fit` 入队导致误返 `Pending`。
    /// 恢复模式由撤销服务按组记录（自动适配组不还原、含重试轮，#168 返修）；
    /// 每次恢复和重试都按原身份登记自写保护，防止恢复几何被误记为手动调整。
    pub(super) fn run_restore_loop(
        &self,
        initial_state: UndoState,
        _inflight: &MutexGuard<'_, ()>,
    ) -> Result<UndoState, IpcError> {
        let no_restore = self.lock_undo().restore_no_restore_mode();
        let mut last_state = initial_state;
        loop {
            let item = {
                let mut undo = self.lock_undo();
                undo.next_restore_item()?
            };
            let Some((identity, snapshot)) = item else {
                break;
            };
            let summary = self.restore_one_if_running(&identity, &snapshot, no_restore);
            let (succeeded, reason) = summary.as_ref().map_or((false, "shutdown"), |summary| {
                (summary.succeeded, summary.reason_code.as_str())
            });
            let (state, skipped_window) = {
                let mut undo = self.lock_undo();
                let state = undo.confirm_restore(&identity, succeeded, Some(reason))?;
                let skipped_window = summary.is_none().then(|| undo.window_id_for(&identity));
                (state, skipped_window)
            };
            if let Some(window_id) = skipped_window {
                self.inner.logger.log(&format!(
                    "undo restore window={window_id} outcome=not_restored reason={reason}"
                ));
            }
            self.emit_undo_state(&state);
            last_state = state;
            if last_state.phase != UndoPhase::Restoring {
                break;
            }
        }
        last_state.validate()?;
        Ok(last_state)
    }

    fn restore_one_if_running(
        &self,
        identity: &B::Identity,
        snapshot: &B::Snapshot,
        no_restore: bool,
    ) -> Option<RestoreSummary> {
        self.with_programmatic_write(identity, || {
            if no_restore {
                self.inner.windows.restore_snapshot_no_restore(snapshot)
            } else {
                self.inner.windows.restore_snapshot(snapshot)
            }
        })
    }

    /// 普通适配和两类撤销共用。自动适配另走必须成功的 mark_if_idle。
    fn with_programmatic_write<T>(
        &self,
        identity: &B::Identity,
        write: impl FnOnce() -> T,
    ) -> Option<T> {
        // 标记只对当前观察器有效，写入期间不能换代。演示模式禁止启动观察，
        // 无需等待切换。调用方已释放撤销和提示状态锁。
        let _generation = (self.inner.mode == super::LaunchMode::Normal).then(|| {
            self.inner
                .auto_fit
                .lifecycle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        });
        if self.shutting_down() {
            return None;
        }
        // 无观察器、未跟踪或通信失败都可能返回 false，不能因此剥夺撤销权，
        // 也不能据此认定后续事件来源可靠。
        let before_mark = self.inner.windows.tick_ms();
        let marked = self.inner.windows.mark_programmatic_identity(identity);
        // 标记可能等待观察线程，退出后不得再发出新写入。
        if self.shutting_down() {
            return None;
        }
        let result = write();
        self.finish_write_protection(identity, before_mark, marked);
        Some(result)
    }
}

fn store_error_log_kind(error: &wm_store::StoreError) -> &'static str {
    super::store_error_kind(error)
}
