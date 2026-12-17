use super::*;
use crate::window_observation::tests::{core_with, Fake, H1, R1};
use crate::window_observation::GuiSignals;

fn step(action: Action, at_ms: u32, generation: u32, visible: bool, input: i32) -> Step {
    Step {
        action,
        at_ms,
        generation,
        event_ms: matches!(action, Action::Create).then_some(at_ms - 1),
        sample: (!matches!(action, Action::Destroy)).then_some(Sample {
            role: Role::Independent,
            state: State::Normal,
            visible,
            cloaked: false,
            focused: true,
            caret: false,
            moving: false,
            input_ms: Some(input),
        }),
    }
}

fn trace(steps: Vec<Step>) -> Trace {
    Trace {
        version: 1,
        end: End::Synthetic,
        evidence_gap: false,
        steps,
    }
}

fn reasons(result: &ReplayResult) -> Vec<&'static str> {
    result
        .decisions
        .iter()
        .map(|decision| decision.reason)
        .collect()
}

#[test]
fn same_trace_roundtrip_matches_existing_fake_and_preserves_generation() {
    let trace = trace(vec![
        step(Action::Create, 10, 1, false, -50),
        step(Action::Show, 20, 1, true, -50),
        step(Action::Poll, 950, 1, true, -50),
        step(Action::Hide, 970, 1, false, -50),
        step(Action::Show, 980, 1, true, -50),
        step(Action::Destroy, 990, 1, false, -50),
        step(Action::Create, 1001, 2, true, -50),
    ]);
    let result = trace.replay().unwrap();
    assert!(result.evidence_complete);
    assert_eq!(
        reasons(&result),
        [
            "new_window_appeared",
            "reshown_existing_window",
            "window_destroyed",
            "new_window_appeared",
        ]
    );
    assert_eq!(result.decisions.last().unwrap().generation, 2);
    assert_eq!(result.decisions[0].step, 2);
    let mut json = Vec::new();
    trace.write_json(&mut json).unwrap();
    let restored = Trace::read_json(&json).unwrap();
    assert_eq!(restored.replay().unwrap(), result);
    assert_eq!(restored.replay().unwrap(), result);

    let fake = Fake::new();
    fake.defaults_for(H1, 10, 100, R1);
    fake.set_visible(H1, false);
    fake.last_input.set(Some(99_950));
    let mut core = core_with(fake);
    core.seed_baseline();
    core.api.tick.set(100_010);
    assert!(core
        .timed_event(EVENT_OBJECT_CREATE, H1, 0, 0, 100_009)
        .is_empty());
    core.api.set_visible(H1, true);
    core.api.tick.set(100_020);
    core.api.queue_gui(
        H1,
        Some(GuiSignals {
            in_move_size: false,
            focused: true,
            caret_visible: false,
        }),
    );
    assert!(core.handle_win_event(WinEventKind::Shown, H1).is_empty());
    core.api.tick.set(100_950);
    let events = core.poll_launches();
    assert_eq!(events[0].kind_code(), result.decisions[0].reason);
}

#[test]
fn new_input_cancels_wait_and_changing_its_timing_changes_the_result() {
    let mut trace = trace(vec![
        step(Action::Create, 10, 1, true, -50),
        step(Action::Poll, 1000, 1, true, 12),
    ]);
    let result = trace.replay().unwrap();
    assert_eq!(reasons(&result), ["interaction_unknown"]);
    assert!(result.evidence_complete);

    // 反例：若误把创建后的输入替换为启动前输入，同一代会被错误放行。
    trace.steps[1].sample.as_mut().unwrap().input_ms = Some(-50);
    assert_eq!(reasons(&trace.replay().unwrap()), ["new_window_appeared"]);

    trace.steps[0].sample.as_mut().unwrap().input_ms = Some(10);
    trace.steps[1].sample.as_mut().unwrap().input_ms = Some(12);
    assert_eq!(reasons(&trace.replay().unwrap()), ["interaction_unknown"]);
}

