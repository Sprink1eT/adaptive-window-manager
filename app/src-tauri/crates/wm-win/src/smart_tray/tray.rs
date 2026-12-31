//! 复用适窗图标和系统菜单。托盘不可用时保留普通任务栏窗口。
use super::{
    menu::{undo::Selection, Action},
    target,
};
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

pub unsafe fn install(hwnd: HWND, show_failure: bool) {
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
    if show_failure && !ready() {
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
    popup(
        hwnd,
        point,
        None,
        |index, _| index,
        |menu| {
            // 空状态随菜单关闭，不覆盖首页上的试调或撤销结果。
            if labels.is_empty() {
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(empty?)).ok()?;
            }
            for (i, label) in labels.iter().enumerate() {
                append_command(menu, i, label.as_ref())?;
            }
            Some(())
        },
    )
}

unsafe fn append_command(menu: HMENU, index: usize, text: &str) -> Option<()> {
    let label = HSTRING::from(text.replace('&', "&&"));
    AppendMenuW(menu, MF_STRING, index + 1, &label).ok()
}

pub unsafe fn choose_undo(
    hwnd: HWND,
    name: &str,
    page: usize,
) -> Option<Option<Result<Selection, &'static str>>> {
    let mut point = POINT::default();
    GetCursorPos(&mut point).ok()?;
    popup(
        hwnd,
        point,
        Some(page),
        |index, opened| {
            if index != 0 {
                return Err("conflict");
            }
            Selection::capture(opened, target::foreground(), target::input_tick()).ok_or("conflict")
        },
        |menu| append_command(menu, 0, &super::menu::undo::label(name)),
    )
}

pub unsafe fn choose_tray<W>(
    hwnd: HWND,
    items: &[(String, Action<W>)],
) -> Option<(usize, Option<Selection>)> {
    let mut point = POINT::default();
    GetCursorPos(&mut point).ok()?;
    let plan = super::menu::secondary::plan(items)?;
    let selected = |index: usize, opened| {
        let selection = match items.get(index) {
            Some((_, Action::UndoLast(_))) => {
                Selection::capture(opened, target::foreground(), target::input_tick())
            }
            _ => None,
        };
        (index, selection)
    };
    popup(hwnd, point, None, selected, |menu| {
        for i in plan.direct {
            append_command(menu, i, &items[i].0)?;
        }
        if !plan.more.is_empty() {
            let child = CreatePopupMenu().ok()?;
            // 挂接成功后由根菜单递归释放，后续添加失败也不单独销毁子菜单。
            if AppendMenuW(menu, MF_POPUP, child.0 as usize, w!("更多操作")).is_err() {
                let _ = DestroyMenu(child);
                return None;
            }
            for i in plan.more {
                append_command(child, i, &items[i].0)?;
            }
        }
        append_command(menu, plan.exit, &items[plan.exit].0)
    })
    .flatten()
}

unsafe fn popup<T>(
    hwnd: HWND,
    point: POINT,
    page: Option<usize>,
    select: impl FnOnce(usize, usize) -> T,
    fill: impl FnOnce(HMENU) -> Option<()>,
) -> Option<Option<T>> {
    let menu = CreatePopupMenu().ok()?;
    let result = fill(menu).and_then(|()| {
        // 首页菜单不激活它背后的原生面板，也不接管已切走的前台。
        if page.is_none() {
            let _ = SetForegroundWindow(hwnd);
        }
        let opened = target::foreground();
        if page.is_some_and(|expected| expected != opened) {
            return None;
        }
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            None,
        );
        Some(
            (command.0 as usize)
                .checked_sub(1)
                .map(|index| select(index, opened)),
        )
    });
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    result
}

/// 仅主动操作缺少可依附的反馈窗口时使用，不唤起面板或切走当前应用。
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
