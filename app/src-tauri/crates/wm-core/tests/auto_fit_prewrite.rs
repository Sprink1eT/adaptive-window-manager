#[allow(dead_code)]
mod common;

use common::{
    app, discovery, gate, gate_failures, manual, mutated, policy_with_manual, pre_write, propose,
    propose_fresh, rect, win, DEADLINE_MS, GRACE_MS, MANUAL_WIN, NEW_WIN, OBSERVED_MS, SWITCH_GEN,
};
use wm_core::auto_fit_policy::{
    AutoFitPolicy, DiscoveryDecision, InteractionState, PreWriteDecision, RecordOutcome,
    SkipReason, WaitInteractionState,
};

#[test]
fn three_consecutive_new_windows_propose_and_approve() {
    // ADR 0008 验收序列：手动建档后连续三次新开同一应用，逐次提出并复核通过。
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    for win_raw in [NEW_WIN, NEW_WIN + 1, NEW_WIN + 2] {
        let candidate = propose_fresh(&mut policy, win_raw);
        assert_eq!(
            policy.verify_before_write(candidate, pre_write(gate(1, win_raw))),
            PreWriteDecision::Approved {
                target_rect: target
            }
        );
    }
}

#[test]
fn wait_period_interaction_skips_even_if_idle_at_write_and_candidate_is_consumed() {
    // 核心反例：等待期间发生过交互，即使写前瞬间恢复 Idle 也必须跳过；
    // 且复核按值消费候选，跳过后同一候选无法再次呈现获批，同一窗口实例也不能重新签发。
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let candidate = propose_fresh(&mut policy, NEW_WIN);
    let mut observed_wait = pre_write(gate(1, NEW_WIN));
    observed_wait.wait_interaction = WaitInteractionState::Observed;
    assert_eq!(
        policy.verify_before_write(candidate, observed_wait),
        PreWriteDecision::Skip {
            reason: SkipReason::UserInteracting
        }
    );
    assert_eq!(
        policy.discover_new_window(discovery(gate(1, NEW_WIN))),
        DiscoveryDecision::Skip {
            reason: SkipReason::DuplicateWindowEvent
        }
    );
    // 等待期交互状态不明同样跳过；写前瞬间在输入也跳过。每次用例签发新候选（旧候选已消费）。
    let candidate = propose_fresh(&mut policy, NEW_WIN + 1);
    let mut unknown_wait = pre_write(gate(1, NEW_WIN + 1));
    unknown_wait.wait_interaction = WaitInteractionState::Unknown;
    assert_eq!(
        policy.verify_before_write(candidate, unknown_wait),
        PreWriteDecision::Skip {
            reason: SkipReason::InteractionUnknown
        }
    );
    let candidate = propose_fresh(&mut policy, NEW_WIN + 2);
    let typing_now = mutated(|g| g.interaction = InteractionState::Typing);
    let mut typing_gate = typing_now;
    typing_gate.window_id = win(NEW_WIN + 2);
    assert_eq!(
        policy.verify_before_write(candidate, pre_write(typing_gate)),
        PreWriteDecision::Skip {
            reason: SkipReason::UserInteracting
        }
    );
    // 恢复路径只能是新窗口实例的新候选。
    let target = rect(10, 20, 800, 600);
    let candidate = propose_fresh(&mut policy, NEW_WIN + 3);
    assert_eq!(
        policy.verify_before_write(candidate, pre_write(gate(1, NEW_WIN + 3))),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn prewrite_identity_and_gate_flips_skipped() {
    // 隐私翻转、提权翻转、身份变化等任一与发现期不同，都不得凭首次通过放行。
    // 每例使用独立策略整体签发与消费一个候选，避免候选消费与窗口登记相互干扰。
    let target = rect(10, 20, 800, 600);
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
        let mut policy = policy_with_manual(target);
        let candidate = propose_fresh(&mut policy, NEW_WIN);
        assert_eq!(
            policy.verify_before_write(candidate, pre_write(snapshot)),
            PreWriteDecision::Skip { reason }
        );
    }
}

#[test]
fn prewrite_switch_closed_then_reopened_stale_generation_skipped() {
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    let candidate = propose_fresh(&mut policy, NEW_WIN);
    let mut closed = pre_write(gate(1, NEW_WIN));
    closed.switch_enabled = false;
    assert_eq!(
        policy.verify_before_write(candidate, closed),
        PreWriteDecision::Skip {
            reason: SkipReason::SwitchDisabled
        }
    );
    // 关闭再重开且代次递增：以旧代次复核新候选仍失效（该次复核同时推进已观测最高代次）。
    let candidate = propose_fresh(&mut policy, NEW_WIN + 1);
    let mut reopened = pre_write(gate(1, NEW_WIN + 1));
    reopened.switch_generation = SWITCH_GEN + 1;
    assert_eq!(
        policy.verify_before_write(candidate, reopened),
        PreWriteDecision::Skip {
            reason: SkipReason::StaleSwitchGeneration
        }
    );
    // 恢复路径：以新代次发现并复核的新窗口。
    let mut fresh_discovery = discovery(gate(1, NEW_WIN + 2));
    fresh_discovery.switch_generation = SWITCH_GEN + 1;
    let candidate = propose(&mut policy, fresh_discovery);
    let mut fresh_write = pre_write(gate(1, NEW_WIN + 2));
    fresh_write.switch_generation = SWITCH_GEN + 1;
    assert_eq!(
        policy.verify_before_write(candidate, fresh_write),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn out_of_order_stale_generation_observation_rejected() {
    // 策略已观测到更高开关代次后，携带旧代次的乱序复核不得放行旧候选。
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    let old_candidate = propose_fresh(&mut policy, NEW_WIN);
    let mut newer_discovery = discovery(gate(1, NEW_WIN + 1));
    newer_discovery.switch_generation = SWITCH_GEN + 1;
    let new_candidate = propose(&mut policy, newer_discovery);
    assert_eq!(
        policy.verify_before_write(old_candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Skip {
            reason: SkipReason::StaleSwitchGeneration
        }
    );
    let mut new_write = pre_write(gate(1, NEW_WIN + 1));
    new_write.switch_generation = SWITCH_GEN + 1;
    assert_eq!(
        policy.verify_before_write(new_candidate, new_write),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn foreign_candidate_rejected_by_other_policy_instance() {
    // 跨实例防重放：另一策略实例签发的候选在本实例复核必须拒绝，哪怕字段碰巧一致。
    let mut policy_a = policy_with_manual(rect(10, 20, 800, 600));
    let candidate = propose_fresh(&mut policy_a, NEW_WIN);
    assert_eq!(candidate.candidate_id(), 1);
    assert!(candidate.policy_instance_id() > 0);
    let mut policy_b = AutoFitPolicy::new(GRACE_MS).unwrap();
    assert_eq!(
        policy_b.verify_before_write(candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Skip {
            reason: SkipReason::ForeignOrConsumedCandidate
        }
    );
}

#[test]
fn forget_window_revokes_pending_candidate_and_clears_seen_registration() {
    let target = rect(10, 20, 800, 600);
    let mut policy = policy_with_manual(target);
    // 未登记窗口的清理是无操作，不 panic。
    policy.forget_window(gate(1, 4242).instance());
    let candidate = propose_fresh(&mut policy, NEW_WIN);
    policy.forget_window(gate(1, NEW_WIN).instance());
    // 待写候选随窗口关闭撤回：同一候选（按值呈现）复核被拒绝。
    assert_eq!(
        policy.verify_before_write(candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Skip {
            reason: SkipReason::ForeignOrConsumedCandidate
        }
    );
    // 登记已清理：同实例再次出现可重新签发并批准（句柄回收的新实例仍须带新代次）。
    let fresh = propose_fresh(&mut policy, NEW_WIN);
    assert_eq!(
        policy.verify_before_write(fresh, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn prewrite_candidate_expired_skipped_and_deadline_approved() {
    let target = rect(10, 20, 800, 600);
    for now_ms in [DEADLINE_MS + 1, OBSERVED_MS - 1] {
        let mut policy = policy_with_manual(target);
        let candidate = propose_fresh(&mut policy, NEW_WIN);
        let mut observation = pre_write(gate(1, NEW_WIN));
        observation.now_ms = now_ms;
        assert_eq!(
            policy.verify_before_write(candidate, observation),
            PreWriteDecision::Skip {
                reason: SkipReason::CandidateExpired
            },
            "now={now_ms}"
        );
    }
    let mut policy = policy_with_manual(target);
    let candidate = propose_fresh(&mut policy, NEW_WIN);
    let mut at_deadline = pre_write(gate(1, NEW_WIN));
    at_deadline.now_ms = DEADLINE_MS;
    assert_eq!(
        policy.verify_before_write(candidate, at_deadline),
        PreWriteDecision::Approved {
            target_rect: target
        }
    );
}

#[test]
fn prewrite_cache_changed_after_discovery_skipped() {
    let mut policy = policy_with_manual(rect(10, 20, 800, 600));
    let candidate = propose_fresh(&mut policy, NEW_WIN);
    // 发现后用户手动改尺寸：旧候选目标作废，不得用新缓存冒充原候选放行。
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), rect(0, 0, 640, 480))),
        RecordOutcome::Recorded { cache_revision: 2 }
    );
    assert_eq!(
        policy.verify_before_write(candidate, pre_write(gate(1, NEW_WIN))),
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
    let candidate = propose_fresh(&mut policy, NEW_WIN);
    assert_eq!(
        policy.record_manual_geometry(manual(gate(1, MANUAL_WIN), target)),
        RecordOutcome::Recorded { cache_revision: 2 }
    );
    assert_eq!(
        policy.verify_before_write(candidate, pre_write(gate(1, NEW_WIN))),
        PreWriteDecision::Skip {
            reason: SkipReason::CacheChanged
        }
    );
}

#[test]
fn desktop_candidate_uses_no_legacy_cache_and_keeps_single_use_gates() {
    let target = rect(10, 20, 800, 600);
    let mut policy = AutoFitPolicy::new(GRACE_MS).unwrap();
    let gate = gate(1, NEW_WIN);
    let DiscoveryDecision::Propose { candidate, .. } =
        policy.discover_placement(discovery(gate), Ok(target))
    else {
        panic!("桌面候选不需要旧缓存");
    };
    let mut fresh = pre_write(gate);
    fresh.wait_interaction = WaitInteractionState::Observed;
    assert_eq!(
        policy.verify_before_write(candidate, fresh),
        PreWriteDecision::Skip {
            reason: SkipReason::UserInteracting
        }
    );
    assert_eq!(
        policy.discover_placement(discovery(gate), Ok(target)),
        DiscoveryDecision::Skip {
            reason: SkipReason::DuplicateWindowEvent
        }
    );
}