#[test]
fn missing_create_and_unresolved_wait_are_unverified() {
    let missing = trace(vec![step(Action::Show, 20, 1, true, -50)])
        .replay()
        .unwrap();
    assert_eq!(reasons(&missing), ["unknown_origin"]);
    assert!(!missing.evidence_complete);
    let waiting = trace(vec![step(Action::Create, 20, 1, false, -50)])
        .replay()
        .unwrap();
    assert!(!waiting.evidence_complete);
    let mut changed = trace(vec![
        step(Action::Create, 20, 1, true, -50),
        step(Action::Show, 21, 2, true, -50),
    ]);
    assert_eq!(changed.replay(), Err(InvalidTrace));
    changed.steps[1].generation = 1;
    changed.end = End::UserTakeover;
    assert!(!changed.replay().unwrap().evidence_complete);
}

#[test]
fn unknown_fields_reject_raw_identifiers() {
    assert!(Trace::read_json(
        br#"{"version":1,"end":"synthetic","evidence_gap":false,"steps":[]}"#
    )
    .is_ok());
    assert!(Trace::read_json(
        br#"{"version":1,"end":"synthetic","evidence_gap":false,"steps":[],"hwnd":123}"#
    )
    .is_err());
}

#[test]
fn hidden_create_requires_first_show_even_if_destroyed_and_reused() {
    let mut trace = trace(vec![
        step(Action::Create, 10, 1, false, -1000),
        step(Action::Poll, 1500, 1, false, -1000),
    ]);
    assert!(!trace.replay().unwrap().evidence_complete);
    trace
        .steps
        .push(step(Action::Destroy, 1501, 1, false, -1000));
    trace.steps.push(step(Action::Create, 1600, 2, true, -1000));
    let result = trace.replay().unwrap();
    assert!(!result.evidence_complete);
    assert_eq!(
        result.decisions.last().unwrap().reason,
        "new_window_appeared"
    );
}

#[test]
fn impossible_input_clock_is_rejected_before_reporting_decisions() {
    let mut trace = trace(vec![
        step(Action::Create, 10, 1, true, -50),
        step(Action::Poll, 500, 1, true, 100),
        step(Action::Poll, 1000, 1, true, -50),
    ]);
    assert_eq!(trace.replay(), Err(InvalidTrace));
    trace.steps.truncate(1);
    trace.steps[0].sample.as_mut().unwrap().input_ms = Some(i32::MIN);
    assert_eq!(trace.replay(), Err(InvalidTrace));
}

#[test]
fn legacy_time_limit_trace_cannot_prove_end_of_capture() {
    // 旧版 v1 文件可能未在超时时设置缺证标志。
    let json = br#"{
        "version": 1,
        "end": "time_limit",
        "evidence_gap": false,
        "steps": [{
            "action": "create",
            "at_ms": 10,
            "event_ms": 9,
            "generation": 1,
            "sample": {
                "role": "independent", "state": "normal", "visible": true,
                "cloaked": false, "focused": true, "caret": false,
                "moving": false, "input_ms": -1000
            }
        }]
    }"#;
    let result = Trace::read_json(json).unwrap().replay().unwrap();
    assert_eq!(result.end, End::TimeLimit);
    assert_eq!(reasons(&result), ["new_window_appeared"]);
    assert!(!result.evidence_complete);
}

#[test]
fn repository_fixture_repeats_same_decisions_and_reasons() {
    let bytes = include_bytes!("../../../fixtures/observation-replay-synthetic.json");
    let first = Trace::read_json(bytes).unwrap().replay().unwrap();
    let second = Trace::read_json(bytes).unwrap().replay().unwrap();
    assert_eq!(first, second);
    assert!(first.evidence_complete);
    assert_eq!(
        reasons(&first),
        [
            "new_window_appeared",
            "reshown_existing_window",
            "window_destroyed",
            "interaction_unknown",
        ]
    );
    assert_eq!(first.decisions.last().unwrap().generation, 2);
}
