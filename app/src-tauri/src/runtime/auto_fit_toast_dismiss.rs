//! M3a 逐卡关闭（#214）：`dismiss_auto_fit_toast` 的后端检查 ③–⑨。
//! 只关闭展示，不重试、不放弃、不清撤销记录；纯逻辑（时刻注入）。

use crate::ipc::auto_fit::{
    AutoFitToastPhase, AutoFitToastSnapshot, DismissAutoFitToastRequest,
    DismissAutoFitToastResponse, DismissAutoFitToastResult,
};

use super::auto_fit_toast::{AutoFitToastService, BindingCheck, ToastEffects};

fn reply(
    result: DismissAutoFitToastResult,
    toast: Option<AutoFitToastSnapshot>,
) -> DismissAutoFitToastResponse {
    DismissAutoFitToastResponse { result, toast }
}

impl AutoFitToastService {
    /// 检查顺序（契约，不得重排）：③ 会话 → ④ 墓碑 → ⑤ 令牌（三者同撤销的 check_binding）→
    /// ⑥ 已关闭 → ⑦ 其他终态 → ⑧ 活跃态修订相等 → ⑨ 生效。
    pub(crate) fn dismiss_toast(
        &mut self,
        request: &DismissAutoFitToastRequest,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> DismissAutoFitToastResponse {
        use DismissAutoFitToastResult::{AlreadyDismissed, AlreadyEnded, StaleState};
        let toast_id =
            match self.check_binding(&request.session_id, &request.toast_id, &request.undo_token) {
                BindingCheck::Proceed(id) => id,
                BindingCheck::Reject(toast) => return reply(StaleState, toast),
            };
        let snapshot = self.record(&toast_id).snapshot.clone();
        let within = request.expected_revision <= snapshot.revision;
        // ⑥ 已关闭：幂等；期望修订超过当前修订属伪造或乱序，回 stale_state。
        if snapshot.dismissed == Some(true) {
            let result = if within { AlreadyDismissed } else { StaleState };
            return reply(result, Some(snapshot));
        }
        // ⑦ 其余终态：这张卡已因别的原因结束，前端照样移除。
        if matches!(
            snapshot.phase,
            AutoFitToastPhase::Consumed
                | AutoFitToastPhase::Expired
                | AutoFitToastPhase::Superseded
                | AutoFitToastPhase::Closed
        ) {
            let result = if within { AlreadyEnded } else { StaleState };
            return reply(result, Some(snapshot));
        }
        // ⑧ shown / undo_failed 要求期望修订精确相等。
        if request.expected_revision != snapshot.revision {
            return reply(StaleState, Some(snapshot));
        }
        // ⑨ 生效。
        if snapshot.phase == AutoFitToastPhase::Shown {
            self.dismiss_shown(&toast_id, now_ms, effects);
        } else {
            self.dismiss_failed(&toast_id, now_ms, effects);
        }
        reply(
            DismissAutoFitToastResult::Dismissed,
            Some(self.record(&toast_id).snapshot.clone()),
        )
    }

    /// shown → expired + dismissed：不论是否悬停、是否已到期。去 hold、held 置 false，
    /// 截止 = max(now, issued+1)。绑定组仍留在撤销历史，托盘与热键的无绑定撤销照常可用。
    fn dismiss_shown(&mut self, toast_id: &str, now_ms: u64, effects: &mut ToastEffects) {
        self.transition(toast_id, AutoFitToastPhase::Expired, now_ms, effects);
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.dismissed = Some(true);
        record.snapshot.expires_at_ms = Some(now_ms.max(record.snapshot.issued_at_ms + 1));
        let snapshot = record.snapshot.clone();
        if let Some(last) = effects.emits.last_mut() {
            *last = snapshot;
        }
        self.arm_toast_hide_fallback(now_ms, effects);
    }

    /// undo_failed + dismissed：相位不变，修订 +1。不重试、不放弃、不清主窗撤销记录；
    /// 该卡不再阻止隐藏空面。
    fn dismiss_failed(&mut self, toast_id: &str, now_ms: u64, effects: &mut ToastEffects) {
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.dismissed = Some(true);
        record.snapshot.revision = record.snapshot.revision.saturating_add(1);
        record.snapshot.changed_at_ms = now_ms;
        effects.emits.push(record.snapshot.clone());
        self.release_dismissed_failed_block(toast_id, now_ms, effects);
    }
}
