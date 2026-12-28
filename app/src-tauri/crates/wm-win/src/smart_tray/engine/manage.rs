use super::{Arc, AtomicU64, Controller, Message, Ordering, State};
use crate::tray_session::{
    control::{Action, Request},
    Mode,
};

impl Controller {
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn counter(&self) -> Arc<AtomicU64> {
        self.generation.clone()
    }

    pub fn manage(&self, mut request: Request) {
        if request.action == Action::Check {
            let _ = self.tx.send(Message::Manage(request));
        } else {
            request.generation = request.generation.wrapping_add(1);
            self.send(Message::Manage(request));
        }
    }
}

impl State {
    fn check(&self, request: &Request) -> Result<(), &'static str> {
        let mode = Mode::from_state(
            !self.paused,
            self.scope.approved,
            self.layouts.iter().any(|r| r.enabled),
            self.layouts.is_empty(),
        );
        request.valid(
            self.generation.load(Ordering::Acquire),
            mode,
            self.pending.is_some()
                || self.accepted != request.generation
                || !request.scope_matches(self.scope.approved),
        )
    }

    pub(super) fn manage(&mut self, request: Request) -> Result<(), &'static str> {
        // 空操作不占代次，不清理回执。其余消息与 Controller::send 一一对应。
        if request.action != Action::Check {
            self.accepted = self.accepted.wrapping_add(1);
        }
        let outcome = self.apply_management(&request);
        request.finish(outcome.err().unwrap_or("settled"));
        Ok(())
    }

    fn apply_management(&mut self, request: &Request) -> Result<(), &'static str> {
        self.check(request)?;
        match request.action {
            Action::Check => return Ok(()),
            Action::Pause => {
                self.trials.clear();
                self.paused = true;
            }
            Action::Resume => {
                if self.scope.approved || self.layouts.iter().any(|r| r.enabled) {
                    self.start().map_err(|_| "unavailable")?;
                }
                self.check(request)?;
                self.paused = false;
            }
        }
        // refresh 同步发布新模式后才允许上层应答。
        self.refresh();
        Ok(())
    }
}
