use std::cell::Cell;
use std::collections::{HashSet, VecDeque};

use windows::Win32::Foundation::HWND;

use super::{Action, CaptureError, End, Sample, Step, Trace, MAX_MS, MAX_STEPS};
use crate::window_observation::ObservationConfig;
use crate::window_snapshot::WindowIdentity;

const POLL_INTERVAL_MS: u64 = 32;

#[derive(Clone, Copy)]
pub(super) struct Event {
    pub(super) hwnd: HWND,
    pub(super) action: Action,
    pub(super) tid: u32,
    pub(super) tick: u32,
}

pub(super) fn with_checked_unhook<T>(
    record: impl FnOnce() -> Result<T, CaptureError>,
    unhook: impl FnOnce() -> bool,
) -> Result<T, CaptureError> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(record));
    if !unhook() {
        return Err(CaptureError::ListenerUnavailable);
    }
    result.map_err(|_| CaptureError::ListenerUnavailable)?
}

pub(super) fn record_armed(
    source: impl Source,
    limit: u32,
    input: u32,
    ready: impl FnOnce() -> Result<(), CaptureError>,
    stop: impl Fn() -> bool,
) -> Result<Trace, CaptureError> {
    use CaptureError::*;
    if stop()
        || !source.alive()
        || !source.preflight()
        || !source.empty_baseline()
        || !source.events()?.is_empty()
        || !source.alive()
    {
        return Err(ScopeUnverified);
    }
    let started = source.now();
    let input_at_start = relative_input(started, input).ok_or(EvidenceUnavailable)?;
    let idle_ms = ObservationConfig::default().typing_idle_ms as i32;
    let mut capture = Session {
        source,
        started,
        deadline: started + u64::from(limit),
        startup_due: started + (idle_ms + input_at_start) as u64,
        next_poll: started,
        input,
        stopped: Cell::new(false),
        evidence_gap: false,
        window: None,
        pending: VecDeque::new(),
        steps: Vec::new(),
    };
    if capture.takeover(&stop) {
        return Err(ScopeUnverified);
    }
    ready()?;
    let end = capture.run(stop)?;
    Ok(Trace {
        version: 1,
        end,
        evidence_gap: capture.evidence_gap,
        steps: capture.steps,
    })
}

pub(super) trait Source {
    fn alive(&self) -> bool;
    fn preflight(&self) -> bool;
    fn empty_baseline(&self) -> bool;
    fn now(&self) -> u64;
    fn input(&self) -> Option<u32>;
    fn events(&self) -> Result<VecDeque<Event>, CaptureError>;
    fn wait(&self, max_ms: u32) -> Result<(), CaptureError>;
    fn tid(&self) -> u32;
    fn is_proven_auxiliary(&self, hwnd: HWND) -> bool;
    fn verify(&self, hwnd: HWND) -> Result<WindowIdentity, CaptureError>;
    fn sample(&self, identity: WindowIdentity) -> Result<Sample, CaptureError>;
}

struct Session<S> {
    source: S,
    started: u64,
    deadline: u64,
    startup_due: u64,
    next_poll: u64,
    input: u32,
    stopped: Cell<bool>,
    evidence_gap: bool,
    window: Option<WindowIdentity>,
    pending: VecDeque<Event>,
    steps: Vec<Step>,
}

impl<S: Source> Session<S> {
    fn takeover(&self, stop: &impl Fn() -> bool) -> bool {
        if !self.stopped.get() {
            self.stopped
                .set(stop() || input_changed(self.input, self.source.input()));
        }
        self.stopped.get()
    }

    fn run(&mut self, stop: impl Fn() -> bool) -> Result<End, CaptureError> {
        loop {
            if self.takeover(&stop) {
                return Ok(End::UserTakeover);
            }
            if self.refill()? || !self.source.alive() {
                return Ok(self.unverified_lifecycle());
            }
            while let Some(event) = self.pending.pop_front() {
                if self.takeover(&stop) {
                    return Ok(End::UserTakeover);
                }
                if self.source.now() >= self.deadline {
                    return Ok(self.time_limit());
                }
                if !self.on_event(event, &stop)? {
                    return Ok(self.unverified_lifecycle());
                }
            }
            if self.takeover(&stop) {
                return Ok(End::UserTakeover);
            }
            if self.source.now() >= self.deadline {
                return Ok(self.time_limit());
            }
            if !self.poll_if_due(&stop)? {
                return Ok(self.unverified_lifecycle());
            }
            if self.stopped.get() {
                return Ok(End::UserTakeover);
            }
            if self.pending.is_empty() {
                let wake = self
                    .window
                    .map_or(self.deadline, |_| self.deadline.min(self.next_poll));
                let remaining = wake.saturating_sub(self.source.now());
                self.source.wait(remaining.min(POLL_INTERVAL_MS) as u32)?;
            }
        }
    }

    fn poll_if_due(&mut self, stop: &impl Fn() -> bool) -> Result<bool, CaptureError> {
        let Some(identity) = self.window else {
            return Ok(true);
        };
        if self.source.now() < self.next_poll {
            return Ok(true);
        }
        let accepted = self.push(Action::Poll, None, identity, stop)?;
        if let Some(sample) = self
            .steps
            .last()
            .filter(|step| matches!(step.action, Action::Poll))
        {
            let sampled_at = self.started + u64::from(sample.at_ms);
            self.next_poll = sampled_at + POLL_INTERVAL_MS;
            // 同一次稳定输入只保留一个启动等待截止，普通 Poll 不得推迟它。
            if sampled_at < self.startup_due {
                self.next_poll = self.next_poll.min(self.startup_due);
            }
        }
        Ok(accepted)
    }

