//! M3a 终态精确反馈与悬停推进（#170，#214 改）：检查 ⑥ 的结果映射与
//! hold/release 的暂停算术（每次连续悬停最多暂停 30 秒，离开后接着走剩余时长）。
//! 纯逻辑（时刻注入）。

use crate::ipc::auto_fit::{
    AutoFitHoldAction, AutoFitHoldResult, AutoFitToastHold, AutoFitToastPhase,
    AutoFitToastSnapshot, SetAutoFitToastHoldResponse, UndoAutoFitToastResponse,
    UndoAutoFitToastResult, AUTO_FIT_HOLD_PAUSE_CAP_MS,
};

use super::auto_fit_toast::{stale_with, AutoFitToastService, ToastEffects};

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
        let due = now_ms >= snapshot.expires_at_ms.unwrap_or(u64::MAX);
        if due {
            return self.expire_for_hold(toast_id, now_ms, effects);
        }
        match action {
            AutoFitHoldAction::Hold => self.apply_hold(toast_id, &snapshot, now_ms, effects),
            AutoFitHoldAction::Release => self.apply_release(toast_id, &snapshot, now_ms, effects),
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
        self.arm_toast_hide_fallback(now_ms, effects);
        SetAutoFitToastHoldResponse {
            result: AutoFitHoldResult::Expired,
            toast: Some(self.record(toast_id).snapshot.clone()),
        }
    }

    /// hold 生效（#214）：冻结剩余 r = 截止 − now，记 hold = {now, now+30000, r}，
    /// 新截止 = now + 30000 + r，修订 +1 并发射。已悬停回 already_held，不续期。
    fn apply_hold(
        &mut self,
        toast_id: &str,
        snapshot: &AutoFitToastSnapshot,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        if snapshot.held {
            return SetAutoFitToastHoldResponse {
                result: AutoFitHoldResult::AlreadyHeld,
                toast: Some(snapshot.clone()),
            };
        }
        // 未到期才会走到这里（apply_hold_action 已先判到期），剩余至少 1 毫秒。
        let remaining_ms = snapshot
            .expires_at_ms
            .unwrap_or(now_ms)
            .saturating_sub(now_ms);
        let resume_at_ms = now_ms + AUTO_FIT_HOLD_PAUSE_CAP_MS;
        let hold = AutoFitToastHold {
            started_at_ms: now_ms,
            resume_at_ms,
            remaining_ms,
        };
        let updated = self.mutate_hold_state(
            toast_id,
            Some(hold),
            resume_at_ms + remaining_ms,
            now_ms,
            effects,
        );
        SetAutoFitToastHoldResponse {
            result: AutoFitHoldResult::Held,
            toast: Some(updated),
        }
    }

    /// release 生效（#214）：暂停期内（now < resumeAt）新截止 = now + 冻结的剩余；
    /// 暂停期满后倒数已恢复，截止不变。清 held 与 hold，修订 +1 并发射。
    fn apply_release(
        &mut self,
        toast_id: &str,
        snapshot: &AutoFitToastSnapshot,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> SetAutoFitToastHoldResponse {
        let (true, Some(hold)) = (snapshot.held, snapshot.hold) else {
            return SetAutoFitToastHoldResponse {
                result: AutoFitHoldResult::AlreadyReleased,
                toast: Some(snapshot.clone()),
            };
        };
        let new_expires = if now_ms < hold.resume_at_ms {
            now_ms + hold.remaining_ms
        } else {
            snapshot.expires_at_ms.unwrap_or(now_ms)
        };
        let updated = self.mutate_hold_state(toast_id, None, new_expires, now_ms, effects);
        SetAutoFitToastHoldResponse {
            result: AutoFitHoldResult::Released,
            toast: Some(updated),
        }
    }

    /// held 翻转的共同落点：写 hold 与截止、修订 +1、落时刻，并把新快照入发射队列。
    fn mutate_hold_state(
        &mut self,
        toast_id: &str,
        hold: Option<AutoFitToastHold>,
        expires_at_ms: u64,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> AutoFitToastSnapshot {
        let record = self.records.get_mut(toast_id).expect("墓碑必存在");
        record.snapshot.held = hold.is_some();
        record.snapshot.hold = hold;
        record.snapshot.expires_at_ms = Some(expires_at_ms);
        record.snapshot.revision = record.snapshot.revision.saturating_add(1);
        record.snapshot.changed_at_ms = now_ms;
        let snapshot = record.snapshot.clone();
        effects.emits.push(snapshot.clone());
        snapshot
    }
}
