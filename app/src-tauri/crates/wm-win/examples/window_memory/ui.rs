//! 任务栏面板。只注册两组系统热键，不监视打字。自动动作只更新面板，不弹窗或抢焦点。
use super::{
    engine::{Controller, Notice},
    target::foreground,
};
use std::{
    cell::{Cell, RefCell},
    sync::mpsc::{self, Receiver},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
use wm_win::{ensure_and_verify_pm_v2, SingleInstanceGuard};

const SAVE: usize = 101;
const UNDO: usize = 102;
const LIST: i32 = 201;
const TOGGLE: i32 = 202;
const REMOVE: i32 = 203;
const HIDE: i32 = 204;
const STATUS: i32 = 205;
const UPDATE: u32 = WM_APP + 10;

thread_local! {
    static CONTROL:RefCell<Option<Controller>>=const{RefCell::new(None)};
    static RX:RefCell<Option<Receiver<Notice>>>=const{RefCell::new(None)};
    static ROWS:RefCell<Vec<(String,String)>>=const{RefCell::new(Vec::new())};
    static ACTIVE:Cell<bool>=const{Cell::new(false)};
    static STOPPING:Cell<bool>=const{Cell::new(false)};
    static QUESTION:Cell<bool>=const{Cell::new(false)};
    static REQUEST:Cell<bool>=const{Cell::new(false)};
}

pub fn run() {
    if let Err(reason) = unsafe { open() } {
        unsafe {
            MessageBoxW(None, &HSTRING::from(reason), w!("适窗 · 布局记忆"), MB_OK);
        }
    }
}

unsafe fn open() -> Result<(), &'static str> {
    let failed = "无法打开布局记忆面板。";
    if !ensure_and_verify_pm_v2().actual_level.is_pm_v2() {
        return Err("系统缩放无法核实。");
    }
    let _only = SingleInstanceGuard::acquire()
        .map_err(|_| failed)?
        .ok_or("适窗已在运行，请从任务栏打开或退出其他版本。")?;
    let instance = HINSTANCE(GetModuleHandleW(None).map_err(|_| failed)?.0);
    let wc = WNDCLASSW {
        hInstance: instance,
        lpfnWndProc: Some(proc),
        hCursor: LoadCursorW(None, IDC_ARROW).map_err(|_| failed)?,
        hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
        lpszClassName: w!("AdaptiveWM.LayoutMemory"),
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return Err(failed);
    }
    let dpi = GetDpiForSystem() as i32;
    let scale = (dpi as f64 / 96.)
        .min((GetSystemMetrics(SM_CXSCREEN) - 30) as f64 / 640.)
        .min((GetSystemMetrics(SM_CYSCREEN) - 90) as f64 / 445.);
    if scale < 0.5 {
        return Err("屏幕工作区过小。");
    }
    let px = |n: i32| (f64::from(n) * scale).round() as i32;
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = RECT {
        right: px(640),
        bottom: px(445),
        ..Default::default()
    };
    AdjustWindowRect(&mut rect, style, false).map_err(|_| failed)?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        wc.lpszClassName,
        w!("适窗   ·   布局记忆"),
        style,
        (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
        (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
        width,
        height,
        None,
        None,
        instance,
        None,
    )
    .map_err(|_| failed)?;
    let modifiers = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
    if RegisterHotKey(hwnd, SAVE as i32, modifiers, u32::from(VK_F8.0)).is_err()
        || RegisterHotKey(hwnd, UNDO as i32, modifiers, u32::from(VK_F9.0)).is_err()
    {
        let _ = DestroyWindow(hwnd);
        return Err("Ctrl + Shift + F8 或 F9 已被占用，未启用布局记忆。");
    }
    let font = |size, weight| {
        CreateFontW(
            -px(size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0.into(),
            0,
            0,
            CLEARTYPE_QUALITY.0.into(),
            0,
            w!("Microsoft YaHei UI"),
        )
    };
    let body = font(15, 400);
    let heading = font(24, 600);
    let child = |class: PCWSTR,
                 text: &str,
                 id: i32,
                 [x, y, w, h]: [i32; 4],
                 extra,
                 face: HFONT|
     -> Result<(), &'static str> {
        let ctrl = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            &HSTRING::from(text),
            WS_CHILD | WS_VISIBLE | extra,
            px(x),
            px(y),
            px(w),
            px(h),
            hwnd,
            HMENU(id as usize as _),
            instance,
            None,
        )
        .map_err(|_| failed)?;
        SendMessageW(ctrl, WM_SETFONT, WPARAM(face.0 as usize), LPARAM(1));
        Ok(())
    };
    let label =
        |text, id, box_, face| child(w!("STATIC"), text, id, box_, WINDOW_STYLE(0x80), face);
    label("记住你喜欢的窗口", 1, [26, 20, 590, 40], heading)?;
    label(
        "在应用窗口按  Ctrl + Shift + F8   ·   记住当前大小和位置",
        2,
        [28, 72, 584, 26],
        body,
    )?;
    label(
        "在调整后的新窗口按  Ctrl + Shift + F9   ·   撤销这扇窗的调整",
        3,
        [28, 102, 584, 26],
        body,
    )?;
    label(
        "只影响启用后打开的同类新窗口。退出后停止，下次启动默认暂停。",
        4,
        [28, 137, 584, 27],
        body,
    )?;
    child(
        w!("LISTBOX"),
        "",
        LIST,
        [28, 174, 584, 121],
        WS_TABSTOP | WS_BORDER | WS_VSCROLL | WINDOW_STYLE(LBS_NOINTEGRALHEIGHT as u32),
        body,
    )?;
    label("正在读取本机布局…", STATUS, [28, 308, 584, 54], body)?;
    child(
        w!("BUTTON"),
        "启用已记住的应用",
        TOGGLE,
        [28, 375, 195, 42],
        WS_TABSTOP,
        body,
    )?;
    child(
        w!("BUTTON"),
        "移除选中项",
        REMOVE,
        [236, 375, 148, 42],
        WS_TABSTOP,
        body,
    )?;
    child(
        w!("BUTTON"),
        "最小化到任务栏",
        HIDE,
        [435, 375, 177, 42],
        WS_TABSTOP,
        body,
    )?;
    let raw = hwnd.0 as usize;
    let (tx, rx) = mpsc::channel();
    RX.replace(Some(rx));
    let ctrl = Controller::new(0, move |event| {
        if tx.send(event).is_ok() {
            let _ = PostMessageW(HWND(raw as _), UPDATE, WPARAM(0), LPARAM(0));
        }
    })?;
    CONTROL.replace(Some(ctrl));
    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    let mut msg = MSG::default();
    loop {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(failed),
            0 => break,
            _ if !IsDialogMessageW(hwnd, &msg).as_bool() => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            _ => {}
        }
    }
    CONTROL.take();
    let _ = DeleteObject(body);
    let _ = DeleteObject(heading);
    Ok(())
}

