//! 仅从本进程会话取请求。伪造唤醒消息或重复唤醒不能构造、改写或重复执行动作。
use super::*;
use crate::tray_session::control::{Action, Request, Route};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(super) const WAKE: u32 = WM_APP + 13;
const _: () = assert!(WAKE != UPDATE && WAKE != tray::CALLBACK && WAKE != groups::EVENT);

thread_local! {
    static PROMPT: RefCell<Option<(HWND, Arc<AtomicBool>)>> = const { RefCell::new(None) };
    static ROUTE: RefCell<Option<Route>> = const { RefCell::new(None) };
}

pub(super) struct Connection;

impl Drop for Connection {
    fn drop(&mut self) {
        disconnect();
    }
}

pub(super) fn disconnect() {
    if let Some(route) = ROUTE.take() {
        route.disconnect();
    }
}

pub(super) fn connect(route: Route, ctrl: &Controller, raw: usize) -> Connection {
    route.attach(ctrl.counter(), move || unsafe {
        PostMessageW(HWND(raw as _), WAKE, WPARAM(0), LPARAM(0)).is_ok()
    });
    ROUTE.replace(Some(route));
    Connection
}

fn validate(request: &Request) -> Result<(), &'static str> {
    if STOPPING.get() {
        return Err("unavailable");
    }
    let confirm = request.action.needs_confirmation();
    let busy =
        QUESTION.get() || REQUEST.get() || REBUILDING.get() || (confirm && !key_page::available());
    request.valid(generation().ok_or("unavailable")?, mode(), busy)?;
    if !confirm {
        return Ok(());
    }
    let current = CONTROL.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|c| c.consent(SHOWN.get()).current())
    });
    if !current {
        send(Controller::sync_scope);
        return Err("conflict");
    }
    Ok(())
}

unsafe fn confirm(hwnd: HWND, request: &mut Request) -> Result<(), &'static str> {
    validate(request)?;
    if request.action == Action::Resume {
        let broad = BROAD.get();
        // 独立隐藏所有者仅用于定位本次弹窗。主面板在等待期间仍可撤权。
        // 以点击处所在屏为锚点。托盘和快捷键可召回这一扇确认框。
        let mut point = windows::Win32::Foundation::POINT::default();
        GetCursorPos(&mut point).map_err(|_| "unavailable")?;
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WS_POPUP,
            point.x,
            point.y,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .map_err(|_| "unavailable")?;
        PROMPT.replace(Some((owner, request.page())));
        let answer = validate(request).and_then(|_| modal::resume_question(hwnd, Some(owner)));
        PROMPT.take();
        let _ = DestroyWindow(owner);
        let answer = answer?;
        validate(request)?;
        if broad != BROAD.get() {
            return Err("conflict");
        }
        if !answer {
            return Err("cancelled");
        }
        request.confirmed_scope = Some(broad);
    }
    Ok(())
}

// 不依赖可复用的标题或类名。只召回本次管理页的弹窗，不干扰其他原生确认。
pub(super) unsafe fn recall(cancel: bool) {
    let Some((owner, page)) = PROMPT.with_borrow(|slot| slot.clone()) else {
        return;
    };
    let Ok(dialog) = GetWindow(owner, GW_ENABLEDPOPUP) else {
        return;
    };
    if dialog != owner && GetWindow(dialog, GW_OWNER) == Ok(owner) {
        if cancel || !page.load(Ordering::Acquire) {
            let _ = SendMessageW(dialog, WM_CLOSE, WPARAM(0), LPARAM(0));
        } else {
            tray::show(dialog);
        }
    }
}

pub(super) unsafe fn receive(hwnd: HWND) {
    if let Some(page) = PROMPT.with_borrow(|slot| slot.as_ref().map(|(_, page)| page.clone())) {
        if !page.load(Ordering::Acquire) {
            recall(true);
        }
        return;
    }
    if !QUESTION.get() && !REBUILDING.get() {
        drain_notices(hwnd);
    }
    let Some(mut request) = ROUTE.with_borrow(|slot| slot.as_ref()?.take()) else {
        return;
    };
    // 跨原生确认不持有控制器、路由锁或 RefCell 借用。
    match confirm(hwnd, &mut request) {
        Ok(()) => send(|c| c.manage(request)),
        Err(outcome) => request.finish(outcome),
    }
}
