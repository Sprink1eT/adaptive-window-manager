//! M3a 运行时集成（#170）：把纯提示服务接到开关/暂停快照、撤销栈同步、
//! 绑定撤销执行与定向事件/窗口托管上。命令层只做鉴权与形状解析后调用这里。

use crate::ipc::auto_fit::{
    AutoFitSnapshot, AutoFitToastSnapshot, FittedSize, OpenMainForUndoRequest,
    OpenMainForUndoResponse, OpenMainForUndoResult, SetAutoFitToastHoldRequest,
    SetAutoFitToastHoldResponse, UndoAutoFitToastRequest, UndoAutoFitToastResponse,
    UndoAutoFitToastResult,
};
use crate::ipc::error::IpcError;
use crate::ipc::types::{UndoPhase, UndoState};

use super::auto_fit_toast::{BoundUndoBegin, ToastEffects};
use super::demo_actions::WindowBackend;
use super::logging::now_ms;
use super::{AppRuntime, StorePort};

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// get_auto_fit_state 后端读：先同步暂停维度再回快照（热键增减可能改变折叠）。
    pub fn auto_fit_snapshot_ipc(&self) -> AutoFitSnapshot {
        self.sync_auto_fit_switch_state();
        self.lock_toast_service().snapshot()
    }

    /// get_auto_fit_toast_state 后端读：先推进到期再回最新墓碑（null=从未签发）。
    pub fn auto_fit_toast_state_ipc(&self) -> Option<AutoFitToastSnapshot> {
        self.expire_auto_fit_toast_if_due();
        self.lock_toast_service().latest()
    }

    /// 到期推进一拍（命令拉取与看护线程共用）：真推进才发事件并托管隐藏。
    pub(crate) fn expire_auto_fit_toast_if_due(&self) -> bool {
        let mut effects = ToastEffects::default();
        let advanced = {
            let mut service = self.lock_toast_service();
            service.expire_if_due(now_ms(), &mut effects)
        };
        if advanced {
            self.apply_toast_effects(&effects);
        }
        advanced
    }

    /// 签发一轮提示（自动适配写窗成功且已提交后调用）：取代旧轮、定向事件、
    /// 不激活建窗显示并起到期看护；无句柄时事件与托管静默短路（纯逻辑仍推进）。
    pub(crate) fn issue_auto_fit_toast(
        &self,
        bound_group: u64,
        affected_count: u64,
        fitted_size: Option<FittedSize>,
    ) -> AutoFitToastSnapshot {
        let mut effects = ToastEffects::default();
        let snapshot = {
            let mut service = self.lock_toast_service();
            service.issue(
                bound_group,
                affected_count,
                fitted_size,
                now_ms(),
                &mut effects,
            )
        };
        // 先建窗显示再发事件：emit_to 作用于尚不存在的标签会无声丢弃，
        // 前端订阅即拉取可对账，但顺序收口避免竞态丢首发。
        self.host_issued_toast(&snapshot.toast_id, snapshot.toast_seq);
        self.apply_toast_effects(&effects);
        snapshot
    }

    /// 新已提交组出现（非提示路径）：绑定组不再最新则旧 shown 推 superseded。
    pub(crate) fn toast_supersede_if_stale(&self) {
        let latest = self.lock_undo().latest_group_id();
        let mut effects = ToastEffects::default();
        {
            let mut service = self.lock_toast_service();
            service.supersede_if_stale(latest, now_ms(), &mut effects);
        }
        self.apply_toast_effects(&effects);
    }

    /// 外部撤销（undo_last/托盘/自动适配无绑定撤销）收尾同步提示。
    pub(crate) fn sync_toast_after_external_undo(&self, final_state: &UndoState) {
        let executed = self.lock_undo().restore_group_id();
        let reason = final_state
            .last_failure
            .as_ref()
            .map(|f| f.reason_code.clone());
        let mut effects = ToastEffects::default();
        {
            let mut service = self.lock_toast_service();
            service.sync_external_consumed(
                executed,
                final_state.phase == UndoPhase::RetryRequired,
                reason.as_deref(),
                now_ms(),
                &mut effects,
            );
        }
        self.apply_toast_effects(&effects);
    }

    /// 主窗重试收尾同步：成功/放弃经各自入口转 closed，再失败刷新分类。
    pub(crate) fn sync_toast_after_retry(&self, final_state: &UndoState) {
        let executed = self.lock_undo().restore_group_id();
        let reason = final_state
            .last_failure
            .as_ref()
            .map(|f| f.reason_code.clone());
        let mut effects = ToastEffects::default();
        {
            let mut service = self.lock_toast_service();
            service.sync_retry_result(
                executed,
                final_state.phase == UndoPhase::RetryRequired,
                reason.as_deref(),
                now_ms(),
                &mut effects,
            );
        }
        self.apply_toast_effects(&effects);
    }

    /// 主窗放弃收尾同步：放弃绑定组 → closed（在 abandon 真执行后调用）。
    pub(crate) fn sync_toast_after_abandon(&self, abandoned_group: Option<u64>) {
        let mut effects = ToastEffects::default();
        {
            let mut service = self.lock_toast_service();
            service.sync_abandoned(abandoned_group, now_ms(), &mut effects);
        }
        self.apply_toast_effects(&effects);
    }

    /// 绑定撤销全程（契约检查顺序 ③–⑪ 的运行时段；①鉴权②形状在命令层）：
    /// 持提示锁串行检查与执行，重复点击靠单写者收敛为 already_consumed。
    pub fn undo_auto_fit_toast_ipc(
        &self,
        request: &UndoAutoFitToastRequest,
    ) -> Result<UndoAutoFitToastResponse, IpcError> {
        let now = now_ms();
        let mut effects = ToastEffects::default();
        let mut service = self.lock_toast_service();
        let (undo_idle, latest_group) = {
            let undo = self.lock_undo();
            (
                undo.undo_state().phase == UndoPhase::Idle,
                undo.latest_group_id(),
            )
        };
        let begin = service.begin_bound_undo(request, now, undo_idle, latest_group, &mut effects);
        let toast_id = match begin {
            BoundUndoBegin::Done(response) => {
                drop(service);
                self.apply_toast_effects(&effects);
                return Ok(response);
            }
            BoundUndoBegin::Execute { toast_id } => toast_id,
        };
        // 接受推进已落服务（consumed）；恢复全程在此锁内执行，只撤绑定组：
        // begin 前已核对绑定组仍是最新，内部入口弹栈取的正是该组。
        match self.execute_undo_last_internal() {
            Ok(final_state) => {
                let final_retry = final_state.phase == UndoPhase::RetryRequired;
                let reason = final_state
                    .last_failure
                    .as_ref()
                    .map(|failure| failure.reason_code.clone());
                let response = service.finish_bound_undo(
                    &toast_id,
                    final_retry,
                    reason.as_deref(),
                    now_ms(),
                    &mut effects,
                );
                drop(service);
                self.apply_toast_effects(&effects);
                Ok(response)
            }
            Err(_) => {
                // 并发外部撤销抢先（已无可弹组）：退回接受前修订并回 busy，
                // 外部路径随后的提示同步会把该轮正确推进 consumed。
                let snapshot = service.revert_accepted_undo(&toast_id, now_ms());
                drop(service);
                Ok(UndoAutoFitToastResponse {
                    result: UndoAutoFitToastResult::Busy,
                    toast: Some(snapshot),
                })
            }
        }
    }

    /// 悬停保活后端段：检查与推进在服务内，事件与隐藏副作用随后执行。
    pub fn set_auto_fit_toast_hold_ipc(
        &self,
        request: &SetAutoFitToastHoldRequest,
    ) -> SetAutoFitToastHoldResponse {
        let mut effects = ToastEffects::default();
        let response = {
            let mut service = self.lock_toast_service();
            service.set_hold(request, now_ms(), &mut effects)
        };
        self.apply_toast_effects(&effects);
        response
    }

    /// 开主窗后端判定：仅 opened 时第二返回值真，命令层据此在主线程开主窗。
    pub fn open_main_for_undo_ipc(
        &self,
        request: &OpenMainForUndoRequest,
    ) -> (OpenMainForUndoResponse, bool) {
        let service = self.lock_toast_service();
        let response = service.open_main_for_undo(request);
        let should_open = response.result == OpenMainForUndoResult::Opened;
        (response, should_open)
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// M3a 是否授权（默认未授权；生产装配按 env/演示/自启一次性置入）。
    /// 放无 'static 界的 impl：托盘桥（无界泛型）是其调用方之一。
    pub fn auto_fit_authorized(&self) -> bool {
        match self.inner.auto_fit.authorized.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// 开发开关原始态（不含暂停叠加），供诊断与测试。
    pub fn is_auto_fit_dev_enabled(&self) -> bool {
        match self.inner.auto_fit.switch.lock() {
            Ok(guard) => guard.enabled,
            Err(poisoned) => poisoned.into_inner().enabled,
        }
    }

    /// 提示服务锁（各集成路径共用；锁序：先持本锁再取撤销锁，反之不得）。
    pub(crate) fn lock_toast_service(
        &self,
    ) -> std::sync::MutexGuard<'_, super::auto_fit_toast::AutoFitToastService> {
        match self.inner.auto_fit.toast.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// 同步开关维度到提示服务：授权且原始开关开才报开；暂停喂有效暂停。
    /// 真变化才 +stateVersion 并定向通知 main（幂等重复不发伪事件）。
    pub(crate) fn sync_auto_fit_switch_state(&self) {
        let switch = self.auto_fit_authorized() && self.is_auto_fit_dev_enabled();
        let paused = self.auto_fit_paused() && self.has_pauseable_feature();
        let now = super::logging::now_ms();
        let changed = {
            let mut service = self.lock_toast_service();
            let by_switch = service.set_switch(switch, now);
            let by_pause = service.set_paused(paused, now);
            by_switch || by_pause
        };
        if changed {
            self.emit_auto_fit_state_event(self.lock_toast_service().snapshot());
        }
    }

    fn emit_auto_fit_state_event(&self, snapshot: crate::ipc::auto_fit::AutoFitSnapshot) {
        let handle = self
            .inner
            .handle_emitter
            .as_ref()
            .and_then(|emitter| emitter.app_handle());
        if let Some(handle) = handle {
            super::logging::emit_auto_fit_state_validated(&handle, &snapshot, &*self.inner.logger);
        }
        self.refresh_tray();
    }
}

/// M3a 授权判定（#170）：环境显式置 1 且非验收演示、非自启携带才授权；
/// 验收参数绝不随自启带入（IC-5 同源），故 --autostart 一票否决。
pub fn auto_fit_dev_authorized(
    env_enabled: bool,
    is_acceptance_demo: bool,
    has_autostart: bool,
) -> bool {
    env_enabled && !is_acceptance_demo && !has_autostart
}

/// 会话发号器：进程内递增，与时刻/PID 拼成进程内唯一 sessionId。
static AUTO_FIT_SESSION_COUNTER: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub(crate) fn next_auto_fit_session_id() -> String {
    let counter = AUTO_FIT_SESSION_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    super::auto_fit_toast::new_auto_fit_session_id(
        super::logging::now_ms(),
        std::process::id(),
        counter,
    )
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 撤销最近一组：真实恢复全程执行，返回执行后的终态。
    /// 无绑定入口：执行后同步提示相位（消耗绑定组 → consumed/undo_failed）。
    pub fn execute_undo_last(&self) -> Result<UndoState, IpcError> {
        let state = self.execute_undo_last_internal()?;
        self.sync_toast_after_external_undo(&state);
        Ok(state)
    }

    /// 绑定撤销专用内层：只执行恢复全程、不碰提示同步（收尾由绑定命令负责）。
    pub(crate) fn execute_undo_last_internal(&self) -> Result<UndoState, IpcError> {
        let state = {
            let mut undo = self.lock_undo();
            undo.begin_undo()?
        };
        self.emit_undo_state(&state);
        self.run_restore_loop(state)
    }

    /// 重试失败集：新一轮恢复只处理失败项，返回执行后的终态；
    /// 收尾同步失败提示（成功 → closed，再失败 → undo_failed 刷新分类）。
    pub fn execute_retry_undo(&self) -> Result<UndoState, IpcError> {
        let state = self.execute_retry_undo_internal()?;
        self.sync_toast_after_retry(&state);
        Ok(state)
    }

    /// 重试内层（仅执行恢复全程，提示同步在外层收尾）。
    pub(crate) fn execute_retry_undo_internal(&self) -> Result<UndoState, IpcError> {
        let state = {
            let mut undo = self.lock_undo();
            undo.begin_retry()?
        };
        self.emit_undo_state(&state);
        self.run_restore_loop(state)
    }

    /// 放弃失败集：逐窗匿名记日志（不记成功），返回终态与交还窗口标识；
    /// 同步把绑定该组的失败提示收尾为 closed。
    pub fn execute_abandon_undo(&self) -> Result<(UndoState, Vec<String>), IpcError> {
        let abandoned_group = self.lock_undo().retry_group_id();
        let (state, window_ids) = {
            let mut undo = self.lock_undo();
            undo.abandon()?
        };
        for window_id in &window_ids {
            self.inner.logger.log(&format!(
                "undo abandon window={window_id} outcome=abandoned"
            ));
        }
        self.emit_undo_state(&state);
        self.sync_toast_after_abandon(abandoned_group);
        Ok((state, window_ids))
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 退出收敛：关开关、停观察、停工作线程（幂等，由 `shutdown` 调用）。
    pub(crate) fn stop_auto_fit_local(&self) {
        {
            let mut guard = match self.inner.auto_fit.switch.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.enabled = false;
            guard.generation = guard.generation.saturating_add(1);
        }
        #[cfg(windows)]
        {
            let mut slot = match self.inner.auto_fit.observation.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Some(mut handle) = slot.take() {
                let _ = handle.shutdown();
            }
            drop(slot);
            let tx = match self.inner.auto_fit.worker_tx.lock() {
                Ok(mut g) => g.take(),
                Err(poisoned) => poisoned.into_inner().take(),
            };
            drop(tx);
            let worker = match self.inner.auto_fit.worker.lock() {
                Ok(mut g) => g.take(),
                Err(poisoned) => poisoned.into_inner().take(),
            };
            if let Some(handle) = worker {
                let _ = handle.join();
            }
        }
    }
}

/// 是否自启启动（M3a 授权一票否决项，与演示模式判定共用精确匹配口径）。
pub fn launch_args_have_autostart(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--autostart")
}
