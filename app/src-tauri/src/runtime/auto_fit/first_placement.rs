//! 001-A 首次摆放会话态开关、桌面空闲预计算缓存与发现/写前核验（#352 / ADR 0020）。
//!
//! 约束：
//! - 独立会话级布尔开关，默认关闭；仅在主开关已开启、已授权且非验收演示模式时允许开启；
//! - 不递增 `switch.generation`（避免使运行中的观察器失效），而用自有 `generation` 与 `cache_revision`；
//! - 绝不持有 `first_placement` 锁调用 `enumerate_desktop_windows()`、`refresh_tray()` 或获取 `lifecycle`。

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use wm_core::auto_fit_policy::{
    AdjustPermission, DiscoveryDecision, DiscoveryObservation, DisplayState, ElevationState,
    GateSnapshot, IdentityState, InteractionState, NewWindowOrigin, PrivacyState, SkipReason,
    WaitInteractionState, WindowValidity,
};
use wm_core::frame_geometry::Rect;
use wm_core::layout::first_placement::{
    is_strict_bidirectional_improvement, prepare_monitor_placement, rect_intersection,
    select_first_placement, ExistingWindowSnapshot, FirstPlacementDecision,
    PreparedMonitorPlacement,
};

use super::discover::PendingAutoFit;
use super::SHOW_CMD_NORMAL;
use crate::runtime::demo_actions::{DesktopWindowRt, WindowBackend};
use crate::runtime::{AppRuntime, LaunchMode, StorePort};

/// 单显示器预计算槽位：以类型擦除身份保存已有窗口，免去给 `AutoFitState` 增加泛型参数。
#[derive(Clone)]
pub(super) struct PreparedEntry {
    pub(super) prepared: PreparedMonitorPlacement,
    pub(super) existing_identity: Arc<dyn Any + Send + Sync>,
}

/// 001-A 首次摆放会话态（挂在 `AutoFitState` 下的叶子锁，无泛型）。
#[derive(Default)]
pub(crate) struct FirstPlacementState {
    pub(super) enabled: bool,
    pub(super) generation: u64,
    pub(super) cache_revision: u64,
    pub(super) monitors: HashMap<String, PreparedEntry>,
}

/// 待写候选的首次摆放上下文（与缓存几何路径互斥）。
pub(crate) struct FirstPlacementPending<I> {
    pub(super) first_placement_generation: u64,
    pub(super) desktop_revision: u64,
    pub(super) deadline_ms: u64,
    pub(super) selected_at_ms: u64,
    pub(super) monitor_key: String,
    pub(super) work_area: Rect,
    pub(super) existing_identity: I,
    pub(super) existing_frame: Rect,
    pub(super) incoming_frame: Rect,
    pub(super) target_rect: Rect,
}

/// 发现期通过后的模式区分：严禁新模式失败时回退到旧尺寸恢复。
pub(crate) enum PendingMode<I> {
    Cached,
    FirstPlacement(FirstPlacementPending<I>),
}

