//! 两项选择本身不改变授权。复用试调需要在已添加的应用上单独确认。
use super::{send, text, Row, ITEM, LIST, REMOVE, REQUEST, ROWS, SELECTED_APP, TOGGLE};
use crate::smart_tray::trials::{Choice, TrialButton};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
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

pub(super) struct Selection {
    pub row: Row,
    index: usize,
    total: usize,
    visible: bool,
}

// 滚轮、滚动条和缩小工作区都可以只改变视口，不会改变 LB_GETCURSEL。
fn in_view(index: usize, first: usize, capacity: usize) -> bool {
    index
        .checked_sub(first)
        .is_some_and(|offset| offset < capacity)
}

pub(super) unsafe fn selection(hwnd: HWND) -> Option<Selection> {
    let list = GetDlgItem(hwnd, LIST).ok()?;
    let read = |msg| SendMessageW(list, msg, WPARAM(0), LPARAM(0)).0;
    let index = read(LB_GETCURSEL) as usize;
    let (row, total) = ROWS.with_borrow(|rows| Some((rows.get(index)?.clone(), rows.len())))?;
    let first = read(LB_GETTOPINDEX) as usize;
    let height = read(LB_GETITEMHEIGHT) as i32;
    let mut client = RECT::default();
    let visible = height > 0
        && GetClientRect(list, &mut client).is_ok()
        && in_view(index, first, (client.bottom / height) as usize);
    Some(Selection {
        row,
        index,
        total,
        visible,
    })
}

pub(super) unsafe fn selected(hwnd: HWND) -> Option<Row> {
    selection(hwnd).filter(|s| s.visible).map(|s| s.row)
}

pub(super) unsafe fn refresh_buttons(hwnd: HWND) {
    if super::REBUILDING.get() {
        return;
    }
    let current = selection(hwnd);
    let caption = current
        .as_ref()
        .map(|s| format!("已选 {} / {}    {}", s.index + 1, s.total, s.row.name))
        .unwrap_or_default();
    text(hwnd, SELECTED_APP, &caption);
    let hidden = current.as_ref().is_some_and(|s| !s.visible);
    let row = current.map(|s| s.row);
    let TrialButton { choice, hint } = row.as_ref().map_or(TrialButton::UNSELECTED, |r| r.button);
    text(
        hwnd,
        TRIAL_HINT,
        if hidden {
            "所选应用已滚出列表视野。请滚回所选行，或选择当前可见的应用再操作。"
        } else {
            hint
        },
    );
    for id in [TOGGLE, ITEM, REMOVE, USE_TRIAL] {
        if let Ok(button) = GetDlgItem(hwnd, id) {
            let enabled = match id {
                TOGGLE => !ROWS.with_borrow(Vec::is_empty),
                USE_TRIAL => !hidden && choice != Choice::Unavailable,
                _ => !hidden && row.is_some(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_and_reducing_capacity_do_not_retarget_an_action() {
        assert!(in_view(0, 0, 3));
        assert!(!in_view(0, 2, 3));
        assert!(in_view(4, 2, 3));
        assert!(!in_view(4, 2, 1));
        assert!(in_view(4, 4, 1));
        assert!(!in_view(4, 4, 0));
    }
}
