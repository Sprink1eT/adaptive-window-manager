//! 空面复核与独立兜底。这里保存承载窗状态，线缆相位仍由提示服务推进。

use std::collections::{HashMap, HashSet};

use crate::ipc::auto_fit::{
    AutoFitToastPhase, AutoFitToastSnapshot, RenewToastSurfaceLeaseRequest,
    RenewToastSurfaceLeaseResponse, RenewToastSurfaceLeaseResult, ReportToastSurfaceEmptyRequest,
    ReportToastSurfaceEmptyResponse, ReportToastSurfaceEmptyResult, TOAST_FALLBACK_FLOOR_MS,
    TOAST_SURFACE_LEASE_GRACE_MS,
};

use super::auto_fit_toast::{AutoFitToastService, ToastEffects};

/// 兜底首次布防的延迟：仍按原 60 秒展示加 5 秒退场；之后只由前端续租推迟（#214）。
const FALLBACK_DELAY_MS: u64 = TOAST_FALLBACK_FLOOR_MS;

pub(super) type ToastWatermark = (u64, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ToastHideFallback {
    pub watermark: ToastWatermark,
    pub deadline_ms: u64,
    pub failure_lease: bool,
    pub surface_generation: u64,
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
    pending_empty: Option<ReportToastSurfaceEmptyRequest>,
    surface_generation: u64,
    current_epoch: Option<String>,
    used_epochs: HashSet<String>,
}

impl AutoFitToastService {
    /// 新宿主成功创建后换代；失败展示给予一次首次同步宽限。
    pub(super) fn current_surface_epoch(&self) -> Option<String> {
        self.surface.current_epoch.clone()
    }

    pub(super) fn is_new_surface_epoch(&self, epoch: &str) -> bool {
        self.surface.surface_generation < u64::MAX && !self.surface.used_epochs.contains(epoch)
    }

    /// 新宿主成功创建后换代；失败展示给予一次首次同步宽限。
    pub(super) fn toast_surface_created(
        &mut self,
        epoch: String,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        assert!(self.is_new_surface_epoch(&epoch), "宿主代次不能复用");
        self.surface.surface_generation += 1;
        self.surface.pending_empty = None;
        self.surface.used_epochs.insert(epoch.clone());
        self.surface.current_epoch = Some(epoch);
        if let Some(mut timer) = self.surface.fallback {
            timer.surface_generation = self.surface.surface_generation;
            if timer.failure_lease {
                timer.deadline_ms = timer
                    .deadline_ms
                    .max(now_ms.saturating_add(TOAST_SURFACE_LEASE_GRACE_MS));
            }
            self.surface.fallback = Some(timer);
            effects.fallback = Some(timer);
        }
    }

    pub(super) fn toast_watermark(&self) -> ToastWatermark {
        self.latest_id.as_deref().map_or((0, 0), |id| {
            let snapshot = &self.record(id).snapshot;
            (snapshot.toast_seq, snapshot.revision)
        })
    }

    pub(super) fn can_hide_toast_surface(&self, watermark: ToastWatermark) -> bool {
        self.toast_watermark() == watermark
            && self.surface.blockers.is_empty()
            && self
                .latest_id
                .as_deref()
                .is_none_or(|id| !self.toast_keeps_surface(&self.record(id).snapshot))
    }

    /// 投递到主线程的空面决定必须保留产生该决定时的宿主代次。
    pub(super) fn can_hide_toast_surface_for_epoch(
        &self,
        watermark: ToastWatermark,
        epoch: &str,
    ) -> bool {
        self.current_surface_epoch().as_deref() == Some(epoch)
            && self.can_hide_toast_surface(watermark)
    }

    /// 这张卡是否仍须占着提示面：shown，或用户还没关闭的 undo_failed（#214）。
    pub(super) fn toast_keeps_surface(&self, snapshot: &AutoFitToastSnapshot) -> bool {
        match snapshot.phase {
            AutoFitToastPhase::Shown => true,
            AutoFitToastPhase::UndoFailed => snapshot.dismissed != Some(true),
            _ => false,
        }
    }

    pub(super) fn block_toast_surface_hide(&mut self, toast_id: &str, blocker: ToastHideBlocker) {
        if blocker == ToastHideBlocker::UndoFailed {
            // 失败卡出现即作废旧报告，之后重试或放弃也不能用它隐藏。
            self.surface.pending_empty = None;
        }
        self.surface.blockers.insert(toast_id.to_owned(), blocker);
        if blocker == ToastHideBlocker::Restoring
            && !self
                .surface
                .blockers
                .values()
                .any(|b| *b == ToastHideBlocker::UndoFailed)
        {
            self.surface.fallback = None;
        }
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
                    effects.confirmed_empty_epoch = Some(request.surface_epoch.clone());
                }
            }
        }
    }

    pub(super) fn arm_toast_hide_fallback(&mut self, now_ms: u64, effects: &mut ToastEffects) {
        let watermark = self.toast_watermark();
        let failure_lease = self
            .surface
            .blockers
            .values()
            .any(|b| *b == ToastHideBlocker::UndoFailed);
        if !failure_lease && !self.can_hide_toast_surface(watermark) {
            self.surface.fallback = None;
            return;
        }
        let existing = self.surface.fallback;
        let deadline_ms = if failure_lease {
            existing
                .filter(|timer| timer.failure_lease)
                .map_or(now_ms.saturating_add(FALLBACK_DELAY_MS), |timer| {
                    timer.deadline_ms
                })
        } else {
            existing
                .filter(|timer| !timer.failure_lease && timer.watermark == watermark)
                .map_or(now_ms.saturating_add(FALLBACK_DELAY_MS), |timer| {
                    timer.deadline_ms
                })
        };
        let timer = ToastHideFallback {
            watermark,
            deadline_ms,
            failure_lease,
            surface_generation: self.surface.surface_generation,
        };
        if existing != Some(timer) || (deadline_ms <= now_ms && failure_lease) {
            self.surface.fallback = Some(timer);
            effects.fallback = Some(timer);
        }
    }

    /// 新的失败展示从该次失败起至少保留 65 秒，不缩短其他失败的现有租约。
    pub(super) fn arm_failed_toast_lease(&mut self, now_ms: u64, effects: &mut ToastEffects) {
        let old_deadline = self
            .surface
            .fallback
            .filter(|timer| timer.failure_lease)
            .map_or(0, |timer| timer.deadline_ms);
        let timer = ToastHideFallback {
            watermark: self.toast_watermark(),
            deadline_ms: old_deadline.max(now_ms.saturating_add(FALLBACK_DELAY_MS)),
            failure_lease: true,
            surface_generation: self.surface.surface_generation,
        };
        self.surface.fallback = Some(timer);
        effects.fallback = Some(timer);
    }

    pub(super) fn toast_hide_fallback_due(&self, timer: ToastHideFallback, now_ms: u64) -> bool {
        if self.surface.fallback != Some(timer)
            || timer.surface_generation != self.surface.surface_generation
            || now_ms < timer.deadline_ms
            || self.toast_watermark() != timer.watermark
        {
            return false;
        }
        if !timer.failure_lease {
            return self.can_hide_toast_surface(timer.watermark);
        }
        !self
            .surface
            .blockers
            .values()
            .any(|b| *b == ToastHideBlocker::Restoring)
            && self
                .latest_id
                .as_deref()
                .is_none_or(|id| self.record(id).snapshot.phase != AutoFitToastPhase::Shown)
    }

    pub(super) fn report_toast_surface_empty(
        &mut self,
        request: &ReportToastSurfaceEmptyRequest,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> ReportToastSurfaceEmptyResponse {
        use ReportToastSurfaceEmptyResult::{Hidden, StaleState, StillActive};
        if self.current_surface_epoch().as_deref() != Some(request.surface_epoch.as_str())
            || request.session_id != self.session_id
        {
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
        // 悬停中的截止已含暂停（#214），到点后同样推进为 expired，不再按 held 跳过。
        self.expire_if_due(now_ms, effects);
        let toast = self.latest();
        let result = if toast
            .as_ref()
            .is_some_and(|snapshot| self.toast_keeps_surface(snapshot))
        {
            StillActive
        } else if self.can_hide_toast_surface(self.toast_watermark()) {
            Hidden
        } else {
            // 仅暂存已对齐且只被占用挡住的报告。若本次推进了到期，则用推进后的水位复核。
            let (last_toast_seq, last_revision) = self.toast_watermark();
            self.surface.pending_empty = Some(ReportToastSurfaceEmptyRequest {
                session_id: request.session_id.clone(),
                surface_epoch: request.surface_epoch.clone(),
                last_toast_seq,
                last_revision,
            });
            StaleState
        };
        ReportToastSurfaceEmptyResponse { result, toast }
    }
}

impl AutoFitToastService {
    /// 失败卡重新占用提示面（重试再失败、重试异常收尾）：已被用户关闭的失败卡不再占用，
    /// 反而要撤掉它自己的占用并重新核对兜底与待复核的空面报告（#214）。
    pub(crate) fn restore_failed_surface_block(
        &mut self,
        toast_id: &str,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        if self.record(toast_id).snapshot.dismissed == Some(true) {
            self.unblock_toast_surface_hide(toast_id, now_ms, effects);
        } else {
            self.block_toast_surface_hide(toast_id, ToastHideBlocker::UndoFailed);
            self.arm_failed_toast_lease(now_ms, effects);
        }
    }

    /// 用户关闭了一张失败卡：它不再阻止隐藏空面。只撤销“失败卡占用”，
    /// 正在进行的重试（Restoring 占用）仍在，收尾时再统一核对。
    pub(super) fn release_dismissed_failed_block(
        &mut self,
        toast_id: &str,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) {
        if self.surface.blockers.get(toast_id) == Some(&ToastHideBlocker::UndoFailed) {
            self.unblock_toast_surface_hide(toast_id, now_ms, effects);
        } else {
            self.arm_toast_hide_fallback(now_ms, effects);
        }
    }

    /// 提示面租约（#214）：核对会话与最新水位后，把已布防的兜底截止延到
    /// max(原截止, now + 15000)；未布防回 not_needed。只推迟、绝不提前，也不改相位。
    pub(crate) fn renew_toast_surface_lease(
        &mut self,
        request: &RenewToastSurfaceLeaseRequest,
        now_ms: u64,
        effects: &mut ToastEffects,
    ) -> RenewToastSurfaceLeaseResponse {
        use RenewToastSurfaceLeaseResult::{NotNeeded, Renewed, StaleState};
        let watermark = (request.last_toast_seq, request.last_revision);
        let result = if self.current_surface_epoch().as_deref()
            != Some(request.surface_epoch.as_str())
            || request.session_id != self.session_id
            || self.toast_watermark() != watermark
        {
            StaleState
        } else if let Some(timer) = self.surface.fallback {
            if now_ms >= timer.deadline_ms {
                return RenewToastSurfaceLeaseResponse { result: StaleState };
            }
            let deadline_ms = timer
                .deadline_ms
                .max(now_ms.saturating_add(TOAST_SURFACE_LEASE_GRACE_MS));
            if deadline_ms != timer.deadline_ms {
                // 旧看护线程拿的是旧三元组，与新兜底不等，醒来后自动作废；另起一条新的。
                let renewed = ToastHideFallback {
                    deadline_ms,
                    ..timer
                };
                self.surface.fallback = Some(renewed);
                effects.fallback = Some(renewed);
            }
            Renewed
        } else {
            NotNeeded
        };
        RenewToastSurfaceLeaseResponse { result }
    }

    /// 测试用：直接给当前最新水位布防一个兜底截止，返回对应三元组。
    #[cfg(test)]
    pub(crate) fn arm_fallback_for_test(&mut self, deadline_ms: u64) -> (u64, u64) {
        let watermark = self.toast_watermark();
        self.surface.fallback = Some(ToastHideFallback {
            watermark,
            deadline_ms,
            failure_lease: false,
            surface_generation: self.surface.surface_generation,
        });
        watermark
    }

    /// 测试用：读当前兜底截止。
    #[cfg(test)]
    pub(crate) fn fallback_deadline_for_test(&self) -> Option<u64> {
        self.surface.fallback.map(|timer| timer.deadline_ms)
    }

    /// 测试用：兜底此刻是否到点且仍可隐藏（等价于看护线程醒来后的判定）。
    #[cfg(test)]
    pub(crate) fn fallback_fires_for_test(&self, now_ms: u64) -> bool {
        self.surface
            .fallback
            .is_some_and(|timer| self.toast_hide_fallback_due(timer, now_ms))
    }
}