/// 从只读桌面枚举构建各显示器的预计算槽位表（无锁纯计算，含跨屏侵入窗口）。
fn build_prepared_monitors<I: Clone + Send + Sync + 'static>(
    windows: Vec<DesktopWindowRt<I>>,
) -> HashMap<String, PreparedEntry> {
    let mut monitors: HashMap<String, Option<Rect>> = HashMap::new();
    for window in &windows {
        monitors
            .entry(window.monitor_key.clone())
            .and_modify(|slot| {
                if *slot != Some(window.work_area) {
                    *slot = None;
                }
            })
            .or_insert(Some(window.work_area));
    }
    let mut prepared_map = HashMap::new();
    for (monitor_key, maybe_work_area) in monitors {
        let Some(work_area) = maybe_work_area else {
            continue;
        };
        let list: Vec<&DesktopWindowRt<I>> = windows
            .iter()
            .filter(|w| {
                w.monitor_key == monitor_key
                    || rect_intersection(w.visible_frame, work_area).is_some()
            })
            .collect();
        let snapshots: Vec<ExistingWindowSnapshot> = list
            .iter()
            .enumerate()
            .map(|(idx, w)| ExistingWindowSnapshot {
                id: idx as u64,
                frame: w.visible_frame,
                display_state: w.display_state,
            })
            .collect();
        if let Ok(prepared) = prepare_monitor_placement(work_area, &snapshots) {
            if let Some(existing) = list.get(prepared.existing_id as usize) {
                prepared_map.insert(
                    monitor_key,
                    PreparedEntry {
                        prepared,
                        existing_identity: Arc::new(existing.identity.clone()),
                    },
                );
            }
        }
    }
    prepared_map
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 首次摆放会话态原始开关（不含主开关/暂停叠加）。
    pub fn is_first_placement_enabled(&self) -> bool {
        self.inner
            .auto_fit
            .first_placement
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .enabled
    }

    /// 持 `lifecycle` 锁时复位首次摆放会话态（主开关关闭/撤权/停机共用）。
    pub(crate) fn reset_first_placement_locked(&self) {
        let mut fp = self
            .inner
            .auto_fit
            .first_placement
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if fp.enabled || !fp.monitors.is_empty() {
            fp.enabled = false;
            fp.generation = fp.generation.saturating_add(1);
            fp.cache_revision = fp.cache_revision.saturating_add(1);
            fp.monitors.clear();
        }
    }

    /// 清空预计算缓存并递增修订号（拖拽中或暂停时调用，使在途候选失效）。
    pub(crate) fn invalidate_first_placement_cache(&self) {
        let mut fp = self
            .inner
            .auto_fit
            .first_placement
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        fp.cache_revision = fp.cache_revision.saturating_add(1);
        fp.monitors.clear();
    }

    fn lock_fp(&self) -> std::sync::MutexGuard<'_, FirstPlacementState> {
        self.inner
            .auto_fit
            .first_placement
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// 首次摆放预计算与写前复核状态快照（短持叶子锁）。
    pub(super) fn first_placement_still_valid(
        &self,
        expected_generation: u64,
        expected_revision: u64,
    ) -> bool {
        let fp = self.lock_fp();
        fp.enabled && fp.generation == expected_generation && fp.cache_revision == expected_revision
    }
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 切换首次摆放会话态开关（仅非 UI 线程调用；UI 走 `request_first_placement_toggle`）。
    pub fn set_first_placement_enabled(&self, enabled: bool) -> bool {
        let guard = self
            .inner
            .auto_fit
            .lifecycle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let ok = self.change_first_placement_locked(enabled);
        drop(guard);
        if ok {
            self.refresh_tray();
        }
        ok
    }

    /// 持 `lifecycle` 锁时切换首次摆放开关并按需刷新预计算缓存。
    pub(crate) fn change_first_placement_locked(&self, enabled: bool) -> bool {
        if enabled
            && (!self.auto_fit_authorized()
                || !self.is_auto_fit_dev_enabled()
                || self.inner.mode != LaunchMode::Normal
                || self.shutting_down())
        {
            return false;
        }
        let prepared = if enabled {
            self.inner
                .windows
                .enumerate_desktop_windows()
                .map(build_prepared_monitors)
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        let prepared_count = prepared.len();
        let fp_gen = {
            let mut fp = self.lock_fp();
            fp.enabled = enabled;
            fp.generation = fp.generation.saturating_add(1);
            fp.cache_revision = fp.cache_revision.saturating_add(1);
            fp.monitors = prepared;
            fp.generation
        };
        self.inner.logger.log(&format!(
            "auto_fit first_placement enabled={enabled} generation={fp_gen} prepared_monitors={prepared_count}"
        ));
        true
    }

    /// 在锁外枚举桌面并预计算，再短持叶子锁替换缓存（若已关闭则放弃写入）。
    pub(crate) fn refresh_first_placement_cache(&self) -> usize {
        if !self.is_first_placement_enabled() {
            return 0;
        }
        let prepared = self
            .inner
            .windows
            .enumerate_desktop_windows()
            .map(build_prepared_monitors)
            .unwrap_or_default();
        let count = prepared.len();
        let mut fp = self.lock_fp();
        if !fp.enabled {
            return 0;
        }
        fp.cache_revision = fp.cache_revision.saturating_add(1);
        fp.monitors = prepared;
        count
    }

    /// 写前桌面实况复核：必须确认全桌面内属于该屏或侵入工作区/新窗/目标框的除新窗外仅有原窗且框未变。
    pub(super) fn verify_live_desktop_for_first_placement(
        &self,
        pending: &FirstPlacementPending<B::Identity>,
        incoming_identity: &B::Identity,
    ) -> bool {
        let Some(windows) = self.inner.windows.enumerate_desktop_windows() else {
            return false;
        };
        let mut matching = windows.into_iter().filter(|w| {
            w.identity != *incoming_identity
                && (w.monitor_key == pending.monitor_key
                    || rect_intersection(w.visible_frame, pending.work_area).is_some()
                    || rect_intersection(w.visible_frame, pending.incoming_frame).is_some()
                    || rect_intersection(w.visible_frame, pending.target_rect).is_some())
        });
        let Some(only) = matching.next() else {
            return false;
        };
        if matching.next().is_some() {
            return false;
        }
        only.identity == pending.existing_identity
            && only.display_state == DisplayState::Normal
            && only.visible_frame == pending.existing_frame
            && only.work_area == pending.work_area
    }

    /// 写后回读桌面实况复核：现查新窗、显示器与桌面列表，确认两窗与工作区仍满足 ADR 0020。
    pub(super) fn verify_post_write_first_placement(
        &self,
        fp: &FirstPlacementPending<B::Identity>,
        identity: &B::Identity,
        actual: Rect,
    ) -> bool {
        let win = &self.inner.windows;
        let Some(post_snap) = win.snapshot_by_identity(identity) else {
            return false;
        };
        let post_info = win.snapshot_info(&post_snap);
        if !win.snapshot_has_trusted_dwm_frame(&post_snap)
            || post_info.show_cmd != SHOW_CMD_NORMAL
            || post_info.pre_visible != Some(actual)
        {
            return false;
        }
        let Some(live_monitor) = win.monitor_of_snapshot(&post_snap) else {
            return false;
        };
        if live_monitor.monitor_key != fp.monitor_key || live_monitor.work_area != fp.work_area {
            return false;
        }
        let Some(windows) = win.enumerate_desktop_windows() else {
            return false;
        };
        let (mut incoming_count, mut existing) = (0usize, None);
        for w in windows {
            if w.identity == *identity {
                // 写后列表必须恰有一条新窗记录，且与回读框、显示器及工作区一致。
                if incoming_count > 0
                    || w.display_state != DisplayState::Normal
                    || w.monitor_key != live_monitor.monitor_key
                    || w.work_area != live_monitor.work_area
                    || w.visible_frame != actual
                {
                    return false;
                }
                incoming_count += 1;
            } else if w.monitor_key == live_monitor.monitor_key
                || rect_intersection(w.visible_frame, live_monitor.work_area).is_some()
                || rect_intersection(w.visible_frame, actual).is_some()
            {
                if existing.is_some() {
                    return false;
                }
                existing = Some(w);
            }
        }
        let Some(existing) = existing.filter(|_| incoming_count == 1) else {
            return false;
        };
        existing.identity == fp.existing_identity
            && existing.display_state == DisplayState::Normal
            && existing.work_area == live_monitor.work_area
            && existing.visible_frame == fp.existing_frame
            && actual.width == fp.incoming_frame.width
            && actual.height == fp.incoming_frame.height
            && is_strict_bidirectional_improvement(
                live_monitor.work_area,
                existing.visible_frame,
                fp.incoming_frame,
                actual,
            )
    }

    /// 写后未达标时的受保护安全恢复：沿用原观察实例重验授权/探针/空闲/身份后才允许恢复。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn recover_first_placement_if_safe<F: FnOnce(bool)>(
        &self,
        identity: &B::Identity,
        snapshot: &B::Snapshot,
        source_generation: u64,
        appeared_at_ms: u64,
        original_gate: GateSnapshot,
        serial: u64,
        original_outcome_kind: &str,
        original_reason_code: &str,
        wait: &impl Fn() -> WaitInteractionState,
        mark_if_idle: &impl Fn(&B::Identity) -> Option<F>,
    ) -> (bool, String, String) {
        let skip = |reason: &str| {
            self.inner.logger.log(&format!(
                "auto_fit recovery skipped window={serial} reason={reason}"
            ));
            if original_outcome_kind == "succeeded" {
                (
                    true,
                    "unconfirmed".to_owned(),
                    "readback_postcheck_failed".to_owned(),
                )
            } else {
                (
                    true,
                    original_outcome_kind.to_owned(),
                    original_reason_code.to_owned(),
                )
            }
        };
        let (effective_now, gen_now) = self.auto_fit_switch();
        if !effective_now || gen_now != source_generation {
            return skip("unauthorized_or_paused");
        }
        if !self.eligible_since_resume(appeared_at_ms) {
            return skip("stale_observation_source");
        }
        let Some(local_only) = self.auto_fit_local_only() else {
            return skip("privacy_unverifiable");
        };
        let (fresh_gate, probe_display) =
            self.auto_fit_probe_gate(identity, original_gate, serial, local_only, false);
        let probe_safe = probe_display == Some(DisplayState::Normal)
            && fresh_gate.app_id == original_gate.app_id
            && fresh_gate.identity == IdentityState::Verified
            && fresh_gate.validity == WindowValidity::Valid
            && fresh_gate.privacy == PrivacyState::NotPrivate
            && fresh_gate.elevation == ElevationState::NotElevated
            && fresh_gate.permission == AdjustPermission::Allowed
            && fresh_gate.interaction == InteractionState::Idle;
        if !probe_safe {
            return skip("probe_not_safe");
        }
        if wait() != WaitInteractionState::NoInteraction {
            return skip("user_interacting");
        }
        let Some(cur) = self.inner.windows.snapshot_by_identity(identity) else {
            return skip("identity_unverifiable");
        };
        if self.inner.windows.identity_of(&cur) != *identity
            || self.inner.windows.snapshot_info(&cur).show_cmd != SHOW_CMD_NORMAL
        {
            return skip("identity_unverifiable");
        }
        let restore_before_mark = self.inner.windows.tick_ms();
        let Some(finish_restore_mark) = mark_if_idle(identity) else {
            return skip("mark_idle_failed");
        };
        if !self.eligible_since_resume(appeared_at_ms) {
            finish_restore_mark(false);
            return skip("stale_observation_source");
        }
        finish_restore_mark(true);
        let restore = self.inner.windows.restore_snapshot_no_restore(snapshot);
        self.finish_write_protection(identity, restore_before_mark, true);
        if restore.succeeded {
            (
                false,
                "recovered".to_owned(),
                "readback_postcheck_failed".to_owned(),
            )
        } else {
            (
                true,
                "recovery_failed".to_owned(),
                "readback_recovery_failed".to_owned(),
            )
        }
    }

    /// 首次摆放发现期登记与 O(1) 预计算槽位选择；跳过前也登记窗口实例杜绝二次适配。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn discover_first_placement_from_source(
        &self,
        source_generation: u64,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        display_state: Option<DisplayState>,
        appeared_at_ms: u64,
        observed_at_ms: u64,
        identity: B::Identity,
        app_key_text: Option<String>,
    ) -> Option<PendingAutoFit<B>> {
        let serial = gate.window_id.raw();
        let (effective, generation) = self.auto_fit_switch();
        if generation != source_generation || !self.eligible_since_resume(appeared_at_ms) {
            self.audit_skip(serial, appeared_at_ms, "stale_observation_source");
            return None;
        }
        let skip_seen = |reason: &str| {
            let first = {
                let mut policy = self
                    .inner
                    .auto_fit
                    .policy
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                policy.record_seen_window(gate.instance())
            };
            let final_reason = if first {
                reason
            } else {
                SkipReason::DuplicateWindowEvent.code()
            };
            self.inner.logger.log(&format!(
                "auto_fit skipped window={serial} reason={final_reason}"
            ));
            self.audit_skip(serial, appeared_at_ms, final_reason);
            None
        };
        if !effective {
            return skip_seen(SkipReason::SwitchDisabled.code());
        }
        if origin != NewWindowOrigin::NewlyAppeared {
            return skip_seen(match origin {
                NewWindowOrigin::Existing => SkipReason::ExistingWindow.code(),
                NewWindowOrigin::DuplicateEvent => SkipReason::DuplicateWindowEvent.code(),
                NewWindowOrigin::Unknown => SkipReason::UnknownWindowOrigin.code(),
                NewWindowOrigin::NewlyAppeared => unreachable!(),
            });
        }
        if let Some(state) = display_state {
            if state != DisplayState::Normal {
                return skip_seen("non_normal_state");
            }
        }
        let win = &self.inner.windows;
        let Some(snapshot) = win.snapshot_by_identity(&identity) else {
            return skip_seen("identity_unverifiable");
        };
        if !win.snapshot_has_trusted_dwm_frame(&snapshot) {
            return skip_seen("untrusted_frame_bounds");
        }
        let info = win.snapshot_info(&snapshot);
        let Some(incoming_frame) = info.pre_visible else {
            return skip_seen("non_normal_state");
        };
        if info.show_cmd != SHOW_CMD_NORMAL {
            return skip_seen("non_normal_state");
        }
        let Some(monitor) = win.monitor_of_snapshot(&snapshot) else {
            return skip_seen("monitor_unverifiable");
        };
        let (fp_gen, desktop_revision, entry) = {
            let fp = self.lock_fp();
            if !fp.enabled {
                return skip_seen("first_placement_disabled");
            }
            let Some(entry) = fp.monitors.get(&monitor.monitor_key).cloned() else {
                return skip_seen("no_prepared_monitor");
            };
            (fp.generation, fp.cache_revision, entry)
        };
        let Some(existing_identity) = entry
            .existing_identity
            .downcast_ref::<B::Identity>()
            .cloned()
        else {
            return skip_seen("desktop_changed");
        };
        if entry.prepared.work_area != monitor.work_area || existing_identity == identity {
            return skip_seen("desktop_changed");
        }
        let selected_at_ms = self.inner.windows.tick_ms();
        let target_rect = match select_first_placement(&entry.prepared, incoming_frame) {
            FirstPlacementDecision::MoveTo(rect) => rect,
            FirstPlacementDecision::AlreadyFits => return skip_seen("already_fits"),
            FirstPlacementDecision::NoMeaningfulGain => return skip_seen("no_meaningful_gain"),
            FirstPlacementDecision::NoSafePlacement => return skip_seen("no_safe_placement"),
            FirstPlacementDecision::InvalidInput => return skip_seen("invalid_input"),
        };
        let observation = DiscoveryObservation {
            gate,
            origin,
            switch_enabled: effective,
            switch_generation: source_generation,
            appeared_at_ms,
            observed_at_ms,
        };
        let decision = {
            let mut policy = self
                .inner
                .auto_fit
                .policy
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            policy.discover_first_placement(observation, target_rect, desktop_revision)
        };
        match decision {
            DiscoveryDecision::Skip { reason } => {
                self.inner.logger.log(&format!(
                    "auto_fit skipped window={serial} reason={}",
                    reason.code()
                ));
                self.audit_skip(serial, appeared_at_ms, reason.code());
                None
            }
            DiscoveryDecision::Propose {
                candidate,
                target_rect,
            } => {
                let deadline_ms = candidate.deadline_ms();
                Some(PendingAutoFit {
                    source_generation,
                    candidate,
                    gate,
                    identity,
                    app_key_text,
                    appeared_at_ms,
                    record_fingerprint: None,
                    mode: PendingMode::FirstPlacement(FirstPlacementPending {
                        first_placement_generation: fp_gen,
                        desktop_revision,
                        deadline_ms,
                        selected_at_ms,
                        monitor_key: monitor.monitor_key,
                        work_area: monitor.work_area,
                        existing_identity,
                        existing_frame: entry.prepared.existing_frame,
                        incoming_frame,
                        target_rect,
                    }),
                })
            }
        }
    }
}
