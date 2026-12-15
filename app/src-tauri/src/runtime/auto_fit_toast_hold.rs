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
        let cap = snapshot.issued_at_ms + AUTO_FIT_HARD_CAP_MS;
        let due = now_ms >= snapshot.expires_at_ms.unwrap_or(u64::MAX);
        if due {
            return self.expire_for_hold(toast_id, now_ms, effects);
        }
        match action {
            AutoFitHoldAction::Hold => self.apply_hold(toast_id, &snapshot, cap, now_ms, effects),
            AutoFitHoldAction::Release => {
                self.apply_release(toast_id, &snapshot, cap, now_ms, effects)
            }
        }
    }

    /// 悬停中/常规到期共用：推进 Expired(+修订）并发射事件并要求托管隐藏。
    fn expire_for_hold(
        &mut self,
        toast_id: &str,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        self.transition(toast_id, AutoFitToastPhase::Expired, now_ms, effects);
        effects.hide = Some(self.hide_request(toast_id, TOAST_HIDE_GRACE_MS));
        SetAutoFitToastHoldResponse {
            result: AutoFitHoldResult::Expired,
            toast: Some(self.record(toast_id).snapshot.clone()),
        }
    }

    /// hold 生效：置 held、截止推至硬上限、修订 +1 并发射（已悬停则幂等）。
    fn apply_hold(
        &mut self,
        toast_id: &str,
        snapshot: &AutoFitToastSnapshot,
        cap: u64,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        if snapshot.held {
            return SetAutoFitToastHoldResponse {
                result: AutoFitHoldResult::AlreadyHeld,
                toast: Some(snapshot.clone()),
            };
        }
        let updated = self.mutate_hold_state(toast_id, true, cap, now_ms, effects);
        SetAutoFitToastHoldResponse {
            result: AutoFitHoldResult::Held,
            toast: Some(updated),
        }
    }

    /// release 生效：清 held、新截止取 min(now+2000, 硬上限）、修订 +1 并发射。
    fn apply_release(
        &mut self,
        toast_id: &str,
        snapshot: &AutoFitToastSnapshot,
        cap: u64,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        if !snapshot.held {
            return SetAutoFitToastHoldResponse {
                result: AutoFitHoldResult::AlreadyReleased,
                toast: Some(snapshot.clone()),
            };
        }
        let new_expires = (now_ms + AUTO_FIT_RELEASE_GRACE_MS).min(cap);
        let updated = self.mutate_hold_state(toast_id, false, new_expires, now_ms, effects);
        SetAutoFitToastHoldResponse {
            result: AutoFitHoldResult::Released,
            toast: Some(updated),
        }
    }

    /// held 翻转的共同落点：写截止、修订 +1、落时刻，并把新快照入发射队列。
    fn mutate_hold_state(
        &mut self,
        toast_id: &str,
        held: bool,
        expires_at_ms: u64,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> AutoFitToastSnapshot {
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.held = held;
        record.snapshot.expires_at_ms = Some(expires_at_ms);
        record.snapshot.revision = record.snapshot.revision.saturating_add(1);
        record.snapshot.changed_at_ms = now_ms;
        let snapshot = record.snapshot.clone();
        effects.emits.push(snapshot.clone());
        snapshot
    }
}
