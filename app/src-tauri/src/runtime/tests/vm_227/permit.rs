use std::sync::{Condvar, Mutex};
use std::time::Instant;

use crate::runtime::production::{AcceptanceGuard, AcceptanceWrite};
use wm_win::window_observation::{ObservationEvent, ObservedWindow};
use wm_win::window_snapshot::WindowIdentity;

use super::target::{Control, Owned};
use super::WAIT;

#[path = "../../../../examples/auto_fit_check/hosted_permit.rs"]
mod hosted_permit;
use hosted_permit::{Operation, Permit};

struct Candidate {
    target: Owned,
    control: Control,
    app_key: String,
    deadline: Instant,
    permit: Permit<ObservedWindow>,
}

#[derive(Default)]
struct State {
    candidate: Option<Candidate>,
    late_observation_only: Option<Owned>,
    late_admitted: u32,
    calls: (u32, u32, u32),
}

#[derive(Default)]
pub(super) struct Gate {
    state: Mutex<State>,
    change: Condvar,
}

impl Gate {
    pub(super) fn stage(&self, target: Owned, control: Control, app_key: String) {
        assert!(target.still_owned() && control.valid() && !app_key.is_empty());
        let mut state = self.state.lock().unwrap();
        assert!(state.candidate.is_none());
        state.candidate = Some(Candidate {
            target,
            control,
            app_key,
            deadline: Instant::now() + WAIT,
            permit: Permit::default(),
        });
    }

    pub(super) fn approve(&self, window: ObservedWindow, operation: AcceptanceWrite) {
        let mut state = self.state.lock().unwrap();
        let candidate = state.candidate.as_mut().expect("bound window");
        assert!(candidate.target.still_owned() && candidate.control.valid());
        assert!(candidate.permit.approve(window, operation_of(operation)));
        self.change.notify_all();
    }

    pub(super) fn counts(&self) -> (u32, u32, u32) {
        self.state.lock().unwrap().calls
    }

    pub(super) fn allow_late_observation_only(&self, target: Owned) {
        let mut state = self.state.lock().unwrap();
        assert!(target.still_owned());
        assert!(state.late_observation_only.replace(target).is_none());
    }

    pub(super) fn late_admitted(&self) -> u32 {
        self.state.lock().unwrap().late_admitted
    }

    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        assert!(state.candidate.take().is_some_and(|c| c.permit.healthy()));
        self.change.notify_all();
    }
}

fn operation_of(operation: AcceptanceWrite) -> Operation {
    match operation {
        AcceptanceWrite::Fit => Operation::Fit,
        AcceptanceWrite::Undo => Operation::Undo,
    }
}

impl AcceptanceGuard for Gate {
    fn admit(&self, event: &ObservationEvent) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        // 让退出后到达的真实观察进入生产准入，但不给这扇窗位置调用许可。
        if let ObservationEvent::NewWindowAppeared { identity, .. } = event {
            if state
                .late_observation_only
                .is_some_and(|late| late.identity == *identity && late.still_owned())
            {
                state.late_admitted += 1;
                return true;
            }
        }
        let Some(candidate) = state.candidate.as_mut() else {
            return false;
        };
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                ..
            } => {
                let bound = candidate.target.identity == *identity
                    && candidate.target.still_owned()
                    && window.generation > 0
                    && app_key
                        .as_ref()
                        .is_some_and(|key| key.as_str() == candidate.app_key);
                candidate.permit.observe(*window, bound)
            }
            ObservationEvent::WindowDestroyed { window } => {
                candidate.permit.destroy(*window);
                self.change.notify_all();
                false
            }
            _ => false,
        }
    }

    fn before_position_attempt(
        &self,
        operation: AcceptanceWrite,
        identity: &WindowIdentity,
    ) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        state.calls.0 += 1;
        let requested = operation_of(operation);
        loop {
            let Some(candidate) = state.candidate.as_mut() else {
                return false;
            };
            let timely = Instant::now() < candidate.deadline;
            let owned = *identity == candidate.target.identity && candidate.target.still_owned();
            let controlled = candidate.control.valid();
            if candidate.permit.awaiting(requested) && timely && owned && controlled {
                let remaining = candidate.deadline.saturating_duration_since(Instant::now());
                let Ok((next, _)) = self.change.wait_timeout(state, remaining) else {
                    return false;
                };
                state = next;
                continue;
            }
            // 在实际位置系统调用前同时复核身份、桌面控制与单次许可。
            if !candidate.permit.consume(
                requested,
                owned && candidate.target.still_owned(),
                controlled && candidate.control.valid(),
                Instant::now() < candidate.deadline,
            ) {
                return false;
            }
            match operation {
                AcceptanceWrite::Fit => state.calls.1 += 1,
                AcceptanceWrite::Undo => state.calls.2 += 1,
            }
            return true;
        }
    }
}

pub(super) struct DenyWrites;

impl AcceptanceGuard for DenyWrites {
    fn admit(&self, _: &ObservationEvent) -> bool {
        false
    }

    fn before_position_attempt(&self, _: AcceptanceWrite, _: &WindowIdentity) -> bool {
        false
    }
}
