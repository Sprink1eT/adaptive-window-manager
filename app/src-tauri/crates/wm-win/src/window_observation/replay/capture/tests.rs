use super::super::fixture::SLOT;
use super::control::{batch_lifecycle, input_changed};
use super::*;

#[test]
fn wrong_process_or_thread_never_reaches_target_queries() {
    for wrong in [(0, 0), (2, 4), (1, 3)] {
        assert_eq!(
            require_scope::<()>(wrong, (1, 4), || panic!("错靶不查询")),
            Err(CaptureError::ScopeUnverified)
        );
    }
}

#[test]
fn privacy_refusal_denies_same_owner() {
    for verdict in [
        PrivacyCheckVerdict::SkippedPrivacyApp,
        PrivacyCheckVerdict::RefusedUnverifiable {
            reason_code: "fixture",
        },
    ] {
        assert_eq!(
            require_scope((1, 4), (1, 4), || ordinary_privacy(verdict).then_some(())),
            Err(CaptureError::ScopeUnverified)
        );
    }
    assert_eq!(
        require_scope((1, 4), (1, 4), || ordinary_privacy(
            PrivacyCheckVerdict::Allowed
        )
        .then_some(())),
        Ok(())
    );
}

#[test]
fn takeover_stops_on_input_change_or_missing_read() {
    assert!(!input_changed(99, Some(99)));
    assert!(input_changed(99, Some(100)));
    assert!(input_changed(99, None));
}

#[test]
fn queued_visibility_or_reuse_cannot_supply_generation_evidence() {
    let event = |action| Event {
        hwnd: super::super::fixture::SLOT,
        action,
        tid: 4,
        tick: 100,
    };
    let mut batch = VecDeque::from([event(Action::Create), event(Action::Show)]);
    assert_eq!(batch_lifecycle(&batch, None, |_| false), (false, true));
    batch.push_back(event(Action::Destroy));
    batch.push_back(event(Action::Create));
    assert_eq!(batch_lifecycle(&batch, None, |_| false), (true, true));
}

struct FakeSource {
    now: Cell<u64>,
    input: Cell<Option<u32>>,
    events: RefCell<VecDeque<Event>>,
    sampled: Cell<usize>,
    enqueue_on_sample: usize,
    late: RefCell<VecDeque<Event>>,
    baseline: bool,
    preflight: bool,
    takeover_on_sample: bool,
    event_at_deadline: Cell<Option<Event>>,
    auxiliary: Option<HWND>,
    visible: Cell<bool>,
    wake_every_ms: u32,
    wake_events: RefCell<VecDeque<Event>>,
}

impl FakeSource {
    fn new() -> Self {
        Self {
            now: Cell::new(1000),
            input: Cell::new(Some(900)),
            events: RefCell::default(),
            sampled: Cell::new(0),
            enqueue_on_sample: 0,
            late: RefCell::default(),
            baseline: true,
            preflight: true,
            takeover_on_sample: false,
            event_at_deadline: Cell::new(None),
            auxiliary: None,
            visible: Cell::new(true),
            wake_every_ms: 32,
            wake_events: RefCell::default(),
        }
    }
}

fn event(action: Action, tick: u32) -> Event {
    Event {
        hwnd: SLOT,
        action,
        tick,
        tid: 4,
    }
}

impl Source for &FakeSource {
    fn alive(&self) -> bool {
        true
    }
    fn preflight(&self) -> bool {
        self.preflight
    }
    fn empty_baseline(&self) -> bool {
        self.baseline
    }
    fn now(&self) -> u64 {
        self.now.get()
    }
    fn input(&self) -> Option<u32> {
        self.input.get()
    }
    fn events(&self) -> Result<VecDeque<Event>, CaptureError> {
        Ok(self.events.take())
    }
    fn wait(&self, max_ms: u32) -> Result<(), CaptureError> {
        self.now
            .set(self.now.get() + u64::from(max_ms.min(self.wake_every_ms)));
        let mut waiting = self.wake_events.borrow_mut();
        while waiting
            .front()
            .is_some_and(|event| u64::from(event.tick) <= self.now.get())
        {
            let Some(event) = waiting.pop_front() else {
                break;
            };
            if event.hwnd == SLOT && matches!(event.action, Action::Show | Action::Hide) {
                self.visible.set(matches!(event.action, Action::Show));
            }
            self.events.borrow_mut().push_back(event);
        }
        if let Some(event) = self.event_at_deadline.take() {
            self.events.borrow_mut().push_back(event);
        }
        Ok(())
    }
    fn tid(&self) -> u32 {
        4
    }
    fn is_proven_auxiliary(&self, hwnd: HWND) -> bool {
        self.auxiliary == Some(hwnd)
    }
    fn verify(&self, _: HWND) -> Result<WindowIdentity, CaptureError> {
        Ok(WindowIdentity::for_test(1, 1, 4, 5))
    }
    fn sample(&self, _: WindowIdentity) -> Result<Sample, CaptureError> {
        self.sampled.set(self.sampled.get() + 1);
        if self.sampled.get() == self.enqueue_on_sample {
            self.events.borrow_mut().append(&mut self.late.borrow_mut());
        }
        if self.takeover_on_sample {
            self.input.set(Some(1002));
        }
        Ok(Sample {
            role: Role::Independent,
            state: State::Normal,
            visible: self.visible.get(),
            cloaked: false,
            focused: false,
            caret: false,
            moving: false,
            input_ms: None,
        })
    }
}

