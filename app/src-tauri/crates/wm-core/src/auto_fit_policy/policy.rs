//! 自动适配策略状态机：手动缓存、已登记窗口实例与候选签发（类型见父模块）。
//!
//! 判定先后固定为：开关关闭 → 来源/重复 → 身份 → 有效性 → 隐私 → 提权 → 权限 → 交互 → 过期 → 缓存。
//! 写入前复核先消费候选（批准或跳过都永久失效），再依次核对开关代次（含已观测最高代次）、
//! 窗口身份、等待期交互与缓存修订，首次发现通过不构成放行依据。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    AdjustPermission, AppId, Candidate, CandidateKind, DiscoveryDecision, DiscoveryObservation,
    DisplayState, ElevationState, GateSnapshot, GeometrySource, IdentityState, InteractionState,
    ManualGeometryObservation, NewWindowOrigin, PreWriteDecision, PreWriteObservation,
    PrivacyState, RecordOutcome, SkipReason, WaitInteractionState, WindowInstance, WindowValidity,
    FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS, FIRST_PLACEMENT_MAX_WAIT_MS,
};
use crate::frame_geometry::Rect;

/// 全局策略实例编号来源（单调递增，保证不同实例签发的候选不被彼此误认）。
static NEXT_POLICY_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

/// 某应用最近一次有效手动几何及其修订号。
#[derive(Clone, Copy, Debug)]
struct CachedGeometry {
    rect: Rect,
    revision: u64,
}

/// 新窗自动适配策略：手动缓存、已登记窗口实例、待写候选与已观测最高开关代次（纯内存，不落盘）。
#[derive(Debug)]
pub struct AutoFitPolicy {
    grace_period_ms: u64,
    policy_instance_id: u64,
    next_candidate_id: u64,
    latest_switch_generation: u64,
    cache: HashMap<AppId, CachedGeometry>,
    seen_windows: HashSet<WindowInstance>,
    pending_candidates: HashMap<u64, WindowInstance>,
}

impl AutoFitPolicy {
    /// 以候选宽限（毫秒，正数）新建策略；宽限为零时无合法候选窗口期，拒绝构造。
    pub fn new(grace_period_ms: u64) -> Option<Self> {
        if grace_period_ms == 0 {
            return None;
        }
        Some(Self {
            grace_period_ms,
            policy_instance_id: NEXT_POLICY_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            next_candidate_id: 0,
            latest_switch_generation: 0,
            cache: HashMap::new(),
            seen_windows: HashSet::new(),
            pending_candidates: HashMap::new(),
        })
    }

    /// 读取某应用当前手动几何（只读快照，不登记窗口、不消耗候选资格）。
    pub fn cached_geometry(&self, app_id: AppId) -> Option<Rect> {
        self.cache.get(&app_id).map(|cached| cached.rect)
    }

    /// 首次发现即登记该窗口实例（即使空间筛选跳过也消费之），杜绝重复或追溯适配。
    pub fn record_seen_window(&mut self, window: WindowInstance) -> bool {
        self.seen_windows.insert(window)
    }

    /// 窗口已确认关闭后的清理：撤下该实例的发现登记并撤回其待写候选，避免长驻无界增长；
    /// 不清除应用手动缓存。仅应在平台确认关闭或销毁后调用，句柄回收的新实例须带新代次。
    pub fn forget_window(&mut self, window: WindowInstance) {
        self.seen_windows.remove(&window);
        self.pending_candidates
            .retain(|_, pending| *pending != window);
    }

