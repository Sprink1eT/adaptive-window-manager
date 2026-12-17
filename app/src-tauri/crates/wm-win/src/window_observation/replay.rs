#![doc = "仅供 #247 本机验收。生产运行时不接线。"]

mod capture;
mod fixture;
#[cfg(test)]
mod tests;

pub use capture::{record, CaptureError, CaptureTarget};

use serde::{Deserialize, Serialize};
use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_CREATE;

use super::{ObservationConfig, ObservationCore, ObservationEvent, WinEventKind};
use fixture::{ReplayApi, SLOT};

const MAX_MS: u32 = 120_000;
const MAX_STEPS: usize = 4096;
const MIN_INPUT_MS: i32 = -(MAX_MS as i32);
// 回放保持 32 位 tick 差与相等关系，并避开 CREATE 的零值哨兵。
const CLOCK_ORIGIN: u64 = 1 << 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    TimeLimit,
    UserTakeover,
    LifecycleUnverified,
    Synthetic,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    version: u8,
    end: End,
    evidence_gap: bool,
    steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Create,
    Show,
    Hide,
    Destroy,
    Poll,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    action: Action,
    at_ms: u32,
    event_ms: Option<u32>,
    generation: u32,
    sample: Option<Sample>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    role: Role,
    state: State,
    visible: bool,
    cloaked: bool,
    focused: bool,
    caret: bool,
    moving: bool,
    input_ms: Option<i32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Independent,
    Auxiliary,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Normal,
    Minimized,
    Maximized,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
    pub step: usize,
    pub generation: u32,
    pub reason: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReplayResult {
    pub end: End,
    pub decisions: Vec<Decision>,
    pub evidence_complete: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidTrace;

impl Trace {
    /// 写入器由验收调用方提供。序列化字段没有窗口标识、进程标识、路径或几何。
    pub fn write_json(&self, writer: impl std::io::Write) -> serde_json::Result<()> {
        serde_json::to_writer(writer, self)
    }

    /// 回放入口只接受调用方读入的有限本机数据。
    pub fn read_json(bytes: &[u8]) -> Result<Self, InvalidTrace> {
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(InvalidTrace);
        }
        serde_json::from_slice(bytes).map_err(|_| InvalidTrace)
    }

    pub fn replay(&self) -> Result<ReplayResult, InvalidTrace> {
        if self.version != 1 || self.steps.len() > MAX_STEPS {
            return Err(InvalidTrace);
        }
        let mut core = ObservationCore::new(ObservationConfig::default(), ReplayApi::default());
        core.seed_baseline();
        let mut result = ReplayResult {
            end: self.end,
            decisions: Vec::new(),
            evidence_complete: !self.evidence_gap
                && !self.steps.is_empty()
                // 超时无法证明末批通知已送达，即使旧轨迹没有标记缺证。
                && matches!(self.end, End::Synthetic),
        };
        let mut timeline = Timeline::default();
        for (index, step) in self.steps.iter().enumerate() {
            timeline.accept(step, &mut result.evidence_complete)?;
            core.api.load(step);
            let events = run_step(&mut core, step);
            let pending = core.tracked_cloned(SLOT).is_some_and(|tracked| {
                tracked.hidden_create_at.is_some() || tracked.launch_wait.is_some()
            });
            for event in events {
                let (window, reason) = match event {
                    ObservationEvent::NewWindowAppeared { window, .. }
                    | ObservationEvent::WindowDestroyed { window } => {
                        (Some(window), event.kind_code())
                    }
                    ObservationEvent::Skipped { window, reason } => (window, reason.reason_code()),
                    _ => return Err(InvalidTrace),
                };
                if window.is_some_and(|window| window.generation != u64::from(step.generation)) {
                    return Err(InvalidTrace);
                }
                timeline.decided |= !pending
                    && !matches!(
                        reason,
                        "window_destroyed" | "duplicate_event" | "reshown_existing_window"
                    );
                result.decisions.push(Decision {
                    step: index,
                    generation: step.generation,
                    reason,
                });
            }
        }
        result.evidence_complete &= !core.timer_needed && timeline.decided;
        Ok(result)
    }
}

#[derive(Default)]
struct Timeline {
    last_ms: u32,
    last_input_ms: Option<i32>,
    generation: u32,
    active: bool,
    decided: bool,
}

impl Timeline {
    fn accept(&mut self, step: &Step, complete: &mut bool) -> Result<(), InvalidTrace> {
        if step.at_ms < self.last_ms
            || step.at_ms > MAX_MS
            || step.generation == 0
            || step.event_ms.is_some_and(|stamp| stamp > step.at_ms)
            || step.sample.is_some_and(|s| {
                s.input_ms
                    .is_some_and(|t| i64::from(t) > i64::from(step.at_ms))
            })
        {
            return Err(InvalidTrace);
        }
        self.last_ms = step.at_ms;
        if let Some(input) = step.sample.and_then(|sample| sample.input_ms) {
            if input < MIN_INPUT_MS || self.last_input_ms.is_some_and(|last| input < last) {
                return Err(InvalidTrace);
            }
            self.last_input_ms = Some(input);
        }
        match step.action {
            Action::Create | Action::Show if !self.active => {
                if self.generation.checked_add(1) != Some(step.generation) {
                    return Err(InvalidTrace);
                }
                self.generation = step.generation;
                self.active = true;
                self.decided = false;
                *complete &= matches!(step.action, Action::Create);
            }
            _ if !self.active || self.generation != step.generation => return Err(InvalidTrace),
            Action::Create => return Err(InvalidTrace),
            Action::Destroy => {
                *complete &= self.decided;
                self.active = false;
            }
            _ => {}
        }
        if matches!(step.action, Action::Destroy) != step.sample.is_none() {
            return Err(InvalidTrace);
        }
        *complete &= !matches!(step.action, Action::Create) || step.event_ms.is_some();
        *complete &= step.sample.is_none_or(|sample| sample.input_ms.is_some());
        Ok(())
    }
}

fn run_step(core: &mut ObservationCore<ReplayApi>, step: &Step) -> Vec<ObservationEvent> {
    match step.action {
        Action::Create => core.timed_event(
            EVENT_OBJECT_CREATE,
            SLOT,
            0,
            0,
            step.event_ms.map_or(0, |stamp| CLOCK_ORIGIN as u32 + stamp),
        ),
        Action::Show => core.handle_win_event(WinEventKind::Shown, SLOT),
        Action::Hide => core.handle_win_event(WinEventKind::Hidden, SLOT),
        Action::Destroy => core.handle_win_event(WinEventKind::Destroyed, SLOT),
        Action::Poll => core.poll_launches(),
    }
}
