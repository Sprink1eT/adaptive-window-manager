use super::*;
use crate::window_restore::RestoreFailureReason;
use crate::window_snapshot::{WindowFrame, WindowPlacement, WindowState};
use std::cell::{Cell, RefCell};

const CURRENT: Rect = Rect {
    x: 0,
    y: 0,
    width: 320,
    height: 240,
};

#[derive(Default)]
struct Fake {
    events: RefCell<Vec<(char, WindowIdentity)>>,
    partial: Cell<Option<WindowIdentity>>,
    unknown: Cell<bool>,
    restore_failure: Cell<Option<WindowIdentity>>,
    other_screen: Cell<Option<WindowIdentity>>,
    stale: Cell<Option<WindowIdentity>>,
    saved: Cell<bool>,
    minimum: Cell<Option<Size>>,
}

fn selection(raw: u64) -> Selection {
    (
        WindowInstance {
            window_id: WindowId::new(raw).unwrap(),
            generation: 1,
        },
        WindowIdentity::for_test(raw as usize, 2, 3, 4),
    )
}

impl Desktop for Fake {
    fn snapshot(&self, (_, identity): Selection) -> Result<(WindowSnapshot, Rect), ArrangeError> {
        let stale = i32::from(self.stale.get() == Some(identity));
        Ok((
            WindowSnapshot {
                identity,
                placement: WindowPlacement {
                    flags: 0,
                    show_cmd: 1,
                    min_pos: [0; 2],
                    max_pos: [0; 2],
                    normal_rect: [stale, 0, 320, 240],
                },
                state: WindowState::Normal,
                frame: WindowFrame::Minimized {
                    raw_outer_edges: [0; 4],
                },
            },
            CURRENT,
        ))
    }

    fn monitor(&self, snapshot: &WindowSnapshot) -> Result<MonitorInfo, ArrangeError> {
        Ok(MonitorInfo {
            monitor_key: if self.other_screen.get() == Some(snapshot.identity) {
                "other"
            } else {
                "monitor"
            }
            .into(),
            dpi: Some(96),
            work_area: Rect {
                width: 800,
                height: 600,
                ..CURRENT
            },
        })
    }

    fn minimum(&self, _: &WindowSnapshot, _: &MonitorInfo) -> Option<Size> {
        self.minimum.get()
    }

    fn write(&self, snapshot: &WindowSnapshot, actual: Rect) -> WriteOutcome {
        assert!(self.saved.get());
        let identity = snapshot.identity;
        self.events.borrow_mut().push(('w', identity));
        if self.unknown.get() {
            return WriteOutcome::FailedAfterChange {
                stage: crate::window_write::FailedStage::AfterWrite,
                reason: crate::window_write::WriteRejectReason::UnverifiedFramePair,
                actual: None,
            };
        }
        if self.partial.get() == Some(identity) {
            WriteOutcome::Partial { actual }
        } else {
            WriteOutcome::Succeeded {
                actual,
                changed: true,
            }
        }
    }

    fn restore(&self, snapshot: &WindowSnapshot, _: Rect) -> RestoreOutcome {
        let identity = snapshot.identity;
        self.events.borrow_mut().push(('r', identity));
        if self.restore_failure.get() == Some(identity) {
            RestoreOutcome::Failed {
                reason: RestoreFailureReason::StateMismatch,
            }
        } else {
            RestoreOutcome::Succeeded {
                actual_state: WindowState::Normal,
                actual_visible: Some(CURRENT),
            }
        }
    }
}

#[test]
fn partial_rolls_back_in_reverse_and_leaves_only_failed_restores_for_undo() {
    let desktop = Fake::default();
    let selected = [selection(1), selection(2), selection(3)];
    let [(_, first), (_, second), (_, third)] = selected;
    let preview = collect(&desktop, &selected, &[], |_| None).unwrap();
    assert!(desktop.events.borrow().is_empty());
    desktop.partial.set(Some(second));
    desktop.restore_failure.set(Some(first));
    let out = execute(&desktop, &preview, 0, |saved| {
        assert_eq!(
            saved.iter().map(|item| item.identity).collect::<Vec<_>>(),
            [first, second, third]
        );
        desktop.saved.set(true);
        true
    })
    .unwrap();
    assert!(matches!(
        out.failed,
        Some(ArrangeError::Write {
            outcome: WriteOutcome::Partial { .. },
            ..
        })
    ));
    assert_eq!(out.affected, [first]);
    assert_eq!(
        *desktop.events.borrow(),
        [('w', first), ('w', second), ('r', second), ('r', first)]
    );
}

#[test]
fn changed_geometry_or_failed_save_never_starts_writing() {
    let desktop = Fake::default();
    let selected = [selection(1), selection(2)];
    let preview = collect(&desktop, &selected, &[], |_| None).unwrap();
    desktop.stale.set(Some(selected[1].1));
    assert_eq!(
        execute(&desktop, &preview, 0, |_| panic!("stale preview")).unwrap_err(),
        ArrangeError::StalePreview
    );
    desktop.stale.set(None);
    assert_eq!(
        execute(&desktop, &preview, 0, |_| false).unwrap_err(),
        ArrangeError::SaveFailed
    );
    assert!(desktop.events.borrow().is_empty());
}

#[test]
fn changed_minimum_invalidates_the_preview_before_save() {
    let desktop = Fake::default();
    desktop.minimum.set(Some(Size {
        width: 200,
        height: 200,
    }));
    let selected = [selection(1), selection(2)];
    let preview = collect(&desktop, &selected, &[], |_| None).unwrap();
    desktop.minimum.set(None);
    assert_eq!(
        execute(&desktop, &preview, 0, |_| panic!("stale minimum")).unwrap_err(),
        ArrangeError::StalePreview
    );
    assert!(desktop.events.borrow().is_empty());
}

#[test]
fn unknown_readback_keeps_undo_without_blind_rollback() {
    let desktop = Fake::default();
    let selected = [selection(1), selection(2)];
    let plan = collect(&desktop, &selected, &[], |_| None).unwrap();
    desktop.unknown.set(true);
    let out = execute(&desktop, &plan, 0, |_| {
        desktop.saved.set(true);
        true
    })
    .unwrap();
    assert!(out.failed.is_some());
    assert_eq!(out.affected, [selected[0].1]);
    assert_eq!(*desktop.events.borrow(), [('w', selected[0].1)]);
}

#[test]
fn second_window_changing_screen_rejects_whole_batch_before_save() {
    let desktop = Fake::default();
    let selected = [selection(1), selection(2)];
    let preview = collect(&desktop, &selected, &[], |_| None).unwrap();
    desktop.other_screen.set(Some(selected[1].1));
    assert_eq!(
        execute(&desktop, &preview, 0, |_| panic!("screen drift")).unwrap_err(),
        ArrangeError::StalePreview
    );
    assert!(matches!(
        collect(&desktop, &selected, &[], |_| None),
        Err(ArrangeError::StalePreview)
    ));
    assert!(desktop.events.borrow().is_empty());
}
