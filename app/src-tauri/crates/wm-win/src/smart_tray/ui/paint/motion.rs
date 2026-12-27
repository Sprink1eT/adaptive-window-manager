//! 一个按需启动的主窗计时器。只重画仍在变化的子控件，停稳时立即退订。
mod curve;
use super::surface::Light;
use super::*;
use curve::{Timeline, Track};
use windows::Win32::Foundation::BOOL;

pub(in crate::smart_tray::ui) const TIMER: usize = 0x483;
thread_local! {
    static ENABLED:Cell<bool>=const{Cell::new(false)};
    static RUNNING:Cell<bool>=const{Cell::new(false)};
    static TRACKS:RefCell<Timeline>=const{RefCell::new(Timeline::empty())};
}

pub(super) unsafe fn configure(high: bool) {
    let mut enabled = BOOL(0);
    ENABLED.set(
        !high
            && SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(std::ptr::from_mut(&mut enabled).cast()),
                Default::default(),
            )
            .is_ok()
            && enabled.as_bool(),
    );
}

fn supports(id: i32) -> bool {
    matches!(
        id,
        HOME | APPS
            | key_page::OPEN
            | groups::PAGE
            | TOGGLE
            | TRAY
            | EXIT
            | ADD
            | ALL
            | groups::SWITCH
            | USE_TRIAL
            | ITEM
            | REMOVE
            | key_page::BACK
            | key_page::SAVE
            | key_page::NUMBERS
            | key_page::LETTERS
    )
}

pub(super) fn frame(id: i32) -> Option<Light> {
    TRACKS.with_borrow(|tracks| tracks.frame(id, Instant::now()))
}

unsafe fn stop(hwnd: HWND) {
    if RUNNING.replace(false) {
        let _ = KillTimer(hwnd, TIMER);
    }
}

pub(in crate::smart_tray::ui) unsafe fn on_surface_event(hwnd: HWND, event: u32, w: WPARAM) {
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
        stop(hwnd);
        TRACKS.take();
        HOT.set((0, -1));
    }
}

pub(super) unsafe fn remove(ctrl: HWND, id: i32) {
    let moving = TRACKS.with_borrow_mut(|tracks| tracks.remove(id));
    if !moving && RUNNING.get() {
        if let Ok(parent) = GetParent(ctrl) {
            stop(parent);
        }
    }
}

unsafe fn change(
    ctrl: HWND,
    id: i32,
    start: bool,
    apply: impl FnOnce(&mut Track, Instant) -> bool,
) -> bool {
    if !ENABLED.get() || !supports(id) {
        return false;
    }
    let changed = TRACKS.with_borrow_mut(|tracks| tracks.change(id, start, Instant::now(), apply));
    if changed && !RUNNING.get() {
        let Ok(hwnd) = GetParent(ctrl) else {
            return false;
        };
        if SetTimer(hwnd, TIMER, 16, None) == 0 {
            // 资源不足时直接采用原控件的即时态。
            TRACKS.take();
            ENABLED.set(false);
            let _ = InvalidateRect(ctrl, None, false);
        } else {
            RUNNING.set(true);
        }
    }
    changed
}

// 原生控件在捕获鼠标期间也会收到框外坐标。所有子控件都须先核对客户区与可用态，避免移出后悬停粘住。
pub(super) unsafe fn position(ctrl: HWND, id: i32, l: LPARAM) -> Option<[f32; 2]> {
    let mut r = RECT::default();
    let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
    if GetClientRect(ctrl, &mut r).is_err()
        || r.right <= 0
        || r.bottom <= 0
        || !(0..r.right).contains(&x)
        || !(0..r.bottom).contains(&y)
        || !IsWindowEnabled(ctrl).as_bool()
        || !IsWindowVisible(ctrl).as_bool()
    {
        return None;
    }
    if !supports(id) {
        return Some([0.5, 0.5]);
    }
    Some([x as f32 / r.right as f32, y as f32 / r.bottom as f32])
}

pub(super) unsafe fn pointer(ctrl: HWND, id: i32, point: Option<[f32; 2]>) {
    change(ctrl, id, point.is_some(), |t, now| t.hover(point, now));
}

pub(super) unsafe fn press(ctrl: HWND, id: i32) -> bool {
    if !ENABLED.get()
        || !supports(id)
        || !IsWindowVisible(ctrl).as_bool()
        || !IsWindowEnabled(ctrl).as_bool()
    {
        return false;
    }
    let down = SendMessageW(ctrl, BM_GETSTATE, WPARAM(0), LPARAM(0)).0 as u32 & BST_PUSHED != 0;
    change(ctrl, id, down, |t, now| t.press(down, now))
}

pub(in crate::smart_tray::ui) unsafe fn tick(hwnd: HWND) {
    if !RUNNING.get() {
        return;
    }
    let (dirty, running) = TRACKS.with_borrow_mut(|tracks| tracks.tick(Instant::now()));
    if !running {
        stop(hwnd);
    }
    for id in dirty {
        if let Ok(ctrl) = GetDlgItem(hwnd, id) {
            let _ = InvalidateRect(ctrl, None, false);
        }
    }
}