fn release(source: &FakeSource) -> Result<(), CaptureError> {
    source.now.set(1002);
    source
        .events
        .borrow_mut()
        .push_back(event(Action::Create, 1001));
    Ok(())
}

#[test]
fn record_rejects_input_newer_than_arm_clock_before_release() {
    let source = FakeSource::new();
    source.input.set(Some(1001));
    let ready = Cell::new(false);
    let result = record_armed(
        &source,
        40,
        1001,
        || {
            ready.set(true);
            Ok(())
        },
        || false,
    );
    assert!(result.is_err());
    assert!(!ready.get());
}

#[test]
fn record_discards_same_slot_reuse_queued_during_final_sample() {
    let mut source = FakeSource::new();
    source.enqueue_on_sample = 2;
    source.late.replace(VecDeque::from([
        event(Action::Destroy, 1002),
        event(Action::Create, 1002),
    ]));
    let trace = record_armed(&source, 10, 900, || release(&source), || false).unwrap();
    assert_eq!(trace.end, End::LifecycleUnverified);
    assert!(trace.steps.is_empty());
}

#[test]
fn record_marks_create_sample_overlapping_queued_show() {
    let mut source = FakeSource::new();
    source.enqueue_on_sample = 1;
    source
        .late
        .replace(VecDeque::from([event(Action::Show, 1002)]));
    let trace = record_armed(&source, 40, 900, || release(&source), || false).unwrap();
    assert!(trace.evidence_gap);
}

#[test]
fn record_checks_baseline_privacy_and_arm_input_before_ready() {
    for (baseline, preflight, input) in [(false, true, 900), (true, false, 900), (true, true, 901)]
    {
        let source = FakeSource {
            baseline,
            preflight,
            ..FakeSource::new()
        };
        source.input.set(Some(input));
        let result = record_armed(&source, 40, 900, || panic!("不得放行"), || false);
        assert!(matches!(result, Err(CaptureError::ScopeUnverified)));
        assert_eq!(source.sampled.get(), 0);
    }
}

#[test]
fn record_stops_before_retaining_sample_on_takeover() {
    let source = FakeSource {
        takeover_on_sample: true,
        ..FakeSource::new()
    };
    let trace = record_armed(&source, 40, 900, || release(&source), || false).unwrap();
    assert_eq!(trace.end, End::UserTakeover);
    assert!(trace.steps.is_empty());

    let source = FakeSource::new();
    let trace = record_armed(
        &source,
        40,
        900,
        || {
            source.input.set(Some(1002));
            release(&source)
        },
        || false,
    )
    .unwrap();
    assert_eq!(trace.end, End::UserTakeover);
    assert_eq!(source.sampled.get(), 0);
}

#[test]
fn deadline_with_undrained_visibility_event_marks_evidence_gap() {
    let source = FakeSource::new();
    source
        .event_at_deadline
        .set(Some(event(Action::Show, 1009)));
    let trace = record_armed(&source, 10, 900, || release(&source), || false).unwrap();
    assert_eq!(trace.end, End::TimeLimit);
    assert!(trace.evidence_gap);
    assert!(!trace
        .steps
        .iter()
        .any(|step| matches!(step.action, Action::Show)));
}

#[test]
fn listener_cleanup_is_checked_on_error_panic_and_success() {
    let calls = Cell::new(0);
    let unhook = || {
        calls.set(calls.get() + 1);
        true
    };
    assert_eq!(
        with_checked_unhook::<()>(|| Err(CaptureError::ScopeUnverified), unhook),
        Err(CaptureError::ScopeUnverified)
    );
    assert_eq!(
        with_checked_unhook::<()>(|| panic!("fixture"), unhook),
        Err(CaptureError::ListenerUnavailable)
    );
    assert_eq!(
        with_checked_unhook(
            || Ok(()),
            || {
                unhook();
                false
            }
        ),
        Err(CaptureError::ListenerUnavailable)
    );
    assert_eq!(calls.get(), 3);
}

#[test]
fn record_ignores_verified_auxiliary_without_sampling_it() {
    let auxiliary = HWND(std::ptr::without_provenance_mut(2));
    let source = FakeSource {
        auxiliary: Some(auxiliary),
        ..FakeSource::new()
    };
    let trace = record_armed(
        &source,
        10,
        900,
        || {
            release(&source)?;
            source.events.borrow_mut().push_back(Event {
                hwnd: auxiliary,
                ..event(Action::Create, 1002)
            });
            Ok(())
        },
        || false,
    )
    .unwrap();
    assert_eq!(trace.end, End::TimeLimit);
    assert_eq!(
        trace
            .steps
            .iter()
            .filter(|step| matches!(step.action, Action::Create))
            .count(),
        1
    );
}

