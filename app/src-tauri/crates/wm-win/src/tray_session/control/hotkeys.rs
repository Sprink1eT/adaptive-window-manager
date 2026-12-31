//! 仅发布原生端实际启用的快捷键。修订号独立于自动适配和编组，防止旧草稿覆盖新设置。
use super::{mpsc, Action, Arc, AtomicBool, Reader, Route};
use crate::smart_tray::keys::{self, Profile};

#[derive(Clone, Copy, Default)]
pub(super) struct Snapshot {
    active: Option<Profile>,
    revision: u32,
    problem: Option<&'static str>,
    legacy_blocked: bool,
}

impl Reader {
    pub fn hotkeys(&self) -> Option<(Option<[String; 3]>, u32)> {
        if self.mode() == "unavailable" {
            return None;
        }
        let current = self.route.hotkeys()?;
        if current.legacy_blocked {
            return None;
        }
        Some((current.active.map(keys::names), current.revision))
    }

    pub fn hotkeys_v2(&self) -> serde_json::Value {
        use serde_json::json;
        let snapshot = self
            .route
            .hotkeys()
            .filter(|_| self.mode() != "unavailable");
        let Some(current) = snapshot else {
            return json!({"active":null,"revision":null,"problem":"unavailable"});
        };
        if let Some(p) = current.active {
            let [trial, add, undo] = p.offline_names();
            let trial = if p.trial.is_none() {
                json!({"disabled":true})
            } else {
                json!(trial)
            };
            return json!({"active":[trial,add,undo],"revision":current.revision,"problem":null});
        }
        match current.problem {
            Some(error @ ("invalid" | "rejected" | "failed")) => {
                json!({"active":null,"revision":current.revision,"problem":error})
            }
            Some("restart_required") => {
                json!({"active":null,"revision":null,"problem":"restart_required"})
            }
            _ => json!({"active":null,"revision":null,"problem":"unavailable"}),
        }
    }

    pub fn request_hotkeys_v2(
        &self,
        trial: Option<&str>,
        add: &str,
        undo: &str,
        revision: u32,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        let bindings = keys::parse_slots(trial, add, undo).map_err(|_| "invalid")?;
        self.request(live, |_| Some(Action::Hotkeys { bindings, revision }))
    }

    pub fn request_hotkeys(
        &self,
        input: [&str; 3],
        revision: u32,
        live: Arc<AtomicBool>,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        if self
            .route
            .hotkeys()
            .is_none_or(|s| s.legacy_blocked || s.revision != revision)
        {
            return Err("conflict");
        }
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

    pub(crate) fn publish_hotkeys(
        &self,
        active: Option<Profile>,
        problem: Option<&'static str>,
        saved_disabled: bool,
    ) -> bool {
        let legacy_blocked = saved_disabled
            || active.is_some_and(|p| p.trial.is_none())
            || matches!(
                problem,
                Some("restart_required" | "invalid" | "failed" | "unavailable")
            );
        let Ok(mut route) = self.0.lock() else {
            return false;
        };
        let Some(binding) = route.as_mut() else {
            return false;
        };
        let Some(prev) = binding.hotkeys else {
            return false;
        };
        if prev.revision != 0
            && prev.active == active
            && prev.problem == problem
            && prev.legacy_blocked == legacy_blocked
        {
            return false;
        }
        binding.hotkeys = prev.revision.checked_add(1).map(|revision| Snapshot {
            active,
            revision,
            problem,
            legacy_blocked,
        });
        true
    }

    pub(crate) fn hotkey_change(
        &self,
        bindings: Profile,
        revision: u32,
    ) -> Result<bool, &'static str> {
        let current = self.hotkeys().ok_or("unavailable")?;
        if current.problem == Some("restart_required") {
            return Err("restart_required");
        }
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
        assert!(route.publish_hotkeys(None, Some("rejected"), false));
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
        assert!(route.publish_hotkeys(Some(other), None, false));
        pending.finish(route.hotkey_change(bindings, revision).unwrap_err());
        assert_eq!(reply.recv().unwrap(), "conflict");
        assert_eq!(route.hotkey_change(other, 2), Ok(false));
        assert!(!route.publish_hotkeys(Some(other), None, false));
        assert_eq!(reader.hotkeys(), Some((Some(keys::names(other)), 2)));
        assert_eq!(reader.mode(), "paused");
        route.disconnect();
        assert_eq!(reader.hotkeys(), None);
    }

    #[test]
    fn unverified_or_saved_disabled_config_never_repaired_by_legacy_write() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Paused), false);
        let live = Arc::new(AtomicBool::new(true));
        for (i, problem) in ["failed", "invalid", "rejected"].into_iter().enumerate() {
            let revision = i as u32 + 1;
            assert!(route.publish_hotkeys(None, Some(problem), problem == "rejected"));
            assert_eq!(
                reader.hotkeys_v2(),
                serde_json::json!({"active":null,"revision":revision,"problem":problem})
            );
            assert!(reader.hotkeys().is_none());
            assert_eq!(
                reader
                    .request_hotkeys(keys::PRESETS[0], revision, live.clone())
                    .unwrap_err(),
                "conflict"
            );
            let keys = keys::parse_slots(None, "Ctrl+Alt+8", "Ctrl+Alt+9").unwrap();
            assert_eq!(route.hotkey_change(keys, revision), Ok(true));
        }
    }

    #[test]
    fn disabled_and_incomplete_cleanup_are_not_three_key_drafts() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        publisher.publish(Some(Mode::Paused), false);
        let live = Arc::new(AtomicBool::new(true));
        let keys = keys::parse_slots(None, "Ctrl+Alt+8", "Ctrl+Alt+9").unwrap();
        assert!(route.publish_hotkeys(Some(keys), None, true));
        let disabled = reader.hotkeys_v2();
        assert_eq!(disabled["active"][0], serde_json::json!({"disabled": true}));
        assert_eq!(reader.hotkeys(), None);
        assert_eq!(
            reader
                .request_hotkeys(keys::PRESETS[0], 1, live.clone())
                .unwrap_err(),
            "conflict"
        );
        assert!(!route.publish_hotkeys(Some(keys), None, true));
        let reply = reader
            .request_hotkeys_v2(None, "Ctrl+Alt+8", "Ctrl+Alt+9", 1, live.clone())
            .unwrap();
        let request = route.take().unwrap();
        assert_eq!(route.hotkey_change(keys, 1), Ok(false));
        request.finish("settled");
        assert_eq!(reply.recv().unwrap(), "settled");
        assert!(route.publish_hotkeys(None, Some("rejected"), true));
        assert_eq!(reader.hotkeys(), None);
        assert_eq!(reader.hotkeys_v2()["revision"], 2);
        assert!(route.publish_hotkeys(None, Some("restart_required"), true));
        assert_eq!(
            reader.hotkeys_v2(),
            serde_json::json!({"active":null,"revision":null,"problem":"restart_required"})
        );
        assert_eq!(route.hotkey_change(keys, 3), Err("restart_required"));
        assert_eq!(reader.mode(), "paused");
    }
}
