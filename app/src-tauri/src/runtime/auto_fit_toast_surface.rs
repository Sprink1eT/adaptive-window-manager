//! 空面复核与独立兜底。这里保存承载窗状态，线缆相位仍由提示服务推进。

use std::collections::HashMap;

use crate::ipc::auto_fit::{
    AutoFitToastPhase, ReportToastSurfaceEmptyRequest, ReportToastSurfaceEmptyResponse,
    ReportToastSurfaceEmptyResult, AUTO_FIT_HARD_CAP_MS,
};

use super::auto_fit_toast::{AutoFitToastService, ToastEffects};

/// 旧普通卡最长展示 60 秒，再留 5 秒给退场和同步。
const FALLBACK_DELAY_MS: u64 = AUTO_FIT_HARD_CAP_MS + 5_000;

pub(super) type ToastWatermark = (u64, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ToastHideFallback {
    pub watermark: ToastWatermark,
    pub deadline_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ToastTimerAction {
    Wait(u64),
    Hide(ToastHideFallback),
    Idle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastHideBlocker {
    Restoring,
    UndoFailed,
}

#[derive(Default)]
pub(super) struct ToastSurface {
    // consumed 在恢复完成前只是暂态。旧轮未解决的失败也继续占用叠放面。
    blockers: HashMap<String, ToastHideBlocker>,
    fallback: Option<ToastHideFallback>,
    fallback_posted: bool,
    pending_empty: Option<ReportToastSurfaceEmptyRequest>,
}

impl AutoFitToastService {
    pub(super) fn toast_watermark(&self) -> ToastWatermark {
        self.latest_id.as_deref().map_or((0, 0), |id| {
            let snapshot = &self.record(id).snapshot;
            (snapshot.toast_seq, snapshot.revision)
        })
    }

    pub(super) fn can_hide_toast_surface(&self, watermark: ToastWatermark) -> bool {
        self.toast_watermark() == watermark
            && self.surface.blockers.is_empty()
            && self.latest_id.as_deref().is_none_or(|id| {
                !matches!(
                    self.record(id).snapshot.phase,
                    AutoFitToastPhase::Shown | AutoFitToastPhase::UndoFailed
                )
            })
    }

    pub(super) fn block_toast_surface_hide(&mut self, toast_id: &str, blocker: ToastHideBlocker) {
        if blocker == ToastHideBlocker::UndoFailed {
            // 失败卡出现即作废旧报告，之后重试或放弃也不能用它隐藏。
            self.surface.pending_empty = None;
        }
        self.surface.blockers.insert(toast_id.to_owned(), blocker);
        self.surface.fallback = None;
    }

    pub(super) fn toast_restore_pending(&self, group: Option<u64>) -> bool {
        self.surface.blockers.iter().any(|(id, blocker)| {
            *blocker == ToastHideBlocker::Restoring && Some(self.record(id).bound_group) == group
        })
    }

    pub(super) fn unblock_toast_surface_hide(
        &mut self,
        toast_id: &str,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        self.surface.blockers.remove(toast_id);
        self.arm_toast_hide_fallback(now_ms, effects);
        if self.surface.blockers.is_empty() {
            if let Some(request) = self.surface.pending_empty.take() {
                // 复用完整判定，绝不把“恢复成功”当成前端已空的证据。
                let response = self.report_toast_surface_empty(&request, now_ms, effects);
                if response.result == ReportToastSurfaceEmptyResult::Hidden {
                    effects.confirmed_empty = Some(self.toast_watermark());
                }
            }
        }
    }

    pub(super) fn arm_toast_hide_fallback(&mut self, now_ms: u64, effects: &mut ToastEffects) {
        let watermark = self.toast_watermark();
        if !self.can_hide_toast_surface(watermark) {
            self.surface.fallback = None;
            return;
        }
        if self
            .surface
            .fallback
            .is_some_and(|timer| timer.watermark == watermark)
        {
            return;
        }
        let timer = ToastHideFallback {
            watermark,
            deadline_ms: now_ms.saturating_add(FALLBACK_DELAY_MS),
        };
        self.surface.fallback = Some(timer);
        self.surface.fallback_posted = false;
        effects.fallback = Some(timer);
    }

    pub(super) fn toast_hide_fallback_due(&self, timer: ToastHideFallback, now_ms: u64) -> bool {
        self.surface.fallback == Some(timer)
            && now_ms >= timer.deadline_ms
            && self.can_hide_toast_surface(timer.watermark)
    }

    /// 只按锁内最新状态决定下一步。悬停、释放与换轮都能提前唤醒并重算。
    pub(super) fn poll_toast_timer(
        &mut self,
        now: u64,
        effects: &mut ToastEffects,
    ) -> ToastTimerAction {
        self.expire_if_due(now, effects);
        if let Some(deadline) = self
            .latest()
            .filter(|s| s.phase == AutoFitToastPhase::Shown)
            .and_then(|s| s.expires_at_ms)
        {
            return ToastTimerAction::Wait(deadline.saturating_sub(now));
        }
        let Some(timer) = self.surface.fallback else {
            return ToastTimerAction::Idle;
        };
        if self.surface.fallback_posted {
            return ToastTimerAction::Idle;
        }
        if now < timer.deadline_ms {
            return ToastTimerAction::Wait(timer.deadline_ms - now);
        }
        if self.toast_hide_fallback_due(timer, now) {
            self.surface.fallback_posted = true;
            return ToastTimerAction::Hide(timer);
        }
        ToastTimerAction::Idle
    }

    pub(super) fn report_toast_surface_empty(
        &mut self,
        request: &ReportToastSurfaceEmptyRequest,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> ReportToastSurfaceEmptyResponse {
        use ReportToastSurfaceEmptyResult::{Hidden, StaleState, StillActive};
        if request.session_id != self.session_id {
            return ReportToastSurfaceEmptyResponse {
                result: StaleState,
                toast: None,
            };
        }
        let watermark = (request.last_toast_seq, request.last_revision);
        if self.toast_watermark() != watermark {
            return ReportToastSurfaceEmptyResponse {
                result: StaleState,
                toast: self.latest(),
            };
        }
        if self.latest().is_some_and(|snapshot| !snapshot.held) {
            self.expire_if_due(now_ms, effects);
        }
        let toast = self.latest();
        let result = if toast.as_ref().is_some_and(|snapshot| {
            matches!(
                snapshot.phase,
                AutoFitToastPhase::Shown | AutoFitToastPhase::UndoFailed
            )
        }) {
            StillActive
        } else if self.can_hide_toast_surface(self.toast_watermark()) {
            Hidden
        } else {
            // 仅暂存本会话已精确对齐且只被在途恢复挡住的报告，重复上报合并为一条。
            // 立即返回，避免在命令线程上等恢复或让前端误以为已隐藏。
            if self
                .surface
                .blockers
                .values()
                .all(|b| *b == ToastHideBlocker::Restoring)
            {
                self.surface.pending_empty = Some(request.clone());
            }
            StaleState
        };
        ReportToastSurfaceEmptyResponse { result, toast }
    }
}

#[test]
fn timer_rechecks_deadlines_and_posts_only_one_hide_for_the_same_round() {
    use crate::ipc::auto_fit::AutoFitHoldAction;
    use ToastTimerAction::{Hide, Idle, Wait};

    let mut service = AutoFitToastService::new("session".into(), 0);
    let mut effects = ToastEffects::default();
    let first = service.issue(1, 1, None, 1000, &mut effects);
    let id = &first.toast_id;
    assert_eq!(service.poll_toast_timer(1000, &mut effects), Wait(10_000));
    service.apply_hold_action(id, AutoFitHoldAction::Hold, 2000, &mut effects);
    assert_eq!(service.poll_toast_timer(11_000, &mut effects), Wait(50_000));
    service.apply_hold_action(id, AutoFitHoldAction::Release, 11_000, &mut effects);
    assert_eq!(service.poll_toast_timer(11_000, &mut effects), Wait(2000));

    let mut expiry = ToastEffects::default();
    assert_eq!(service.poll_toast_timer(13_000, &mut expiry), Wait(65_000));
    assert_eq!(expiry.emits[0].phase, AutoFitToastPhase::Expired);
    let timer = expiry.fallback.unwrap();
    assert_eq!(service.poll_toast_timer(77_999, &mut expiry), Wait(1));
    assert_eq!(service.poll_toast_timer(78_000, &mut expiry), Hide(timer));
    assert_eq!(service.poll_toast_timer(78_001, &mut expiry), Idle);
    assert_eq!(expiry.emits.len(), 1);

    // 模拟主线程尚未处理旧的隐藏任务，新卡已签发。
    service.issue(2, 1, None, 78_002, &mut effects);
    assert!(!service.toast_hide_fallback_due(timer, 78_003));
    assert_eq!(service.poll_toast_timer(78_003, &mut effects), Wait(9999));
}
