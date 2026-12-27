//! 托盘和应用管理。只注册显式快捷操作，不监视打字。自动动作只更新面板，不弹窗或抢焦点。
mod groups;
mod layout;
mod modal;
mod options;
mod paint;
mod surface;

use super::{
    engine::{Controller, Notice, Row, Trial},
    feedback, key_page,
    menu::{self, Action},
    recent::Opening,
    scope::Exception,
    target::foreground,
    tray,
    trials::Choice,
};
use crate::{ensure_and_verify_pm_v2, SingleInstanceGuard};
pub(super) use layout::{badge, section, switch_page};
use modal::{question, QUESTION};
use options::{refresh_buttons, selected, selection};
use options::{CHECK_MINIMUM, LESS_RESIZE, TRIAL_HINT, USE_TRIAL};
use std::{
    cell::{Cell, RefCell},
    sync::mpsc::{self, Receiver},
    time::Instant,
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

const COMPARISON: i32 = 2;
const RECENT_APP: i32 = 6;
const RECENT_RESULT: i32 = 7;
const BADGE: i32 = 8;
const EMPTY: i32 = 9;
const GUIDE: i32 = 10;
const SCOPE: i32 = 11;
const COUNT: i32 = 12;
const BRAND: i32 = 13;
const HEADLINE: i32 = 14;
const INTRO: i32 = 15;
const SELECTED_APP: i32 = 214;
const HOME: i32 = 215;
const APPS: i32 = 216;
const ALL: i32 = 218;
const LIST: i32 = 201;
const TOGGLE: i32 = 202;
const REMOVE: i32 = 203;
const EXIT: i32 = 204;
const ADD: i32 = 206;
const ITEM: i32 = 207;
const TRAY: i32 = 208;
pub(super) const STATUS: i32 = 205;
const UPDATE: u32 = WM_APP + 10;
// 三条自定义消息同属面板，重号会使托盘单击和右键悄悄落入编组回调。
const _: () = {
    assert!(UPDATE >= WM_APP && tray::CALLBACK >= WM_APP && groups::EVENT >= WM_APP);
    assert!(UPDATE < 0xc000 && tray::CALLBACK < 0xc000 && groups::EVENT < 0xc000);
    assert!(UPDATE != tray::CALLBACK && UPDATE != groups::EVENT && tray::CALLBACK != groups::EVENT);
};

thread_local! {
    static CONTROL:RefCell<Option<Controller>>=const{RefCell::new(None)};
    static RX:RefCell<Option<Receiver<Notice>>>=const{RefCell::new(None)};
    static ROWS:RefCell<Vec<Row>>=const{RefCell::new(Vec::new())};
    static REBUILDING:Cell<bool>=const{Cell::new(false)};
    static BROAD:Cell<bool>=const{Cell::new(false)};
    static ACTIVE:Cell<bool>=const{Cell::new(false)};
    static STOPPING:Cell<bool>=const{Cell::new(false)};
    static ORIGIN:Cell<usize>=const{Cell::new(0)};
    static MENU:Cell<Option<Instant>>=const{Cell::new(None)};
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
    let hwnd = layout::create(instance, wc.lpszClassName)?;
    key_page::setup(hwnd);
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
    groups::finish();
    CONTROL.take();
    layout::release();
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
unsafe fn recent(hwnd: HWND, opening: Option<&Opening>) {
    let [app, result, comparison] = Opening::lines(opening);
    text(hwnd, RECENT_APP, app);
    text(hwnd, COMPARISON, comparison);
    text(hwnd, RECENT_RESULT, result);
}
unsafe fn entries(hwnd: HWND, rows: Vec<Row>, active: bool, all: bool, reset: bool) {
    if !reset {
        ROWS.replace(rows);
        refresh_buttons(hwnd);
        return;
    }
    ACTIVE.set(active);
    BROAD.set(all);
    let Ok(list) = GetDlgItem(hwnd, LIST) else {
        return;
    };
    let previous = selection(hwnd).map(|s| s.row.key);
    let top = SendMessageW(list, LB_GETTOPINDEX, WPARAM(0), LPARAM(0));
    // 恢复滚动位置和选中行会同步触发列表回调。等原生行与 ROWS 都换好后再刷新一次。
    let nested = REBUILDING.replace(true);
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
    if !rows.is_empty() {
        SendMessageW(list, LB_SETTOPINDEX, WPARAM(top.0 as usize), LPARAM(0));
        SendMessageW(list, LB_SETCURSEL, WPARAM(i), LPARAM(0));
    }
    recent(hwnd, None);
    text(
        hwnd,
        TOGGLE,
        if active {
            "暂停适配"
        } else {
            "恢复适配"
        },
    );
    let count = rows.iter().filter(|r| r.enabled).count();
    let status = if all && active {
        "只在新窗口打开时判断。原本合适、你已开始操作或把握不足时，保持原样。".into()
    } else if all {
        "自动适配已暂停。仍可试调当前窗口，或撤销这扇窗的调整。".into()
    } else if rows.is_empty() {
        layout::intro().into()
    } else if !active {
        "自动适配已暂停。恢复后只处理启用的应用，已打开的窗口保持不动。".into()
    } else if count == 0 {
        "所有应用已停用。选择一款应用，点击「启用所选」。".into()
    } else {
        format!("正在为 {count} 款应用待命。只处理新打开的普通前台窗口。")
    };
    text(hwnd, STATUS, &status);
    ROWS.replace(rows);
    REBUILDING.set(nested);
    layout::show_rows(hwnd);
    refresh_buttons(hwnd);
}
unsafe fn update(hwnd: HWND, event: Notice) {
    match event {
        Notice::Stopped => {
            let _ = DestroyWindow(hwnd);
        }
        _ if STOPPING.get() => {}
        Notice::Menu(at, asked, actions) => {
            if MENU.get() == Some(at)
                && at.elapsed().as_millis() < 1000
                && !REQUEST.get()
                && generation() == Some(asked)
            {
                MENU.set(None);
                popup(hwnd, true, actions);
            }
        }
        Notice::ExceptionStatus(status) => text(hwnd, STATUS, status),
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
        Notice::State(rows, active, all, reset) => entries(hwnd, rows, active, all, reset),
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
            let hidden = !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool();
            if hidden || REQUEST.get() || ROWS.with_borrow(Vec::is_empty) {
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

fn can_pause() -> bool {
    BROAD.get() || !ROWS.with_borrow(Vec::is_empty)
}

unsafe fn change_scope(hwnd: HWND) {
    if BROAD.get() {
        send(|c| c.all(false));
        return;
    }
    let ready = || !REQUEST.get() && !STOPPING.get() && key_page::available();
    if !ready() {
        return;
    }
    let resume = if !ACTIVE.get() && !ROWS.with_borrow(Vec::is_empty) {
        "同时恢复列表里已启用的单独授权。"
    } else {
        ""
    };
    let Some(asked) = generation() else { return };
    let prompt = format!(
        "本次运行中，为所有符合条件的新窗口开启智能适配？\n\n\
         无需逐个添加应用。只在有明显改善时自动调整大小和位置，可能放大或缩小。缩小前会向应用核对尺寸下限。只看外框，无法确认里面的内容是否完整。应用可能记住调整。\n\n\
         {resume}已添加的应用仍按单独授权处理，已停用和本次移除的应用会跳过。\n\n\
         可用「撤销本窗」恢复，也可随时暂停或在首页、托盘结束全局适配。已打开的窗口保持不动，退出后此次许可失效。"
    );
    if question(hwnd, &prompt) && Some(asked) == generation() && !BROAD.get() && ready() {
        send(|c| c.all(true));
    }
}

unsafe fn command(hwnd: HWND, id: i32) {
    if !key_page::available() && (matches!(id, ADD | ITEM | TOGGLE) || (id == ALL && !BROAD.get()))
    {
        tray::show(hwnd);
        key_page::command(hwnd, key_page::OPEN);
        return;
    }
    match id {
        HOME | APPS | groups::PAGE => layout::navigate(hwnd, id),
        groups::SWITCH if layout::view().page() == groups::PAGE => groups::toggle(hwnd),
        ALL => change_scope(hwnd),
        key_page::OPEN if layout::view().editing => {}
        key_page::OPEN | 300..=317 => key_page::command(hwnd, id),
        ADD => {
            REQUEST.set(true);
            send(Controller::choices);
        }
        TRAY => {
            let _ = ShowWindow(hwnd, if tray::ready() { SW_HIDE } else { SW_MINIMIZE });
        }
        TOGGLE if can_pause() => {
            let enable = !ACTIVE.get();
            if enable && REQUEST.get() {
                return;
            }
            if !enable
                || question(
                    hwnd,
                    if BROAD.get() {
                        "恢复对所有合格新窗口的智能适配？单独授权继续优先，已停用和本次移除的应用仍会跳过。"
                    } else {
                        "恢复列表中已启用应用的新窗口智能适配？已停用的应用保持停用。"
                    },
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
                        &format!("移除此应用的自动适配授权？本次运行不再自动处理它，已打开的窗口不变。\n\n{label}"),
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
        EXIT if question(
            hwnd,
            "退出适窗并结束本次编组、清空撤销记录？应用列表会保留在本机。",
        ) =>
        {
            STOPPING.set(true);
            groups::stop();
            recent(hwnd, None);
            tray::show(hwnd);
            text(hwnd, STATUS, "正在停止…");
            send(Controller::stop);
        }
        _ => {}
    }
}

fn generation() -> Option<u64> {
    CONTROL.with_borrow(|c| c.as_ref().map(Controller::generation))
}

unsafe fn popup(hwnd: HWND, ready: bool, actions: Vec<Exception>) {
    let opened = generation();
    let ready = ready && key_page::available();
    let items =
        ROWS.with_borrow(|rows| menu::items(rows, ACTIVE.get(), ready, BROAD.get(), actions));
    let labels: Vec<_> = items.iter().map(|(label, _)| label).collect();
    let picked = modal::show(Some(hwnd), || tray::choose(hwnd, &labels));
    if STOPPING.get() {
        return;
    }
    match menu::picked(items, picked, opened == generation()) {
        Some(Action::Scope(enable)) if enable != BROAD.get() && !REQUEST.get() => {
            change_scope(hwnd)
        }
        Some(Action::Scope(_)) => {}
        Some(Action::Manage) => tray::show(hwnd),
        Some(Action::Toggle) => command(hwnd, TOGGLE),
        Some(Action::Exit) => command(hwnd, EXIT),
        Some(Action::Exception(action)) => send(|c| c.exception(action)),
        Some(Action::Trial(key, id)) => {
            REQUEST.set(true);
            send(|c| c.use_trial(key, Choice::Offer(id)));
        }
        None => {}
    }
}

unsafe extern "system" fn proc(hwnd: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ready = !STOPPING.get() && !QUESTION.get() && !REQUEST.get();
    if matches!(
        event,
        WM_DESTROY
            | WM_DPICHANGED
            | WM_THEMECHANGED
            | WM_SETTINGCHANGE
            | WM_DISPLAYCHANGE
            | WM_SYSCOLORCHANGE
    ) || (event == WM_SHOWWINDOW && w.0 == 0)
        || (event == WM_SIZE && w.0 == SIZE_MINIMIZED as usize)
    {
        paint::motion::reset(hwnd);
    }
    match event {
        WM_TIMER if w.0 == paint::motion::TIMER => paint::motion::tick(hwnd),
        WM_PAINT | WM_PRINTCLIENT => return paint::render(hwnd, event, w, 0),
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONDOWN if !STOPPING.get() && !QUESTION.get() => {
            layout::focus_field(hwnd, l);
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => return paint::colors(HDC(w.0 as _), HWND(l.0 as _)),
        WM_DPICHANGED if l.0 != 0 => {
            layout::resize(hwnd, (w.0 & 0xffff) as u32, *(l.0 as *const RECT))
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            layout::settings(hwnd, event, w);
            return DefWindowProcW(hwnd, event, w, l);
        }
        groups::EVENT if !STOPPING.get() => groups::update(hwnd),
        UPDATE if modal::defer_notice() => {}
        UPDATE => {
            while let Some(event) = RX.with_borrow(|r| r.as_ref()?.try_recv().ok()) {
                update(hwnd, event);
            }
        }
        tray::CALLBACK if !QUESTION.get() && w.0 == 1 => match l.0 as u32 {
            WM_LBUTTONUP => {
                MENU.set(None);
                tray::show(hwnd);
            }
            WM_RBUTTONUP if STOPPING.get() => tray::show(hwnd),
            // 先让工作线程送达此前的暂停、结束和初始列表，再为这次右键生成菜单。
            WM_RBUTTONUP if ready => {
                let at = Instant::now();
                MENU.set(Some(at));
                send(|c| c.menu(at));
            }
            WM_RBUTTONUP => popup(hwnd, ready, Vec::new()),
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
                if key_page::FIELDS.contains(&id) {
                    if w.0 >> 16 == EN_CHANGE as usize {
                        key_page::edited(hwnd);
                    }
                } else if matches!(id, LESS_RESIZE | CHECK_MINIMUM) && w.0 >> 16 == 0 {
                    options::changed(hwnd);
                } else if id == LIST {
                    refresh_buttons(hwnd);
                } else if id == ALL && BROAD.get() && w.0 >> 16 == 0 {
                    change_scope(hwnd);
                } else if QUESTION.get() && !(id == TOGGLE && ACTIVE.get()) {
                    return LRESULT(0);
                } else if w.0 >> 16 == 0
                    && (ready || matches!(id, EXIT | TRAY) || (id == TOGGLE && ACTIVE.get()))
                {
                    command(hwnd, id);
                }
            }
        }
        WM_SIZE if w.0 == SIZE_RESTORED as usize => layout::restored(hwnd),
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
            groups::stop();
            tray::remove(hwnd);
            key_page::stop();
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, event, w, l),
    }
    LRESULT(0)
}
