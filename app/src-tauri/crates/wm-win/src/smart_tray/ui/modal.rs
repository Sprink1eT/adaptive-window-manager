//! Windows 对话框和弹出菜单会自行派发消息。显示期间拒绝重入，
//! 后台通知留在原通道内，关闭后再唤醒主循环处理。

use super::{HWND, LPARAM, UPDATE, WPARAM};
use std::cell::Cell;
use windows::{
    core::{w, HSTRING},
    Win32::UI::WindowsAndMessaging::*,
};

thread_local! {
    pub(super) static QUESTION: Cell<bool> = const { Cell::new(false) };
    static DEFERRED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn defer_notice() -> bool {
    if !QUESTION.get() {
        return false;
    }
    DEFERRED.set(true);
    true
}

pub(super) fn show<T: Default>(hwnd: Option<HWND>, open: impl FnOnce() -> T) -> T {
    present(open, || {
        if let Some(hwnd) = hwnd {
            unsafe {
                let _ = PostMessageW(hwnd, UPDATE, WPARAM(0), LPARAM(0));
            }
        }
    })
}

pub(super) unsafe fn toggle(hwnd: HWND) {
    use super::{key_page, send, Controller, ACTIVE, CONTROL, REQUEST, SHOWN, STOPPING};

    if ACTIVE.get() {
        send(Controller::pause);
    } else if !REQUEST.get() {
        let Some(consent) = CONTROL.with_borrow(|c| c.as_ref().map(|c| c.consent(SHOWN.get())))
        else {
            return;
        };
        if !consent.current() {
            send(Controller::sync_scope);
            return;
        }
        if resume_question(hwnd, None) == Ok(true)
            && consent.current()
            && !STOPPING.get()
            && !ACTIVE.get()
            && !REQUEST.get()
            && key_page::available()
        {
            send(|c| c.resume(consent));
        }
    }
}

pub(super) unsafe fn resume_question(
    hwnd: HWND,
    owner: Option<HWND>,
) -> Result<bool, &'static str> {
    let prompt = if super::REMEMBERED.get() {
        "恢复全局智能适配？重启适窗后也将继续。始终跳过的应用保持不动。"
    } else if super::BROAD.get() {
        "恢复对所有合格新窗口的智能适配？单独授权继续优先，已停用和本次移除的应用仍会跳过。"
    } else {
        "恢复列表中已启用应用的新窗口智能适配？已停用的应用保持停用。"
    };
    confirm(hwnd, owner, prompt)
}

pub(super) unsafe fn global_question(
    hwnd: HWND,
    owner: Option<HWND>,
) -> Result<bool, &'static str> {
    let resume = if !super::ACTIVE.get() && !super::ROWS.with_borrow(Vec::is_empty) {
        "同时恢复列表里已启用的单独授权。"
    } else {
        ""
    };
    let prompt = format!(
        "本次运行中，为所有符合条件的新窗口开启智能适配？\n\n\
         无需逐个添加应用。只在有明显改善时自动调整大小和位置，可能放大或缩小。缩小前会向应用核对尺寸下限。只看外框，无法确认里面的内容是否完整。应用可能记住调整。\n\n\
         {resume}已添加的应用仍按单独授权处理，已停用、本次移除和本次跳过的应用继续跳过。\n\n\
         可用「撤销本窗」恢复，也可随时暂停或在首页、托盘结束全局适配。已打开的窗口保持不动，退出后此次许可失效。"
    );
    confirm(hwnd, owner, &prompt)
}

pub(super) unsafe fn remember_question(hwnd: HWND, owner: HWND) -> Result<bool, &'static str> {
    confirm(hwnd,Some(owner),"记住全局适配授权？重启适窗后继续评估合格的新窗口。有明显改善时会调整大小和位置，应用可能记住变化。已打开的窗口保持不动。仅本次跳过的应用下次会重新评估。可随时暂停、撤销调整或结束全局适配。")
}

pub(super) unsafe fn confirm(
    hwnd: HWND,
    owner: Option<HWND>,
    prompt: &str,
) -> Result<bool, &'static str> {
    // 默认取消，Esc 和关闭按钮均明确表示拒绝。系统调用失败不能当成用户拒绝。
    let answer = show(Some(hwnd), || {
        MessageBoxW(
            owner.as_ref(),
            &HSTRING::from(prompt),
            w!("适窗 · 智能适配"),
            MB_OKCANCEL | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        )
    });
    match answer {
        IDOK => Ok(true),
        IDCANCEL => Ok(false),
        _ => Err("unavailable"),
    }
}

pub(super) unsafe fn question(hwnd: HWND, text: &str) -> bool {
    // 确认框不禁用面板，保留暂停和撤回授权入口。
    show(Some(hwnd), || {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("适窗 · 智能适配"),
            MB_YESNO | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    })
}

pub(super) unsafe fn problem(hwnd: Option<HWND>, reason: &str) {
    show(hwnd, || {
        // 指定面板为所有者会使用户无法暂停，重入由 show 和消息入口统一阻止。
        MessageBoxW(None, &HSTRING::from(reason), w!("适窗 · 智能适配"), MB_OK);
    });
}

fn present<T: Default>(open: impl FnOnce() -> T, wake: impl FnOnce()) -> T {
    if QUESTION.replace(true) {
        return T::default();
    }
    let answer = open();
    QUESTION.set(false);
    if DEFERRED.take() {
        wake();
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_input_is_rejected_and_notices_wait_until_the_menu_closes() {
        let wakes = Cell::new(0);
        let selected = present(
            || {
                assert!(QUESTION.get());
                let nested: bool = present(|| panic!("重入确认"), || panic!("提前唤醒"));
                assert!(!nested);
                assert!(defer_notice());
                assert!(defer_notice());
                assert!(QUESTION.get());
                Some(2)
            },
            || {
                assert!(!QUESTION.get());
                wakes.set(wakes.get() + 1);
            },
        );
        assert_eq!(selected, Some(2));
        assert_eq!(wakes.get(), 1);
        assert!(!defer_notice());
        assert!(!present(|| false, || panic!("取消时没有待处理通知")));
        assert!(present(|| true, || panic!("下一次操作应独立")));
    }
}
