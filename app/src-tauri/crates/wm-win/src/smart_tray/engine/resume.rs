use super::{Consent, Controller, Message, State};

impl Controller {
    pub fn pause(&self) {
        self.send(Message::Pause);
    }
    pub fn consent(&self, shown: u64) -> Consent {
        self.changes.for_display(shown)
    }
    pub fn resume(&self, consent: Consent) {
        self.send(Message::Resume(consent));
    }
    pub fn sync_scope(&self) {
        let _ = self.tx.send(Message::SyncScope);
    }
}

impl Message {
    pub(super) fn changes_scope(&self) -> bool {
        if let Self::Manage(request) = self {
            return request.action == crate::tray_session::control::Action::Pause;
        }
        matches!(
            self,
            Self::Pause
                | Self::Stop
                | Self::All(_)
                | Self::Toggle(..)
                | Self::Forget(_)
                | Self::Confirm(true)
                | Self::Exception(_)
        )
    }
}

impl State {
    pub(super) fn resume(&mut self, consent: Consent) -> Result<(), &'static str> {
        if !self.paused || self.pending.is_some() || !consent.current() {
            self.report(false);
            return Ok(());
        }
        if self.scope.approved || self.layouts.iter().any(|r| r.enabled) {
            self.start()?;
        }
        // 初始化观察器可能阻塞。此时收到的暂停、撤回或退出仍优先。
        if consent.current() {
            self.paused = false;
            self.refresh();
        } else {
            self.report(false);
        }
        Ok(())
    }
}

#[test]
fn queued_resume_survives_unrelated_work_but_not_new_authority_or_stop() {
    for change in [
        Controller::pause as fn(&Controller),
        |c| c.all(false),
        |c| c.all(true),
        |c| c.toggle("app".into(), false),
        Controller::stop,
    ] {
        let (tx, rx) = std::sync::mpsc::channel();
        let controller = Controller {
            changes: Default::default(),
            generation: Default::default(),
            tx,
        };
        controller.resume(controller.consent(0));
        controller.undo(0);
        controller.options(true, true);
        let Message::Resume(consent) = rx.try_recv().unwrap() else {
            panic!("恢复指令应在队首");
        };
        assert!(consent.current());
        let displayed = controller.generation();
        change(&controller);
        assert!(!consent.current());
        assert!(!controller.consent(displayed).current());
    }
}
