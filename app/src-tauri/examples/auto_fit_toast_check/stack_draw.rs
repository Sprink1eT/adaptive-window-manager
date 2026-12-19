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
    fn GetDCEx(hwnd: *mut c_void, region: *mut c_void, flags: u32) -> *mut c_void;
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
    pub(super) caption: &'static str,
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

    pub(super) fn draw(&self) -> Option<Cue> {
        let region = self.region()?;
        if !(self.live() && disjoint(region, self.host_rect)) {
            return None;
        }
        let caption = self.caption;
        let child = ui::create_stack_hint(self.hwnd, self.token, region, caption)?;
        let cue = Cue {
            gate: super::stack_invitation::CueGate::new(self.token),
            child,
            region,
            request: self.clone(),
        };
        if self.live()
            && cue.check(self.token)
            && paint(child, region.width, region.height, caption, || {
                self.live() && cue.check(self.token)
            })
            && self.live()
            && cue.check(self.token)
        {
            return Some(cue);
        }
        ui::destroy_stack_hint(child);
        None
    }
}

pub(super) struct Cue {
    gate: super::stack_invitation::CueGate,
    child: usize,
    region: Rect,
    request: Request,
}

impl Cue {
    pub(super) fn binding(&self) -> (usize, usize, u64) {
        (self.child, self.request.hwnd, self.request.token)
    }

    pub(super) fn child(&self) -> usize {
        self.child
    }

    pub(super) fn check(&self, token: u64) -> bool {
        self.gate.check(token, || {
            let frame = &self.request;
            if frame.cancelled.load(Ordering::Acquire)
                || frame.focus_lost.load(Ordering::Acquire)
                || ui::verify_baseline(frame.hwnd, frame.lower).is_err()
                || super::receipt::window_rect(&frame.lower) != Some(frame.lower_rect)
            {
                return false;
            }
            let same_child = ui::same_stack_hint(self.child, frame.hwnd, token);
            let visible = same_child && ui::is_visible(self.child);
            let same_region = visible && matches_client(self.child, self.region);
            // 用户松开后提示卡可正常隐藏/缩回。仅否决实际覆盖邀请区的本轮宿主。
            let host_clear = !ui::is_visible(frame.host)
                || (ui::owned_identity(frame.host) == Some(frame.host_identity)
                    && super::receipt::window_rect(&frame.host_identity)
                        .is_some_and(|host| disjoint(self.region, host)));
            super::stack_invitation::CueEvidence {
                same_child,
                visible,
                same_region,
                host_clear,
                full_clip: same_region && host_clear && whole_client_clip(self.child, self.region),
            }
            .complete()
        })
    }
}

fn disjoint(first: Rect, second: Rect) -> bool {
    let [x, y, right, bottom] = edges(first);
    let [x2, y2, right2, bottom2] = edges(second);
    right <= x2 || right2 <= x || bottom <= y2 || bottom2 <= y
}

fn edges(rect: Rect) -> [i64; 4] {
    let x = i64::from(rect.x);
    let y = i64::from(rect.y);
    [x, y, x + i64::from(rect.width), y + i64::from(rect.height)]
}

fn cue_dc(hwnd: *mut c_void) -> *mut c_void {
    // 只取得自有子窗的客户端 DC，不读取像素。让系统裁去上层同级子窗。
    const DCX_CACHE_CLIPSIBLINGS: u32 = 0x12;
    unsafe { GetDCEx(hwnd, std::ptr::null_mut(), DCX_CACHE_CLIPSIBLINGS) }
}

fn whole_client_clip(child: usize, region: Rect) -> bool {
    let hwnd = child as *mut c_void;
    let dc = cue_dc(hwnd);
    if dc.is_null() {
        return false;
    }
    let covered = clip_covers(dc, region.width, region.height);
    unsafe { ReleaseDC(hwnd, dc) };
    covered
}

fn clip_covers(dc: *mut c_void, width: i32, height: i32) -> bool {
    let mut clip = Bounds::default();
    let complexity = unsafe { GetClipBox(dc, &mut clip) };
    super::stack_invitation::covered(
        complexity,
        [clip.left, clip.top, clip.right, clip.bottom],
        [width, height],
    )
}

pub(super) fn client_rect(hwnd: usize) -> Option<Rect> {
    let mut bounds = Bounds::default();
    let mut origin = Point::default();
    let hwnd = hwnd as *mut c_void;
    let valid =
        unsafe { GetClientRect(hwnd, &mut bounds) != 0 && ClientToScreen(hwnd, &mut origin) != 0 };
    (valid && bounds.left == 0 && bounds.top == 0 && bounds.right > 0 && bounds.bottom > 0)
        .then_some(Rect {
            x: origin.x,
            y: origin.y,
            width: bounds.right,
            height: bounds.bottom,
        })
}

fn matches_client(child: usize, region: Rect) -> bool {
    ui::is_visible(child) && client_rect(child) == Some(region)
}

fn paint(
    child: usize,
    width: i32,
    height: i32,
    caption: &str,
    live: impl FnOnce() -> bool,
) -> bool {
    let hwnd = child as *mut c_void;
    let dc = cue_dc(hwnd);
    if dc.is_null() {
        return false;
    }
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
        clip_covers(dc, width, height)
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
