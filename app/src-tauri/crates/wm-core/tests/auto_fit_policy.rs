#[allow(dead_code)]
mod common;

use common::{
    app, discovery, discovery_skip, gate, gate_failures, manual, mutated, policy_with_manual,
    propose, rect, win, APPEARED_MS, DEADLINE_MS, GRACE_MS, MANUAL_WIN, NEW_WIN, OBSERVED_MS,
    SWITCH_GEN,
};
use wm_core::auto_fit_policy::{
    AppId, AutoFitPolicy, DiscoveryDecision, DisplayState, GeometrySource, InteractionState,
    NewWindowOrigin, PreWriteDecision, RecordOutcome, SkipReason, WindowId,
};
use wm_core::window_write::ShowState;

#[test]
fn opaque_ids_reject_zero_and_zero_grace_rejected() {
    assert_eq!(AppId::new(0), None);
    assert_eq!(WindowId::new(0), None);
    assert_eq!(app(3).raw(), 3);
    assert_eq!(win(4).raw(), 4);
    assert!(AutoFitPolicy::new(0).is_none());
    assert!(AutoFitPolicy::new(1).is_some());
}

#[test]
fn display_state_reuses_show_state_vocabulary() {
    assert_eq!(DisplayState::from(ShowState::Normal), DisplayState::Normal);
    assert_eq!(
        DisplayState::from(ShowState::Maximized),
        DisplayState::Maximized
    );
    assert_eq!(
        DisplayState::from(ShowState::Minimized),
        DisplayState::Minimized
    );
}

#[test]
fn empty_cache_new_window_skips_no_cached_geometry() {
    // ADR 0008 从空缓存验收：应用 A 首次打开无记录，保持原状（跳过，不计命中）。
    let mut policy = AutoFitPolicy::new(GRACE_MS).unwrap();
    assert_eq!(policy.cached_geometry(app(1)), None);
    assert_eq!(
        policy.discover_new_window(discovery(gate(1, NEW_WIN))),
        DiscoveryDecision::Skip {
            reason: SkipReason::NoCachedGeometry
        }
    );
}

#[test]
fn valid_manual_record_then_new_window_proposes_target() {
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    // 只读快照不消耗候选资格。
    assert_eq!(policy.cached_geometry(app(1)), Some(target));
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    assert_eq!(candidate.app_id(), app(1));
    assert_eq!(candidate.window_id(), win(NEW_WIN));
    assert_eq!(candidate.window_generation(), 1);
    assert_eq!(candidate.switch_generation(), SWITCH_GEN);
    assert_eq!(candidate.target_rect(), target);
    assert_eq!(candidate.cache_revision(), 1);
    assert_eq!(candidate.discovered_at_ms(), OBSERVED_MS);
    assert_eq!(candidate.deadline_ms(), DEADLINE_MS);
    assert!(candidate.policy_instance_id() > 0);
    assert_eq!(
        policy.verify_before_write(candidate, common::pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn manual_update_latest_wins_and_revision_increments() {
    let mut policy = policy_with_manual(rect(0, 0, 640, 480));
    let latest = rect(30, 40, 1024, 768);
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), latest)),
        RecordOutcome::Recorded { cache_revision: 2 }
    );
    assert_eq!(policy.cached_geometry(app(1)), Some(latest));
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    assert_eq!(candidate.target_rect(), latest);
    assert_eq!(candidate.cache_revision(), 2);
}

#[test]
fn manual_record_for_seen_window_still_updates_cache() {
    // 回归：发现期登记进 seen 的窗口不阻断用户后续手动调整记录，
    // 手动偏好与自动适配彼此独立，关闭/开启开关也不影响手动记录。
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    propose(&mut policy, discovery(gate(1, NEW_WIN)));
    let updated = rect(5, 6, 700, 500);
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, NEW_WIN), updated)),
        RecordOutcome::Recorded { cache_revision: 2 }
    );
    assert_eq!(policy.cached_geometry(app(1)), Some(updated));
    // 下一次新窗口应命中更新后的手动几何。
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN + 1)));
    assert_eq!(candidate.target_rect(), updated);
    assert_eq!(candidate.cache_revision(), 2);
}

