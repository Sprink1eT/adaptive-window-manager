//! 写前探针同次交互诊断回归（#168 L2）：同次信号留痕、诊断码区分与
//! 32 位 tick 回绕/边界，全部经确定性 Fake 离线覆盖。
use super::tests::{core_with, Fake, H1, R1};
use super::types::{GuiSignals, InteractionSignals, ObservationSkipReason};
use super::GateProbeFailure;

fn sig(in_move_size: bool, focused: bool, caret_visible: bool) -> GuiSignals {
    GuiSignals {
        in_move_size,
        focused,
        caret_visible,
    }
}

fn signals_of(gui: Option<GuiSignals>, age: Option<u32>) -> Option<InteractionSignals> {
    Some(InteractionSignals {
        gui,
        last_input_age_ms: age,
        signals_complete: gui.is_some() && age.is_some(),
    })
}

fn diag_of(signals: Option<InteractionSignals>) -> Option<&'static str> {
    GateProbeFailure {
        reason: ObservationSkipReason::InteractionUnknown,
        interaction_signals: signals,
        typing_idle_ms: 1_000,
    }
    .interaction_diag_code()
}

#[test]
fn interaction_diag_code_distinguishes_every_signal_gap() {
    assert_eq!(diag_of(None), None, "进入交互判定前失败无同次信号");
    assert_eq!(diag_of(signals_of(None, Some(1))), Some("gui_query_failed"));
    assert_eq!(
        diag_of(signals_of(None, None)),
        Some("gui_and_last_input_unavailable")
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(false, false, false)), None)),
        Some("last_input_unavailable")
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(true, false, false)), None)),
        Some("in_move_size"),
        "拖动态优先于输入时间缺失（与判定顺序一致）"
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(true, false, false)), Some(1))),
        Some("in_move_size")
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(false, true, true)), Some(999))),
        Some("focused_caret_recent")
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(false, true, true)), Some(1_000))),
        Some("unknown"),
        "恰达静默阈值不再算近期输入"
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(false, true, false)), Some(0))),
        Some("focused_recent_without_caret")
    );
    assert_eq!(
        diag_of(signals_of(Some(sig(false, false, false)), Some(0))),
        Some("unknown")
    );
}

fn attempt_with(
    gui: Option<GuiSignals>,
    last_input: Option<u32>,
    tick: u64,
) -> super::gate::GateAttempt {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.queue_gui(H1, gui);
    fake.last_input.set(last_input);
    fake.tick.set(tick);
    let core = core_with(fake);
    core.try_build_gate(H1, None, false)
}

fn failure_of(attempt: &super::gate::GateAttempt) -> GateProbeFailure {
    match &attempt.result {
        Err(reason) => GateProbeFailure {
            reason: *reason,
            interaction_signals: attempt.interaction_signals,
            typing_idle_ms: 1_000,
        },
        Ok(_) => panic!("预期门禁失败，实际通过"),
    }
}

/// 探针同次信号用例元组：名称、GUI 信号、末次输入、时钟、预期原因、诊断码、年龄。
type InteractionProbeCase = (
    &'static str,
    Option<GuiSignals>,
    Option<u32>,
    u64,
    ObservationSkipReason,
    &'static str,
    Option<u32>,
);

#[test]
fn interaction_probe_carries_same_sample_signals() {
    let cases: Vec<InteractionProbeCase> = vec![
        (
            "gui_missing_recent",
            None,
            Some(99_900),
            100_000,
            ObservationSkipReason::InteractionUnknown,
            "gui_query_failed",
            Some(100),
        ),
        (
            "last_input_missing",
            Some(sig(false, true, false)),
            None,
            100_000,
            ObservationSkipReason::InteractionUnknown,
            "last_input_unavailable",
            None,
        ),
        (
            "both_missing",
            None,
            None,
            100_000,
            ObservationSkipReason::InteractionUnknown,
            "gui_and_last_input_unavailable",
            None,
        ),
        (
            "focused_recent_no_caret",
            Some(sig(false, true, false)),
            Some(99_900),
            100_000,
            ObservationSkipReason::InteractionUnknown,
            "focused_recent_without_caret",
            Some(100),
        ),
        (
            "dragging",
            Some(sig(true, false, false)),
            Some(99_900),
            100_000,
            ObservationSkipReason::UserInteractingDrag,
            "in_move_size",
            Some(100),
        ),
        (
            "typing",
            Some(sig(false, true, true)),
            Some(99_900),
            100_000,
            ObservationSkipReason::UserInteractingTyping,
            "focused_caret_recent",
            Some(100),
        ),
        (
            "tick_wraparound",
            Some(sig(false, true, true)),
            Some(u32::MAX - 10),
            5,
            ObservationSkipReason::UserInteractingTyping,
            "focused_caret_recent",
            Some(16),
        ),
    ];
    for (name, gui, last_input, tick, expected, detail, age) in cases {
        let attempt = attempt_with(gui, last_input, tick);
        let failure = failure_of(&attempt);
        assert_eq!(failure.reason, expected, "{name}");
        assert_eq!(failure.interaction_diag_code(), Some(detail), "{name}");
        let signals = failure.interaction_signals.expect("交互失败须携带同次信号");
        assert_eq!(signals.last_input_age_ms, age, "{name} 同次年龄");
        assert_eq!(signals.gui, gui, "{name} 同次 GUI 信号");
    }
    let boundary = attempt_with(Some(sig(false, true, true)), Some(99_000), 100_000);
    match &boundary.result {
        Ok(build) => assert_eq!(build.signals.last_input_age_ms, Some(1_000)),
        Err(reason) => panic!("恰达静默阈值应放行，实际 {reason:?}"),
    }
}

#[test]
fn discover_then_prewrite_probes_once_with_fresh_focus() {
    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.queue_gui(H1, Some(sig(false, false, false)));
    fake.queue_gui(H1, Some(sig(false, true, false)));
    fake.last_input.set(Some(99_900));
    let core = core_with(fake);
    let discovered = core.try_build_gate(H1, None, false);
    assert!(discovered.result.is_ok(), "发现期未聚焦应放行");
    let prewrite = core.try_build_gate(H1, None, false);
    let failure = failure_of(&prewrite);
    assert_eq!(failure.reason, ObservationSkipReason::InteractionUnknown);
    assert_eq!(
        failure.interaction_diag_code(),
        Some("focused_recent_without_caret")
    );
    let remaining = core
        .api
        .guis
        .borrow()
        .get(&(H1.0 as usize))
        .map_or(0, |q| q.len());
    assert_eq!(remaining, 0, "两次构建各恰消费一次 GUI 信号，诊断不重查");
}
