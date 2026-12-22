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
    #[cfg(windows)]
    feedback: Mutex<Option<layout::Tracking>>,
    #[cfg(windows)]
    report: Mutex<wm_core::layout::feedback::FeedbackReport>,
}

impl Service {
    #[cfg(windows)]
    pub(super) fn end_tracking(&self) {
        self.feedback
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
    #[cfg(windows)]
    pub(super) fn clear_feedback(&self) {
        self.end_tracking();
        *self.report.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
    }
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
                        Some(&runtime),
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

#[cfg(windows)]
mod layout {
    use super::*;
    use crate::runtime::demo_actions::WindowBackend;
    use wm_core::auto_fit_policy::{WindowId, WindowInstance};
    use wm_core::layout::Size;
    use wm_win::arrange::{apply, ArrangePreview};
    use wm_win::selection::native::LayoutRuntime;
    use wm_win::window_restore::{WindowRestoreLogEntry, WindowRestoreLogger};
    use wm_win::window_snapshot::{WindowIdentity, WindowSnapshot};
    use wm_win::window_write::{WindowWriteLogEntry, WindowWriteLogger};

    pub(in crate::runtime) struct Tracking {
        group: u64,
        since: u64,
        members: Vec<(WindowInstance, WindowIdentity)>,
        feedback: wm_core::layout::feedback::LayoutFeedback<'static>,
    }

    impl Service {
        pub(in crate::runtime) fn observe_layout_change(
            &self,
            identity: WindowIdentity,
            rect: Option<wm_core::frame_geometry::Rect>,
            source: wm_core::auto_fit_policy::GeometrySource,
        ) {
            use wm_core::auto_fit_policy::GeometrySource;
            if !matches!(
                source,
                GeometrySource::Programmatic | GeometrySource::Unknown
            ) {
                return;
            }
            let mut slot = self.feedback.lock().unwrap_or_else(|e| e.into_inner());
            let Some(t) = slot.as_mut() else { return };
            let Some((id, _)) = t.members.iter().find(|(_, other)| *other == identity) else {
                return;
            };
            // 排布本身的延迟回声与基线相同，不会打断手调统计。
            if let Some(rect) = rect {
                t.feedback.observe_geometry(id.window_id, rect, source);
            } else {
                *slot = None;
            }
        }
    }

    impl ProductionRuntime {
        /// 仅供本地复核，按最近一次明确选择覆盖，不返回身份、窗口几何或应用名。
        pub fn last_layout_report(&self) -> wm_core::layout::feedback::FeedbackReport {
            *self
                .inner
                .groups
                .report
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        }
        pub(in crate::runtime) fn expire_layout_tracking(&self) {
            let now = self.inner.windows.tick_ms();
            let mut slot = self
                .inner
                .groups
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if slot
                .as_ref()
                .is_some_and(|t| now.saturating_sub(t.since) >= 60_000)
            {
                *slot = None;
            }
        }

        pub(in crate::runtime) fn observe_layout_adjustment(
            &self,
            identity: WindowIdentity,
            started: u64,
            rect: wm_core::frame_geometry::Rect,
        ) {
            let latest = self.lock_undo().latest_group_id();
            let mut slot = self
                .inner
                .groups
                .feedback
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(tracking) = slot.as_mut() else {
                return;
            };
            if Some(tracking.group) != latest || started.saturating_sub(tracking.since) > 60_000 {
                *slot = None;
                return;
            }
            if started <= tracking.since {
                return;
            }
            if let Some((id, _)) = tracking
                .members
                .iter()
                .find(|(_, other)| *other == identity)
            {
                if tracking.feedback.observe_geometry(
                    id.window_id,
                    rect,
                    wm_core::auto_fit_policy::GeometrySource::ManualCompleted,
                ) {
                    *self
                        .inner
                        .groups
                        .report
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = tracking.feedback.report();
                }
            }
        }
    }

    struct Guard<'a>(&'a ProductionRuntime, &'a dyn Fn() -> bool);
    impl WindowWriteLogger for Guard<'_> {
        fn before_position_attempt(&self, _: &WindowIdentity) -> bool {
            (self.1)()
        }
        fn record_window_write(&self, e: &WindowWriteLogEntry) {
            self.0.inner.logger.log(&format!(
                "arrange write id={} result={}",
                e.window_log_id,
                e.outcome.reason_code()
            ));
        }
    }
    impl WindowRestoreLogger for Guard<'_> {
        fn record_window_restore(&self, e: &WindowRestoreLogEntry) {
            self.0.inner.logger.log(&format!(
                "arrange restore id={} result={}",
                e.window_log_id,
                e.outcome.reason_code()
            ));
        }
    }