#[test]
fn app_b_is_not_served_from_app_a_cache() {
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    assert_eq!(
        policy.discover_new_window(discovery(gate(2, NEW_WIN))),
        DiscoveryDecision::Skip {
            reason: SkipReason::NoCachedGeometry
        }
    );
    assert_eq!(policy.cached_geometry(app(2)), None);
    assert!(policy.cached_geometry(app(1)).is_some());
}

#[test]
fn non_manual_sources_never_pollute_or_overwrite_cache() {
    let kept = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(kept);
    for (source, reason) in [
        (GeometrySource::AutoFit, SkipReason::GeometryFromAutoFit),
        (GeometrySource::UndoRestore, SkipReason::GeometryFromUndo),
        (
            GeometrySource::Programmatic,
            SkipReason::GeometryFromProgrammatic,
        ),
        (GeometrySource::Unknown, SkipReason::GeometrySourceUnknown),
        (
            GeometrySource::ManualInProgress,
            SkipReason::ManualInteractionInProgress,
        ),
    ] {
        let mut observation = manual(gate(1, MANUAL_WIN), rect(1, 1, 111, 111));
        observation.source = source;
        assert_eq!(
            policy.record_manual_geometry(observation),
            RecordOutcome::Rejected { reason },
            "{source:?}"
        );
        assert_eq!(policy.cached_geometry(app(1)), Some(kept), "{source:?}");
    }
    // 空缓存下自动适配几何同样不得建档（否则程序写入会自我学习）。
    let mut empty = AutoFitPolicy::new(GRACE_MS).unwrap();
    let mut observation = manual(gate(1, MANUAL_WIN), kept);
    observation.source = GeometrySource::AutoFit;
    assert_eq!(
        empty.record_manual_geometry(observation),
        RecordOutcome::Rejected {
            reason: SkipReason::GeometryFromAutoFit
        }
    );
    assert_eq!(empty.cached_geometry(app(1)), None);
}

#[test]
fn manual_record_with_unfinished_or_unknown_interaction_rejected() {
    // 即使来源声称已完成，快照仍在拖动/打字或状态不明时不得记录。
    let kept = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(kept);
    for (snapshot, reason) in [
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
    ] {
        let mut snapshot = snapshot;
        snapshot.window_id = win(MANUAL_WIN);
        assert_eq!(
            policy.record_manual_geometry(manual(snapshot, rect(1, 1, 111, 111))),
            RecordOutcome::Rejected { reason }
        );
        assert_eq!(policy.cached_geometry(app(1)), Some(kept));
    }
}

#[test]
fn manual_record_gate_failures_never_pollute_cache() {
    let kept = rect(10, 20, 800, 600);
    for (snapshot, reason) in gate_failures() {
        let mut policy = policy_with_manual(kept);
        let mut snapshot = snapshot;
        snapshot.window_id = win(MANUAL_WIN);
        assert_eq!(
            policy.record_manual_geometry(manual(snapshot, rect(1, 1, 111, 111))),
            RecordOutcome::Rejected { reason }
        );
        assert_eq!(policy.cached_geometry(app(1)), Some(kept));
    }
}

#[test]
fn invalid_geometry_and_non_normal_display_rejected() {
    let kept = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(kept);
    for bad in [
        rect(0, 0, 0, 600),
        rect(0, 0, 800, -1),
        rect(i32::MAX - 10, 0, 100, 10),
        rect(0, i32::MAX - 10, 10, 100),
    ] {
        assert_eq!(
            policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), bad)),
            RecordOutcome::Rejected {
                reason: SkipReason::InvalidGeometry
            },
            "{bad:?}"
        );
    }
    for (display_state, reason) in [
        (DisplayState::Maximized, SkipReason::NonNormalDisplayState),
        (DisplayState::Minimized, SkipReason::NonNormalDisplayState),
        (DisplayState::Unknown, SkipReason::DisplayStateUnknown),
    ] {
        let mut observation = manual(gate(1, MANUAL_WIN), rect(1, 1, 111, 111));
        observation.display_state = display_state;
        assert_eq!(
            policy.record_manual_geometry(observation),
            RecordOutcome::Rejected { reason },
            "{display_state:?}"
        );
    }
    assert_eq!(policy.cached_geometry(app(1)), Some(kept));
}

