//! 仅从本进程会话取请求。伪造唤醒消息或重复唤醒不能构造、改写或重复执行动作。
use super::super::rule_menu::{Dialog, Interrupt, Operation, Pick};
use super::*;
use crate::tray_session::{
    control::{groups::GroupState, Action, Request, Route},
    Invalidate,
};
type Link = (Route, Invalidate);
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(super) const WAKE: u32 = WM_APP + 13;
const _: () = assert!(WAKE != UPDATE && WAKE != tray::CALLBACK && WAKE != groups::EVENT);

thread_local! {
    static RULE: Dialog<(Box<Row>, u64)> = const { Dialog::new() };
    static MENU: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
    static PROMPT: RefCell<Option<(HWND, Arc<AtomicBool>)>> = const { RefCell::new(None) };
    static ROUTE: RefCell<Option<Link>> = const { RefCell::new(None) };
}

pub(super) struct Connection;

impl Drop for Connection {
    fn drop(&mut self) {
        disconnect();
    }
}

pub(super) fn disconnect() {
    if let Some((route, _)) = ROUTE.take() {
        route.disconnect();
    }
}

pub(super) fn connect(link: Link, ctrl: &Controller, raw: usize) -> Connection {
    link.0.attach(ctrl.counter(), move || unsafe {
        PostMessageW(HWND(raw as _), WAKE, WPARAM(0), LPARAM(0)).is_ok()
    });
    ROUTE.replace(Some(link));
    hotkeys_changed();
    Connection
}

pub(in crate::smart_tray) fn hotkeys_changed() {
    if let Some((route, invalidate)) = ROUTE.with_borrow(Clone::clone) {
        if route.publish_hotkeys(
            key_page::active(),
            key_page::problem(),
            key_page::saved_disabled(),
        ) {
            invalidate();
        }
    }
}

pub(super) fn group_changed(state: GroupState) {
    if let Some((route, invalidate)) = ROUTE.with_borrow(Clone::clone) {
        if route.publish_group(state) {
            invalidate();
        }
    }
}

fn validate(request: &Request) -> Result<(), &'static str> {
    if STOPPING.get() {
        return Err("unavailable");
    }
    let confirm = request.action.needs_confirmation();
    let busy = QUESTION.get()
        || REQUEST.get()
        || FIT_PENDING.get()
        || REBUILDING.get()
        || (confirm && !key_page::available());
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

unsafe fn with_owner(
    request: &Request,
    show: impl FnOnce(HWND) -> Result<bool, &'static str>,
) -> Result<bool, &'static str> {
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
    let answer = validate(request).and_then(|_| show(owner));
    PROMPT.take();
    let _ = DestroyWindow(owner);
    answer
}

unsafe fn confirm(hwnd: HWND, request: &mut Request) -> Result<(), &'static str> {
    validate(request)?;
    if request.action.needs_confirmation() || matches!(request.action, Action::Login(..)) {
        let broad = BROAD.get();
        let answer = with_owner(request, |owner| {
            if let Action::Login(enabled, _) = request.action {
                request.before_login_confirmation(generation().ok_or("unavailable")?)?;
                let prompt = if enabled {
                    "开启「登录 Windows 时启动适窗」？登录后适窗会在托盘运行，保持现有适配授权不变。"
                } else {
                    "关闭「登录 Windows 时启动适窗」？本次运行会继续，适配授权保持不变。"
                };
                modal::confirm(hwnd, Some(owner), prompt)
            } else if request.action == Action::Remember {
                modal::remember_question(hwnd, owner)
            } else if request.action == Action::Grant {
                modal::global_question(hwnd, Some(owner))
            } else {
                modal::resume_question(hwnd, Some(owner))
            }
        });
        let answer = answer?;
        validate(request)?;
        if broad != BROAD.get() {
            return Err("conflict");
        }
        if !answer {
            return Err("cancelled");
        }
        if matches!(request.action, Action::Login(..)) {
            request.confirm_login()?;
        } else {
            request.confirmed_scope = Some(broad);
        }
    }
    Ok(())
}