fn send(action: impl FnOnce(&Controller)) {
    CONTROL.with_borrow(|slot| {
        if let Some(c) = slot {
            action(c);
        }
    });
}

unsafe fn question(text: &str) -> bool {
    QUESTION.set(true);
    let yes = MessageBoxW(
        None,
        &HSTRING::from(text),
        w!("适窗 · 布局记忆"),
        MB_YESNO | MB_DEFBUTTON2 | MB_SETFOREGROUND,
    ) == IDYES;
    QUESTION.set(false);
    yes
}

unsafe fn text(hwnd: HWND, id: i32, msg: &str) {
    if let Ok(ctrl) = GetDlgItem(hwnd, id) {
        let _ = SetWindowTextW(ctrl, &HSTRING::from(msg));
    }
}

unsafe fn entries(hwnd: HWND, rows: Vec<(String, String)>, active: bool) {
    ACTIVE.set(active);
    let Ok(list) = GetDlgItem(hwnd, LIST) else {
        return;
    };
    SendMessageW(list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
    for (_, label) in &rows {
        let name = HSTRING::from(label);
        SendMessageW(
            list,
            LB_ADDSTRING,
            WPARAM(0),
            LPARAM(name.as_ptr() as isize),
        );
    }
    for id in [TOGGLE, REMOVE] {
        if let Ok(button) = GetDlgItem(hwnd, id) {
            let _ = EnableWindow(button, !rows.is_empty());
        }
    }
    text(
        hwnd,
        TOGGLE,
        if active {
            "暂停全部"
        } else {
            "启用已记住的应用"
        },
    );
    text(
        hwnd,
        STATUS,
        if rows.is_empty() {
            "还没有记住应用。切到一个用着顺手的窗口，按 Ctrl + Shift + F8。"
        } else if active {
            "正在待命。新窗口与记住的布局一致时不会重复调整。"
        } else {
            "自动调整已暂停。启用后，列表中的应用才会自动沿用布局。"
        },
    );
    ROWS.replace(rows);
}

unsafe fn update(hwnd: HWND, event: Notice) {
    match event {
        Notice::Stopped => {
            let _ = DestroyWindow(hwnd);
        }
        _ if STOPPING.get() => {}
        Notice::Confirm(msg) => {
            let yes = question(&msg);
            REQUEST.set(yes);
            send(|c| c.confirm(yes));
        }
        Notice::State(rows, active) => entries(hwnd, rows, active),
        Notice::Saved => {
            REQUEST.set(false);
            text(
                hwnd,
                STATUS,
                "已记住并启用。下次新开同类窗口时，适窗会尝试沿用这个布局。",
            );
        }
        Notice::Applied => text(
            hwnd,
            STATUS,
            "已调整新窗口。在那扇窗口按 Ctrl + Shift + F9 可撤销。",
        ),
        Notice::Undone => {
            REQUEST.set(false);
            text(hwnd, STATUS, "已恢复原样。其他窗口和应用记忆保持不变。");
        }
        Notice::Problem(reason) => {
            text(hwnd, STATUS, reason);
            if REQUEST.replace(false) || ROWS.with_borrow(Vec::is_empty) {
                MessageBoxW(None, &HSTRING::from(reason), w!("适窗 · 布局记忆"), MB_OK);
            }
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match event {
        WM_CTLCOLORSTATIC => {
            let dc = HDC(w.0 as _);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x004b5240));
            return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
        }
        UPDATE => {
            let next = RX.with_borrow(|r| r.as_ref()?.try_recv().ok());
            if let Some(event) = next {
                update(hwnd, event);
            }
        }
        WM_HOTKEY if !STOPPING.get() && !QUESTION.get() && !REQUEST.get() => {
            let raw = foreground();
            if raw == 0 || raw == hwnd.0 as usize {
                return LRESULT(0);
            }
            match w.0 {
                SAVE => {
                    REQUEST.set(true);
                    send(|c| c.select(raw));
                }
                UNDO => {
                    REQUEST.set(true);
                    send(|c| c.undo(raw));
                }
                _ => {}
            }
        }
        WM_COMMAND if !STOPPING.get() && !QUESTION.get() && !REQUEST.get() && l.0 != 0 => {
            let id = w.0 as i32;
            if !GetDlgItem(hwnd, id).is_ok_and(|b| b.0 as isize == l.0) {
                return LRESULT(0);
            }
            match id {
                HIDE => {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
                TOGGLE => {
                    let enable = !ACTIVE.get();
                    // 点击暂停时只发送暂停，不能因双击或延迟回执反向开启。
                    if !enable || question("允许列表中记住的应用对新窗口自动套用布局？")
                    {
                        send(|c| c.enable(enable));
                    }
                }
                REMOVE => {
                    if let Ok(list) = GetDlgItem(hwnd, LIST) {
                        let i = SendMessageW(list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
                        if let Some((key, name)) = ROWS.with_borrow(|r| r.get(i).cloned()) {
                            if question(&format!("停止自动调整并从本机移除这项记忆？\n\n{name}"))
                            {
                                send(|c| c.forget(key));
                            }
                        } else {
                            text(hwnd, STATUS, "请先从列表里选择要移除的应用。");
                        }
                    }
                }
                _ => {}
            }
        }
        WM_CLOSE => {
            if QUESTION.get() {
                return LRESULT(0);
            }
            if STOPPING.get() {
                if question("仍在停止，窗口操作可能尚未完成。强制退出将失去撤销记录，确定退出吗？")
                {
                    let _ = DestroyWindow(hwnd);
                }
            } else if question(
                "退出后停止自动调整，已记住的应用保留在本机。本次撤销记录将清空，确定退出吗？",
            ) {
                STOPPING.set(true);
                text(hwnd, STATUS, "正在停止…");
                send(Controller::stop);
            }
        }
        WM_DESTROY => {
            let _ = UnregisterHotKey(hwnd, SAVE as i32);
            let _ = UnregisterHotKey(hwnd, UNDO as i32);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, event, w, l),
    }
    LRESULT(0)
}
