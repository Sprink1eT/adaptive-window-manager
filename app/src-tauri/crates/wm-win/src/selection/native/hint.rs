//! 单轮、单线程的提示窗。窗口存在与本次计数确实完成绘制分开核对。
use super::{desktop::Owned, events, Error};
use crate::monitor::{enumerate_monitors, window_monitor_info};
use crate::window_snapshot::{read_window_snapshot, FrameSource, WindowFrame, WindowIdentity};
use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use wm_core::frame_geometry::Rect;

const CLASS: PCWSTR = w!("AdaptiveWM_SelectionCount");

fn placement(work: Rect, anchor: Rect, dpi: i32) -> Option<Rect> {
    let scale = |dip: i32| dip.checked_mul(dpi)?.checked_add(48).map(|p| p / 96);
    let (width, height, gap) = (scale(320)?, scale(64)?, scale(12)?);
    if dpi < 96 || width > work.width || height > work.height {
        return None;
    }
    let right = work.x.checked_add(work.width)?;
    let bottom = work.y.checked_add(work.height)?;
    let left = anchor.x.max(work.x);
    let top = anchor.y.max(work.y);
    let end = anchor.x.checked_add(anchor.width)?.min(right);
    let base = anchor.y.checked_add(anchor.height)?.min(bottom);
    if end <= left || base <= top {
        return None;
    }
    let x = (left + (end - left) / 2)
        .saturating_sub(width / 2)
        .clamp(work.x, right - width);
    // 首窗正上方留缝；贴顶则在标题栏下沿内侧，矮窗尽量贴下方。
    let above = top.saturating_sub(gap).saturating_sub(height);
    let inside = top.checked_add(scale(52)?)?;
    let below = base.saturating_add(gap);
    let y = if above >= work.y {
        above
    } else if inside.saturating_add(height) <= top + (base - top) / 2 {
        inside
    } else if below <= bottom - height {
        below
    } else {
        bottom - height
    };
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

pub(super) fn near_first(identity: WindowIdentity) -> Option<Rect> {
    let hwnd = identity.hwnd();
    let snapshot = read_window_snapshot(hwnd).ok()?;
    let WindowFrame::Current(frame) = snapshot.frame else {
        return None;
    };
    if snapshot.identity != identity || frame.source != FrameSource::Dwm {
        return None;
    }
    let monitor = window_monitor_info(hwnd, &identity).ok()?;
    placement(monitor.work_area, frame.visible, monitor.dpi?)
}

pub(super) fn set_layout(enabled: bool) {
    LAYOUT.set(enabled);
}
thread_local! {
    static LAYOUT: Cell<bool> = const {Cell::new(false)};
    static PAINT: Cell<(usize,Option<usize>)> = const {Cell::new((0,None))};
}

fn ready(updated: bool, requested: usize, painted: Option<usize>) -> bool {
    updated && painted == Some(requested)
}

fn request_paint(count: usize, redraw: impl FnOnce() -> bool) -> bool {
    // 即使撤回后计数再次相同，也不能复用旧的成功回执。
    PAINT.set((count, None));
    ready(redraw(), count, PAINT.get().1)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let (count, prior) = PAINT.get();
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            let ok = std::panic::catch_unwind(|| {
                let mut r = RECT::default();
                !dc.0.is_null()
                    && unsafe { GetClientRect(hwnd, &mut r) }.is_ok()
                    && (prior == Some(count) || ps.rcPaint == r)
                    && draw(dc, r, count)
            })
            .unwrap_or(false);
            let ended = unsafe { EndPaint(hwnd, &ps) }.as_bool();
            PAINT.set((count, (ok && ended).then_some(count)));
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn draw(dc: HDC, mut r: RECT, count: usize) -> bool {
    let mut text: Vec<u16> = (if LAYOUT.get() {
        format!("已选 {count}  长按 Ctrl+Alt+L  Esc 取消")
    } else {
        format!("已选 {count}   Enter 成组   Esc 取消")
    })
    .encode_utf16()
    .collect();
    unsafe {
        // 窗高 64 DIP，文字约 18 DIP。黑底白字，整行放不下即退出。
        let font = CreateFontW(
            -(r.bottom * 9 / 32),
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0.into(),
            0,
            0,
            CLEARTYPE_QUALITY.0.into(),
            0,
            w!("Microsoft YaHei UI"),
        );
        if font.0.is_null() {
            return false;
        }
        let old = SelectObject(dc, font);
        let mut extent = SIZE::default();
        let ok = !old.0.is_null()
            && GetTextExtentPoint32W(dc, &text, &mut extent).as_bool()
            && extent.cx < r.right
            && extent.cy < r.bottom
            && FillRect(dc, &r, HBRUSH(GetStockObject(BLACK_BRUSH).0)) != 0
            && SetTextColor(dc, COLORREF(0x00ff_ffff)).0 != CLR_INVALID
            && SetBkMode(dc, TRANSPARENT) != 0
            && DrawTextW(
                dc,
                &mut text,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            ) > 0
            && GdiFlush().as_bool();
        if !old.0.is_null() {
            let _ = SelectObject(dc, old);
        }
        DeleteObject(font).as_bool() && ok
    }
}

#[derive(Default)]
pub(super) struct Hint {
    window: Owned,
    class: Option<HINSTANCE>,
    bounds: Option<Rect>,
}

impl Hint {
    fn create(&mut self, r: Rect) -> Option<HWND> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return None;
            }
            self.class = Some(instance);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                None,
                WS_POPUP,
                r.x,
                r.y,
                r.width,
                r.height,
                None,
                None,
                instance,
                None,
            )
            .ok()?;
            self.window = Owned::bind(hwnd).ok()?;
            self.bounds = Some(r);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW,
            )
            .ok()?;
            Some(hwnd)
        }
    }

    pub fn show(&mut self, count: usize, initial: impl FnOnce() -> Option<Rect>) -> bool {
        let hwnd = if self.bounds.is_none() {
            // 首次显示也可能同步触发 WM_PAINT。
            PAINT.set((count, None));
            initial().and_then(|r| self.create(r))
        } else {
            self.window.live()
        };
        let Some(hwnd) = hwnd else {
            return false;
        };
        request_paint(count, || {
            unsafe { RedrawWindow(hwnd, None, None, RDW_INVALIDATE | RDW_UPDATENOW) }.as_bool()
        }) && self.present()
    }

    fn present(&self) -> bool {
        let (Some(hwnd), Some(r)) = (self.window.live(), self.bounds) else {
            return false;
        };
        let (count, painted) = PAINT.get();
        let mut bounds = RECT::default();
        let mut cloak = 0u32;
        unsafe {
            ready(true, count, painted)
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32)
                    .contains(WS_EX_TOPMOST | WS_EX_NOACTIVATE)
                && GetWindowRect(hwnd, &mut bounds).is_ok()
                && bounds
                    == RECT {
                        left: r.x,
                        top: r.y,
                        right: r.x + r.width,
                        bottom: r.y + r.height,
                    }
                && DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    std::ptr::from_mut(&mut cloak).cast(),
                    4,
                )
                .is_ok()
                && cloak == 0
        }
    }

    pub fn visible(&self) -> bool {
        let (Some(hwnd), Some(r)) = (self.window.live(), self.bounds) else {
            return false;
        };
        self.present()
            && unsafe { GetForegroundWindow() } != hwnd
            && [1, 2, 3].into_iter().all(|i| {
                let point = POINT {
                    x: r.x + r.width * i / 4,
                    y: r.y + r.height / 2,
                };
                unsafe { WindowFromPoint(point) == hwnd }
            })
    }

    pub fn close(&mut self) -> bool {
        if !self.window.close() {
            return false;
        }
        if let Some(instance) = self.class {
            if unsafe { UnregisterClassW(CLASS, instance) }.is_err() {
                return false;
            }
            self.class = None;
        }
        self.bounds = None;
        PAINT.set((0, None));
        true
    }
}

