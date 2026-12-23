#[cfg(windows)]
use super::{LaunchMode, StorePort};
use super::{Mutex, ProductionRuntime};

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    #[cfg_attr(not(windows), allow(dead_code))]
    Starting,
    #[cfg_attr(not(windows), allow(dead_code))]
    Ready,
    #[cfg_attr(not(windows), allow(dead_code))]
    Conflict,
    #[default]
    Unavailable,
}

#[derive(Default)]
pub(super) struct Service {
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    status: Mutex<Availability>,
}

impl Service {
    pub(super) fn join(&self) {
        let handle = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    #[cfg(windows)]
    fn set(&self, status: Availability) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }
}

impl ProductionRuntime {
    pub fn group_availability(&self) -> Availability {
        *self
            .inner
            .groups
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    // Called only by the normal tray watcher, never by observation fixtures.
    pub(crate) fn start_groups(&self) {
        #[cfg(windows)]
        {
            use wm_win::selection::native::{run_groups, Error};
            let service = &self.inner.groups;
            let mut slot = service.worker.lock().unwrap_or_else(|e| e.into_inner());
            if self.inner.mode != LaunchMode::Normal || self.shutting_down() || slot.is_some() {
                return;
            }
            let Ok(apps) = self.inner.store.get_local_only_apps() else {
                return;
            };
            let runtime = self.clone();
            service.set(Availability::Starting);
            *slot = std::thread::Builder::new()
                .name("window-groups".into())
                .spawn(move || {
                    let service = &runtime.inner.groups;
                    let result = run_groups(
                        &apps,
                        || service.set(Availability::Ready),
                        || runtime.shutting_down(),
                    );
                    service.set(match result {
                        Err(Error::Rejected(wm_core::selection::Notice::PartialKeys)) => {
                            Availability::Conflict
                        }
                        _ => Availability::Unavailable,
                    });
                    if result.is_err() {
                        crate::append_log("group service unavailable");
                    }
                })
                .ok();
            if slot.is_none() {
                service.set(Availability::Unavailable);
            }
        }
    }
}
