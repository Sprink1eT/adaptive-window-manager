//! 写入引擎的 fake 平台与共享测试数据。
//!
//! `pub(crate)` 可见以便 `window_restore` 回归测试复用同一 fake 与
//! `write_with_api`，真实驱动写入引擎走完「已改动后失败」路径，
//! 再接 `UndoHistory` 与恢复执行器（总管明令的回归链）。

use super::{auto_fit_position_at, AutoFitPositionFailure};
use super::{write_with_api, PlatformFailure, WindowWriteLogEntry, WindowWriteLogger, WriteApi};
use std::cell::RefCell;
use std::collections::VecDeque;
use windows::Win32::Foundation::HWND;
use wm_core::elevation::{IntegrityLevel, ProcessPrivilege};
use wm_core::frame_geometry::{outer_for_visible, FrameMargins, Rect};

use crate::elevation::ElevationCheck;
use crate::window_snapshot::{
    FrameSource, SnapshotError, WindowFrame, WindowIdentity, WindowPlacement, WindowSnapshot,
    WindowState,
};

pub(crate) const HANDLE: HWND = HWND(std::ptr::without_provenance_mut(1));

pub(crate) fn identity() -> WindowIdentity {
    WindowIdentity::for_test(1, 10, 20, 1234)
}

pub(crate) fn other_identity() -> WindowIdentity {
    WindowIdentity::for_test(2, 10, 20, 1234)
}

pub(crate) fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

pub(crate) fn margins(left: i32, top: i32, right: i32, bottom: i32) -> FrameMargins {
    FrameMargins {
        left,
        top,
        right,
        bottom,
    }
}

/// 按状态拼出一份 fake 快照；正常边距用纯几何换算得到外框。
pub(crate) fn snap(state: WindowState, visible: Rect, margins: FrameMargins) -> WindowSnapshot {
    let frame = if state == WindowState::Minimized {
        WindowFrame::Minimized {
            raw_outer_edges: [-32000, -32000, -31840, -31972],
        }
    } else {
        WindowFrame::Current(crate::window_snapshot::FrameBounds {
            outer: outer_for_visible(visible, margins).unwrap(),
            visible,
            source: FrameSource::Dwm,
            margins,
        })
    };
    WindowSnapshot {
        identity: identity(),
        placement: WindowPlacement {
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

type RoleSample = (Option<u32>, Option<isize>);

#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) roles: RefCell<VecDeque<RoleSample>>,
    pub(crate) targets: RefCell<Vec<HWND>>,
    pub(crate) verify_results: RefCell<VecDeque<Result<(), SnapshotError>>>,
    pub(crate) snapshots: RefCell<VecDeque<Result<WindowSnapshot, SnapshotError>>>,
    pub(crate) visible: RefCell<VecDeque<bool>>,
    pub(crate) cloaked: RefCell<VecDeque<bool>>,
    pub(crate) set_results: RefCell<VecDeque<Result<(), PlatformFailure>>>,
    pub(crate) elevation_results: RefCell<VecDeque<ElevationCheck>>,
    pub(crate) auto_fit_entry_ms: std::cell::Cell<u64>,
    pub(crate) set_outers: RefCell<Vec<Rect>>,
    pub(crate) calls: RefCell<Vec<&'static str>>,
}

impl Fake {
    pub(crate) fn with_snapshots(snapshots: Vec<Result<WindowSnapshot, SnapshotError>>) -> Self {
        let fake = Self::default();
        fake.snapshots.replace(snapshots.into_iter().collect());
        fake
    }

    pub(crate) fn call_index(&self, name: &str) -> Option<usize> {
        self.calls.borrow().iter().position(|call| *call == name)
    }
}

pub(crate) fn call_count(fake: &Fake, name: &str) -> usize {
    fake.calls
        .borrow()
        .iter()
        .filter(|call| **call == name)
        .count()
}

impl WriteApi for Fake {
    fn independent_top_level(&self, _: HWND) -> Option<bool> {
        let (style, owner) = self.roles.borrow_mut().pop_front().expect("缺少逐写角色");
        crate::auto_fit_target::independent(style, owner)
    }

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

    fn show_restore(&self, _: HWND) {
        self.calls.borrow_mut().push("restore");
    }

    fn check_elevation(&self, _: &WindowIdentity) -> ElevationCheck {
        self.calls.borrow_mut().push("elevation");
        self.elevation_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(ElevationCheck::Writable)
    }

    fn set_auto_fit_window_pos(
        &self,
        hwnd: HWND,
        outer: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> Result<(), AutoFitPositionFailure> {
        auto_fit_position_at(logger, self.auto_fit_entry_ms.get(), || {
            self.set_window_pos(hwnd, outer)
        })
    }

    fn set_window_pos(&self, hwnd: HWND, outer: Rect) -> Result<(), PlatformFailure> {
        self.targets.borrow_mut().push(hwnd);
        self.calls.borrow_mut().push("set");
        self.set_outers.borrow_mut().push(outer);
        self.set_results.borrow_mut().pop_front().unwrap_or(Ok(()))
    }
}

#[derive(Default)]
pub(crate) struct CollectLogger(
    pub(crate) RefCell<Vec<WindowWriteLogEntry>>,
    pub(crate) RefCell<Vec<WindowIdentity>>,
);

impl WindowWriteLogger for CollectLogger {
    fn record_window_write(&self, entry: &WindowWriteLogEntry) {
        self.0.borrow_mut().push(*entry);
    }

    fn before_position_attempt(&self, identity: &WindowIdentity) -> bool {
        self.1.borrow_mut().push(*identity);
        true
    }
}

/// 跑一次写入并断言日志恰好一条，返回结果与日志供各用例细查。
pub(crate) fn write(fake: &Fake, target: Rect) -> (super::WriteOutcome, WindowWriteLogEntry) {
    let logger = CollectLogger::default();
    let outcome = write_with_api(fake, HANDLE, &identity(), target, &logger);
    let attempts = logger.1.borrow();
    assert_eq!(attempts.len(), fake.set_outers.borrow().len());
    assert!(attempts.iter().all(|attempt| *attempt == identity()));
    let entries = logger.0.borrow();
    assert_eq!(entries.len(), 1, "每次写入必须恰记一条日志");
    let entry = entries[0];
    assert_eq!(entry.window_log_id, identity().anonymous_log_id());
    assert_eq!(entry.target, target);
    assert_eq!(entry.actual, outcome.actual());
    assert_eq!(entry.outcome, outcome);
    (outcome, entry)
}

pub(crate) fn privilege(integrity: IntegrityLevel, ui_access: bool) -> ProcessPrivilege {
    ProcessPrivilege {
        integrity,
        ui_access,
    }
}

pub(crate) fn blocked_check() -> ElevationCheck {
    ElevationCheck::BlockedByUipi {
        self_privilege: privilege(IntegrityLevel::MEDIUM, false),
        target_privilege: privilege(IntegrityLevel::HIGH, false),
    }
}
