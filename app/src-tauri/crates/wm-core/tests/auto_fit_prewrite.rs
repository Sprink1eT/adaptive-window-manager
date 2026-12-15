#[allow(dead_code)]
mod common;

use common::{
    app, discovery, gate, gate_failures, manual, mutated, policy_with_manual, pre_write, propose,
    rect, win, DEADLINE_MS, MANUAL_WIN, NEW_WIN, OBSERVED_MS, SWITCH_GEN,
};
use wm_core::auto_fit_policy::{InteractionState, PreWriteDecision, RecordOutcome, SkipReason};

#[test]
fn three_consecutive_new_windows_propose_and_approve() {
    // ADR 0008 验收序列：手动建档后连续三次新开同一应用，逐次提出并复核通过。
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    for win_raw in [NEW_WIN, NEW_WIN + 1, NEW_WIN + 2] {
        let candidate = propose(&mut policy, discovery(gate(1, win_raw)));
        assert_eq!(
            policy.verify_before_write(&candidate, pre_write(gate(1, win_raw))),
            PreWriteDecision::Approved {
                target_rect: target
            }
        );
    }
}

#[test]
fn prewrite_interaction_started_while_waiting_skipped() {
    // 发现期 Idle 通过、等待期间开始拖动/打字：写前必须拦截（本单核心反例）。
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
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
        assert_eq!(
            policy.verify_before_write(&candidate, pre_write(snapshot)),
            PreWriteDecision::Skip { reason }
        );
    }
    // 复核不消耗候选：状态恢复安全后仍可批准同一候选。
    assert!(matches!(
        policy.verify_before_write(&candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Approved { .. }
    ));
}

#[test]
fn prewrite_identity_and_gate_flips_skipped() {
    // 隐私翻转、提权翻转、身份变化等任一与发现期不同，都不得凭首次通过放行。
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    let mut cases = gate_failures();
    cases.push((
        mutated(|g| g.app_id = app(2)),
        SkipReason::WindowIdentityChanged,
    ));
    cases.push((
        mutated(|g| g.window_id = win(NEW_WIN + 9)),
        SkipReason::WindowIdentityChanged,
    ));
    cases.push((
        mutated(|g| g.window_generation = 2),
        SkipReason::WindowIdentityChanged,
    ));
    for (snapshot, reason) in cases {
        assert_eq!(
            policy.verify_before_write(&candidate, pre_write(snapshot)),
            PreWriteDecision::Skip { reason }
        );
    }
}

#[test]
fn prewrite_switch_reopened_with_new_generation_skipped() {
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    let mut closed = pre_write(gate(1, NEW_WIN));
    closed.switch_enabled = false;
    assert_eq!(
        policy.verify_before_write(&candidate, closed),
        PreWriteDecision::Skip {
            reason: SkipReason::SwitchDisabled
        }
    );
    // 关闭再重开且代次递增：旧候选必须失效，即使当前开关开启。
    let mut reopened = pre_write(gate(1, NEW_WIN));
    reopened.switch_generation = SWITCH_GEN + 1;
    assert_eq!(
        policy.verify_before_write(&candidate, reopened),
        PreWriteDecision::Skip {
            reason: SkipReason::StaleSwitchGeneration
        }
    );
    assert_eq!(
        policy.verify_before_write(&candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn prewrite_candidate_expired_skipped_and_deadline_approved() {
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    for now_ms in [DEADLINE_MS + 1, OBSERVED_MS - 1] {
        let mut observation = pre_write(gate(1, NEW_WIN));
        observation.now_ms = now_ms;
        assert_eq!(
            policy.verify_before_write(&candidate, observation),
            PreWriteDecision::Skip {
                reason: SkipReason::CandidateExpired
            },
            "now={now_ms}"
        );
    }
    let mut at_deadline = pre_write(gate(1, NEW_WIN));
    at_deadline.now_ms = DEADLINE_MS;
    assert_eq!(
        policy.verify_before_write(&candidate, at_deadline),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn prewrite_cache_changed_after_discovery_skipped() {
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    // 发现后用户手动改尺寸：旧候选目标作废，不得用新缓存冒充原候选放行。
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), rect(0, 0, 640, 480))),
        RecordOutcome::Recorded { cache_revision: 2 }
    );
    assert_eq!(
        policy.verify_before_write(&candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Skip {
            reason: SkipReason::CacheChanged
        }
    );
}

#[test]
fn prewrite_same_rect_rerecord_still_invalidates_candidate() {
    // 修订号递增即视为缓存已变：即使矩形文本相同也保守拦截，等待下一次发现。
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    let candidate = propose(&mut policy, discovery(gate(1, NEW_WIN)));
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), target)),
        RecordOutcome::Recorded { cache_revision: 2 }
    );
    assert_eq!(
        policy.verify_before_write(&candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Skip {
            reason: SkipReason::CacheChanged
        }
    );
}
