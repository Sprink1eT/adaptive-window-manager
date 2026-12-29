//! 仅发布原生端实际启用的快捷键。修订号独立于自动适配和编组，防止旧草稿覆盖新设置。
use super::{mpsc, Action, Arc, AtomicBool, Reader, Route};
use crate::smart_tray::keys::{self, Profile};

#[derive(Clone, Copy, Default)]
pub(super) struct Snapshot {
    active: Option<Profile>,
    revision: u32,
}

impl Reader {
    pub fn hotkeys(&self) -> Option<(Option<[String; 3]>, u32)> {
        if self.mode() == "unavailable" {
            return None;
        }
        let current = self.route.hotkeys()?;
        Some((current.active.map(keys::names), current.revision))
    }

    pub fn request_hotkeys(
        &self,
        input: [&str; 3],
        revision: u32,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        let bindings = keys::parse(input).map_err(|_| "invalid")?;
        self.request(live, |_| Some(Action::Hotkeys { bindings, revision }))
    }
}

impl Route {
    fn hotkeys(&self) -> Option<Snapshot> {
        self.0
            .lock()
            .ok()?
            .as_ref()?
            .hotkeys
            .filter(|s| s.revision != 0)
    }

    pub(crate) fn publish_hotkeys(&self, active: Option<Profile>) -> bool {
        let Ok(mut route) = self.0.lock() else {
            return false;
        };
        let Some(binding) = route.as_mut() else {
            return false;
        };
        let Some(prev) = binding.hotkeys else {
            return false;
        };
        if prev.revision != 0 && prev.active == active {
            return false;
        }
        binding.hotkeys = prev
            .revision
            .checked_add(1)
            .map(|revision| Snapshot { active, revision });
        true
    }

    pub(crate) fn hotkey_change(
        &self,
        bindings: Profile,
        revision: u32,
    ) -> Result<bool, &'static str> {
        let current = self.hotkeys().ok_or("unavailable")?;
        if current.revision != revision {
            return Err("conflict");
        }
        Ok(current.active != Some(bindings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_session::{channel, Mode};

    #[test]
    fn active_bindings_are_independent_of_pause_and_an_old_draft_cannot_overwrite_them() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Paused), false);
        let live = Arc::new(AtomicBool::new(true));
        assert_eq!(reader.hotkeys(), None);
        assert!(route.publish_hotkeys(None));
        assert_eq!(reader.hotkeys(), Some((None, 1)));
        assert_eq!(
            reader
                .request_hotkeys(["Ctrl+Alt+A", "Alt+Ctrl+A", "Ctrl+Alt+C"], 1, live.clone())
                .unwrap_err(),
            "invalid"
        );
        let reply = reader
            .request_hotkeys(keys::PRESETS[0], 1, live.clone())
            .unwrap();
        assert_eq!(reader.request_pause(false, live).unwrap_err(), "conflict");
        let pending = route.take().unwrap();
        let Action::Hotkeys { bindings, revision } = pending.action else {
            panic!()
        };
        assert_eq!(route.hotkey_change(bindings, revision), Ok(true));
        let other = keys::parse(keys::PRESETS[1]).unwrap();
        assert!(route.publish_hotkeys(Some(other)));
        pending.finish(route.hotkey_change(bindings, revision).unwrap_err());
        assert_eq!(reply.recv().unwrap(), "conflict");
        assert_eq!(route.hotkey_change(other, 2), Ok(false));
        assert!(!route.publish_hotkeys(Some(other)));
        assert_eq!(reader.hotkeys(), Some((Some(keys::names(other)), 2)));
        assert_eq!(reader.mode(), "paused");
        route.disconnect();
        assert_eq!(reader.hotkeys(), None);
    }
}