#[test]
fn discovery_rejects_existing_duplicate_and_unknown_origin() {
    for (origin, reason) in [
        (NewWindowOrigin::Existing, SkipReason::ExistingWindow),
        (
            NewWindowOrigin::DuplicateEvent,
            SkipReason::DuplicateWindowEvent,
        ),
        (NewWindowOrigin::Unknown, SkipReason::UnknownWindowOrigin),
    ] {
        let mut observation = discovery(gate(1, NEW_WIN));
        observation.origin = origin;
        discovery_skip(observation, reason);
    }
}

#[test]
fn duplicate_sighting_rejected_but_distinct_instances_propose() {
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    propose(&mut policy, discovery(gate(1, NEW_WIN)));
    // 同一窗口实例的第二个出现事件不得再次提出（哪怕内容完全合法）。
    assert_eq!(
        policy.discover_new_window(discovery(gate(1, NEW_WIN))),
        DiscoveryDecision::Skip {
            reason: SkipReason::DuplicateWindowEvent
        }
    );
    // 不同窗口实例、以及同句柄但已递增代次的新实例，都是新的刚出现窗口。
    propose(&mut policy, discovery(gate(1, NEW_WIN + 1)));
    let mut recycled = gate(1, NEW_WIN);
    recycled.window_generation = 2;
    propose(&mut policy, discovery(recycled));
}

#[test]
fn switch_disabled_appeared_window_is_not_retroactively_fitted_on_reopen() {
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let mut off = discovery(gate(1, NEW_WIN));
    off.switch_enabled = false;
    assert_eq!(
        policy.discover_new_window(off),
        DiscoveryDecision::Skip {
            reason: SkipReason::SwitchDisabled
        }
    );
    // 重开后用新代次重发同一实例：首次发现已登记，只能按重复处理，不得追溯。
    let mut reopened = discovery(gate(1, NEW_WIN));
    reopened.switch_generation = SWITCH_GEN + 1;
    assert_eq!(
        policy.discover_new_window(reopened),
        DiscoveryDecision::Skip {
            reason: SkipReason::DuplicateWindowEvent
        }
    );
    // 重开之后真正新出现的窗口仍可正常命中且绑定新代次。
    let mut fresh = discovery(gate(1, NEW_WIN + 1));
    fresh.switch_generation = SWITCH_GEN + 1;
    let candidate = propose(&mut policy, fresh);
    assert_eq!(candidate.switch_generation(), SWITCH_GEN + 1);
    // 无缓存时开关关闭原因优先于无缓存（顺序已在策略文档中锁定）。
    let mut empty = AutoFitPolicy::new(GRACE_MS).unwrap();
    let mut observation = discovery(gate(1, NEW_WIN));
    observation.switch_enabled = false;
    assert_eq!(
        empty.discover_new_window(observation),
        DiscoveryDecision::Skip {
            reason: SkipReason::SwitchDisabled
        }
    );
}

#[test]
fn candidate_expired_at_discovery_and_boundary_inclusive() {
    // 超过宽限：刚出现的窗口已过期，不得追溯。
    let mut late = discovery(gate(1, NEW_WIN));
    late.observed_at_ms = DEADLINE_MS + 1;
    discovery_skip(late, SkipReason::CandidateExpired);
    // 观察时刻早于出现时刻属于时间戳异常，同样按过期拦截。
    let mut early = discovery(gate(1, NEW_WIN));
    early.observed_at_ms = APPEARED_MS - 1;
    discovery_skip(early, SkipReason::CandidateExpired);
    // 出现时刻与宽限相加溢出时按过期拦截，不回绕放行。
    let mut overflow = discovery(gate(1, NEW_WIN));
    overflow.appeared_at_ms = u64::MAX;
    overflow.observed_at_ms = u64::MAX;
    discovery_skip(overflow, SkipReason::CandidateExpired);
    // 恰在截止时刻仍在宽限内。
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let mut boundary = discovery(gate(1, NEW_WIN));
    boundary.observed_at_ms = DEADLINE_MS;
    let candidate = propose(&mut policy, boundary);
    assert_eq!(candidate.deadline_ms(), DEADLINE_MS);
}

#[test]
fn discovery_gate_failures_fail_closed() {
    for (snapshot, reason) in gate_failures() {
        discovery_skip(discovery(snapshot), reason);
    }
}
