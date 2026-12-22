//! 发现期登记（#168）：首次发现即登记窗口实例，重复/重开绝不追溯适配。

use wm_core::auto_fit_policy::{
    AdjustPermission, DiscoveryDecision, DiscoveryObservation, DisplayState, ElevationState,
    GateSnapshot, IdentityState, InteractionState, ManualGeometryObservation, NewWindowOrigin,
    PrivacyState, SkipReason, WindowId, WindowInstance, WindowValidity,
};

use wm_core::frame_geometry::Rect;

use super::{app_id_from_key_text, fingerprint, ManualFingerprint};
use crate::runtime::demo_actions::WindowBackend;
use crate::runtime::{AppRuntime, StorePort};

/// 发现期通过后待写上下文（候选只能经写前复核消费一次）。
pub(crate) struct PendingAutoFit<B: WindowBackend> {
    pub(super) source_generation: u64,
    pub(in crate::runtime) candidate: wm_core::auto_fit_policy::Candidate,
    pub(in crate::runtime) gate: GateSnapshot,
    pub(super) identity: B::Identity,
    pub(super) app_key_text: Option<String>,
    pub(super) appeared_at_ms: u64,
    pub(super) record_fingerprint: Option<ManualFingerprint>,
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 发现期：登记窗口实例并判定；通过返回待写上下文（须紧随写前复核）。
    #[allow(clippy::too_many_arguments)]
    #[cfg(test)]
    pub(crate) fn auto_fit_discover(
        &self,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        appeared_at_ms: u64,
        observed_at_ms: u64,
        identity: B::Identity,
        app_key_text: Option<String>,
    ) -> Option<PendingAutoFit<B>> {
        let (_, generation) = self.auto_fit_switch();
        self.auto_fit_discover_from_source(
            generation,
            gate,
            origin,
            appeared_at_ms,
            observed_at_ms,
            identity,
            app_key_text,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn auto_fit_discover_from_source(
        &self,
        source_generation: u64,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        appeared_at_ms: u64,
        observed_at_ms: u64,
        identity: B::Identity,
        app_key_text: Option<String>,
    ) -> Option<PendingAutoFit<B>> {
        self.auto_fit_discover_inner(
            source_generation,
            gate,
            origin,
            (appeared_at_ms, observed_at_ms),
            identity,
            app_key_text,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::runtime) fn auto_fit_discover_inner(
        &self,
        source_generation: u64,
        gate: GateSnapshot,
        origin: NewWindowOrigin,
        (appeared_at_ms, observed_at_ms): (u64, u64),
        identity: B::Identity,
        app_key_text: Option<String>,
        placement: Option<Result<Rect, SkipReason>>,
    ) -> Option<PendingAutoFit<B>> {
        let serial = gate.window_id.raw();
        let (effective, generation) = self.auto_fit_switch();
        if generation != source_generation || !self.eligible_since_resume(appeared_at_ms) {
            self.audit_skip(serial, appeared_at_ms, "stale_observation_source");
            return None;
        }
        let observation = DiscoveryObservation {
            gate,
            origin,
            switch_enabled: effective,
            switch_generation: source_generation,
            appeared_at_ms,
            observed_at_ms,
        };
        let decision = {
            let mut policy = match self.inner.auto_fit.policy.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            match placement {
                Some(target) => policy.discover_placement(observation, target),
                None => policy.discover_new_window(observation),
            }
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
            DiscoveryDecision::Propose { candidate, .. } => {
                let record_fingerprint = app_key_text
                    .as_deref()
                    .and_then(|key| self.inner.store.get_manual_geometry(key))
                    .map(|record| fingerprint(&record));
                Some(PendingAutoFit {
                    source_generation,
                    candidate,
                    gate,
                    identity,
                    app_key_text,
                    appeared_at_ms,
                    record_fingerprint,
                })
            }
        }
    }

    /// 窗口销毁：撤下策略登记（观察层种子仍保证重开不追溯）。
    pub(crate) fn auto_fit_on_destroyed(&self, window: WindowInstance) {
        let mut policy = match self.inner.auto_fit.policy.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        policy.forget_window(window);
    }
}

impl<B: WindowBackend, S: StorePort> AppRuntime<B, S> {
    /// 启动种子：以存储内存快照预热策略缓存（公开供验收装配在预置记录后调用）。
    pub fn seed_auto_fit_policy_from_store(&self) {
        let records = self.inner.store.list_manual_geometry();
        self.seed_auto_fit_policy_records(&records);
    }

    /// 以给定记录预热策略缓存（启动种子与 #232 旧键迁移共用）。
    pub(super) fn seed_auto_fit_policy_records(&self, records: &[wm_store::ManualGeometry]) {
        if records.is_empty() {
            return;
        }
        let monitors = self.inner.windows.enumerate_monitors();
        let mut policy = match self.inner.auto_fit.policy.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        for record in records {
            let Some(app_id) = app_id_from_key_text(&record.app_key) else {
                continue;
            };
            let origin = monitors
                .iter()
                .find(|m| m.monitor_key == record.monitor_key)
                .map(|m| (m.work_area.x, m.work_area.y))
                .unwrap_or((0, 0));
            let (Ok(x), Ok(y)) = (
                i32::try_from(i64::from(origin.0) + i64::from(record.offset_x)),
                i32::try_from(i64::from(origin.1) + i64::from(record.offset_y)),
            ) else {
                continue;
            };
            let gate = GateSnapshot {
                app_id,
                window_id: WindowId::new(1).expect("1 必为有效 WindowId"),
                window_generation: 0,
                identity: IdentityState::Verified,
                validity: WindowValidity::Valid,
                privacy: PrivacyState::NotPrivate,
                elevation: ElevationState::NotElevated,
                permission: AdjustPermission::Allowed,
                interaction: InteractionState::Idle,
            };
            let _ = policy.record_manual_geometry(ManualGeometryObservation {
                gate,
                rect: wm_core::frame_geometry::Rect {
                    x,
                    y,
                    width: record.width,
                    height: record.height,
                },
                display_state: DisplayState::Normal,
                source: wm_core::auto_fit_policy::GeometrySource::ManualCompleted,
            });
        }
    }
}