    fn refill(&mut self) -> Result<bool, CaptureError> {
        self.pending.extend(self.source.events()?);
        if self.pending.len() > MAX_STEPS {
            return Err(CaptureError::EvidenceUnavailable);
        }
        if self
            .pending
            .iter()
            .any(|event| event.tid != self.source.tid())
        {
            return Err(CaptureError::ScopeUnverified);
        }
        let (ended, ambiguous) = batch_lifecycle(
            &self.pending,
            self.window.map(|window| window.hwnd()),
            |hwnd| self.source.is_proven_auxiliary(hwnd),
        );
        self.evidence_gap |= ambiguous;
        Ok(ended)
    }

    fn unverified_lifecycle(&mut self) -> End {
        // 同线程同槽 ABA 无法从快照身份中分离，不能保留可能错代的前缀。
        self.steps.clear();
        self.evidence_gap = true;
        End::LifecycleUnverified
    }

    fn time_limit(&mut self) -> End {
        // 异步钩子的空队列不证明目标线程的末批通知已经全部送达。
        self.evidence_gap = true;
        End::TimeLimit
    }

    fn on_event(&mut self, event: Event, stop: &impl Fn() -> bool) -> Result<bool, CaptureError> {
        use Action::*;
        if let Some(identity) = self.window {
            if event.hwnd == identity.hwnd() {
                // 同槽重建或槽位已失效时不能把旧事件归给当前窗口。
                if matches!(event.action, Create | Destroy) {
                    return Ok(false);
                }
                return self.push(event.action, Some(event.tick), identity, stop);
            }
        }
        if matches!(event.action, Destroy) {
            return Ok(false);
        }
        if self.source.is_proven_auxiliary(event.hwnd) {
            return Ok(true);
        }
        if self.window.is_some() || !matches!(event.action, Create) {
            return Ok(false);
        }
        let identity = self.source.verify(event.hwnd)?;
        self.window = Some(identity);
        self.push(Create, Some(event.tick), identity, stop)
    }

    fn push(
        &mut self,
        action: Action,
        event_tick: Option<u32>,
        identity: WindowIdentity,
        stop: &impl Fn() -> bool,
    ) -> Result<bool, CaptureError> {
        use CaptureError::*;
        if self.steps.len() >= MAX_STEPS {
            return Err(EvidenceUnavailable);
        }
        let mut sample = self.source.sample(identity)?;
        sample.input_ms = relative_input(self.started, self.input);
        let now = self.source.now();
        if self.takeover(stop) {
            return Ok(true);
        }
        if self.refill()? {
            return Ok(false);
        }
        let overlaps = self
            .pending
            .iter()
            .any(|event| event.hwnd == identity.hwnd());
        self.evidence_gap |= overlaps || (matches!(action, Action::Create) && sample.visible);
        self.evidence_gap |= matches!(action, Action::Show) && !sample.visible
            || matches!(action, Action::Hide) && sample.visible;
        if matches!(action, Action::Poll) {
            self.evidence_gap |= self
                .steps
                .last()
                .and_then(|step| step.sample)
                .is_some_and(|previous| previous.visible != sample.visible);
        }
        if self.takeover(stop) {
            return Ok(true);
        }
        if self.source.now() >= self.deadline {
            self.evidence_gap = true;
            return Ok(true);
        }
        let at_ms = u32::try_from(now - self.started).map_err(|_| EvidenceUnavailable)?;
        if at_ms > MAX_MS {
            return Err(EvidenceUnavailable);
        }
        let event_ms = event_tick
            .map(|tick| {
                at_ms
                    .checked_sub((now as u32).wrapping_sub(tick))
                    .ok_or(EvidenceUnavailable)
            })
            .transpose()?;
        self.steps.push(Step {
            action,
            at_ms,
            event_ms,
            generation: 1,
            sample: Some(sample),
        });
        Ok(true)
    }
}

pub(super) fn input_changed(baseline: u32, current: Option<u32>) -> bool {
    current != Some(baseline)
}

fn relative_input(started: u64, input: u32) -> Option<i32> {
    let age = i32::try_from((started as u32).wrapping_sub(input)).ok()?;
    // 超过产品静默阈值的精确时距不会影响本段判断，保留类别所需的边界值。
    Some(-age.min(ObservationConfig::default().typing_idle_ms as i32))
}

pub(super) fn batch_lifecycle(
    events: &VecDeque<Event>,
    bound: Option<HWND>,
    is_proven_auxiliary: impl Fn(HWND) -> bool,
) -> (bool, bool) {
    let mut created = HashSet::new();
    for event in events
        .iter()
        .filter(|event| matches!(event.action, Action::Create))
    {
        // 不能用当前辅助角色为同一槽的两次创建背书。
        if !created.insert(event.hwnd.0) {
            return (true, true);
        }
    }
    let mut visibility = HashSet::new();
    let mut ambiguous = false;
    for event in events {
        let seen_here = created.contains(&event.hwnd.0);
        let bound_here = bound == Some(event.hwnd);
        match event.action {
            // 同批旧事件的实例已经无法核实。
            Action::Destroy if bound_here || seen_here => return (true, true),
            Action::Create if bound_here => return (true, true),
            Action::Show | Action::Hide
                if bound_here || (seen_here && !is_proven_auxiliary(event.hwnd)) =>
            {
                // 多次通知后才取得快照，无法证明每个通知瞬间的可见状态。
                ambiguous |= seen_here || !visibility.insert(event.hwnd.0);
            }
            _ => {}
        }
    }
    (false, ambiguous)
}