    /// 记录一次手动几何：来源、显示态、几何合法性与全部门禁须同时通过，否则既不建档也不覆盖。
    pub fn record_manual_geometry(
        &mut self,
        observation: ManualGeometryObservation,
    ) -> RecordOutcome {
        let rejected = |reason| RecordOutcome::Rejected { reason };
        match observation.source {
            GeometrySource::ManualCompleted => {}
            GeometrySource::ManualInProgress => {
                return rejected(SkipReason::ManualInteractionInProgress);
            }
            GeometrySource::AutoFit => return rejected(SkipReason::GeometryFromAutoFit),
            GeometrySource::UndoRestore => return rejected(SkipReason::GeometryFromUndo),
            GeometrySource::Programmatic => return rejected(SkipReason::GeometryFromProgrammatic),
            GeometrySource::Unknown => return rejected(SkipReason::GeometrySourceUnknown),
        }
        match observation.display_state {
            DisplayState::Normal => {}
            DisplayState::Maximized | DisplayState::Minimized => {
                return rejected(SkipReason::NonNormalDisplayState);
            }
            DisplayState::Unknown => return rejected(SkipReason::DisplayStateUnknown),
        }
        if !is_valid_rect(observation.rect) {
            return rejected(SkipReason::InvalidGeometry);
        }
        if let Some(reason) = gate_skip_reason(&observation.gate) {
            return rejected(reason);
        }
        let cached = self
            .cache
            .entry(observation.gate.app_id)
            .or_insert(CachedGeometry {
                rect: observation.rect,
                revision: 0,
            });
        cached.rect = observation.rect;
        cached.revision = cached.revision.saturating_add(1);
        RecordOutcome::Recorded {
            cache_revision: cached.revision,
        }
    }

    /// 发现期判定：首次发现即登记该窗口实例，其后任何重复、过期或开关重开都不能追溯命中。
    pub fn discover_new_window(&mut self, observation: DiscoveryObservation) -> DiscoveryDecision {
        if let Err(reason) = self.validate_discovery_gates(observation) {
            return DiscoveryDecision::Skip { reason };
        }
        let Some(deadline_ms) = observation.appeared_at_ms.checked_add(self.grace_period_ms) else {
            return DiscoveryDecision::Skip {
                reason: SkipReason::CandidateExpired,
            };
        };
        if observation.observed_at_ms < observation.appeared_at_ms
            || observation.observed_at_ms > deadline_ms
        {
            return DiscoveryDecision::Skip {
                reason: SkipReason::CandidateExpired,
            };
        }
        let Some(&cached) = self.cache.get(&observation.gate.app_id) else {
            return DiscoveryDecision::Skip {
                reason: SkipReason::NoCachedGeometry,
            };
        };
        let candidate = self.issue_candidate(
            observation,
            cached.rect,
            CandidateKind::Cached {
                cache_revision: cached.revision,
            },
            deadline_ms,
        );
        DiscoveryDecision::Propose {
            candidate,
            target_rect: cached.rect,
        }
    }

    /// 001-A 首次摆放发现期判定：复用完整发现门禁与实例去重，不依赖手动缓存，并收紧发现延迟与等待预算。
    pub fn discover_first_placement(
        &mut self,
        observation: DiscoveryObservation,
        target_rect: Rect,
        desktop_revision: u64,
    ) -> DiscoveryDecision {
        if let Err(reason) = self.validate_discovery_gates(observation) {
            return DiscoveryDecision::Skip { reason };
        }
        let effective_discovery_lag = self
            .grace_period_ms
            .min(FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS);
        let effective_wait = self.grace_period_ms.min(FIRST_PLACEMENT_MAX_WAIT_MS);
        if observation.observed_at_ms < observation.appeared_at_ms
            || observation
                .observed_at_ms
                .saturating_sub(observation.appeared_at_ms)
                > effective_discovery_lag
        {
            return DiscoveryDecision::Skip {
                reason: SkipReason::CandidateExpired,
            };
        }
        let Some(deadline_ms) = observation.observed_at_ms.checked_add(effective_wait) else {
            return DiscoveryDecision::Skip {
                reason: SkipReason::CandidateExpired,
            };
        };
        if !is_valid_rect(target_rect) {
            return DiscoveryDecision::Skip {
                reason: SkipReason::InvalidGeometry,
            };
        }
        let candidate = self.issue_candidate(
            observation,
            target_rect,
            CandidateKind::FirstPlacement { desktop_revision },
            deadline_ms,
        );
        DiscoveryDecision::Propose {
            candidate,
            target_rect,
        }
    }

