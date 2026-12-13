use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use wm_core::elevation::{IntegrityLevel, ProcessPrivilege};

const HANDLE: HWND = HWND(std::ptr::without_provenance_mut(1));

fn identity() -> WindowIdentity {
    WindowIdentity::for_test(1, 10, 20, 1234)
}

fn other_identity() -> WindowIdentity {
    WindowIdentity::for_test(2, 10, 20, 1234)
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn margins(left: i32, top: i32, right: i32, bottom: i32) -> FrameMargins {
    FrameMargins {
        left,
        top,
        right,
        bottom,
    }
}

/// 按状态拼出一份 fake 快照；正常边距用 74 的换算得到外框。
fn snap(state: WindowState, visible: Rect, margins: FrameMargins) -> WindowSnapshot {
    let frame = if state == WindowState::Minimized {
        WindowFrame::Minimized {
            raw_outer_edges: [-32000, -32000, -31840, -31972],
        }
    } else {
        WindowFrame::Current(FrameBounds {
            outer: outer_for_visible(visible, margins).unwrap(),
            visible,
            source: crate::window_snapshot::FrameSource::Dwm,
            margins,
        })
    };
    WindowSnapshot {
        identity: identity(),
        placement: crate::window_snapshot::WindowPlacement {
            flags: 0,
            show_cmd: 0,
            min_pos: [-1, -1],
            max_pos: [-1, -1],
            normal_rect: [100, 100, 1300, 900],
        },
        state,
        frame,
    }
}

#[derive(Default)]
struct Fake {
    verify_results: RefCell<VecDeque<Result<(), SnapshotError>>>,
    snapshots: RefCell<VecDeque<Result<WindowSnapshot, SnapshotError>>>,
    visible: RefCell<VecDeque<bool>>,
    cloaked: RefCell<VecDeque<bool>>,
    restores: RefCell<VecDeque<Result<(), PlatformFailure>>>,
    set_results: RefCell<VecDeque<Result<(), PlatformFailure>>>,
    elevation_results: RefCell<VecDeque<ElevationCheck>>,
    set_outers: RefCell<Vec<Rect>>,
    calls: RefCell<Vec<&'static str>>,
}

impl Fake {
    fn with_snapshots(snapshots: Vec<Result<WindowSnapshot, SnapshotError>>) -> Self {
        let fake = Self::default();
        fake.snapshots.replace(snapshots.into_iter().collect());
        fake
    }

    fn call_index(&self, name: &str) -> Option<usize> {
        self.calls.borrow().iter().position(|call| *call == name)
    }
}

impl WriteApi for Fake {
    fn verify_identity(&self, _: HWND, _: &WindowIdentity) -> Result<(), SnapshotError> {
        self.calls.borrow_mut().push("verify");
        self.verify_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn read_snapshot(&self, _: HWND) -> Result<WindowSnapshot, SnapshotError> {
        self.calls.borrow_mut().push("snapshot");
        self.snapshots
            .borrow_mut()
            .pop_front()
            .expect("fake 快照队列已用完")
    }

    fn is_visible(&self, _: HWND) -> bool {
        self.calls.borrow_mut().push("visible");
        self.visible.borrow_mut().pop_front().unwrap_or(true)
    }

    fn is_cloaked(&self, _: HWND) -> bool {
        self.calls.borrow_mut().push("cloaked");
        self.cloaked.borrow_mut().pop_front().unwrap_or(false)
    }

    fn show_restore(&self, _: HWND) -> Result<(), PlatformFailure> {
        self.calls.borrow_mut().push("restore");
        self.restores.borrow_mut().pop_front().unwrap_or(Ok(()))
    }

    fn check_elevation(&self, _: &WindowIdentity) -> ElevationCheck {
        self.calls.borrow_mut().push("elevation");
        self.elevation_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(ElevationCheck::Writable)
    }

    fn set_window_pos(&self, _: HWND, outer: Rect) -> Result<(), PlatformFailure> {
        self.calls.borrow_mut().push("set");
        self.set_outers.borrow_mut().push(outer);
        self.set_results.borrow_mut().pop_front().unwrap_or(Ok(()))
    }
}

struct CollectLogger(RefCell<Vec<WindowWriteLogEntry>>);

impl WindowWriteLogger for CollectLogger {
    fn record_window_write(&self, entry: &WindowWriteLogEntry) {
        self.0.borrow_mut().push(*entry);
    }
}

/// 跑一次写入并断言日志恰好一条，返回结果与日志供各用例细查。
fn write(fake: &Fake, target: Rect) -> (WriteOutcome, WindowWriteLogEntry) {
    let logger = CollectLogger(RefCell::default());
    let outcome = write_with_api(fake, HANDLE, &identity(), target, &logger);
    let entries = logger.0.borrow();
    assert_eq!(entries.len(), 1, "每次写入必须恰记一条日志");
    let entry = entries[0];
    assert_eq!(entry.window_log_id, identity().anonymous_log_id());
    assert_eq!(entry.target, target);
    assert_eq!(entry.actual, outcome.actual());
    assert_eq!(entry.outcome, outcome);
    (outcome, entry)
}

#[test]
fn 匿名标识_稳定且区分窗口() {
    assert_eq!(identity().anonymous_log_id(), identity().anonymous_log_id());
    assert_ne!(
        identity().anonymous_log_id(),
        other_identity().anonymous_log_id()
    );
    assert_ne!(
        identity().anonymous_log_id(),
        WindowIdentity::for_test(1, 11, 20, 1234).anonymous_log_id()
    );
}

#[test]
fn 无效目标_不碰平台() {
    let fake = Fake::default();
    let (outcome, entry) = write(&fake, rect(0, 0, 0, 600));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(GeometryError::InvalidSize)
        }
    );
    assert_eq!(entry.outcome.reason_code(), "invalid_target");
    assert!(!outcome.counts_as_affected());
    assert!(fake.calls.borrow().is_empty());

    let fake = Fake::default();
    let (outcome, _) = write(&fake, rect(i32::MAX, 0, 1, 600));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(GeometryError::Overflow)
        }
    );
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn 身份不符与窗口已关闭_拒绝且不写() {
    let fake = Fake::default();
    fake.verify_results
        .replace([Err(SnapshotError::IdentityMismatch)].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::IdentityMismatch
        }
    );
    assert_eq!(entry.outcome.reason_code(), "identity_mismatch");
    assert!(fake.set_outers.borrow().is_empty());

    let fake = Fake::default();
    fake.verify_results
        .replace([Err(SnapshotError::WindowGone)].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::WindowGone
        }
    );
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 快照身份与令牌不符_拒绝且不写() {
    let mut foreign = snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    );
    foreign.identity = other_identity();
    let fake = Fake::with_snapshots(vec![Ok(foreign)]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::IdentityMismatch
        }
    );
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 隐藏窗口_跳过且不写() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.visible.replace([false].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Hidden,
            actual: Some(rect(100, 100, 1200, 800))
        }
    );
    assert_eq!(entry.outcome.reason_code(), "hidden");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("restore"), None);
}

