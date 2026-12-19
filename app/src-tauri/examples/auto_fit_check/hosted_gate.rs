//! 托管验收的单向许可。观察阶段先登记实例，原生写入前复核目标和桌面。

use std::ffi::c_void;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use adaptive_wm::runtime::production::{AcceptanceGuard, AcceptanceWrite};
use windows::Win32::Foundation::HWND;
use wm_win::window_observation::{ObservationEvent, ObservedWindow};
use wm_win::window_snapshot::{verify_window_identity, WindowIdentity};

use crate::{click_open_diag::focused_foreground_control, idle};

#[path = "hosted_permit.rs"]
mod hosted_permit;
use hosted_permit::{Operation, Permit};

const APPROVAL_LIMIT: Duration = Duration::from_secs(8);
const PROPERTY: [u16; 13] = [65, 87, 77, 50, 52, 56, 84, 97, 114, 103, 101, 116, 0];

#[link(name = "user32")]
extern "system" {
    fn SetPropW(hwnd: *mut c_void, name: *const u16, value: *mut c_void) -> i32;
    fn GetPropW(hwnd: *mut c_void, name: *const u16) -> *mut c_void;
    fn RemovePropW(hwnd: *mut c_void, name: *const u16) -> *mut c_void;
}

#[derive(Clone, Copy)]
pub(super) struct OwnedTarget {
    pub(super) identity: WindowIdentity,
    hwnd: usize,
    pub(super) stamp: usize,
}

pub(super) fn property_matches(hwnd: usize, stamp: usize) -> bool {
    stamp != 0 && unsafe { GetPropW(hwnd as *mut c_void, PROPERTY.as_ptr()) as usize == stamp }
}

impl OwnedTarget {
    pub(super) fn register(identity: WindowIdentity, hwnd: usize, stamp: usize) -> Option<Self> {
        // Win32 自动随窗口销毁移除属性。相同数值的重用句柄也不会继承此凭据。
        let ok = unsafe { SetPropW(hwnd as *mut c_void, PROPERTY.as_ptr(), stamp as *mut c_void) };
        (ok != 0).then_some(Self {
            identity,
            hwnd,
            stamp,
        })
    }

    /// 只由自建类的同代 WM_NCDESTROY 调用。
    pub(super) fn remove_from_own_window(self, hwnd: usize) -> bool {
        self.hwnd == hwnd
            && self.still_owned()
            && unsafe { RemovePropW(hwnd as *mut c_void, PROPERTY.as_ptr()) as usize == self.stamp }
    }

    pub(super) fn verified_for(self, hwnd: usize) -> bool {
        self.hwnd == hwnd
            && self.still_owned()
            && verify_window_identity(HWND(hwnd as *mut c_void), &self.identity).is_ok()
            && self.still_owned()
    }

    pub(super) fn still_owned(self) -> bool {
        property_matches(self.hwnd, self.stamp)
    }
}

fn permit_operation(operation: AcceptanceWrite) -> Operation {
    match operation {
        AcceptanceWrite::Fit => Operation::Fit,
        AcceptanceWrite::Undo => Operation::Undo,
    }
}

struct Candidate {
    target: OwnedTarget,
    expected_app: Option<String>,
    deadline: Instant,
    last_input: u32,
    focus_control: OwnedTarget,
    permit: Permit<ObservedWindow>,
}

impl Candidate {
    fn control_unchanged(&self) -> bool {
        let control = self.focus_control;
        let hwnd = HWND(control.hwnd as *mut c_void);
        control.still_owned()
            && verify_window_identity(hwnd, &control.identity).is_ok()
            && idle::last_input_tick() == Some(self.last_input)
            && focused_foreground_control(hwnd.0)
            && control.still_owned()
    }

    fn target_is_owned(&self, identity: &WindowIdentity) -> bool {
        self.target.identity == *identity && self.target.still_owned()
    }
}

#[derive(Default)]
struct State {
    current: Option<Candidate>,
    rejected: bool,
    fits: u32,
    undos: u32,
}

