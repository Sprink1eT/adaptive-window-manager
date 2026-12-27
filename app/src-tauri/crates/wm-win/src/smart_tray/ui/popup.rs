//! 从首页和托盘请求同一份快照，回复只交给最后一次请求的入口。
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Tray,
    Home,
}

thread_local! {
    static PENDING: Cell<Option<(Instant, Source)>> = const { Cell::new(None) };
}

pub(super) fn cancel() {
    PENDING.set(None);
}

pub(super) fn cancel_home() {
    if matches!(PENDING.get(), Some((_, Source::Home))) {
        cancel();
    }
}

pub(super) fn request(source: Source) {
    let at = Instant::now();
    PENDING.set(Some((at, source)));
    send(|c| c.menu(at));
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

pub(super) unsafe fn reply(hwnd: HWND, at: Instant, asked: u64, actions: Vec<Exception>) {
    let Some((sent, source)) = PENDING.get() else {
        return;
    };
    if sent != at {
        return;
    }
    cancel();
    if at.elapsed().as_millis() < 1000 && !REQUEST.get() && generation() == Some(asked) {
        show(hwnd, source, true, actions);
    }
}

pub(super) unsafe fn show(hwnd: HWND, source: Source, ready: bool, actions: Vec<Exception>) {
    let opened = generation();
    let ready = ready && key_page::available();
    let home = source == Source::Home;
    let items = if home {
        if !ready || !at_home(hwnd) {
            return;
        }
        menu::exceptions(actions)
    } else {
        ROWS.with_borrow(|rows| menu::items(rows, ACTIVE.get(), ready, BROAD.get(), actions))
    };
    let labels: Vec<_> = items.iter().map(|(label, _)| label).collect();
    let picked = modal::show(Some(hwnd), || {
        if home {
            tray::choose_below(hwnd, EXCEPTIONS, &labels)
        } else {
            tray::choose(hwnd, &labels)
        }
    });
    if STOPPING.get() || (home && !at_home(hwnd)) {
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