#[test]
fn cloaked窗口_跳过且不写() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.cloaked.replace([true].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Cloaked,
            actual: Some(rect(100, 100, 1200, 800))
        }
    );
    assert_eq!(entry.outcome.reason_code(), "cloaked");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("restore"), None);
}

#[test]
fn 普通态直接写_外框按边距补偿() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, entry) = write(&fake, target);
    assert_eq!(outcome, WriteOutcome::Succeeded { actual: target });
    assert_eq!(entry.outcome.reason_code(), "succeeded");
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707)]
    );
}

#[test]
fn 已在容差内_无操作成功不写() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(201, 149, 1001, 699),
        margins(7, 0, 7, 7),
    ))]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Succeeded {
            actual: rect(201, 149, 1001, 699)
        }
    );
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 最大化先还原再按还原态边距写() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(outcome, WriteOutcome::Succeeded { actual: target });
    assert!(fake.call_index("restore").unwrap() < fake.call_index("set").unwrap());
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707)]
    );
}

#[test]
fn 最小化先还原再写() {
    let target = rect(120, 80, 1000, 600);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Minimized,
            rect(0, 0, 10, 10),
            margins(0, 0, 0, 0),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(outcome, WriteOutcome::Succeeded { actual: target });
    assert!(fake.call_index("restore").unwrap() < fake.call_index("set").unwrap());
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(113, 80, 1014, 607)]
    );
}

#[test]
fn 还原被拒与还原无效_都不设矩形() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Maximized,
        rect(0, 0, 2560, 1392),
        margins(8, 8, 8, 8),
    ))]);
    fake.restores.replace(
        [Err(PlatformFailure {
            api: "ShowWindow",
            last_error: 5,
        })]
        .into(),
    );
    let (outcome, entry) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::AccessDenied {
                api: "ShowWindow",
                last_error: 5
            }
        }
    );
    assert_eq!(entry.outcome.reason_code(), "access_denied");
    assert!(fake.set_outers.borrow().is_empty());

    // 两次还原后仍是最大化：已发起还原，窗口可能已改变，必须计受影响。
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::RestoreNotEffective,
            actual: Some(rect(0, 0, 2560, 1392))
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(
        fake.calls
            .borrow()
            .iter()
            .filter(|call| **call == "restore")
            .count(),
        2
    );
}