    fn validate_discovery_gates(
        &mut self,
        observation: DiscoveryObservation,
    ) -> Result<(), SkipReason> {
        let gate = observation.gate;
        self.latest_switch_generation = self
            .latest_switch_generation
            .max(observation.switch_generation);
        // 登记与判定分离：先记下首次出现，后续失败路径返回时该实例也已消耗。
        let instance = gate.instance();
        let first_sighting = self.seen_windows.insert(instance);
        if !observation.switch_enabled {
            return Err(SkipReason::SwitchDisabled);
        }
        match observation.origin {
            NewWindowOrigin::NewlyAppeared => {}
            NewWindowOrigin::Existing => return Err(SkipReason::ExistingWindow),
            NewWindowOrigin::DuplicateEvent => return Err(SkipReason::DuplicateWindowEvent),
            NewWindowOrigin::Unknown => return Err(SkipReason::UnknownWindowOrigin),
        }
        if !first_sighting {
            return Err(SkipReason::DuplicateWindowEvent);
        }
        if let Some(reason) = gate_skip_reason(&gate) {
            return Err(reason);
        }
        Ok(())
    }

    fn issue_candidate(
        &mut self,
        observation: DiscoveryObservation,
        target_rect: Rect,
        kind: CandidateKind,
        deadline_ms: u64,
    ) -> Candidate {
        let gate = observation.gate;
        self.next_candidate_id = self.next_candidate_id.saturating_add(1);
        let candidate_id = self.next_candidate_id;
        self.pending_candidates
            .insert(candidate_id, gate.instance());
        Candidate {
            policy_instance_id: self.policy_instance_id,
            candidate_id,
            app_id: gate.app_id,
            window_id: gate.window_id,
            window_generation: gate.window_generation,
            switch_generation: observation.switch_generation,
            target_rect,
            kind,
            discovered_at_ms: observation.observed_at_ms,
            deadline_ms,
        }
    }

    /// 写前二次复核：按值消费候选——入口先核对来源实例并从待写集合移除，
    /// 无论本次批准或跳过该候选都永久失效；其余以当下快照重判全部门禁与代次/期限/缓存修订。
    pub fn verify_before_write(
        &mut self,
        candidate: Candidate,
        observation: PreWriteObservation,
    ) -> PreWriteDecision {
        let skip = |reason| PreWriteDecision::Skip { reason };
        self.latest_switch_generation = self
            .latest_switch_generation
            .max(observation.switch_generation);
        if candidate.policy_instance_id != self.policy_instance_id
            || self
                .pending_candidates
                .remove(&candidate.candidate_id)
                .is_none()
        {
            return skip(SkipReason::ForeignOrConsumedCandidate);
        }
        let CandidateKind::Cached { cache_revision } = candidate.kind else {
            return skip(SkipReason::ForeignOrConsumedCandidate);
        };
        if let Err(reason) = self.validate_prewrite_gates(&candidate, observation) {
            return skip(reason);
        }
        match self.cache.get(&candidate.app_id) {
            Some(cached)
                if cached.revision == cache_revision && cached.rect == candidate.target_rect =>
            {
                PreWriteDecision::Approved {
                    target_rect: candidate.target_rect,
                }
            }
            _ => skip(SkipReason::CacheChanged),
        }
    }

