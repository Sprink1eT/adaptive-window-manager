//! 观察线程只投递复核提示的失效线索，不改撤销、试调样本或授权。
use super::{rules, AtomicU64, Message, NewWindow, Ordering, Sender, State};
use crate::window_observation::{
    ObservationEvent, ObservationSink, ObservationSkipReason, ObservedWindow,
};
use wm_core::auto_fit_policy::{DisplayState, GeometrySource, NewWindowOrigin};

pub(super) struct Sink {
    pub tx: Sender<Message>,
    pub withdrawn: AtomicU64,
}

impl ObservationSink for Sink {
    fn on_observation(&self, event: &ObservationEvent) {
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key: Some(key),
                display_state: DisplayState::Normal,
                origin: NewWindowOrigin::NewlyAppeared,
                rect: Some(rect),
                work_area: Some(area),
                appeared_at_ms,
                observed_at_ms,
                ..
            } => {
                self.withdrawn.store(0, Ordering::Relaxed);
                let _ = self.tx.send(Message::New(NewWindow {
                    window: *window,
                    identity: *identity,
                    key: key.as_str().to_owned(),
                    frame: rules::coords(*rect),
                    area: rules::coords(*area),
                    appeared: *appeared_at_ms,
                    observed: *observed_at_ms,
                }));
            }
            ObservationEvent::ManualMoveSizeEnded { window, .. } => {
                let _ = self.tx.send(Message::Touched(*window));
            }
            ObservationEvent::WindowDestroyed { window } => {
                let _ = self.tx.send(Message::Gone(*window));
            }
            _ => {
                if let Some(check) = Check::next(event, &self.withdrawn) {
                    let _ = self.tx.send(Message::CheckHint(check));
                }
            }
        }
    }
}

pub(super) struct Check {
    window: ObservedWindow,
    echo: Option<([i32; 4], [i32; 4])>,
}

impl Check {
    fn next(event: &ObservationEvent, withdrawn: &AtomicU64) -> Option<Self> {
        use ObservationSkipReason::{DuplicateEvent, ExistingAtStartup, ReshownExistingWindow};
        let window = match event {
            // 保护期只能提示可能是自写。回到工作线程按同一实例的写后快照核对。
            ObservationEvent::GeometryChanged {
                window,
                source:
                    GeometrySource::Programmatic | GeometrySource::AutoFit | GeometrySource::UndoRestore,
                display_state: DisplayState::Normal,
                rect: Some(rect),
                work_area: Some(area),
            } => {
                return Some(Self {
                    window: *window,
                    echo: Some((rules::coords(*rect), rules::coords(*area))),
                })
            }
            ObservationEvent::GeometryChanged { window, .. } => window,
            ObservationEvent::Skipped {
                window: Some(window),
                reason,
            } if !matches!(
                reason,
                DuplicateEvent | ExistingAtStartup | ReshownExistingWindow
            ) =>
            {
                window
            }
            _ => return None,
        };
        // 连续拖动不逐帧排队。新窗入队前清零，最终仍用包含代次与令牌的完整引用查找。
        let id = window.window_id.raw();
        (withdrawn.swap(id, Ordering::Relaxed) != id).then_some(Self {
            window: *window,
            echo: None,
        })
    }

    fn matches(&self, frame: [i32; 4], area: [i32; 4]) -> bool {
        self.echo == Some((frame, area))
    }
}

impl State {
    pub(super) fn check_hint(&self, check: Check) {
        let Some(row) = self.undo.get(&check.window) else {
            return;
        };
        if !row
            .applied
            .as_ref()
            .is_some_and(|a| check.matches(a.layout.frame, a.layout.area))
        {
            super::Opening::withdraw_hint(&row.opening);
        }
    }
}

#[cfg(test)]
pub(crate) fn withdrawn_for_test(
    event: &ObservationEvent,
    frame: [i32; 4],
    area: [i32; 4],
) -> Option<ObservedWindow> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sink = Sink {
        tx,
        withdrawn: AtomicU64::new(0),
    };
    sink.on_observation(event);
    match rx.try_recv().ok()? {
        Message::CheckHint(check) if !check.matches(frame, area) => Some(check.window),
        _ => None,
    }
}
