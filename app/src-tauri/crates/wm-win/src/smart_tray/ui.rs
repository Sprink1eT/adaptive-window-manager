//! 托盘和应用管理。只注册显式快捷操作，不监视打字。自动动作只更新面板，不弹窗或抢焦点。
mod modal;
mod options;

use super::{
    engine::{Controller, Notice, Row, Trial},
    feedback, key_page,
    menu::{self, Action},
    recent::Opening,
    target::foreground,
    tray,
    trials::Choice,
};
use crate::{ensure_and_verify_pm_v2, SingleInstanceGuard};
use modal::{question, QUESTION};
use options::refresh_buttons;
pub(super) use options::{CHECK_MINIMUM, LESS_RESIZE, TRIAL_HINT, USE_TRIAL};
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
        UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
    },
};

const COMPARISON: i32 = 2;
const RECENT_APP: i32 = 6;
pub(super) const RECENT_RESULT: i32 = 7;
const LIST: i32 = 201;
const TOGGLE: i32 = 202;
const REMOVE: i32 = 203;
const EXIT: i32 = 204;
const ADD: i32 = 206;
const ITEM: i32 = 207;
const TRAY: i32 = 208;
pub(super) const STATUS: i32 = 205;
const UPDATE: u32 = WM_APP + 10;

thread_local! {
    static CONTROL:RefCell<Option<Controller>>=const{RefCell::new(None)};
    static RX:RefCell<Option<Receiver<Notice>>>=const{RefCell::new(None)};
    static ROWS:RefCell<Vec<Row>>=const{RefCell::new(Vec::new())};
    static ACTIVE:Cell<bool>=const{Cell::new(false)};
    static STOPPING:Cell<bool>=const{Cell::new(false)};
    static ORIGIN:Cell<usize>=const{Cell::new(0)};
    static REQUEST:Cell<bool>=const{Cell::new(false)};
}

pub fn run() {
    if let Err(reason) = unsafe { open() } {
        // 启动失败时面板和快捷键可能已经存在，错误框仍会派发消息。
        STOPPING.set(true);
        unsafe {
            modal::problem(None, reason);
        }
    }
}

