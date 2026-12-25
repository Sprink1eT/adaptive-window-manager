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
    DiscoveryDecision, DiscoveryObservation, DisplayState, GateSnapshot, NewWindowOrigin,
    SkipReason,
};
use wm_core::frame_geometry::Rect;
use wm_core::layout::first_placement::{
    prepare_monitor_placement, select_first_placement, ExistingWindowSnapshot,
    FirstPlacementDecision, PreparedMonitorPlacement,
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

/// 从只读桌面枚举构建各显示器的预计算槽位表（无锁纯计算）。
fn build_prepared_monitors<I: Clone + Send + Sync + 'static>(
    windows: Vec<DesktopWindowRt<I>>,
) -> HashMap<String, PreparedEntry> {
    let mut by_monitor: HashMap<String, Vec<DesktopWindowRt<I>>> = HashMap::new();
    for window in windows {
        by_monitor
            .entry(window.monitor_key.clone())
            .or_default()
            .push(window);
    }
    let mut prepared_map = HashMap::new();
    for (monitor_key, list) in by_monitor {
        let Some(work_area) = list.first().map(|w| w.work_area) else {
            continue;
        };
        if list.iter().any(|w| w.work_area != work_area) {
            continue;
        }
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

    /// 首次摆放预计算与写前复核状态快照（短持叶子锁）。
    pub(super) fn first_placement_still_valid(
        &self,
        expected_generation: u64,
        expected_revision: u64,
    ) -> bool {
        let fp = self
            .inner
            .auto_fit
            .first_placement
            .lock()
            .unwrap_or_else(|e| e.into_inner());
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
            let mut fp = self
                .inner
                .auto_fit
                .first_placement
                .lock()
                .unwrap_or_else(|e| e.into_inner());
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
        let mut fp = self
            .inner
            .auto_fit
            .first_placement
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !fp.enabled {
            return 0;
        }
        fp.cache_revision = fp.cache_revision.saturating_add(1);
        fp.monitors = prepared;
        count
    }

    /// 写前桌面实况复核：必须确认同一显示器上除新窗外仅有原预计算的那个普通窗口且框未变。
    pub(super) fn verify_live_desktop_for_first_placement(
        &self,
        pending: &FirstPlacementPending<B::Identity>,
        incoming_identity: &B::Identity,
    ) -> bool {
        let Some(windows) = self.inner.windows.enumerate_desktop_windows() else {
            return false;
        };
        let mut matching = windows
            .into_iter()
            .filter(|w| w.monitor_key == pending.monitor_key && w.identity != *incoming_identity);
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
        let Some(snapshot) = self.inner.windows.snapshot_by_identity(&identity) else {
            return skip_seen("identity_unverifiable");
        };
        let info = self.inner.windows.snapshot_info(&snapshot);
        let Some(incoming_frame) = info.pre_visible else {
            return skip_seen("non_normal_state");
        };
        if info.show_cmd != SHOW_CMD_NORMAL {
            return skip_seen("non_normal_state");
        }
        let Some(monitor) = self.inner.windows.monitor_of_snapshot(&snapshot) else {
            return skip_seen("monitor_unverifiable");
        };
        let (fp_gen, desktop_revision, entry) = {
            let fp = self
                .inner
                .auto_fit
                .first_placement
                .lock()
                .unwrap_or_else(|e| e.into_inner());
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
            } => Some(PendingAutoFit {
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
                    monitor_key: monitor.monitor_key,
                    work_area: monitor.work_area,
                    existing_identity,
                    existing_frame: entry.prepared.existing_frame,
                    incoming_frame,
                    target_rect,
                }),
            }),
        }
    }
}