#[test]
fn 平台写失败_带错误码分拒绝类别() {
    let target = rect(200, 150, 1000, 700);
    for (last_error, expected) in [
        (
            5,
            WriteRejectReason::AccessDenied {
                api: "SetWindowPos",
                last_error: 5,
            },
        ),
        (
            1400,
            WriteRejectReason::ApiFailure {
                api: "SetWindowPos",
                last_error: 1400,
            },
        ),
    ] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        ))]);
        fake.set_results.replace(
            [Err(PlatformFailure {
                api: "SetWindowPos",
                last_error,
            })]
            .into(),
        );
        let (outcome, _) = write(&fake, target);
        assert_eq!(outcome, WriteOutcome::Rejected { reason: expected });
        assert_eq!(fake.set_outers.borrow().len(), 1);
    }
}

#[test]
fn 回读超差用新边距重试一次成功() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        // 首次后边距在目的屏变了：可见尺寸少了 6x3。
        Ok(snap(
            WindowState::Normal,
            rect(190, 150, 994, 697),
            margins(10, 0, 10, 10),
        )),
        Ok(snap(WindowState::Normal, target, margins(10, 0, 10, 10))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(outcome, WriteOutcome::Succeeded { actual: target });
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707), rect(190, 150, 1020, 710)]
    );
}

#[test]
fn 两次后仍超差_部分生效附实际矩形() {
    let clamped = rect(200, 150, 900, 650);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, clamped, margins(7, 0, 7, 7))),
        Ok(snap(WindowState::Normal, clamped, margins(7, 0, 7, 7))),
    ]);
    let (outcome, entry) = write(&fake, rect(200, 150, 500, 400));
    assert_eq!(outcome, WriteOutcome::Partial { actual: clamped });
    assert_eq!(entry.outcome.reason_code(), "partial");
    assert_eq!(fake.set_outers.borrow().len(), 2);
}

#[test]
fn 回读身份变化与读取失败_已改动后失败不采信() {
    let target = rect(200, 150, 1000, 700);
    let mut foreign = snap(WindowState::Normal, target, margins(7, 0, 7, 7));
    foreign.identity = other_identity();
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(foreign),
    ]);
    let (outcome, entry) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::IdentityMismatch,
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(entry.actual, None);

    let read_error = SnapshotError::ApiFailure {
        api: "GetWindowRect",
        hresult: -2147467259,
    };
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Err(read_error),
    ]);
    let (outcome, entry) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::ReadbackFailed(read_error),
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(entry.outcome.reason_code(), "readback_failed");
}

#[test]
fn 写后变最大化_已改动后失败且不再补写() {
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::StateChangedDuringWrite,
            actual: Some(rect(0, 0, 2560, 1392))
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 1);
}

#[test]
fn 边距使外框溢出_拒绝且不写() {
    let mut snapshot = snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    );
    let WindowFrame::Current(frame) = &mut snapshot.frame else {
        panic!("预期当前边框");
    };
    frame.margins.left = i32::MAX;
    let fake = Fake::with_snapshots(vec![Ok(snapshot)]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(GeometryError::Overflow)
        }
    );
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 最大化后最小化_两次还原后写成功() {
    // WPF_RESTORETOMAXIMIZED：第一次还原只回到最大化，第二次才回普通态。
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Minimized,
            rect(0, 0, 10, 10),
            margins(0, 0, 0, 0),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(WindowState::Normal, target, margins(7, 0, 7, 7))),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(outcome, WriteOutcome::Succeeded { actual: target });
    assert_eq!(
        fake.calls
            .borrow()
            .iter()
            .filter(|call| **call == "restore")
            .count(),
        2
    );
    assert_eq!(
        fake.set_outers.borrow().as_slice(),
        [rect(193, 150, 1014, 707)]
    );
}

#[test]
fn 还原后设矩形被拒_计受影响() {
    // P1-1 复现路径：已还原成功，随后 SetWindowPos 被拒，窗口停在普通态。
    let restored_visible = rect(100, 100, 1200, 800);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            restored_visible,
            margins(7, 0, 7, 7),
        )),
    ]);
    fake.set_results.replace(
        [Err(PlatformFailure {
            api: "SetWindowPos",
            last_error: 5,
        })]
        .into(),
    );
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::AccessDenied {
                api: "SetWindowPos",
                last_error: 5
            },
            actual: Some(restored_visible)
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 1);
}

