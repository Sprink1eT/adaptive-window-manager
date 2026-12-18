//! 双卡邀请的同代可见客户区绘制，局限于本场自建对照窗。
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use wm_core::frame_geometry::Rect;
use wm_win::window_snapshot::WindowIdentity;

use super::ui;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetClientRect(hwnd: *mut c_void, bounds: *mut Bounds) -> i32;
    fn ClientToScreen(hwnd: *mut c_void, point: *mut Point) -> i32;
    fn GetSysColor(index: i32) -> u32;
    fn GetDC(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hwnd: *mut c_void, dc: *mut c_void) -> i32;
    fn FillRect(dc: *mut c_void, bounds: *const Bounds, brush: *mut c_void) -> i32;
    fn DrawTextW(
        dc: *mut c_void,
        text: *const u16,
        count: i32,
        bounds: *mut Bounds,
        flags: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn GetClipBox(dc: *mut c_void, bounds: *mut Bounds) -> i32;
    fn GdiFlush() -> i32;
    fn SetTextColor(dc: *mut c_void, color: u32) -> u32;
    fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
}

#[derive(Clone)]
pub(super) struct Request {
    pub(super) token: u64,
    pub(super) hwnd: usize,
    pub(super) lower: WindowIdentity,
    pub(super) lower_rect: Rect,
    pub(super) host: usize,
    pub(super) host_identity: WindowIdentity,
    pub(super) host_rect: Rect,
    pub(super) scale: f64,
    pub(super) deadline: Instant,
    pub(super) cancelled: Arc<AtomicBool>,
    pub(super) focus_lost: Arc<AtomicBool>,
}

impl Request {
    pub(super) fn live(&self) -> bool {
        Instant::now() < self.deadline
            && !self.cancelled.load(Ordering::Acquire)
            && !self.focus_lost.load(Ordering::Acquire)
            && ui::verify_baseline(self.hwnd, self.lower).is_ok()
            && ui::is_visible(self.hwnd)
            && ui::is_visible(self.host)
            && ui::owned_identity(self.host) == Some(self.host_identity)
            && super::receipt::window_rect(&self.lower) == Some(self.lower_rect)
            && super::receipt::window_rect(&self.host_identity) == Some(self.host_rect)
    }

    fn region(&self) -> Option<Rect> {
        let mut bounds = Bounds::default();
        let mut origin = Point::default();
        let hwnd = self.hwnd as *mut c_void;
        if unsafe {
            GetClientRect(hwnd, &mut bounds) == 0 || ClientToScreen(hwnd, &mut origin) == 0
        } {
            return None;
        }
        let height = (32.0 * self.scale).round() as i32;
        let width = bounds.right.checked_sub(16)?;
        if height <= 0 || height > bounds.bottom || width <= 0 {
            return None;
        }
        Some(Rect {
            x: origin.x.checked_add(8)?,
            y: origin.y,
            width,
            height,
        })
    }

    fn region_visible(&self, region: Rect) -> bool {
        let right = i64::from(region.x) + i64::from(region.width);
        let bottom = i64::from(region.y) + i64::from(region.height);
        let host_right = i64::from(self.host_rect.x) + i64::from(self.host_rect.width);
        let host_bottom = i64::from(self.host_rect.y) + i64::from(self.host_rect.height);
        let overlaps = i64::from(region.x) < host_right
            && right > i64::from(self.host_rect.x)
            && i64::from(region.y) < host_bottom
            && bottom > i64::from(self.host_rect.y);
        if overlaps {
            return false;
        }
        let (Ok(x), Ok(y)) = (i32::try_from(right - 1), i32::try_from(bottom - 1)) else {
            return false;
        };
        [(region.x, region.y), (x, region.y), (region.x, y), (x, y)]
            .into_iter()
            .all(|(x, y)| ui::window_at(x, y) == self.hwnd)
    }

    pub(super) fn draw(&self) -> Option<usize> {
        let region = self.region()?;
        if !(self.live() && self.region_visible(region)) {
            return None;
        }
        let caption = "双卡就绪 · 请点当前提示卡的「撤销」";
        let child = ui::create_stack_hint(self.hwnd, region, caption)?;
        if self.live()
            && self.region_visible(region)
            && matches_client(child, region)
            && paint(child, region.width, region.height, caption, || {
                self.live() && self.region_visible(region)
            })
            && self.live()
            && self.region_visible(region)
            && matches_client(child, region)
        {
            return Some(child);
        }
        ui::destroy_stack_hint(child);
        None
    }
}

fn matches_client(child: usize, region: Rect) -> bool {
    let hwnd = child as *mut c_void;
    let mut bounds = Bounds::default();
    let mut origin = Point::default();
    ui::is_visible(child)
        && unsafe {
            GetClientRect(hwnd, &mut bounds) != 0 && ClientToScreen(hwnd, &mut origin) != 0
        }
        && bounds.left == 0
        && bounds.top == 0
        && bounds.right == region.width
        && bounds.bottom == region.height
        && (origin.x, origin.y) == (region.x, region.y)
}

fn paint(
    child: usize,
    width: i32,
    height: i32,
    caption: &str,
    live: impl FnOnce() -> bool,
) -> bool {
    let hwnd = child as *mut c_void;
    let dc = unsafe { GetDC(hwnd) };
    if dc.is_null() {
        return false;
    }
    let mut clip = Bounds::default();
    let mut area = Bounds {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let mut measured = area;
    let caption: Vec<u16> = caption.encode_utf16().chain(Some(0)).collect();
    const FORMAT: u32 = 0x0000_0825; // NOPREFIX | SINGLELINE | VCENTER | CENTER
    let done = unsafe {
        GetClipBox(dc, &mut clip) == 2
            && clip.left <= area.left && clip.top <= area.top
            && clip.right >= area.right && clip.bottom >= area.bottom
            && DrawTextW(dc, caption.as_ptr(), -1, &mut measured, FORMAT | 0x400) > 0
            && measured.right <= area.right && measured.bottom <= area.bottom
            && live()
            && FillRect(dc, &area, 6usize as *mut c_void) != 0 // COLOR_WINDOW + 1
            && SetTextColor(dc, GetSysColor(8)) != u32::MAX
            && SetBkMode(dc, 1) != 0
            && DrawTextW(dc, caption.as_ptr(), -1, &mut area, FORMAT) > 0
            && GdiFlush() != 0
    };
    unsafe { ReleaseDC(hwnd, dc) };
    done
}
