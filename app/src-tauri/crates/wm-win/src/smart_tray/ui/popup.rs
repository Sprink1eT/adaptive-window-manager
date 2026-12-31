//! 从首页和托盘请求同一份快照，回复只交给最后一次请求的入口。
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Tray,
    Home,
}

thread_local! {
    static STATUS_PAGE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    static PENDING: Cell<Option<(Instant, Source)>> = const { Cell::new(None) };
}

/// 回调只在菜单所属的原生 UI 线程上注册和触发，独立入口没有管理页。
pub fn run_with_status(
    publisher: crate::tray_session::Publisher,
    login: bool,
    show: impl Fn() + 'static,
) {
    STATUS_PAGE.replace(Some(Box::new(show)));
    super::launch(Some(publisher), login);
    STATUS_PAGE.take();
}

pub(super) fn hosted() -> bool {
    STATUS_PAGE.with_borrow(Option::is_some)
}

pub(super) fn cancel() {
    PENDING.set(None);
}

pub(super) unsafe fn open(hwnd: HWND) {
    cancel();
    STATUS_PAGE.with_borrow(|page| {
        menu::open_default(page.as_deref(), STOPPING.get(), || tray::show(hwnd))
    });
}

pub(super) fn cancel_home() {
    if matches!(PENDING.get(), Some((_, Source::Home))) {
        cancel();
    }
}

pub(super) fn request(source: Source) {
    let at = Instant::now();
    PENDING.set(Some((at, source)));
    send(|c| c.menu(at, source == Source::Tray));
}

pub(super) unsafe fn at_home(hwnd: HWND) -> bool {
    layout::view().page() == HOME
        && BROAD.get()
        && ACTIVE.get()
        && key_page::available()
        && IsWindowVisible(hwnd).as_bool()
        && !IsIconic(hwnd).as_bool()
        && GetForegroundWindow() == hwnd
}

pub(super) unsafe fn reply(
    hwnd: HWND,
    at: Instant,
    asked: u64,
    actions: Vec<Exception>,
    undo: Option<menu::undo::Offer>,
) {
    let Some((sent, source)) = PENDING.get() else {
        return;
    };
    if sent != at {
        return;
    }
    cancel();
    if at.elapsed().as_millis() < 1000 && !REQUEST.get() && generation() == Some(asked) {
        show(hwnd, source, true, actions, undo);
    }
}

pub(super) unsafe fn show(
    hwnd: HWND,
    source: Source,
    ready: bool,
    actions: Vec<Exception>,
    undo: Option<menu::undo::Offer>,
) {
    let opened = generation();
    let checked_undo = ready
        && (key_page::problem() == Some("restart_required")
            || (key_page::available() && ACTIVE.get()));
    let ready = ready && key_page::available();
    let home = source == Source::Home;
    let items = if home {
        if !ready || !at_home(hwnd) {
            return;
        }
        menu::exceptions(actions)
    } else {
        let mut items =
            ROWS.with_borrow(|rows| menu::items(rows, ACTIVE.get(), ready, BROAD.get(), actions));
        if let Some(offer) = undo.filter(|_| checked_undo) {
            menu::undo::insert(&mut items, offer);
        }
        menu::with_status(items, hosted())
    };
    let picked = modal::show(Some(hwnd), || {
        if home {
            let labels: Vec<_> = items.iter().map(|(label, _)| label).collect();
            tray::choose_below(hwnd, EXCEPTIONS, &labels).map(|i| (i, None))
        } else {
            tray::choose_tray(hwnd, &items)
        }
    });
    if STOPPING.get() || (home && !at_home(hwnd)) {
        return;
    }
    let (picked, selection) = picked.unzip();
    match menu::picked(items, picked, opened == generation()) {
        Some(Action::UndoLast(ticket)) => {
            REQUEST.set(true);
            send(|c| c.undo_last(ticket, selection.flatten()));
        }
        Some(Action::Scope(enable)) if enable != BROAD.get() && !REQUEST.get() => {
            change_scope(hwnd)
        }
        Some(Action::Scope(_)) => {}
        Some(Action::Manage) => tray::show(hwnd),
        Some(Action::Status) => open(hwnd),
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