#[test]
fn 还原后身份复核失败_计受影响且不写() {
    // 锁住 restore() 里的 verify：删掉它本用例会转绿为红。
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Maximized,
        rect(0, 0, 2560, 1392),
        margins(8, 8, 8, 8),
    ))]);
    fake.verify_results
        .replace([Ok(()), Err(SnapshotError::WindowGone)].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::WindowGone,
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("set"), None);
    assert!(fake.call_index("restore").is_some());
}

#[test]
fn 回读身份复核失败_计受影响() {
    // 锁住 readback_after_write() 里的 verify：含窗口缺失与身份不符两种。
    for error in [SnapshotError::WindowGone, SnapshotError::IdentityMismatch] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        ))]);
        fake.verify_results.replace([Ok(()), Err(error)].into());
        let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
        let expected_reason = match error {
            SnapshotError::WindowGone => WriteRejectReason::WindowGone,
            _ => WriteRejectReason::IdentityMismatch,
        };
        assert_eq!(
            outcome,
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterWrite,
                reason: expected_reason,
                actual: None
            }
        );
        assert!(outcome.counts_as_affected());
        assert_eq!(fake.set_outers.borrow().len(), 1);
    }
}

#[test]
fn 还原后不可见_计受影响且不写() {
    let restored_visible = rect(100, 100, 1200, 800);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(snap(
            WindowState::Normal,
            restored_visible,
            margins(7, 0, 7, 7),
        )),
    ]);
    // prepare 时可见、还原后重读时不可见。
    fake.visible.replace([true, false].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::RestoreNotEffective,
            actual: Some(restored_visible)
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 还原后边距溢出_计受影响且不写() {
    let restored_visible = rect(100, 100, 1200, 800);
    let mut restored = snap(WindowState::Normal, restored_visible, margins(7, 0, 7, 7));
    let WindowFrame::Current(frame) = &mut restored.frame else {
        panic!("预期当前边框");
    };
    frame.margins.left = i32::MAX;
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
        Ok(restored),
    ]);
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterRestore,
            reason: WriteRejectReason::InvalidTarget(GeometryError::Overflow),
            actual: Some(restored_visible)
        }
    );
    assert!(outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 重试设矩形失败_保留首次实际() {
    let first_actual = rect(190, 150, 994, 697);
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            first_actual,
            margins(10, 0, 10, 10),
        )),
    ]);
    fake.set_results.replace(
        [
            Ok(()),
            Err(PlatformFailure {
                api: "SetWindowPos",
                last_error: 5,
            }),
        ]
        .into(),
    );
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::AccessDenied {
                api: "SetWindowPos",
                last_error: 5
            },
            actual: Some(first_actual)
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 2);
}

#[test]
fn 重试后状态变化与回读失败_计受影响() {
    let target = rect(200, 150, 1000, 700);
    // 重试后变最大化。
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(190, 150, 994, 697),
            margins(10, 0, 10, 10),
        )),
        Ok(snap(
            WindowState::Maximized,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        )),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::StateChangedDuringWrite,
            actual: Some(rect(0, 0, 2560, 1392))
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 2);

    // 重试后回读失败。
    let read_error = SnapshotError::ApiFailure {
        api: "GetWindowRect",
        hresult: -2147467259,
    };
    let fake = Fake::with_snapshots(vec![
        Ok(snap(
            WindowState::Normal,
            rect(100, 100, 1200, 800),
            margins(7, 0, 7, 7),
        )),
        Ok(snap(
            WindowState::Normal,
            rect(190, 150, 994, 697),
            margins(10, 0, 10, 10),
        )),
        Err(read_error),
    ]);
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            reason: WriteRejectReason::ReadbackFailed(read_error),
            actual: None
        }
    );
    assert!(outcome.counts_as_affected());
    assert_eq!(fake.set_outers.borrow().len(), 2);
}

#[test]
fn dpi上下文错误_完全没动拒绝() {
    let fake = Fake::with_snapshots(vec![Err(SnapshotError::DpiContext)]);
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::Snapshot(SnapshotError::DpiContext)
        }
    );
    assert_eq!(entry.outcome.reason_code(), "dpi_context");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(fake.call_index("restore"), None);
}

fn privilege(integrity: IntegrityLevel, ui_access: bool) -> ProcessPrivilege {
    ProcessPrivilege {
        integrity,
        ui_access,
    }
}

