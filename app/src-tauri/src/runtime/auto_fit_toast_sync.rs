//! M3a 提示同步段（#170 Round 1）：开关快照读、到期推进、签发与
//! 外部撤销/重试/放弃后的提示相位同步。锁序：各方法均先短持单锁
//! 落状态、放锁后再发事件/托管，绝不跨 Win32 调用持锁。

use crate::ipc::auto_fit::{AutoFitSnapshot, AutoFitToastSnapshot, FittedSize};
use crate::ipc::types::{UndoPhase, UndoState};

use super::auto_fit_toast::ToastEffects;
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
}