unsafe fn open() -> Result<(), &'static str> {
    let failed = "无法打开智能适配面板。";
    if !ensure_and_verify_pm_v2().actual_level.is_pm_v2() {
        return Err("系统缩放无法核实。");
    }
    let _only = SingleInstanceGuard::acquire()
        .map_err(|_| failed)?
        .ok_or("适窗已在运行，请从系统托盘打开或退出其他版本。")?;
    let instance = HINSTANCE(GetModuleHandleW(None).map_err(|_| failed)?.0);
    let wc = WNDCLASSW {
        hInstance: instance,
        lpfnWndProc: Some(proc),
        hCursor: LoadCursorW(None, IDC_ARROW).map_err(|_| failed)?,
        hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
        lpszClassName: w!("AdaptiveWM.SmartTray"),
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return Err(failed);
    }
    let dpi = GetDpiForSystem() as i32;
    let scale = (dpi as f64 / 96.)
        .min((GetSystemMetrics(SM_CXSCREEN) - 30) as f64 / 640.)
        .min((GetSystemMetrics(SM_CYSCREEN) - 90) as f64 / 488.);
    if scale < 0.5 {
        return Err("屏幕工作区过小。");
    }
    let px = |n: i32| (f64::from(n) * scale).round() as i32;
    let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = RECT {
        right: px(640),
        bottom: px(488),
        ..Default::default()
    };
    AdjustWindowRect(&mut rect, style, false).map_err(|_| failed)?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        wc.lpszClassName,
        w!("适窗   ·   智能适配"),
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
    let lead = font(16, 600);
    let secondary = font(14, 400);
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
    let label = |text: &str, id, box_, face| {
        // SS_NOPREFIX 保留程序名中的 &。单行结果在窄屏优先显示开头的结论。
        let extra = match id {
            RECENT_APP | RECENT_RESULT => 0x4080, // SS_ENDELLIPSIS | SS_NOPREFIX
            _ => 0x80,
        };
        child(w!("STATIC"), text, id, box_, WINDOW_STYLE(extra), face)
    };
    let button = |text, id, box_| child(w!("BUTTON"), text, id, box_, WS_TABSTOP, body);
    label("新窗口智能适配", 1, [26, 20, 320, 36], heading)?;
    button("暂停全部", TOGGLE, [488, 20, 124, 36])?;
    label("正在读取应用列表…", STATUS, [28, 63, 584, 45], body)?;
    label("应用管理", 3, [28, 117, 100, 26], body)?;
    options::setup(child, body)?;
    button("添加应用…", ADD, [466, 108, 146, 36])?;
    child(
        w!("LISTBOX"),
        "",
        LIST,
        [28, 183, 584, 82],
        WS_TABSTOP
            | WS_BORDER
            | WS_VSCROLL
            | WINDOW_STYLE((LBS_NOINTEGRALHEIGHT | LBS_NOTIFY) as u32),
        body,
    )?;
    button("停用所选", ITEM, [28, 273, 130, 34])?;
    button("移除", REMOVE, [166, 273, 90, 34])?;
    button("用这次试调…", USE_TRIAL, [264, 273, 112, 34])?;
    button("收起到托盘", TRAY, [384, 273, 134, 34])?;
    button("退出", EXIT, [526, 273, 86, 34])?;
    label("", TRIAL_HINT, [28, 311, 584, 22], secondary)?;
    label("最近自动开窗", 5, [28, 338, 110, 24], lead)?;
    label("", RECENT_APP, [142, 339, 470, 24], body)?;
    label("", RECENT_RESULT, [28, 364, 584, 26], lead)?;
    label("", COMPARISON, [28, 393, 584, 42], secondary)?;
    label("", 4, [28, 444, 584, 42], secondary)?;
    key_page::setup(hwnd, body, heading, child)?;
    refresh_buttons(hwnd);
    let raw = hwnd.0 as usize;
    let (tx, rx) = mpsc::channel();
    RX.replace(Some(rx));
    let ctrl = Controller::new(0, move |event| {
        if tx.send(event).is_ok() {
            let _ = PostMessageW(HWND(raw as _), UPDATE, WPARAM(0), LPARAM(0));
        }
    })?;
    CONTROL.replace(Some(ctrl));
    tray::install(hwnd);
    tray_button(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    let mut msg = MSG::default();
    loop {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(failed),
            0 => break,
            _ if msg.message == WM_HOTKEY || !IsDialogMessageW(hwnd, &msg).as_bool() => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            _ => {}
        }
    }
    CONTROL.take();
    for face in [body, heading, lead, secondary] {
        let _ = DeleteObject(face);
    }
    Ok(())
}

fn send(action: impl FnOnce(&Controller)) {
    CONTROL.with_borrow(|slot| {
        if let Some(c) = slot {
            action(c);
        }
    });
}

pub(super) unsafe fn text(hwnd: HWND, id: i32, msg: &str) {
    if let Ok(ctrl) = GetDlgItem(hwnd, id) {
        let _ = SetWindowTextW(ctrl, &HSTRING::from(msg));
    }
}

