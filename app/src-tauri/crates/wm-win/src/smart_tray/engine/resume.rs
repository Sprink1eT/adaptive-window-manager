use super::{Consent, Controller, Message, State};

impl Controller {
    pub fn bindings_changed(&self, failed: bool) {
        self.send(Message::BindingsChanged(failed));
    }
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
        if let Self::Manage(request, choice) = self {
            return request.action.changes_scope() || choice.is_some();
        }
        matches!(
            self,
            Self::Pause
                | Self::Stop
                | Self::BindingsChanged(_)
                | Self::All(_)
                | Self::ApplyRule(..)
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
        self.memory.ready()?;
        if self.scope.approved || self.layouts.iter().any(|r| r.enabled) {
            self.start()?;
        }
        // 初始化观察器可能阻塞。此时收到的暂停、撤回或退出仍优先。
        if consent.current() {
            self.restore_grant(|_| {
                consent
                    .current()
                    .then_some(())
                    .ok_or("恢复确认已失效，仍保持暂停。")
            })?;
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
        |c| c.bindings_changed(false),
        |c| c.bindings_changed(true),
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

// 同步的是已处理指令的序号，不伪造状态变化，不清空最近结果。
fn dispatch_scope<T>(message: Message, run: impl FnOnce(Message) -> (T, u64)) -> (T, Option<u64>) {
    let sync = message.changes_scope();
    let (result, accepted) = run(message);
    (result, sync.then_some(accepted))
}

impl State {
    pub(super) fn dispatch_and_sync(&mut self, message: Message) -> Result<(), &'static str> {
        let (result, seen) = dispatch_scope(message, |m| (self.dispatch(m), self.accepted));
        if let Some(sequence) = seen {
            (self.notify)(super::Notice::ScopeSeen(sequence));
        }
        result
    }
}

#[test]
fn failed_scope_commands_and_exception_changes_acknowledge_their_sequence() {
    let mut scope = super::Scope::default();
    scope.approved = true;
    scope.refresh(false, 1);
    scope.judged(Some(("id", "test.exe")));
    let skip = scope.actions(&[], |_| true).pop().unwrap();
    for message in [
        Message::Confirm(true),
        Message::All(true),
        Message::Toggle("test".into(), false),
        Message::Exception(skip),
    ] {
        assert!(message.changes_scope());
        let (result, seen) = dispatch_scope(message, |msg| {
            assert!(msg.changes_scope());
            (Err::<(), _>("failed"), 7)
        });
        assert_eq!(result, Err("failed"));
        assert_eq!(seen, Some(7));
    }
}

impl State {
    // 使在途试调和恢复确认失效。正常保存不改变适配范围，也不触碰撤销回执。
    pub(super) fn bindings_changed(&mut self, failed: bool) -> Result<(), &'static str> {
        if failed {
            self.hotkey_failure = true;
            // 仅保留这一刻的核对回执，后续撤权仍会按原规则销毁。
            let ticket = std::mem::take(&mut self.recent);
            let paused = self.pause_all();
            self.recent = ticket;
            paused?;
        } else {
            self.report(false);
        }
        Ok(())
    }
}
