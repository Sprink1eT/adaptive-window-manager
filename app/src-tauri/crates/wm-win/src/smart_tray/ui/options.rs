//! 两项选择本身不改变授权。复用试调需要在已添加的应用上单独确认。
use super::{selected, send, text, ITEM, REMOVE, REQUEST, ROWS, TOGGLE};
use crate::smart_tray::trials::{Choice, TrialButton};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

pub const LESS_RESIZE: i32 = 210;
pub const CHECK_MINIMUM: i32 = 211;
pub const USE_TRIAL: i32 = 212;
pub const TRIAL_HINT: i32 = 213;

unsafe fn checked(hwnd: HWND, id: i32) -> bool {
    SendDlgItemMessageW(hwnd, id, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1
}

pub(super) unsafe fn changed(hwnd: HWND) {
    let check = checked(hwnd, CHECK_MINIMUM);
    let less = checked(hwnd, LESS_RESIZE);
    send(|c| c.options(less, check));
}

pub(super) unsafe fn refresh_buttons(hwnd: HWND) {
    let row = selected(hwnd);
    let TrialButton { choice, hint } = row.as_ref().map_or(TrialButton::UNSELECTED, |r| r.button);
    text(hwnd, TRIAL_HINT, hint);
    for id in [TOGGLE, ITEM, REMOVE, USE_TRIAL] {
        if let Ok(button) = GetDlgItem(hwnd, id) {
            let enabled = match id {
                TOGGLE => !ROWS.with_borrow(Vec::is_empty),
                USE_TRIAL => choice != Choice::Unavailable,
                _ => row.is_some(),
            };
            let _ = EnableWindow(button, enabled);
        }
    }
    text(
        hwnd,
        ITEM,
        if row.is_some_and(|r| !r.enabled) {
            "启用所选"
        } else {
            "停用所选"
        },
    );
    text(
        hwnd,
        USE_TRIAL,
        if choice == Choice::Revert {
            "恢复原授权"
        } else {
            "用这次试调…"
        },
    );
}

pub(super) unsafe fn use_trial(hwnd: HWND) {
    if let Some(row) = selected(hwnd) {
        if row.button.choice != Choice::Unavailable {
            REQUEST.set(true);
            send(|c| c.use_trial(row.key, row.button.choice));
        }
    }
}
