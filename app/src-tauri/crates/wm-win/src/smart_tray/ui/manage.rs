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
    let busy = QUESTION.get() || REQUEST.get() || REBUILDING.get() || !key_page::available();
    request.valid(generation().ok_or("unavailable")?, mode(), busy)?;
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
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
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

pub(super) unsafe fn receive(hwnd: HWND) {
    // 页面退出时只取消自己那一个原生确认，不关闭其他对话框。
    let prompt = PROMPT.with_borrow(|slot| slot.clone());
    if let Some((owner, live)) = prompt {
        if !live.load(Ordering::Acquire) {
            if let Ok(dialog) = GetWindow(owner, GW_ENABLEDPOPUP) {
                if dialog != owner && GetWindow(dialog, GW_OWNER) == Ok(owner) {
                    let _ = SendMessageW(dialog, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        return;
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
