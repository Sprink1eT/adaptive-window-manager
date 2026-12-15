//! 自动适配策略集成测试的共享辅助：基准快照、观察构造与门禁翻转表。
//! 两个测试文件各以 `mod common;` 引入；子目录模块本身不是独立测试 crate。

use wm_core::auto_fit_policy::{
    AdjustPermission, AppId, AutoFitPolicy, Candidate, DiscoveryDecision, DiscoveryObservation,
    DisplayState, ElevationState, GateSnapshot, GeometrySource, IdentityState, InteractionState,
    ManualGeometryObservation, NewWindowOrigin, PreWriteObservation, PrivacyState, SkipReason,
    WaitInteractionState, WindowId, WindowValidity,
};
use wm_core::frame_geometry::Rect;

pub const GRACE_MS: u64 = 500;
pub const SWITCH_GEN: u64 = 7;
pub const APPEARED_MS: u64 = 1_000;
pub const OBSERVED_MS: u64 = 1_100;
pub const DEADLINE_MS: u64 = APPEARED_MS + GRACE_MS;
pub const MANUAL_WIN: u64 = 99;
pub const NEW_WIN: u64 = 50;

pub fn app(raw: u64) -> AppId {
    AppId::new(raw).expect("non-zero app id")
}

pub fn win(raw: u64) -> WindowId {
    WindowId::new(raw).expect("non-zero window id")
}

pub fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// 全部门禁明确可用的基准快照，后续用例只改动被测字段。
pub fn gate(app_raw: u64, win_raw: u64) -> GateSnapshot {
    GateSnapshot {
        app_id: app(app_raw),
        window_id: win(win_raw),
        window_generation: 1,
        identity: IdentityState::Verified,
        validity: WindowValidity::Valid,
        privacy: PrivacyState::NotPrivate,
        elevation: ElevationState::NotElevated,
        permission: AdjustPermission::Allowed,
        interaction: InteractionState::Idle,
    }
}

pub fn mutated<F>(mutate: F) -> GateSnapshot
where
    F: Fn(&mut GateSnapshot),
{
    let mut snapshot = gate(1, NEW_WIN);
    mutate(&mut snapshot);
    snapshot
}

pub fn manual(gate: GateSnapshot, target: Rect) -> ManualGeometryObservation {
    ManualGeometryObservation {
        gate,
        rect: target,
        display_state: DisplayState::Normal,
        source: GeometrySource::ManualCompleted,
    }
}

pub fn discovery(gate: GateSnapshot) -> DiscoveryObservation {
    DiscoveryObservation {
        gate,
        origin: NewWindowOrigin::NewlyAppeared,
        switch_enabled: true,
        switch_generation: SWITCH_GEN,
        appeared_at_ms: APPEARED_MS,
        observed_at_ms: OBSERVED_MS,
    }
}

pub fn pre_write(gate: GateSnapshot) -> PreWriteObservation {
    PreWriteObservation {
        gate,
        wait_interaction: WaitInteractionState::NoInteraction,
        switch_enabled: true,
        switch_generation: SWITCH_GEN,
        now_ms: OBSERVED_MS + 100,
    }
}

/// 已有应用 1 手动记录（修订号 1）的策略；记录窗口使用独立虚拟窗口 id 99。
pub fn policy_with_manual(target: Rect) -> AutoFitPolicy {
    let mut policy = AutoFitPolicy::new(GRACE_MS).expect("non-zero grace");
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), target)),
        wm_core::auto_fit_policy::RecordOutcome::Recorded { cache_revision: 1 }
    );
    policy
}

pub fn propose(policy: &mut AutoFitPolicy, observation: DiscoveryObservation) -> Candidate {
    match policy.discover_new_window(observation) {
        DiscoveryDecision::Propose { candidate, .. } => candidate,
        other => panic!("expected Propose, got {other:?}"),
    }
}

/// 为应用 1 的新窗口 `win_raw` 签发候选；复核按值消费候选，故每个用例须各签发一次。
pub fn propose_fresh(policy: &mut AutoFitPolicy, win_raw: u64) -> Candidate {
    propose(policy, discovery(gate(1, win_raw)))
}

/// 在带缓存的新策略上断言一次发现跳过（每次用例独立策略，避免登记状态相互干扰）。
pub fn discovery_skip(observation: DiscoveryObservation, reason: SkipReason) {
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    assert_eq!(
        policy.discover_new_window(observation),
        DiscoveryDecision::Skip { reason }
    );
}

/// 门禁翻转表：每项只破坏一个字段，并给出期望的结构化原因（三阶段共用同一张表）。
pub fn gate_failures() -> Vec<(GateSnapshot, SkipReason)> {
    vec![
        (
            mutated(|g| g.identity = IdentityState::Unknown),
            SkipReason::WindowIdentityUnknown,
        ),
        (
            mutated(|g| g.identity = IdentityState::Changed),
            SkipReason::WindowIdentityChanged,
        ),
        (
            mutated(|g| g.validity = WindowValidity::Invalid),
            SkipReason::WindowInvalid,
        ),
        (
            mutated(|g| g.validity = WindowValidity::Unknown),
            SkipReason::WindowStateUnknown,
        ),
        (
            mutated(|g| g.privacy = PrivacyState::Private),
            SkipReason::PrivacyBlocked,
        ),
        (
            mutated(|g| g.privacy = PrivacyState::Unknown),
            SkipReason::PrivacyUnknown,
        ),
        (
            mutated(|g| g.elevation = ElevationState::Elevated),
            SkipReason::ElevationBlocked,
        ),
        (
            mutated(|g| g.elevation = ElevationState::Unknown),
            SkipReason::ElevationUnknown,
        ),
        (
            mutated(|g| g.permission = AdjustPermission::Denied),
            SkipReason::PermissionDenied,
        ),
        (
            mutated(|g| g.permission = AdjustPermission::Unknown),
            SkipReason::PermissionUnknown,
        ),
        (
            mutated(|g| g.interaction = InteractionState::Dragging),
            SkipReason::UserInteracting,
        ),
        (
            mutated(|g| g.interaction = InteractionState::Typing),
            SkipReason::UserInteracting,
        ),
        (
            mutated(|g| g.interaction = InteractionState::Unknown),
            SkipReason::InteractionUnknown,
        ),
    ]
}