    impl LayoutRuntime for ProductionRuntime {
        fn preferred_size(&self, snapshot: &WindowSnapshot) -> Option<Size> {
            if !self.auto_fit_switch().0 {
                return None;
            }
            let app =
                wm_win::window_observation::layout_app_id(snapshot, &self.local_only_apps()?)?;
            let monitor = wm_win::window_actions::snapshot_monitor_info(snapshot).ok()?;
            self.preferred_layout_size(app, &monitor)
        }
        fn local_only_apps(&self) -> Option<Vec<String>> {
            self.inner.store.get_local_only_apps().ok()
        }
        fn confirm(
            &self,
            plan: &ArrangePreview,
            index: usize,
            selected: &[(WindowInstance, WindowIdentity)],
            stacks: &[&[WindowId]],
            stable: &dyn Fn() -> bool,
        ) -> &'static str {
            let Some(apps) = self.local_only_apps() else {
                return "无法核实保护设置，已取消";
            };
            let Ok(_serial) = self.inner.auto_fit.lifecycle.try_lock() else {
                return "窗口操作忙，请稍后重试";
            };
            if !stable() {
                return "窗口已变化，已取消";
            }
            let mut feedback = plan.feedback();
            feedback.record_selection(index);
            self.inner.groups.end_tracking();
            *self
                .inner
                .groups
                .report
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = feedback.report();
            let mut pending = None;
            let mut marks = vec![];
            let guard = Guard(self, stable);
            let result = apply(
                plan,
                index,
                selected,
                stacks,
                &apps,
                |snapshots| {
                    {
                        let mut undo = self.lock_undo();
                        let Ok(token) = undo.begin() else {
                            return false;
                        };
                        for snapshot in snapshots {
                            if undo.record(&token, snapshot.identity, *snapshot).is_err() {
                                let _ = undo.finish_batch(&token, &[], true);
                                return false;
                            }
                        }
                        pending = Some(token);
                    }
                    for snapshot in snapshots {
                        let start = self.inner.windows.tick_ms();
                        let marked = self
                            .inner
                            .windows
                            .mark_programmatic_identity(&snapshot.identity);
                        marks.push((snapshot.identity, start, marked));
                    }
                    stable()
                },
                &guard,
                &guard,
            );
            for (identity, start, marked) in marks {
                self.finish_write_protection(&identity, start, marked);
            }
            if let Some(token) = pending {
                let affected = result
                    .as_ref()
                    .map_or(&[][..], |out| out.affected.as_slice());
                let mut undo = self.lock_undo();
                if undo.finish_batch(&token, affected, true).is_err() {
                    return "无法完成撤销记录";
                }
                let state = undo.undo_state();
                let latest = undo.latest_group_id();
                drop(undo);
                let tracking = result.as_ref().ok().and_then(|out| {
                    if out.failed.is_some()
                        || affected.is_empty()
                        || !self.uses_desktop_placement()
                        || !self.auto_fit_switch().0
                        || !feedback.confirm_applied(&out.readback)
                    {
                        return None;
                    }
                    Some(Tracking {
                        group: latest?,
                        since: self.inner.windows.tick_ms(),
                        members: selected.to_vec(),
                        feedback: feedback.into_tracking()?,
                    })
                });
                *self
                    .inner
                    .groups
                    .feedback
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = tracking;
                drop(_serial);
                self.emit_undo_state(&state);
            }
            match result {
                Err(_) => "无法核实排布条件，未移动窗口",
                Ok(out) if out.failed.is_some() && !out.affected.is_empty() => {
                    "部分恢复失败，请在适窗中撤销"
                }
                Ok(out) if out.failed.is_some() => "排布未完成，已恢复原位",
                Ok(out) if out.affected.is_empty() => "窗口已在目标位置",
                Ok(_) => "已排布，可在适窗中撤销",
            }
        }
    }
}