unsafe fn tray_button(hwnd: HWND) {
    text(
        hwnd,
        TRAY,
        if tray::ready() {
            "收起到托盘"
        } else {
            "最小化"
        },
    );
}
unsafe fn selected(hwnd: HWND) -> Option<Row> {
    let list = GetDlgItem(hwnd, LIST).ok()?;
    let i = SendMessageW(list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
    ROWS.with_borrow(|r| r.get(i).cloned())
}
unsafe fn recent(hwnd: HWND, opening: Option<&Opening>) {
    let [app, result, comparison] = Opening::lines(opening);
    text(hwnd, RECENT_APP, app);
    text(hwnd, COMPARISON, comparison);
    text(hwnd, RECENT_RESULT, result);
}
unsafe fn entries(hwnd: HWND, rows: Vec<Row>, active: bool, reset: bool) {
    if !reset {
        ROWS.replace(rows);
        refresh_buttons(hwnd);
        return;
    }
    ACTIVE.set(active);
    let Ok(list) = GetDlgItem(hwnd, LIST) else {
        return;
    };
    let previous = selected(hwnd).map(|r| r.key);
    SendMessageW(list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
    for row in &rows {
        let name = HSTRING::from(row.label(active));
        SendMessageW(
            list,
            LB_ADDSTRING,
            WPARAM(0),
            LPARAM(name.as_ptr() as isize),
        );
    }
    let i = rows
        .iter()
        .position(|r| Some(&r.key) == previous.as_ref())
        .unwrap_or(0);
    SendMessageW(list, LB_SETCURSEL, WPARAM(i), LPARAM(0));
    recent(hwnd, None);
    text(
        hwnd,
        TOGGLE,
        if active {
            "暂停全部"
        } else {
            "恢复适配"
        },
    );
    let count = rows.iter().filter(|r| r.enabled).count();
    let status = if rows.is_empty() {
        "点击「添加应用」，选择一款正在使用的软件。无需手动调整大小。".into()
    } else if !active {
        "自动适配已暂停。恢复后只处理启用的应用，已打开的窗口保持不动。".into()
    } else if count == 0 {
        "所有应用已停用。选择一款应用，点击「启用所选」。".into()
    } else {
        format!("正在为 {count} 款应用待命。只处理新打开的普通前台窗口。")
    };
    text(hwnd, STATUS, &status);
    ROWS.replace(rows);
    refresh_buttons(hwnd);
}
unsafe fn update(hwnd: HWND, event: Notice) {
    match event {
        Notice::Stopped => {
            let _ = DestroyWindow(hwnd);
        }
        _ if STOPPING.get() => {}
        Notice::Choices(names) => {
            let choice = if IsWindowVisible(hwnd).as_bool() {
                modal::show(Some(hwnd), || tray::choose(hwnd, &names))
            } else {
                None
            };
            REQUEST.set(choice.is_some());
            send(|c| c.choose(choice));
        }
        Notice::Confirm(msg) => {
            let yes = question(hwnd, &msg);
            REQUEST.set(yes);
            send(|c| c.confirm(yes));
        }
        Notice::State(rows, active, reset) => entries(hwnd, rows, active, reset),
        Notice::TrialQuestion(msg) => {
            let yes = question(hwnd, &msg);
            send(|c| c.confirm(yes));
        }
        Notice::TrialStatus(status) => {
            REQUEST.set(false);
            text(hwnd, STATUS, status);
        }
        Notice::Saved => {
            REQUEST.set(false);
            text(
                hwnd,
                STATUS,
                if ACTIVE.get() {
                    "应用已授权。下次打开同类窗口，会按当时的情况重新判断。"
                } else {
                    "应用已添加。全局暂停中，点「恢复适配」后生效。"
                },
            );
        }
        Notice::Automatic(latest) => recent(hwnd, latest.upgrade().as_deref()),
        Notice::FitDone(result) => {
            REQUEST.set(false);
            match result {
                Ok(Trial::Kept) => receipt(hwnd, feedback::Reply::Kept),
                Ok(Trial::Adjusted(summary)) => receipt(hwnd, feedback::Reply::Adjusted(&summary)),
                Err(reason) => receipt(hwnd, reason),
            }
        }
        Notice::UndoFailed(reason) => {
            REQUEST.set(false);
            receipt(hwnd, reason);
        }
        Notice::Undone => {
            REQUEST.set(false);
            receipt(hwnd, feedback::Reply::Undone);
        }
        Notice::Problem(reason) => {
            text(hwnd, STATUS, reason);
            if REQUEST.get() || ROWS.with_borrow(Vec::is_empty) {
                modal::problem(Some(hwnd), reason);
                REQUEST.set(false);
            } else {
                tray::show(hwnd);
            }
        }
    }
}
unsafe fn receipt<'a>(hwnd: HWND, result: impl Into<feedback::Reply<'a>>) {
    let result = result.into();
    let msg = result.text();
    // 忙碌提示不能替前一个操作消费它的目标。
    let origin = if REQUEST.get() { 0 } else { ORIGIN.take() };
    let changed = origin != 0 && origin != foreground();
    let previous = if changed { "上一窗口   ·   " } else { "" };
    let status = match result {
        feedback::Reply::Adjusted(_) | feedback::Reply::Kept => {
            format!("主动试调 · {previous}{msg}")
        }
        _ => format!("{previous}{msg}"),
    };
    text(hwnd, STATUS, &status);
    if feedback::show(HWND(origin as _), result).is_none() {
        let msg = if changed || (origin != 0 && origin != foreground()) {
            feedback::PREVIOUS
        } else {
            msg
        };
        if GetDlgItem(hwnd, key_page::STATUS).is_ok_and(|ctrl| IsWindowVisible(ctrl).as_bool()) {
            text(hwnd, key_page::STATUS, msg);
        }
        tray::fallback(hwnd, msg);
    }
}

unsafe fn command(hwnd: HWND, id: i32) {
    if !key_page::available() && matches!(id, ADD | ITEM | TOGGLE) {
        tray::show(hwnd);
        key_page::command(hwnd, key_page::OPEN);
        return;
    }
    match id {
        key_page::OPEN | 300..=317 => key_page::command(hwnd, id),
        ADD => {
            REQUEST.set(true);
            send(Controller::choices);
        }
        TRAY => {
            let _ = ShowWindow(hwnd, if tray::ready() { SW_HIDE } else { SW_MINIMIZE });
        }
        TOGGLE if !ROWS.with_borrow(Vec::is_empty) => {
            let enable = !ACTIVE.get();
            if enable && REQUEST.get() {
                return;
            }
            if !enable
                || question(
                    hwnd,
                    "恢复列表中已启用应用的新窗口智能适配？已停用的应用保持停用。",
                )
            {
                send(|c| c.enable(enable));
            }
        }
        USE_TRIAL => options::use_trial(hwnd),
        ITEM | REMOVE => {
            if let Some(row) = selected(hwnd) {
                let label = row.label(ACTIVE.get());
                if id == REMOVE {
                    if question(
                        hwnd,
                        &format!("移除此应用的自动适配授权？已打开的窗口不变。\n\n{label}"),
                    ) {
                        send(|c| c.forget(row.key));
                    }
                } else if row.enabled
                    || question(hwnd, &format!("重新启用此应用原有的授权？\n\n{label}"))
                {
                    send(|c| c.toggle(row.key, !row.enabled));
                }
            }
        }
        EXIT if question(hwnd, "退出适窗并清空本次撤销记录？应用列表会保留在本机。") =>
        {
            STOPPING.set(true);
            recent(hwnd, None);
            tray::show(hwnd);
            text(hwnd, STATUS, "正在停止…");
            send(Controller::stop);
        }
        _ => {}
    }
}

unsafe extern "system" fn proc(hwnd: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ready = !STOPPING.get() && !QUESTION.get() && !REQUEST.get();
    match event {
        WM_CTLCOLORSTATIC => {
            let dc = HDC(w.0 as _);
            SetBkMode(dc, TRANSPARENT);
            let ink = match GetDlgCtrlID(HWND(l.0 as _)) {
                1 | 3 | RECENT_RESULT => 0x00191b1c,
                COMPARISON | 4 => 0x005e666a,
                5 => 0x00905c26,
                _ => 0x004b5240,
            };
            SetTextColor(dc, COLORREF(ink));
            return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
        }
        UPDATE if modal::defer_notice() => {}
        UPDATE => {
            while let Some(event) = RX.with_borrow(|r| r.as_ref()?.try_recv().ok()) {
                update(hwnd, event);
            }
        }
        tray::CALLBACK if !QUESTION.get() && w.0 == 1 => match l.0 as u32 {
            WM_LBUTTONUP => tray::show(hwnd),
            WM_RBUTTONUP if STOPPING.get() => tray::show(hwnd),
            WM_RBUTTONUP => {
                let generation = || CONTROL.with_borrow(|c| c.as_ref().map(Controller::generation));
                let opened = generation();
                let items = ROWS.with_borrow(|rows| menu::items(rows, ACTIVE.get(), ready));
                let labels: Vec<_> = items.iter().map(|(label, _)| label).collect();
                let picked = modal::show(Some(hwnd), || tray::choose(hwnd, &labels));
                match menu::picked(items, picked, opened == generation()) {
                    Some(Action::Manage) => tray::show(hwnd),
                    Some(Action::Toggle) => command(hwnd, TOGGLE),
                    Some(Action::Exit) => command(hwnd, EXIT),
                    Some(Action::Trial(key, id)) => {
                        REQUEST.set(true);
                        send(|c| c.use_trial(key, Choice::Offer(id)));
                    }
                    None => {}
                }
            }
            _ => {}
        },
        e if tray::restart(e) && !STOPPING.get() => {
            tray::install(hwnd);
            tray_button(hwnd);
        }
        WM_HOTKEY if QUESTION.get() => {}
        WM_HOTKEY if !STOPPING.get() => {
            let Some(action) = key_page::action(w.0 as i32, l.0 as usize) else {
                return LRESULT(0);
            };
            if !ready {
                receipt(hwnd, "上一次操作还在处理中，请稍候");
                return LRESULT(0);
            }
            let raw = foreground();
            if raw == 0 || raw == hwnd.0 as usize {
                receipt(hwnd, "请先切到要操作的应用窗口");
                return LRESULT(0);
            }
            REQUEST.set(true);
            if matches!(action, 0 | 2) {
                ORIGIN.set(raw);
            }
            match action {
                0 => send(|c| c.fit(raw)),
                1 => send(|c| c.select(raw)),
                2 => send(|c| c.undo(raw)),
                _ => REQUEST.set(false),
            }
        }
        WM_COMMAND if !STOPPING.get() && l.0 != 0 => {
            let id = (w.0 & 0xffff) as i32;
            if GetDlgItem(hwnd, id).is_ok_and(|b| b.0 as isize == l.0) {
                // 原生复选框已自行翻转。在途操作和确认框不能吞掉用户的取消。
                if matches!(id, LESS_RESIZE | CHECK_MINIMUM) && w.0 >> 16 == 0 {
                    options::changed(hwnd);
                } else if id == LIST {
                    refresh_buttons(hwnd);
                } else if QUESTION.get() && !(id == TOGGLE && ACTIVE.get()) {
                    return LRESULT(0);
                } else if w.0 >> 16 == 0
                    && (ready || matches!(id, EXIT | TRAY) || (id == TOGGLE && ACTIVE.get()))
                {
                    command(hwnd, id);
                }
            }
        }
        WM_SIZE if w.0 == SIZE_MINIMIZED as usize && !QUESTION.get() && tray::ready() => {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        WM_CLOSE if !QUESTION.get() => {
            if STOPPING.get() {
                if question(hwnd, "仍在停止。强制退出将失去撤销记录，确定退出吗？")
                {
                    let _ = DestroyWindow(hwnd);
                }
            } else if tray::ready() {
                command(hwnd, TRAY);
            } else {
                command(hwnd, EXIT);
            }
        }
        WM_CLOSE => {}
        WM_DESTROY => {
            tray::remove(hwnd);
            key_page::stop();
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, event, w, l),
    }
    LRESULT(0)
}
