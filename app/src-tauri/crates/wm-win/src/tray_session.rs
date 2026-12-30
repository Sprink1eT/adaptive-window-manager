//! 每个引擎会话一对端点。只共享策略、编组、已生效快捷键和匿名结论，不保留应用、窗口或原生文案。
use std::sync::{Arc, Mutex};

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) mod control;
pub use control::exceptions::ExceptionActions;
use control::Route;
mod assessment;
#[cfg(any(windows, test))]
pub(crate) use assessment::Summary;
pub use assessment::{AutomaticOutcome, LastAutomatic, RecentAutomatic, UnchangedReason};

// 只用引擎已回报的状态。授权成功与某一扇窗口已经调整是两件事。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) enum Mode {
    Manual,
    Global,
    Listed,
    Paused,
    Disabled,
}

impl Mode {
    #[cfg(any(windows, test))]
    pub fn from_state(active: bool, all: bool, enabled: bool, empty: bool) -> Self {
        if !active && (all || !empty) {
            Self::Paused
        } else if all {
            Self::Global
        } else if enabled {
            Self::Listed
        } else if empty {
            Self::Manual
        } else {
            Self::Disabled
        }
    }
}

#[derive(Clone)]
pub struct Reader {
    mode: SharedPolicy,
    route: Route,
    busy: Arc<std::sync::atomic::AtomicBool>,
    latest: assessment::Latest,
}

type SharedPolicy = Arc<Mutex<Option<(Mode, bool)>>>;

pub(crate) type Invalidate = Arc<dyn Fn() + Send + Sync>;

pub struct Publisher {
    pub(crate) route: Route,
    mode: SharedPolicy,
    pub(crate) invalidate: Invalidate,
    latest: assessment::Latest,
}

pub fn channel(invalidate: impl Fn() + Send + Sync + 'static) -> (Reader, Publisher) {
    let mode = Arc::new(Mutex::new(None));
    let route = Route::default();
    let latest = assessment::Latest::default();
    (
        Reader {
            mode: mode.clone(),
            route: route.clone(),
            busy: Arc::default(),
            latest: latest.clone(),
        },
        Publisher {
            route,
            mode,
            invalidate: Arc::new(invalidate),
            latest,
        },
    )
}

impl Reader {
    pub fn mode(&self) -> &'static str {
        self.policy().0
    }

    pub fn policy(&self) -> (&'static str, &'static str) {
        Self::labels(self.mode.lock().ok().and_then(|v| *v))
    }

    fn labels(policy: Option<(Mode, bool)>) -> (&'static str, &'static str) {
        let Some((mode, remembered)) = policy else {
            return ("unavailable", "unknown");
        };
        let memory = match (mode, remembered) {
            (_, false) => "off",
            (Mode::Global, true) => "active",
            (Mode::Paused, true) => "paused",
            _ => return ("unavailable", "unknown"),
        };
        let text = match mode {
            Mode::Manual => "manual",
            Mode::Global => "global",
            Mode::Listed => "listed",
            Mode::Disabled => "disabled",
            Mode::Paused => "paused",
        };
        (text, memory)
    }
}

impl Publisher {
    pub(crate) fn publish(&self, next: Option<Mode>, reset: bool) {
        self.publish_policy(next.map(|mode| (mode, false)), reset);
    }
    pub(crate) fn publish_policy(&self, next: Option<(Mode, bool)>, reset: bool) {
        if next.is_none() {
            self.route.disconnect();
        }
        let changed = {
            let mut value = self.mode.lock().unwrap_or_else(|e| e.into_inner());
            let changed = std::mem::replace(&mut *value, next) != next;
            if changed || reset {
                self.capture(None);
            }
            changed
        };
        if changed || reset {
            self.invalidate_state();
        }
    }

    pub(crate) fn invalidate_state(&self) {
        (self.invalidate)();
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.publish(None, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn memory_and_mode_are_one_snapshot_including_disconnect() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../ui/src/ipc/fixtures/smart-tray-memory-v1.json"
        ))
        .unwrap();
        let (reader, publisher) = channel(|| {});
        for case in fixture["read"]["cases"].as_array().unwrap() {
            let expected = &case["response"];
            let mode = match expected["mode"].as_str().unwrap() {
                "manual" => Some(Mode::Manual),
                "listed" => Some(Mode::Listed),
                "disabled" => Some(Mode::Disabled),
                "global" => Some(Mode::Global),
                "paused" => Some(Mode::Paused),
                "unavailable" => None,
                _ => unreachable!(),
            };
            publisher.publish_policy(mode.map(|m| (m, expected["memory"] != "off")), false);
            let (actual, memory) = reader.policy();
            assert_eq!(
                serde_json::json!({"mode":actual,"memory":memory}),
                *expected
            );
        }
        publisher.publish_policy(Some((Mode::Listed, true)), true);
        assert_eq!(reader.policy(), ("unavailable", "unknown"));
    }

    #[test]
    fn session_matches_shared_cases_and_invalidates_after_publish() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../ui/src/ipc/fixtures/smart-tray-state-v1.json"
        ))
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let (reader, publisher) = channel(move || tx.send(()).unwrap());
        let (other, _other_publisher) = channel(|| {});
        for case in fixture["cases"].as_array().unwrap() {
            let source = &case["source"];
            let before = reader.mode();
            if !source.is_null() {
                let rows = source["rows"].as_array().unwrap();
                let mode = Mode::from_state(
                    source["active"].as_bool().unwrap(),
                    source["all"].as_bool().unwrap(),
                    rows.iter().any(|v| v == true),
                    rows.is_empty(),
                );
                publisher.publish(Some(mode), false);
            }
            assert_eq!(case["response"]["mode"], reader.mode());
            assert_eq!(rx.try_recv().is_ok(), before != reader.mode());
            assert_eq!(other.mode(), "unavailable");
        }
        publisher.publish(Some(Mode::Disabled), true);
        assert!(rx.try_recv().is_ok());
        drop(publisher);
        assert_eq!(reader.mode(), "unavailable");
        assert!(rx.try_recv().is_ok());
        assert!(rx.try_recv().is_err());
    }
}
