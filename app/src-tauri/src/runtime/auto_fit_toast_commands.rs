//! M3a 提示命令段（#170）：外部消耗/重试/放弃同步、绑定撤销检查 ③–⑪、
//! 悬停命令入口与开主窗判定。纯逻辑（时刻注入），副作用经 ToastEffects 回交。

use crate::ipc::auto_fit::{
    AutoFitHoldResult, AutoFitToastPhase, AutoFitToastSnapshot, OpenMainForUndoRequest,
    OpenMainForUndoResponse, OpenMainForUndoResult, SetAutoFitToastHoldRequest,
    SetAutoFitToastHoldResponse, UndoAutoFitToastRequest, UndoAutoFitToastResponse,
    UndoAutoFitToastResult,
};

use super::auto_fit_toast::{
    stale_with, AutoFitToastService, BindingCheck, BoundUndoBegin, ToastEffects,
    TOAST_HIDE_GRACE_MS, TOAST_UNDO_STAY_MS,
};

impl AutoFitToastService {
    pub(crate) fn supersede_if_stale(
        &mut self,
        latest_group: Option<u64>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        let stale = match self.latest() {
            Some(snapshot) if snapshot.phase == AutoFitToastPhase::Shown => {
                let bound = self
                    .latest_id
                    .as_ref()
                    .and_then(|id| self.records.get(id))
                    .map(|record| record.bound_group);
                bound != latest_group
            }
            _ => false,
        };
        if stale {
            if let Some(id) = self.latest_id.clone() {
                self.transition(&id, AutoFitToastPhase::Superseded, now_ms, effects);
                effects.hide = Some(self.hide_request(&id, TOAST_HIDE_GRACE_MS));
            }
        }
    }

    /// 外部 undo_last/托盘撤销真正消耗了绑定组：shown → consumed，
    /// 整轮失败则再 consumed → undo_failed（常驻脱敏保留态）。
    pub(crate) fn sync_external_consumed(
        &mut self,
        executed_group: Option<u64>,
        final_retry: bool,
        reason_code: Option<&str>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        self.sync_shown_group(executed_group, final_retry, reason_code, now_ms, effects);
    }

    /// 主窗 retry_undo 收尾：undo_failed 成功 → closed；再失败 → undo_failed 刷新分类。
    pub(crate) fn sync_retry_result(
        &mut self,
        executed_group: Option<u64>,
        final_retry: bool,
        reason_code: Option<&str>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        let Some(id) = self.failed_id_for_group(executed_group) else {
            return;
        };
        if final_retry {
            self.refresh_failure(&id, reason_code, now_ms, effects);
        } else {
            self.close_failed(&id, now_ms, effects);
        }
    }

    /// 主窗 abandon_undo 收尾：undo_failed → closed（不自动重试、不记成功）。
    pub(crate) fn sync_abandoned(
        &mut self,
        abandoned_group: Option<u64>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        if let Some(id) = self.failed_id_for_group(abandoned_group) {
            self.close_failed(&id, now_ms, effects);
        }
    }

    pub(crate) fn begin_bound_undo(
        &mut self,
        request: &UndoAutoFitToastRequest,
        now_ms: u64,
        undo_is_idle: bool,
        latest_group: Option<u64>,
        effects: &mut ToastEffects,
    ) -> BoundUndoBegin {
        let toast_id =
            match self.check_binding(&request.session_id, &request.toast_id, &request.undo_token) {
                BindingCheck::Proceed(id) => id,
                BindingCheck::Reject(toast) => {
                    return BoundUndoBegin::Done(UndoAutoFitToastResponse {
                        result: UndoAutoFitToastResult::StaleState,
                        toast,
                    });
                }
            };
        let snapshot = self.record(&toast_id).snapshot.clone();
        // ⑥ 终态精确反馈先于修订相等（期望修订小于终态修订的迟到请求必须可达）。
        if let Some(done) = self.terminal_undo_result(&snapshot, request.expected_revision) {
            return BoundUndoBegin::Done(done);
        }
        // ⑦ 活跃态修订必须相等。
        if snapshot.phase == AutoFitToastPhase::Shown
            && request.expected_revision != snapshot.revision
        {
            return BoundUndoBegin::Done(stale_with(snapshot));
        }
        // ⑧ 到期：先推进 expired 再回精确结果（绝不撤销已过期提示）。
        if snapshot
            .expires_at_ms
            .is_some_and(|expires| now_ms >= expires)
        {
            self.transition(&toast_id, AutoFitToastPhase::Expired, now_ms, effects);
            effects.hide = Some(self.hide_request(&toast_id, TOAST_HIDE_GRACE_MS));
            return BoundUndoBegin::Done(UndoAutoFitToastResponse {
                result: UndoAutoFitToastResult::Expired,
                toast: Some(self.record(&toast_id).snapshot.clone()),
            });
        }
        // ⑨ 忙：不消费、不改修订，前端可再次点击。
        if !undo_is_idle {
            return BoundUndoBegin::Done(UndoAutoFitToastResponse {
                result: UndoAutoFitToastResult::Busy,
                toast: Some(snapshot),
            });
        }
        // ⑩ 绑定组必须仍是最新可撤销组，否则推 superseded，绝不改撤最新组。
        if self.record(&toast_id).bound_group != latest_group.unwrap_or(0) {
            self.transition(&toast_id, AutoFitToastPhase::Superseded, now_ms, effects);
            effects.hide = Some(self.hide_request(&toast_id, TOAST_HIDE_GRACE_MS));
            return BoundUndoBegin::Done(UndoAutoFitToastResponse {
                result: UndoAutoFitToastResult::Superseded,
                toast: Some(self.record(&toast_id).snapshot.clone()),
            });
        }
        // ⑪ 接受：先推进 consumed(+修订)，恢复全程由集成层在其后执行。
        self.transition(&toast_id, AutoFitToastPhase::Consumed, now_ms, effects);
        BoundUndoBegin::Execute { toast_id }
    }