#[derive(Default)]
pub(super) struct Guard {
    state: Mutex<State>,
    change: Condvar,
}

impl Guard {
    pub(super) fn stage(
        &self,
        target: OwnedTarget,
        expected_app: Option<String>,
        last_input: u32,
        focus_control: OwnedTarget,
    ) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.rejected || state.current.is_some() || !target.still_owned() {
            return false;
        }
        state.current = Some(Candidate {
            target,
            expected_app,
            deadline: Instant::now() + APPROVAL_LIMIT,
            last_input,
            focus_control,
            permit: Permit::default(),
        });
        true
    }

    pub(super) fn approve(&self, window: ObservedWindow, operation: AcceptanceWrite) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let ok = state.current.as_mut().is_some_and(|candidate| {
            if candidate.deadline <= Instant::now() {
                return candidate.permit.reject();
            }
            candidate
                .permit
                .approve(window, permit_operation(operation))
        });
        self.change.notify_all();
        ok
    }

    pub(super) fn healthy(&self) -> bool {
        self.state.lock().is_ok_and(|state| {
            !state.rejected
                && state
                    .current
                    .as_ref()
                    .is_none_or(|item| item.permit.healthy())
        })
    }

    pub(super) fn totals(&self) -> Option<(u32, u32)> {
        let state = self.state.lock().ok()?;
        Some((state.fits, state.undos))
    }

    pub(super) fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            let rejected = state
                .current
                .take()
                .is_some_and(|candidate| !candidate.permit.healthy());
            state.rejected |= rejected;
        }
        self.change.notify_all();
    }
}

impl AcceptanceGuard for Guard {
    fn admit(&self, event: &ObservationEvent) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        match event {
            ObservationEvent::NewWindowAppeared {
                window,
                identity,
                app_key,
                ..
            } => {
                let Some(candidate) = state.current.as_mut() else {
                    state.rejected = true;
                    return false;
                };
                let correct = candidate.target.identity == *identity
                    && candidate.target.still_owned()
                    && window.generation > 0
                    && app_key.as_ref().is_some_and(|key| {
                        candidate
                            .expected_app
                            .as_deref()
                            .is_none_or(|app| key.as_str() == app)
                    });
                let accepted = candidate.permit.observe(*window, correct);
                self.change.notify_all();
                accepted
            }
            ObservationEvent::WindowDestroyed { window } => {
                if let Some(candidate) = state.current.as_mut() {
                    candidate.permit.destroy(*window);
                    self.change.notify_all();
                }
                true
            }
            _ => true,
        }
    }

    fn before_position_attempt(
        &self,
        operation: AcceptanceWrite,
        identity: &WindowIdentity,
    ) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let requested = permit_operation(operation);
        loop {
            let Some(candidate) = state.current.as_mut() else {
                state.rejected = true;
                return false;
            };
            if candidate.permit.awaiting(requested) {
                let remaining = candidate.deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero()
                    || !candidate.target_is_owned(identity)
                    || !candidate.control_unchanged()
                {
                    return candidate.permit.reject();
                }
                let Ok((next, _)) = self.change.wait_timeout(state, remaining) else {
                    return false;
                };
                state = next;
                continue;
            }

            let hwnd = HWND(candidate.target.hwnd as *mut c_void);
            let identity_current = candidate.target_is_owned(identity)
                && verify_window_identity(hwnd, identity).is_ok();
            // 最终身份查询也会耗时。返回给真实系统调用前，再查凭据、控制权和期限。
            let owned = identity_current && candidate.target_is_owned(identity);
            let controlled = candidate.control_unchanged();
            let timely = Instant::now() < candidate.deadline;
            if !candidate
                .permit
                .consume(requested, owned, controlled, timely)
            {
                return false;
            }
            match operation {
                AcceptanceWrite::Fit => state.fits += 1,
                AcceptanceWrite::Undo => state.undos += 1,
            }
            return true;
        }
    }
}
