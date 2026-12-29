//! 原生面板与管理页共用这一份状态。只让原生 UI 线程推进修订号。
use super::{mpsc, Action, Arc, AtomicBool, Reader, Route};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupState {
    Off,
    Starting,
    On,
    Stopping,
    Conflict,
    Failed,
}

impl GroupState {
    fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Starting => "starting",
            Self::On => "on",
            Self::Stopping => "stopping",
            Self::Conflict => "conflict",
            Self::Failed => "failed",
        }
    }
}

impl Reader {
    pub fn groups(&self) -> Option<(&'static str, u32)> {
        if self.mode() == "unavailable" {
            return None;
        }
        self.route
            .group_snapshot()
            .map(|(state, rev)| (state.label(), rev))
    }

    pub fn request_groups(
        &self,
        enabled: bool,
        revision: u32,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |_| Some(Action::Groups { enabled, revision }))
    }
}

impl Route {
    fn group_snapshot(&self) -> Option<(GroupState, u32)> {
        self.0.lock().ok()?.as_ref()?.groups
    }

    pub(crate) fn publish_group(&self, state: GroupState) -> bool {
        let Ok(mut route) = self.0.lock() else {
            return false;
        };
        let Some(binding) = route.as_mut() else {
            return false;
        };
        let Some((previous, revision)) = binding.groups else {
            return false;
        };
        if state == previous {
            return false;
        }
        // 耗尽后保持不可用，不能让旧关闭请求对新会话生效。
        binding.groups = revision.checked_add(1).map(|next| (state, next));
        true
    }

    pub(crate) fn group_change(&self, enabled: bool, revision: u32) -> Result<bool, &'static str> {
        let (state, current) = self.group_snapshot().ok_or("unavailable")?;
        if current != revision || matches!(state, GroupState::Starting | GroupState::Stopping) {
            return Err("conflict");
        }
        Ok(enabled != (state == GroupState::On))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_session::{channel, Mode};
    use std::sync::atomic::AtomicU64;

    #[test]
    fn only_current_targets_can_start_or_stop_the_single_native_service() {
        use GroupState::*;
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::new(AtomicU64::new(0)), || true);
        assert_eq!(reader.groups(), None);
        publisher.publish(Some(Mode::Paused), false);
        let active = Arc::new(AtomicBool::new(true));
        let reply = reader.request_groups(false, 3, active.clone()).unwrap();
        assert_eq!(reader.request_pause(false, active).unwrap_err(), "conflict");
        for (revision, state) in (1..).zip([Off, Starting, On, Stopping, Off, Starting, On]) {
            route.publish_group(state);
            assert!(!route.publish_group(state));
            assert_eq!(reader.groups(), Some((state.label(), revision)));
            let expected = match state {
                Starting | Stopping => Err("conflict"),
                _ => Ok(state != On),
            };
            assert_eq!(route.group_change(true, revision), expected);
            assert_eq!(route.group_change(false, revision), expected.map(|v| !v));
        }
        let req = route.take().unwrap();
        let Action::Groups { enabled, revision } = req.action else {
            panic!()
        };
        req.finish(route.group_change(enabled, revision).unwrap_err());
        assert_eq!(reply.recv().unwrap(), "conflict");
        assert_eq!(reader.groups(), Some(("on", 7)));
        for state in [Failed, Conflict] {
            route.publish_group(state);
            assert_eq!(
                route.group_change(true, reader.groups().unwrap().1),
                Ok(true)
            );
        }
        assert_eq!(reader.mode(), "paused");
        route.disconnect();
        assert_eq!(reader.groups(), None);
    }
}