    /// 绑定撤销第 ⑪ 步收尾：成功保持 consumed；整轮待重试转 undo_failed 常驻。
    pub(crate) fn finish_bound_undo(
        &mut self,
        toast_id: &str,
        final_retry: bool,
        reason_code: Option<&str>,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> UndoAutoFitToastResponse {
        if !final_retry {
            let snapshot = self.record(toast_id).snapshot.clone();
            effects.emits.push(snapshot.clone());
            effects.hide = Some(self.hide_request(toast_id, TOAST_UNDO_STAY_MS));
            return UndoAutoFitToastResponse {
                result: UndoAutoFitToastResult::Undone,
                toast: Some(snapshot),
            };
        }
        self.enter_undo_failed(toast_id, reason_code, now_ms, effects);
        UndoAutoFitToastResponse {
            result: UndoAutoFitToastResult::UndoFailedRetryRequired,
            toast: Some(self.record(toast_id).snapshot.clone()),
        }
    }

    /// 接受后发现恢复入口已忙/已空（并发外部撤销抢先）：撤销接受推进，
    /// 回到 shown 且修订退回接受前（中间态从未对外发射），回 busy 结果。
    pub(crate) fn revert_accepted_undo(
        &mut self,
        toast_id: &str,
        now_ms: u64,
    ) -> AutoFitToastSnapshot {
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.phase = AutoFitToastPhase::Shown;
        record.snapshot.revision = record.snapshot.revision.saturating_sub(1).max(1);
        record.snapshot.changed_at_ms = now_ms;
        record.snapshot.clone()
    }

    /// 悬停保活（检查 ①–⑤、⑥、⑦ 同撤销，之后按 hold/release 语义）。
    pub(crate) fn set_hold(
        &mut self,
        request: &SetAutoFitToastHoldRequest,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        let toast_id =
            match self.check_binding(&request.session_id, &request.toast_id, &request.undo_token) {
                BindingCheck::Proceed(id) => id,
                BindingCheck::Reject(toast) => {
                    return SetAutoFitToastHoldResponse {
                        result: AutoFitHoldResult::StaleState,
                        toast,
                    };
                }
            };
        let snapshot = self.record(&toast_id).snapshot.clone();
        if let Some(response) = self.terminal_hold_result(&snapshot, request.expected_revision) {
            return response;
        }
        if request.expected_revision != snapshot.revision {
            return SetAutoFitToastHoldResponse {
                result: AutoFitHoldResult::StaleState,
                toast: Some(snapshot),
            };
        }
        self.apply_hold_action(&toast_id, request.action, now_ms, effects)
    }

    /// 打开主窗最小意图：仅 undo_failed 且期望修订相等才 opened（不触发重试）。
    pub(crate) fn open_main_for_undo(
        &self,
        request: &OpenMainForUndoRequest,
    ) -> OpenMainForUndoResponse {
        let toast_id =
            match self.check_binding(&request.session_id, &request.toast_id, &request.undo_token) {
                BindingCheck::Proceed(id) => id,
                BindingCheck::Reject(toast) => {
                    return OpenMainForUndoResponse {
                        result: OpenMainForUndoResult::StaleState,
                        toast,
                    };
                }
            };
        let snapshot = self.record(&toast_id).snapshot.clone();
        let stale = OpenMainForUndoResponse {
            result: OpenMainForUndoResult::StaleState,
            toast: Some(snapshot.clone()),
        };
        match snapshot.phase {
            AutoFitToastPhase::UndoFailed => {
                if request.expected_revision == snapshot.revision {
                    OpenMainForUndoResponse {
                        result: OpenMainForUndoResult::Opened,
                        toast: Some(snapshot),
                    }
                } else {
                    stale
                }
            }
            AutoFitToastPhase::Shown => {
                if request.expected_revision == snapshot.revision {
                    OpenMainForUndoResponse {
                        result: OpenMainForUndoResult::NotFailed,
                        toast: Some(snapshot),
                    }
                } else {
                    stale
                }
            }
            AutoFitToastPhase::Expired => {
                let result = if request.expected_revision <= snapshot.revision {
                    OpenMainForUndoResult::Expired
                } else {
                    OpenMainForUndoResult::StaleState
                };
                OpenMainForUndoResponse {
                    result,
                    toast: Some(snapshot),
                }
            }
            AutoFitToastPhase::Superseded => {
                let result = if request.expected_revision <= snapshot.revision {
                    OpenMainForUndoResult::Superseded
                } else {
                    OpenMainForUndoResult::StaleState
                };
                OpenMainForUndoResponse {
                    result,
                    toast: Some(snapshot),
                }
            }
            AutoFitToastPhase::Consumed | AutoFitToastPhase::Closed => {
                let result = if request.expected_revision <= snapshot.revision {
                    OpenMainForUndoResult::NotFailed
                } else {
                    OpenMainForUndoResult::StaleState
                };
                OpenMainForUndoResponse {
                    result,
                    toast: Some(snapshot),
                }
            }
        }
    }
}