#[test]
fn verified_auxiliary_create_and_show_do_not_taint_bound_hidden_window() {
    let auxiliary = HWND(std::ptr::without_provenance_mut(2));
    let source = FakeSource {
        auxiliary: Some(auxiliary),
        visible: Cell::new(false),
        ..FakeSource::new()
    };
    source.wake_events.replace(VecDeque::from([
        Event {
            hwnd: auxiliary,
            ..event(Action::Create, 1003)
        },
        Event {
            hwnd: auxiliary,
            ..event(Action::Show, 1004)
        },
    ]));
    let trace = record_armed(
        &source,
        100,
        900,
        || release(&source),
        || source.now.get() >= 1036,
    )
    .unwrap();
    assert_eq!(trace.end, End::UserTakeover);
    assert!(!trace.evidence_gap);
    assert_eq!(
        trace
            .steps
            .iter()
            .filter(|step| matches!(step.action, Action::Create))
            .count(),
        1
    );
}

#[test]
fn frequent_wakes_cannot_exhaust_poll_budget() {
    let source = FakeSource {
        wake_every_ms: 1,
        ..FakeSource::new()
    };
    let trace = record_armed(&source, 5000, 900, || release(&source), || false).unwrap();
    let polls: Vec<_> = trace
        .steps
        .iter()
        .filter(|step| matches!(step.action, Action::Poll))
        .map(|step| step.at_ms)
        .collect();
    assert_eq!(trace.end, End::TimeLimit);
    assert!(trace.evidence_gap);
    assert!(polls.len() <= 158);
    assert!(polls.contains(&900), "启动等待截止应取得样本");
    assert!(polls
        .windows(2)
        .all(|pair| pair[1] - pair[0] >= 32 || pair[1] == 900));
    let replay = trace.replay().unwrap();
    let appeared = replay
        .decisions
        .iter()
        .find(|decision| decision.reason == "new_window_appeared")
        .unwrap();
    assert_eq!(trace.steps[appeared.step].at_ms, 900);
}

#[test]
fn unrelated_candidate_or_unverified_lifecycle_still_stops_recording() {
    let other = HWND(std::ptr::without_provenance_mut(2));
    for (role, actions) in [
        (None, vec![Action::Create, Action::Show]),
        (None, vec![Action::Destroy]),
        (Some(other), vec![Action::Create, Action::Destroy]),
        (Some(other), vec![Action::Create, Action::Create]),
    ] {
        let source = FakeSource {
            auxiliary: role,
            ..FakeSource::new()
        };
        source.wake_events.replace(
            actions
                .into_iter()
                .map(|action| Event {
                    hwnd: other,
                    ..event(action, 1003)
                })
                .collect(),
        );
        let trace = record_armed(&source, 100, 900, || release(&source), || false).unwrap();
        assert_eq!(trace.end, End::LifecycleUnverified);
        assert!(trace.steps.is_empty());
    }
}

#[test]
fn hide_cancels_startup_wait_between_polls() {
    let source = FakeSource {
        wake_every_ms: 1,
        ..FakeSource::new()
    };
    source
        .wake_events
        .replace(VecDeque::from([event(Action::Hide, 1899)]));
    let trace = record_armed(&source, 920, 900, || release(&source), || false).unwrap();
    assert!(trace
        .steps
        .iter()
        .any(|step| matches!(step.action, Action::Hide) && step.at_ms == 899));
    assert!(!trace
        .replay()
        .unwrap()
        .decisions
        .iter()
        .any(|decision| decision.reason == "new_window_appeared"));
}

#[test]
fn poll_does_not_delay_buffered_event_or_takeover() {
    let source = FakeSource {
        enqueue_on_sample: 2,
        ..FakeSource::new()
    };
    source
        .late
        .replace(VecDeque::from([event(Action::Hide, 1002)]));
    let trace = record_armed(
        &source,
        100,
        900,
        || release(&source),
        || source.now.get() > 1002,
    )
    .unwrap();
    assert_eq!(trace.end, End::UserTakeover);
    assert_eq!(trace.steps.last().unwrap().at_ms, 2);
    assert!(matches!(trace.steps.last().unwrap().action, Action::Hide));
}

#[test]
fn ffi_callback_converts_panicking_queue_to_listener_error() {
    let _guard = EventQueue::start().unwrap();
    EVENTS.with(|state| {
        let _occupied = state.borrow_mut();
        // DESTROY 在检查窗口前进入队列，这条路径只操作本线程的替身槽。
        unsafe {
            event_proc(
                std::ptr::null_mut(),
                EVENT_OBJECT_DESTROY,
                SLOT.0,
                0,
                0,
                4,
                1000,
            )
        };
    });
    assert!(matches!(
        EventQueue::take(),
        Err(CaptureError::ListenerUnavailable)
    ));
}
