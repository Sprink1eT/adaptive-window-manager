//! M3a 终态精确反馈与悬停推进（#170）：检查 ⑥ 的结果映射与
//! hold/release 的双封顶语义。纯逻辑（时刻注入）。

use crate::ipc::auto_fit::{
    AutoFitHoldAction, AutoFitHoldResult, AutoFitToastPhase, AutoFitToastSnapshot,
    SetAutoFitToastHoldResponse, UndoAutoFitToastResponse, UndoAutoFitToastResult,
    AUTO_FIT_HARD_CAP_MS, AUTO_FIT_RELEASE_GRACE_MS,
};

use super::auto_fit_toast::{stale_with, AutoFitToastService, ToastEffects, TOAST_HIDE_GRACE_MS};

impl AutoFitToastService {
    pub(crate) fn terminal_undo_result(
        &self,
        snapshot: &AutoFitToastSnapshot,
        expected_revision: u64,
    ) -> Option<UndoAutoFitToastResponse> {
        let within = expected_revision <= snapshot.revision;
        let done = |result| {
            Some(UndoAutoFitToastResponse {
                result,
                toast: Some(snapshot.clone()),
            })
        };
        let stale = || stale_with(snapshot.clone());
        match snapshot.phase {
            AutoFitToastPhase::Shown => None,
            AutoFitToastPhase::Consumed
            | AutoFitToastPhase::UndoFailed
            | AutoFitToastPhase::Closed => {
                if within {
                    done(UndoAutoFitToastResult::AlreadyConsumed)
                } else {
                    Some(stale())
                }
            }
            AutoFitToastPhase::Expired => {
                if within {
                    done(UndoAutoFitToastResult::Expired)
                } else {
                    Some(stale())
                }
            }
            AutoFitToastPhase::Superseded => {
                if within {
                    done(UndoAutoFitToastResult::Superseded)
                } else {
                    Some(stale())
                }
            }
        }
    }

    pub(crate) fn terminal_hold_result(
        &self,
        snapshot: &AutoFitToastSnapshot,
        expected_revision: u64,
    ) -> Option<SetAutoFitToastHoldResponse> {
        let within = expected_revision <= snapshot.revision;
        let done = |result| {
            Some(SetAutoFitToastHoldResponse {
                result,
                toast: Some(snapshot.clone()),
            })
        };
        match snapshot.phase {
            AutoFitToastPhase::Shown => None,
            AutoFitToastPhase::Consumed
            | AutoFitToastPhase::UndoFailed
            | AutoFitToastPhase::Closed => {
                if within {
                    done(AutoFitHoldResult::AlreadyConsumed)
                } else {
                    done(AutoFitHoldResult::StaleState)
                }
            }
            AutoFitToastPhase::Expired => {
                if within {
                    done(AutoFitHoldResult::Expired)
                } else {
                    done(AutoFitHoldResult::StaleState)
                }
            }
            AutoFitToastPhase::Superseded => {
                if within {
                    done(AutoFitHoldResult::Superseded)
                } else {
                    done(AutoFitHoldResult::StaleState)
                }
            }
        }
    }

    pub(crate) fn apply_hold_action(
        &mut self,
        toast_id: &str,
        action: AutoFitHoldAction,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        let snapshot = self.record(toast_id).snapshot.clone();
        let expires = snapshot.expires_at_ms.unwrap_or(u64::MAX);
        let cap = snapshot.issued_at_ms + AUTO_FIT_HARD_CAP_MS;
        let due = now_ms >= expires;
        let current = |service: &Self| service.record(toast_id).snapshot.clone();
        match action {
            AutoFitHoldAction::Hold => {
                if due {
                    self.transition(toast_id, AutoFitToastPhase::Expired, now_ms, effects);
                    effects.hide = Some(self.hide_request(toast_id, TOAST_HIDE_GRACE_MS));
                    return SetAutoFitToastHoldResponse {
                        result: AutoFitHoldResult::Expired,
                        toast: Some(current(self)),
                    };
                }
                if snapshot.held {
                    return SetAutoFitToastHoldResponse {
                        result: AutoFitHoldResult::AlreadyHeld,
                        toast: Some(snapshot),
                    };
                }
                let record = self.records.get_mut(toast_id).expect("墓碑必存在");
                record.snapshot.held = true;
                record.snapshot.expires_at_ms = Some(cap);
                record.snapshot.revision = record.snapshot.revision.saturating_add(1);
                record.snapshot.changed_at_ms = now_ms;
                let snapshot = record.snapshot.clone();
                effects.emits.push(snapshot.clone());
                SetAutoFitToastHoldResponse {
                    result: AutoFitHoldResult::Held,
                    toast: Some(snapshot),
                }
            }
            AutoFitHoldAction::Release => {
                if due {
                    self.transition(toast_id, AutoFitToastPhase::Expired, now_ms, effects);
                    effects.hide = Some(self.hide_request(toast_id, TOAST_HIDE_GRACE_MS));
                    return SetAutoFitToastHoldResponse {
                        result: AutoFitHoldResult::Expired,
                        toast: Some(current(self)),
                    };
                }
                if !snapshot.held {
                    return SetAutoFitToastHoldResponse {
                        result: AutoFitHoldResult::AlreadyReleased,
                        toast: Some(snapshot),
                    };
                }
                let new_expires = (now_ms + AUTO_FIT_RELEASE_GRACE_MS).min(cap);
                let record = self.records.get_mut(toast_id).expect("墓碑必存在");
                record.snapshot.held = false;
                record.snapshot.expires_at_ms = Some(new_expires);
                record.snapshot.revision = record.snapshot.revision.saturating_add(1);
                record.snapshot.changed_at_ms = now_ms;
                let snapshot = record.snapshot.clone();
                effects.emits.push(snapshot.clone());
                SetAutoFitToastHoldResponse {
                    result: AutoFitHoldResult::Released,
                    toast: Some(snapshot),
                }
            }
        }
    }
}