fn blocked_check() -> ElevationCheck {
    ElevationCheck::BlockedByUipi {
        self_privilege: privilege(IntegrityLevel::MEDIUM, false),
        target_privilege: privilege(IntegrityLevel::HIGH, false),
    }
}

fn call_count(fake: &Fake, name: &str) -> usize {
    fake.calls
        .borrow()
        .iter()
        .filter(|call| **call == name)
        .count()
}

#[test]
fn 正常态提权窗_拒绝且不写含已在目标处() {
    // 不在目标处：提权预检命中后完全没动，日志恰一条由 write() 已断言。
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ElevatedWindow
        }
    );
    assert_eq!(entry.outcome.reason_code(), "elevated_window");
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(call_count(&fake, "restore"), 0);
    assert_eq!(call_count(&fake, "elevation"), 1);

    // 恰在目标容差内也要被拒，不能假报 Succeeded 进撤销栈。
    let target = rect(200, 150, 1000, 700);
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        target,
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, _) = write(&fake, target);
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ElevatedWindow
        }
    );
    assert!(!outcome.counts_as_affected());
    assert!(fake.set_outers.borrow().is_empty());
    assert_eq!(call_count(&fake, "restore"), 0);
}

#[test]
fn 最大化与最小化提权窗_还原前拒绝() {
    // 修复误报 AfterRestore：提权窗必须在 SW_RESTORE 之前就被拒绝。
    for state in [WindowState::Maximized, WindowState::Minimized] {
        let fake = Fake::with_snapshots(vec![Ok(snap(
            state,
            rect(0, 0, 2560, 1392),
            margins(8, 8, 8, 8),
        ))]);
        fake.elevation_results.replace([blocked_check()].into());
        let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
        assert_eq!(
            outcome,
            WriteOutcome::Rejected {
                reason: WriteRejectReason::ElevatedWindow
            }
        );
        assert_eq!(entry.outcome.reason_code(), "elevated_window");
        assert!(!outcome.counts_as_affected());
        assert!(fake.set_outers.borrow().is_empty());
        assert_eq!(call_count(&fake, "restore"), 0);
        assert_eq!(call_count(&fake, "elevation"), 1);
    }
}

#[test]
fn 提权检查其他结论_分别映射拒绝原因() {
    // 进程打开被拒保守归提权窗口。
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace(
        [ElevationCheck::AccessDenied {
            api: "OpenProcess",
            last_error: 5,
        }]
        .into(),
    );
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ElevatedWindow
        }
    );
    assert_eq!(entry.outcome.reason_code(), "elevated_window");
    assert!(fake.set_outers.borrow().is_empty());

    // 进程已消失归窗口已消失，绝不误报成提权窗口。
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results
        .replace([ElevationCheck::ProcessGone].into());
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::WindowGone
        }
    );
    assert_eq!(entry.outcome.reason_code(), "window_gone");
    assert!(fake.set_outers.borrow().is_empty());

    // 其他查询错误不静默放行，带 API 与错误码拒绝。
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.elevation_results.replace(
        [ElevationCheck::QueryFailed {
            api: "GetTokenInformation",
            last_error: 1234,
        }]
        .into(),
    );
    let (outcome, entry) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Rejected {
            reason: WriteRejectReason::ApiFailure {
                api: "GetTokenInformation",
                last_error: 1234,
            }
        }
    );
    assert_eq!(entry.outcome.reason_code(), "api_failure");
    assert!(fake.set_outers.borrow().is_empty());
}

#[test]
fn 隐藏与cloaked优先跳过_不查提权() {
    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.visible.replace([false].into());
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Hidden,
            actual: Some(rect(100, 100, 1200, 800)),
        }
    );
    assert_eq!(call_count(&fake, "elevation"), 0);

    let fake = Fake::with_snapshots(vec![Ok(snap(
        WindowState::Normal,
        rect(100, 100, 1200, 800),
        margins(7, 0, 7, 7),
    ))]);
    fake.cloaked.replace([true].into());
    fake.elevation_results.replace([blocked_check()].into());
    let (outcome, _) = write(&fake, rect(200, 150, 1000, 700));
    assert_eq!(
        outcome,
        WriteOutcome::Skipped {
            reason: SkipReason::Cloaked,
            actual: Some(rect(100, 100, 1200, 800)),
        }
    );
    assert_eq!(call_count(&fake, "elevation"), 0);
    assert!(fake.set_outers.borrow().is_empty());
}