impl Drop for Hint {
    fn drop(&mut self) {
        self.close();
    }
}

/// 仅供独立示例。沿用同一绘制路径，只看显示器与自己的提示，不建立观察源或热键。
pub fn preview_hint() -> Result<(), Error> {
    let monitor = enumerate_monitors()
        .into_iter()
        .min_by_key(|m| {
            m.work_area
                .x
                .unsigned_abs()
                .saturating_add(m.work_area.y.unsigned_abs())
        })
        .ok_or(Error::Dpi)?;
    let work = monitor.work_area;
    let anchor = Rect {
        y: work.y + work.height / 2,
        height: work.height / 2,
        ..work
    };
    let bounds = placement(work, anchor, monitor.dpi.ok_or(Error::Dpi)?).ok_or(Error::Dpi)?;
    let mut hint = Hint::default();
    let mut ok = true;
    for count in 1..=3 {
        ok = hint.show(count, || Some(bounds));
        let start = Instant::now();
        while ok && start.elapsed() < Duration::from_secs(2) {
            ok = events::wait(50) && events::pump(HWND::default()).is_some() && hint.present();
        }
        if !ok {
            break;
        }
    }
    if !hint.close() {
        return Err(Error::Cleanup);
    }
    if !ok {
        return Err(Error::Interrupted);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_display_and_first_window_determine_position_and_scale() {
        let work = Rect {
            x: -2560,
            y: 120,
            width: 2560,
            height: 1380,
        };
        let anchor = Rect {
            x: -2300,
            y: 520,
            width: 960,
            height: 600,
        };
        let r = placement(work, anchor, 144).unwrap();
        assert_eq!(r.x + r.width / 2, anchor.x + anchor.width / 2);
        assert!(r.y >= work.y && r.y + r.height <= anchor.y);
        assert_eq!((r.width, r.height), (480, 96));
    }

    #[test]
    fn maximized_window_keeps_title_and_center_clear() {
        let work = Rect {
            x: 40,
            y: 0,
            width: 1250,
            height: 780,
        };
        let r = placement(work, work, 192).unwrap();
        assert!(r.y >= 96 && r.y + r.height < 390);
        assert_eq!((r.width, r.height), (640, 128));
        assert!(placement(work, work, 0).is_none());
        assert!(placement(Rect { width: 200, ..work }, work, 96).is_none());
    }

    #[test]
    fn repaint_must_acknowledge_each_request_even_for_the_same_count() {
        let painted = || {
            PAINT.set((1, Some(1)));
            true
        };
        assert!(request_paint(1, painted));
        assert!(!request_paint(1, || true));
        assert!(!request_paint(2, painted));
        assert!(!request_paint(2, || false));
    }

    #[test]
    fn no_first_paint_or_stale_update_is_not_ready() {
        assert!(!ready(true, 1, None));
        assert!(ready(true, 1, Some(1)));
        assert!(!ready(true, 2, Some(1)));
        assert!(!ready(false, 2, Some(2)));
        assert!(!ready(true, 2, None));
    }
}
