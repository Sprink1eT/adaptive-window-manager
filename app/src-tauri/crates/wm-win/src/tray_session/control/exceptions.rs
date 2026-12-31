//! 只传操作类别。名称、身份和可选项目始终留在原生侧。
use super::{mpsc, Action, Arc, AtomicBool, Mode, Reader, Reply, Request};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    any(windows, test),
    derive(serde::Serialize),
    serde(rename_all = "snake_case")
)]
enum Options {
    Add,
    Restore,
    Both,
    None,
    Inactive,
    #[default]
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(any(windows, test), derive(serde::Serialize))]
pub struct ExceptionActions {
    temporary: Options,
    persistent: Options,
}

impl ExceptionActions {
    pub(crate) fn summarize(
        temporary: Option<impl Iterator<Item = bool>>,
        persistent: Option<impl Iterator<Item = bool>>,
    ) -> Self {
        fn options(actions: impl Iterator<Item = bool>) -> Options {
            let (mut add, mut restore) = (false, false);
            for undo in actions {
                add |= !undo;
                restore |= undo;
            }
            match (add, restore) {
                (true, true) => Options::Both,
                (true, false) => Options::Add,
                (false, true) => Options::Restore,
                _ => Options::None,
            }
        }
        let temporary = temporary.map_or(Options::Inactive, options);
        let persistent = persistent.map_or(Options::Unavailable, options);
        if temporary == Options::Inactive && matches!(persistent, Options::Add | Options::Both) {
            return Self::default();
        }
        Self {
            temporary,
            persistent,
        }
    }
}

impl Reader {
    pub fn request_exclusions(
        &self,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |_| Some(Action::Exclusions))
    }

    pub fn request_exceptions(
        &self,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |mode| {
            (mode == Mode::Global).then_some(Action::Exceptions)
        })
    }

    pub fn request_exception_actions(
        &self,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<ExceptionActions>, &'static str> {
        self.submit(live, |_| Some(Action::ExceptionActions), Reply::Actions)
    }
}

impl Request {
    pub(crate) fn finish_actions(self, value: ExceptionActions) {
        if let Reply::Actions(reply) = self.release() {
            let _ = reply.send(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_session::{channel, Mode};
    use std::sync::atomic::Ordering;

    #[test]
    fn read_does_not_hold_a_control_slot_or_release_a_newer_action() {
        let (reader, publisher) = channel(|| {});
        let live = Arc::new(AtomicBool::new(true));
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Global), false);
        let queued = reader.request_exception_actions(live.clone()).unwrap();
        let pause = reader.request_pause(true, live.clone()).unwrap();
        assert!(queued.recv().is_err());
        let action = route.take().unwrap();
        assert_eq!(action.action, Action::Pause);
        action.finish("settled");
        assert_eq!(pause.recv().unwrap(), "settled");

        let result = reader.request_exception_actions(live.clone()).unwrap();
        let reading = route.take().unwrap();
        assert_eq!(reading.action, Action::ExceptionActions);
        assert!(!reading.action.changes_scope());
        assert!(reader.request_exception_actions(live.clone()).is_err());
        let revoke = reader.request_global(false, live.clone()).unwrap();
        reading.finish_actions(ExceptionActions::default());
        assert_eq!(result.recv().unwrap(), ExceptionActions::default());
        assert!(reader.request_pause(true, live.clone()).is_err());
        route.take().unwrap().finish("settled");
        assert_eq!(revoke.recv().unwrap(), "settled");

        let stale = reader.request_exception_actions(live.clone()).unwrap();
        live.store(false, Ordering::Release);
        let request = route.take().unwrap();
        assert!(request.valid(0, Mode::Global, false).is_err());
        request.finish("unavailable");
        assert!(stale.recv().is_err());
        assert!(reader.request_exception_actions(live).is_err());
    }
}