// 不依赖可复用的标题或类名。只召回本次管理页的弹窗，不干扰其他原生确认。
pub(super) unsafe fn recall(cancel: bool) {
    if let Some(page) = MENU.with_borrow(|slot| slot.clone()) {
        if cancel || !page.load(Ordering::Acquire) {
            let _ = EndMenu();
        }
        return;
    }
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
    if MENU.with_borrow(Option::is_some) {
        recall(false);
        return;
    }
    if let Some(page) = PROMPT.with_borrow(|slot| slot.as_ref().map(|(_, page)| page.clone())) {
        if !page.load(Ordering::Acquire) {
            recall(true);
        }
        return;
    }
    if !QUESTION.get() && !REBUILDING.get() {
        drain_notices(hwnd);
    }
    let Some((route, _)) = ROUTE.with_borrow(Clone::clone) else {
        return;
    };
    if route.take_home_failure() && !STOPPING.get() {
        // 慢启动期间用户可能已切走。只恢复可见的控制入口，不追焦、不覆盖已有错误。
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    let Some(mut request) = route.take() else {
        return;
    };
    // 和原生保存共用同一线程、同一注册器。原生面板可能在请求排队期间改过键。
    if let Action::Hotkeys { bindings, revision } = request.action {
        let outcome = match validate(&request).and_then(|_| route.hotkey_change(bindings, revision))
        {
            Ok(true) => key_page::apply_from_management(hwnd, bindings),
            Ok(false) => "settled",
            Err(outcome) => outcome,
        };
        request.finish(outcome);
        return;
    }
    // 编组和原生按钮共用消息线程。核对到执行间不让出控制，不向适配引擎发命令。
    if let Action::Groups { enabled, revision } = request.action {
        let result = validate(&request).and_then(|_| route.group_change(enabled, revision));
        match result {
            Ok(change) => {
                if change {
                    groups::set_enabled(hwnd, enabled);
                }
                request.finish("accepted");
            }
            Err(outcome) => request.finish(outcome),
        }
        return;
    }
    // 跨原生确认不持有控制器、路由锁或 RefCell 借用。
    match confirm(hwnd, &mut request) {
        Ok(()) => send(|c| c.manage(request, None)),
        Err(outcome) => request.finish(outcome),
    }
}

// 只在原生线程显示名称。过期菜单不能把项目序号套到更新后的名单上。
pub(super) unsafe fn exceptions(
    hwnd: HWND,
    request: Request,
    actions: Vec<Exception>,
    at: Instant,
) {
    if let Err(error) = validate(&request) {
        request.finish(error);
        return;
    }
    if at.elapsed().as_millis() >= 1000 {
        request.finish("conflict");
        return;
    }
    let items = if request.action == Action::Exclusions {
        actions
            .into_iter()
            .map(|action| {
                let verb = if action.restore {
                    "取消始终跳过"
                } else {
                    "始终跳过"
                };
                (
                    format!("{verb}    {}", action.name),
                    menu::Action::Exception(action),
                )
            })
            .collect()
    } else {
        menu::exceptions::<()>(actions)
    };
    let labels: Vec<_> = items.iter().map(|(label, _)| label).collect();
    MENU.replace(Some(request.page()));
    let picked = modal::show(Some(hwnd), || tray::try_choose(hwnd, &labels));
    MENU.take();
    if let Err(error) = validate(&request) {
        request.finish(error);
        return;
    }
    match picked {
        None => request.finish("unavailable"),
        Some(None) => request.finish("cancelled"),
        Some(Some(index)) => {
            if let Some((_, menu::Action::Exception(action))) = items.into_iter().nth(index) {
                send(|c| c.manage(request, Some(action)));
            } else {
                request.finish("conflict");
            }
        }
    }
}

// 只有管理页仍在前台才弹出。关页和重载沿用例外菜单的撤销通道。
pub(super) unsafe fn undo(hwnd: HWND, request: Request, (name, ticket): menu::undo::Offer) {
    if let Err(error) = validate(&request) {
        request.finish(error);
        return;
    }
    let page = foreground();
    if !request.can_open_undo(page) || !ticket.for_request(&request) {
        request.finish("conflict");
        return;
    }
    MENU.replace(Some(request.page()));
    let picked = modal::show(Some(hwnd), || tray::choose_undo(hwnd, &name, page));
    MENU.take();
    if let Err(error) = validate(&request) {
        request.finish(error);
        return;
    }
    match picked {
        None => request.finish("unavailable"),
        Some(None) => request.finish("cancelled"),
        Some(Some(Err(error))) => request.finish(error),
        Some(Some(Ok(selection))) => send(|c| c.management_undo(request, ticket, selection)),
    }
}

// 不能让一次旧菜单在关页、暂停或权限变化后对新名单生效。
fn rule_valid(request: &Request, pick: &Pick) -> Result<(), &'static str> {
    validate(request)?;
    if pick.operation == Operation::Enable && !key_page::available() {
        return Err("conflict");
    }
    Ok(())
}

