//! 复用适窗图标和系统菜单。托盘不可用时保留普通任务栏窗口。
use std::cell::Cell;
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
pub const CALLBACK: u32 = WM_APP + 11;
thread_local! {
    static PRESENT:Cell<bool>=const{Cell::new(false)};
    static RESTART:Cell<u32>=const{Cell::new(0)};
}

fn icon() -> Option<HICON> {
    let data = include_bytes!("../../../../icons/icon.ico");
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let item = data
        .get(6..6 + count * 16)?
        .as_chunks::<16>()
        .0
        .iter()
        .min_by_key(|i| (i[0] as i32 - size).abs())?;
    let start = u32::from_le_bytes(item[12..16].try_into().ok()?) as usize;
    let len = u32::from_le_bytes(item[8..12].try_into().ok()?) as usize;
    let bytes = data.get(start..start.checked_add(len)?)?;
    unsafe { CreateIconFromResourceEx(bytes, true, 0x00030000, size, size, LR_DEFAULTCOLOR).ok() }
}

pub fn ready() -> bool {
    PRESENT.get()
}
pub fn restart(event: u32) -> bool {
    event != 0 && event == RESTART.get()
}

pub unsafe fn show(hwnd: HWND) {
    let _ = ShowWindow(hwnd, SW_RESTORE);
    let _ = SetForegroundWindow(hwnd);
}

pub unsafe fn install(hwnd: HWND) {
    RESTART.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    PRESENT.set(false);
    if let Some(icon) = icon() {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_TIP | NIF_ICON | NIF_MESSAGE,
            hIcon: icon,
            uCallbackMessage: CALLBACK,
            ..Default::default()
        };
        let mut tip = [0u16; 128];
        for (slot, ch) in tip
            .iter_mut()
            .zip("适窗  ·  左键打开，右键可找到原生面板或退出".encode_utf16())
        {
            *slot = ch;
        }
        data.szTip = tip;
        PRESENT.set(Shell_NotifyIconW(NIM_ADD, &data).as_bool());
        let _ = DestroyIcon(icon);
    }
    if !ready() {
        show(hwnd);
    }
}

pub unsafe fn remove(hwnd: HWND) {
    if PRESENT.replace(false) {
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

pub unsafe fn choose(hwnd: HWND, labels: &[impl AsRef<str>]) -> Option<usize> {
    try_choose(hwnd, labels).flatten()
}

// 外层 None 表示无法构建菜单，内层 None 表示未选择任何项。
pub unsafe fn try_choose(hwnd: HWND, labels: &[impl AsRef<str>]) -> Option<Option<usize>> {
    let mut point = POINT::default();
    GetCursorPos(&mut point).ok()?;
    choose_at(hwnd, labels, point, None)
}

// 菜单锚在按钮下沿，用键盘操作时也不追随屏幕另一端的鼠标。
pub unsafe fn choose_below(hwnd: HWND, id: i32, labels: &[impl AsRef<str>]) -> Option<usize> {
    let mut rect = windows::Win32::Foundation::RECT::default();
    GetWindowRect(GetDlgItem(hwnd, id).ok()?, &mut rect).ok()?;
    choose_at(
        hwnd,
        labels,
        POINT {
            x: rect.left,
            y: rect.bottom,
        },
        Some("暂无可跳过或恢复的应用"),
    )
    .flatten()
}

unsafe fn choose_at(
    hwnd: HWND,
    labels: &[impl AsRef<str>],
    point: POINT,
    empty: Option<&str>,
) -> Option<Option<usize>> {
    let menu = CreatePopupMenu().ok()?;
    let result = (|| {
        // 空状态随菜单关闭，不覆盖首页上的试调或撤销结果。
        if labels.is_empty() {
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(empty?)).ok()?;
        }
        for (i, label) in labels.iter().enumerate() {
            let label = HSTRING::from(label.as_ref().replace('&', "&&"));
            AppendMenuW(menu, MF_STRING, i + 1, &label).ok()?;
        }
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            None,
        );
        Some((command.0 as usize).checked_sub(1))
    })();
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    result
}

/// 仅主动操作的悬浮提示创建失败时使用，不唤起面板或切走当前应用。
pub unsafe fn fallback(hwnd: HWND, message: &str) {
    if !ready() {
        return;
    }
    let mut title = [0u16; 64];
    for (out, c) in title.iter_mut().zip("适窗".encode_utf16()) {
        *out = c;
    }
    let mut info = [0u16; 256];
    for (out, c) in info[..255].iter_mut().zip(message.encode_utf16()) {
        *out = c;
    }
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_NOSOUND,
        szInfoTitle: title,
        szInfo: info,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
}