    /// 001-A 首次摆放写前二次复核：拒绝跨模式候选，并核对桌面/显示器拓扑修订号未变更。
    pub fn verify_first_placement_before_write(
        &mut self,
        candidate: Candidate,
        observation: PreWriteObservation,
        current_desktop_revision: Option<u64>,
    ) -> PreWriteDecision {
        let skip = |reason| PreWriteDecision::Skip { reason };
        self.latest_switch_generation = self
            .latest_switch_generation
            .max(observation.switch_generation);
        if candidate.policy_instance_id != self.policy_instance_id
            || self
                .pending_candidates
                .remove(&candidate.candidate_id)
                .is_none()
        {
            return skip(SkipReason::ForeignOrConsumedCandidate);
        }
        let CandidateKind::FirstPlacement { desktop_revision } = candidate.kind else {
            return skip(SkipReason::ForeignOrConsumedCandidate);
        };
        if let Err(reason) = self.validate_prewrite_gates(&candidate, observation) {
            return skip(reason);
        }
        if current_desktop_revision != Some(desktop_revision) {
            return skip(SkipReason::DesktopChanged);
        }
        PreWriteDecision::Approved {
            target_rect: candidate.target_rect,
        }
    }

    fn validate_prewrite_gates(
        &self,
        candidate: &Candidate,
        observation: PreWriteObservation,
    ) -> Result<(), SkipReason> {
        if !observation.switch_enabled {
            return Err(SkipReason::SwitchDisabled);
        }
        if observation.switch_generation != candidate.switch_generation
            || candidate.switch_generation != self.latest_switch_generation
        {
            return Err(SkipReason::StaleSwitchGeneration);
        }
        let gate = observation.gate;
        if gate.app_id != candidate.app_id
            || gate.window_id != candidate.window_id
            || gate.window_generation != candidate.window_generation
        {
            return Err(SkipReason::WindowIdentityChanged);
        }
        match observation.wait_interaction {
            WaitInteractionState::NoInteraction => {}
            WaitInteractionState::Observed => return Err(SkipReason::UserInteracting),
            WaitInteractionState::Unknown => return Err(SkipReason::InteractionUnknown),
        }
        if let Some(reason) = gate_skip_reason(&gate) {
            return Err(reason);
        }
        if observation.now_ms < candidate.discovered_at_ms
            || observation.now_ms > candidate.deadline_ms
        {
            return Err(SkipReason::CandidateExpired);
        }
        Ok(())
    }
}

/// 几何合法性：宽高为正且右/下终点不溢出 `i32`（用 `i64` 中间量，与 `frame_geometry` 同口径）。
fn is_valid_rect(rect: Rect) -> bool {
    if rect.width <= 0 || rect.height <= 0 {
        return false;
    }
    i32::try_from(i64::from(rect.x) + i64::from(rect.width)).is_ok()
        && i32::try_from(i64::from(rect.y) + i64::from(rect.height)).is_ok()
}

/// 两阶段共用门禁：任一非明确可用态返回对应跳过原因（Fail-Closed）。
fn gate_skip_reason(gate: &GateSnapshot) -> Option<SkipReason> {
    match gate.identity {
        IdentityState::Verified => {}
        IdentityState::Unknown => return Some(SkipReason::WindowIdentityUnknown),
        IdentityState::Changed => return Some(SkipReason::WindowIdentityChanged),
    }
    match gate.validity {
        WindowValidity::Valid => {}
        WindowValidity::Invalid => return Some(SkipReason::WindowInvalid),
        WindowValidity::Unknown => return Some(SkipReason::WindowStateUnknown),
    }
    match gate.privacy {
        PrivacyState::NotPrivate => {}
        PrivacyState::Private => return Some(SkipReason::PrivacyBlocked),
        PrivacyState::Unknown => return Some(SkipReason::PrivacyUnknown),
    }
    match gate.elevation {
        ElevationState::NotElevated => {}
        ElevationState::Elevated => return Some(SkipReason::ElevationBlocked),
        ElevationState::Unknown => return Some(SkipReason::ElevationUnknown),
    }
    match gate.permission {
        AdjustPermission::Allowed => {}
        AdjustPermission::Denied => return Some(SkipReason::PermissionDenied),
        AdjustPermission::Unknown => return Some(SkipReason::PermissionUnknown),
    }
    match gate.interaction {
        InteractionState::Idle => None,
        InteractionState::Dragging | InteractionState::Typing => Some(SkipReason::UserInteracting),
        InteractionState::Unknown => Some(SkipReason::InteractionUnknown),
    }
}
