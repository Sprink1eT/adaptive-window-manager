//! 编组只在主动开启时使用独立会话。权限和自动适配分开，不借用试调或已保存的许可。
use super::*;
use crate::tray_session::control::groups::GroupState;
use crate::{
    hotkey::{HotkeyLogEntry, HotkeyLogger},
    selection::native::{run_groups, Error, GroupControl},
    smart_tray::target,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

pub(super) const PAGE: i32 = 217;
pub(super) const SWITCH: i32 = 219;
pub(super) const EVENT: u32 = WM_APP + 12;
pub(super) const STATUS_ID: i32 = 18;
pub(super) const CLOSED: &str = "编组未开启";
const FAILED: &str = "未能启用编组，请检查隐私设置与快捷键。";

struct Quiet;
impl HotkeyLogger for Quiet {
    fn record_hotkey_event(&self, _: &HotkeyLogEntry) {}
}

enum Notice {
    Ready,
    Ended(GroupState, &'static str),
}

struct Session {
    worker: JoinHandle<()>,
    stop: Arc<AtomicBool>,
    notices: Receiver<Notice>,
}

thread_local! {
    static SESSION:RefCell<Option<Session>>=const{RefCell::new(None)};
}

fn serve(
    stop: Arc<AtomicBool>,
    notify: &impl Fn(Notice),
) -> Result<(), (GroupState, &'static str)> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or((GroupState::Failed, FAILED))?;
    let apps = target::exclusions(&root).map_err(|error| (GroupState::Failed, error))?;
    let stopped = || stop.load(Ordering::Acquire);
    let control = GroupControl {
        initial: Default::default(),
        changes: mpsc::channel().1,
        logger: &Quiet,
        permission: &|| (!stopped()).then_some(0),
        idle: &|| true,
    };
    if stopped() {
        return Ok(());
    }
    run_groups(&apps, control, |_| notify(Notice::Ready), stopped).map_err(|e| match e {
        Error::Rejected(wm_core::selection::Notice::PartialKeys) => (
            GroupState::Conflict,
            "Ctrl + Alt + G 已被占用，编组未开启。",
        ),
        _ => (GroupState::Failed, FAILED),
    })
}

fn start(hwnd: HWND) -> Result<Session, &'static str> {
    let raw = hwnd.0 as usize;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, notices) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("smart-group".into())
        .spawn(move || {
            let notify = |event| {
                if tx.send(event).is_ok() {
                    unsafe {
                        let _ = PostMessageW(HWND(raw as _), EVENT, WPARAM(0), LPARAM(0));
                    }
                }
            };
            let (state, status) = serve(flag, &notify)
                .err()
                .unwrap_or((GroupState::Off, CLOSED));
            notify(Notice::Ended(state, status));
        })
        .map_err(|_| FAILED)?;
    Ok(Session {
        worker,
        stop,
        notices,
    })
}

pub(super) fn stop() -> bool {
    SESSION.with_borrow(|s| {
        s.as_ref().is_some_and(|s| {
            s.stop.store(true, Ordering::Release);
            true
        })
    })
}

pub(super) fn finish() {
    if let Some(s) = SESSION.take() {
        s.stop.store(true, Ordering::Release);
        let _ = s.worker.join();
    }
}

unsafe fn display(hwnd: HWND, state: GroupState, status: &str, label: &str, enabled: bool) {
    manage::group_changed(state);
    text(hwnd, STATUS_ID, status);
    text(hwnd, SWITCH, label);
    if let Ok(button) = GetDlgItem(hwnd, SWITCH) {
        let _ = EnableWindow(button, enabled);
    }
}

pub(super) unsafe fn toggle(hwnd: HWND) {
    set_enabled(hwnd, SESSION.with_borrow(Option::is_none));
}

pub(super) unsafe fn set_enabled(hwnd: HWND, enabled: bool) {
    if !enabled {
        if stop() {
            display(
                hwnd,
                GroupState::Stopping,
                "正在结束编组…",
                "正在关闭",
                false,
            );
        }
        return;
    }
    if SESSION.with_borrow(Option::is_some) {
        return;
    }
    match start(hwnd) {
        Ok(s) => {
            SESSION.replace(Some(s));
            display(hwnd, GroupState::Starting, "正在开启…", "关闭编组", true);
        }
        Err(e) => display(hwnd, GroupState::Failed, e, "开启编组", true),
    }
}

// 只消费当前会话的回执。没有通道回执的外部消息不能伪造状态或触发等待。
pub(super) unsafe fn update(hwnd: HWND) {
    while let Some(event) = SESSION.with_borrow(|slot| slot.as_ref()?.notices.try_recv().ok()) {
        match event {
            Notice::Ready => {
                if SESSION
                    .with_borrow(|s| s.as_ref().is_some_and(|s| !s.stop.load(Ordering::Acquire)))
                {
                    display(
                        hwnd,
                        GroupState::On,
                        "已开启  ·  Ctrl + Alt + G 开始选窗",
                        "关闭编组",
                        true,
                    );
                }
            }
            Notice::Ended(state, status) => {
                finish();
                display(hwnd, state, status, "开启编组", true);
            }
        }
    }
}
