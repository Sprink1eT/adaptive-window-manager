//! M3a 运行时集成（#170）：把纯提示服务接到开关/暂停快照、撤销栈同步、
//! 绑定撤销执行与定向事件/窗口托管上。命令层只做鉴权与形状解析后调用这里。

use std::sync::MutexGuard;

use crate::ipc::auto_fit::{
    DismissAutoFitToastRequest, DismissAutoFitToastResponse, OpenMainForUndoRequest,
    OpenMainForUndoResponse, OpenMainForUndoResult, RenewToastSurfaceLeaseRequest,
    RenewToastSurfaceLeaseResponse, SetAutoFitToastHoldRequest, SetAutoFitToastHoldResponse,
    UndoAutoFitToastRequest, UndoAutoFitToastResponse, UndoAutoFitToastResult,
};
use crate::ipc::error::IpcError;
use crate::ipc::types::{UndoPhase, UndoState};

use super::auto_fit_toast::{BoundUndoBegin, ToastEffects};
use super::auto_fit_toast_surface::ToastHideBlocker;
use super::demo_actions::WindowBackend;
use super::logging::now_ms;
use super::{AppRuntime, StorePort};

/// 绑定撤销临界区的出口：Done 直接回结果，Execute 已在同一 toast→undo
/// 临界区内原子出栈绑定组并完成接受推进，锁外只剩恢复与收尾。
enum BoundBeginOutcome<'a> {
    Done(UndoAutoFitToastResponse, ToastEffects),
    Execute {
        toast_id: String,
        initial_state: UndoState,
        effects: ToastEffects,
        inflight: MutexGuard<'a, ()>,
    },
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 绑定撤销临界区（toast→undo 锁序，全仓唯一嵌套方向）：同锁内核验
    /// 相位与最新组、确认可消费并当场 begin_undo 原子出栈；出栈成功才
    /// 提交接受推进（consumed 发射计入 effects），失败不半改提示状态。
    fn begin_bound_undo_critical(
        &self,
        request: &UndoAutoFitToastRequest,
    ) -> Result<BoundBeginOutcome<'_>, IpcError> {
        let now = now_ms();
        let mut effects = ToastEffects::default();
        let mut service = self.lock_toast_service();
        let mut undo = self.lock_undo();
        let check = service.check_bound_undo(
            request,
            now,
            undo.undo_state().phase == UndoPhase::Idle,
            undo.latest_group_id(),
            &mut effects,
        );
        let toast_id = match check {
            BoundUndoBegin::Done(response) => {
                return Ok(BoundBeginOutcome::Done(response, effects));
            }
            BoundUndoBegin::Execute { toast_id } => toast_id,
        };
        // 同锁原子出栈：check 已在同一把 undo 锁内核对最新组即绑定组，
        // 此刻弹栈的必是绑定组，锁外新入栈的无关组永不被误撤。
        let admitted = self
            .try_admit_undo_operation()
            .and_then(|inflight| undo.begin_undo().map(|state| (inflight, state)));
        match admitted {
            Ok((inflight, initial_state)) => {
                service.accept_bound_undo(&toast_id, now, &mut effects);
                Ok(BoundBeginOutcome::Execute {
                    toast_id,
                    initial_state,
                    effects,
                    inflight,
                })
            }
            Err(error) => {
                let result = if matches!(error, IpcError::UndoEmpty { .. }) {
                    UndoAutoFitToastResult::AlreadyConsumed
                } else if matches!(error, IpcError::Busy { .. }) {
                    UndoAutoFitToastResult::Busy
                } else {
                    return Err(IpcError::internal());
                };
                let snapshot = service.record(&toast_id).snapshot.clone();
                Ok(BoundBeginOutcome::Done(
                    UndoAutoFitToastResponse {
                        result,
                        toast: Some(snapshot),
                    },
                    effects,
                ))
            }
        }
    }

    /// 恢复收尾（短持 toast 锁调 finish，放锁后再执行副作用）。
    fn finish_bound_undo_after_restore(
        &self,
        toast_id: &str,
        final_state: &UndoState,
    ) -> UndoAutoFitToastResponse {
        let mut effects = ToastEffects::default();
        let final_retry = final_state.phase == UndoPhase::RetryRequired;
        let reason = final_state
            .last_failure
            .as_ref()
            .map(|failure| failure.reason_code.clone());
        let response = {
            let mut service = self.lock_toast_service();
            service.finish_bound_undo(
                toast_id,
                final_retry,
                reason.as_deref(),
                now_ms(),
                &mut effects,
            )
        };
        self.apply_toast_effects(&effects);
        response
    }

    /// 已出栈且 consumed 已发布，内部错误也不能倒退修订、复活旧卡。
    /// 若恢复服务已形成失败集，仍须保留提示直至主窗处理完毕。
    pub(super) fn settle_restore_error(&self, toast_id: &str) {
        let mut effects = ToastEffects::default();
        {
            let mut service = self.lock_toast_service();
            let undo = self.lock_undo();
            let group = service.record(toast_id).bound_group;
            if undo.retry_group_id() == Some(group) {
                let state = undo.undo_state();
                let reason = state.last_failure.as_ref().map(|f| f.reason_code.as_str());
                service.enter_undo_failed(toast_id, reason, now_ms(), &mut effects);
            } else {
                service.unblock_toast_surface_hide(toast_id, now_ms(), &mut effects);
            }
        }
        self.apply_toast_effects(&effects);
    }

    /// 绑定撤销全程（契约检查顺序 ③–⑪ 的运行时段；①鉴权②形状在命令层）：
    /// 临界区只做校验/出栈/接受推进，恢复循环与收尾全程在锁外执行，
    /// 期间 get/hold 等命令不被阻塞，重复点击由相位检查收敛。
    pub fn undo_auto_fit_toast_ipc(
        &self,
        request: &UndoAutoFitToastRequest,
    ) -> Result<UndoAutoFitToastResponse, IpcError> {
        let (toast_id, initial_state, effects, inflight) =
            match self.begin_bound_undo_critical(request)? {
                BoundBeginOutcome::Done(response, effects) => {
                    self.apply_toast_effects(&effects);
                    return Ok(response);
                }
                BoundBeginOutcome::Execute {
                    toast_id,
                    initial_state,
                    effects,
                    inflight,
                } => (toast_id, initial_state, effects, inflight),
            };
        // 锁外：先发 consumed 与 Restoring 初始态，再执行恢复全程。
        self.apply_toast_effects(&effects);
        self.emit_undo_state(&initial_state);
        match self.run_restore_loop(initial_state, &inflight) {
            Ok(final_state) => Ok(self.finish_bound_undo_after_restore(&toast_id, &final_state)),
            Err(error) => {
                self.settle_restore_error(&toast_id);
                Err(error)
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

    /// 逐卡关闭后端段（#214）：检查与推进在服务内，事件与隐藏副作用随后执行。
    pub fn dismiss_auto_fit_toast_ipc(
        &self,
        request: &DismissAutoFitToastRequest,
    ) -> DismissAutoFitToastResponse {
        let mut effects = ToastEffects::default();
        let response = {
            let mut service = self.lock_toast_service();
            service.dismiss_toast(request, now_ms(), &mut effects)
        };
        self.apply_toast_effects(&effects);
        response
    }

    /// 提示面续租后端段（#214）：只推迟已布防的兜底，不改相位、撤销资格与空面判定。
    pub fn renew_toast_surface_lease_ipc(
        &self,
        request: &RenewToastSurfaceLeaseRequest,
    ) -> RenewToastSurfaceLeaseResponse {
        let mut effects = ToastEffects::default();
        let response = {
            let mut service = self.lock_toast_service();
            service.renew_toast_surface_lease(request, now_ms(), &mut effects)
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
    pub(crate) fn sync_auto_fit_switch_state(&self) -> bool {
        // 热键后端查询放在锁外；开关与暂停位在提交时读取，避免迟到同步覆盖新状态。
        let can_pause = self.has_pauseable_feature();
        let changed = {
            let mut service = self.lock_toast_service();
            let switch = self.auto_fit_authorized() && self.is_auto_fit_dev_enabled();
            let paused = self.auto_fit_paused() && can_pause;
            let now = super::logging::now_ms();
            let by_switch = service.set_switch(switch, now);
            let by_pause = service.set_paused(paused, now);
            (by_switch || by_pause).then(|| service.snapshot())
        };
        if let Some(snapshot) = changed {
            self.emit_auto_fit_state_event(snapshot);
            return true;
        }
        false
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
        let mut effects = ToastEffects::default();
        let (inflight, initial_state, toast_id) = {
            let mut service = self.lock_toast_service();
            let mut undo = self.lock_undo();
            let inflight = self.try_admit_undo_operation()?;
            let initial_state = undo.begin_undo()?;
            let toast_id = service.shown_id_for_group(undo.restore_group_id());
            if let Some(id) = &toast_id {
                service.accept_bound_undo(id, now_ms(), &mut effects);
            }
            (inflight, initial_state, toast_id)
        };
        self.apply_toast_effects(&effects);
        self.emit_undo_state(&initial_state);
        let result = self.run_restore_loop(initial_state, &inflight);
        if let Some(id) = toast_id {
            match &result {
                Ok(state) => {
                    self.finish_bound_undo_after_restore(&id, state);
                }
                Err(_) => self.settle_restore_error(&id),
            }
        }
        result
    }

    /// 重试失败集：新一轮恢复只处理失败项，返回执行后的终态；
    /// 收尾同步失败提示（成功 → closed，再失败 → undo_failed 刷新分类）。
    pub fn execute_retry_undo(&self) -> Result<UndoState, IpcError> {
        let (inflight, initial_state, group, toast_id) = {
            let mut service = self.lock_toast_service();
            let mut undo = self.lock_undo();
            let group = undo.retry_group_id();
            // 恢复服务可先到 RetryRequired，提示收尾尚未完成时不能消费同一失败集。
            if service.toast_restore_pending(group) {
                return Err(IpcError::busy(super::undo_service::BUSY_REASON));
            }
            let inflight = self.try_admit_undo_operation()?;
            let state = undo.begin_retry()?;
            let toast_id = service.failed_id_for_group(group);
            if let Some(id) = &toast_id {
                service.block_toast_surface_hide(id, ToastHideBlocker::Restoring);
            }
            (inflight, state, group, toast_id)
        };
        self.emit_undo_state(&initial_state);
        let result = self.run_restore_loop(initial_state, &inflight);
        match &result {
            Ok(state) => self.sync_toast_after_retry(group, state),
            Err(_) => {
                if let Some(id) = toast_id {
                    let mut effects = ToastEffects::default();
                    self.lock_toast_service().restore_failed_surface_block(
                        &id,
                        now_ms(),
                        &mut effects,
                    );
                    self.apply_toast_effects(&effects);
                }
            }
        }
        result
    }

    /// 放弃失败集：逐窗匿名记日志（不记成功），返回终态与交还窗口标识；
    /// 同步把绑定该组的失败提示收尾为 closed。
    pub fn execute_abandon_undo(&self) -> Result<(UndoState, Vec<String>), IpcError> {
        let (_inflight, (state, window_ids), abandoned_group) = {
            let service = self.lock_toast_service();
            let mut undo = self.lock_undo();
            let group = undo.retry_group_id();
            if service.toast_restore_pending(group) {
                return Err(IpcError::busy(super::undo_service::BUSY_REASON));
            }
            let inflight = self.try_admit_undo_operation()?;
            (inflight, undo.abandon()?, group)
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