// 普通确认仍沿用原来的防重入。规则确认中的收回动作立即生效，
// 只有本身需要点名确认的移除和退出才等旧弹窗消失再询问。
pub(super) unsafe fn interrupt_rule(hwnd: HWND, id: i32) -> bool {
    if !RULE.with(Dialog::active) {
        return false;
    }
    let action = match id {
        EXIT => Interrupt::Exit,
        TOGGLE if ACTIVE.get() => {
            send(Controller::pause);
            Interrupt::Revoked
        }
        ALL if BROAD.get() => {
            send(|c| c.all(false));
            Interrupt::Revoked
        }
        ITEM | REMOVE => {
            let (Some(row), Some(version)) = (selected(hwnd), generation()) else {
                return true;
            };
            if id == REMOVE {
                Interrupt::Remove((Box::new(row), version))
            } else if row.enabled {
                send(|c| c.toggle(row.key, false));
                Interrupt::Revoked
            } else {
                return true;
            }
        }
        _ => return false,
    };
    RULE.with(|dialog| dialog.interrupt(action));
    recall(true);
    true
}

unsafe fn rule_dialog<T>(
    hwnd: HWND,
    request: Request,
    show: impl FnOnce(&Request) -> T,
) -> Option<(Request, T)> {
    match RULE.with(|dialog| dialog.run(|| show(&request))) {
        Ok(answer) => Some((request, answer)),
        Err(action) => {
            request.finish("conflict");
            if !STOPPING.get() {
                match action {
                    Interrupt::Exit => command(hwnd, EXIT),
                    Interrupt::Remove((row, version)) if Some(version) == generation() => {
                        remove_rule(hwnd, *row, version)
                    }
                    _ => {}
                }
            }
            None
        }
    }
}

pub(super) unsafe fn rules(hwnd: HWND, request: Request, items: Vec<Pick>, at: Instant) {
    if let Err(code) = validate(&request) {
        request.finish(code);
        return;
    }
    if at.elapsed().as_millis() >= 1000 {
        request.finish("conflict");
        return;
    }
    let labels: Vec<_> = items.iter().map(Pick::label).collect();
    let Some((request, picked)) = rule_dialog(hwnd, request, |request| {
        MENU.replace(Some(request.page()));
        let picked = modal::show(Some(hwnd), || tray::try_choose(hwnd, &labels));
        MENU.take();
        picked
    }) else {
        return;
    };
    if let Err(code) = validate(&request) {
        request.finish(code);
        return;
    }
    let pick = match picked {
        None => return request.finish("unavailable"),
        Some(None) => return request.finish("cancelled"),
        Some(Some(i)) => items.into_iter().nth(i),
    };
    let Some(pick) = pick else {
        return request.finish("conflict");
    };
    if let Err(code) = rule_valid(&request, &pick) {
        return request.finish(code);
    }
    if pick.operation == Operation::Disable {
        send(|c| c.apply_rule(request, pick));
    } else {
        // 引擎重新读隐私名单和目标，不能用选单的旧文案直接弹确认框。
        send(|c| c.check_rule(request, pick));
    }
}

pub(super) unsafe fn rule_prompt(hwnd: HWND, request: Request, pick: Pick, at: Instant) {
    let Some(prompt) = pick.prompt() else {
        return request.finish("conflict");
    };
    if at.elapsed().as_millis() >= 1000 {
        return request.finish("conflict");
    }
    let Some((request, result)) = rule_dialog(hwnd, request, |request| {
        rule_valid(request, &pick)
            .and_then(|_| with_owner(request, |owner| modal::confirm(hwnd, Some(owner), &prompt)))
    }) else {
        return;
    };
    let result = result.and_then(|yes| rule_valid(&request, &pick).map(|_| yes));
    match result {
        Ok(true) => send(|c| c.apply_rule(request, pick)),
        Ok(false) => request.finish("cancelled"),
        Err(code) => request.finish(code),
    }
}
