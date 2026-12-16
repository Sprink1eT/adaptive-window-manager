//! 新窗适配只接受无 owner 的独立顶层窗。绝不把辅助窗事件改投父窗。
use windows::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE, WINDOW_LONG_PTR_INDEX, WS_CHILD,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

pub(crate) fn independent(style: Option<u32>, parent_or_owner: Option<isize>) -> Option<bool> {
    Some(style? & WS_CHILD.0 == 0 && parent_or_owner? == 0)
}

pub(crate) fn query(hwnd: HWND) -> Option<bool> {
    // 两个字段都允许合法零值；每次独立清错，不能把查询失败解释成无 owner。
    let read = |index: WINDOW_LONG_PTR_INDEX| unsafe {
        SetLastError(ERROR_SUCCESS);
        let value = GetWindowLongPtrW(hwnd, index);
        (value != 0 || GetLastError() == ERROR_SUCCESS).then_some(value)
    };
    let role = independent(read(GWL_STYLE).map(|v| v as u32), read(GWLP_HWNDPARENT))?;
    Some(role && regular_style(read(GWL_EXSTYLE).map(|v| v as u32))?)
}

fn regular_style(extended: Option<u32>) -> Option<bool> {
    Some(extended? & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 == 0)
}

#[test]
fn utility_and_nonactivating_windows_are_not_targets() {
    assert_eq!(regular_style(None), None);
    assert_eq!(regular_style(Some(0)), Some(true));
    for style in [
        WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
    ] {
        assert_eq!(regular_style(Some(style.0)), Some(false));
    }
}
