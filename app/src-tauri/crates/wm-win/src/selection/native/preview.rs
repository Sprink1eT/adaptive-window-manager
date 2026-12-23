//! 多方案预览只绘制目标，不读取或修改真实窗口。
use super::desktop::Owned;
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use wm_core::frame_geometry::Rect;

const CLASS: PCWSTR = w!("AdaptiveWM_LayoutPreview");
const DIM_CLASS: PCWSTR = w!("AdaptiveWM_LayoutPreviewDim");

#[derive(Clone)]
struct Frame {
    work: Rect,
    targets: Vec<Rect>,
    candidate: usize,
    total: usize,
    painted: bool,
    dpi: u32,
}

thread_local! {
    static FRAME: RefCell<Option<Frame>> = const { RefCell::new(None) };
}

fn local_rect(work: Rect, target: Rect) -> Option<RECT> {
    if work.width <= 0 || work.height <= 0 || target.width <= 0 || target.height <= 0 {
        return None;
    }
    let left = target.x.checked_sub(work.x)?.max(0);
    let top = target.y.checked_sub(work.y)?.max(0);
    let right = target
        .x
        .checked_add(target.width)?
        .checked_sub(work.x)?
        .min(work.width);
    let bottom = target
        .y
        .checked_add(target.height)?
        .checked_sub(work.y)?
        .min(work.height);
    (left < right && top < bottom).then_some(RECT {
        left,
        top,
        right,
        bottom,
    })
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            let ok = std::panic::catch_unwind(|| {
                FRAME.with(|cell| {
                    let mut frame = cell.borrow_mut();
                    let Some(frame) = frame.as_mut() else {
                        return false;
                    };
                    !dc.0.is_null() && draw(dc, frame)
                })
            })
            .unwrap_or(false);
            let ended = unsafe { EndPaint(hwnd, &ps) }.as_bool();
            FRAME.with(|cell| {
                if let Some(frame) = cell.borrow_mut().as_mut() {
                    frame.painted = ok && ended;
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

unsafe extern "system" fn dim_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            let _ = unsafe { FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0)) };
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn member_label(targets: &[Rect], index: usize) -> Option<String> {
    let target = targets.get(index)?;
    if targets[..index].contains(target) {
        return None;
    }
    Some(
        targets
            .iter()
            .enumerate()
            .filter(|(_, r)| *r == target)
            .map(|(i, _)| (i + 1).to_string())
            .collect::<Vec<_>>()
            .join(" + "),
    )
}

fn draw(dc: HDC, frame: &Frame) -> bool {
    unsafe {
        let mut area = RECT {
            left: 0,
            top: 0,
            right: frame.work.width,
            bottom: frame.work.height,
        };
        let background = CreateSolidBrush(COLORREF(0x0019191c));
        let transparent = HBRUSH(GetStockObject(BLACK_BRUSH).0);
        let block = CreateSolidBrush(COLORREF(0x00aeb6b9));
        let font = CreateFontW(
            -((20 * frame.dpi.clamp(96, 768) as i32 + 48) / 96),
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
        if background.0.is_null() || block.0.is_null() || font.0.is_null() {
            if !background.0.is_null() {
                let _ = DeleteObject(background);
            }
            if !block.0.is_null() {
                let _ = DeleteObject(block);
            }
            if !font.0.is_null() {
                let _ = DeleteObject(font);
            }
            return false;
        }
        let old = SelectObject(dc, font);
        let mut ok = !old.0.is_null()
            && FillRect(dc, &area, transparent) != 0
            && SetBkMode(dc, TRANSPARENT) != 0
            && SetTextColor(dc, COLORREF(0x0023201f)).0 != CLR_INVALID;
        for (i, target) in frame.targets.iter().enumerate() {
            if let Some(mut r) = local_rect(frame.work, *target) {
                let Some(label) = member_label(&frame.targets, i) else {
                    continue;
                };
                let unit = frame.dpi.clamp(96, 768) as i32;
                let inset = ((2 * unit + 48) / 96)
                    .min((r.right - r.left) / 4)
                    .min((r.bottom - r.top) / 4);
                let diameter = (24 * unit + 48) / 96;
                let shape = CreateRoundRectRgn(
                    r.left + inset,
                    r.top + inset,
                    r.right - inset,
                    r.bottom - inset,
                    diameter,
                    diameter,
                );
                if shape.0.is_null() {
                    ok = false;
                    continue;
                }
                ok &= FillRgn(dc, shape, block).as_bool();
                let _ = DeleteObject(shape);
                let mut text: Vec<u16> = format!("{label} · {} × {}", target.width, target.height)
                    .encode_utf16()
                    .collect();
                ok &= DrawTextW(
                    dc,
                    &mut text,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                ) > 0;
            }
        }
        area.top = (area.bottom - ((52 * frame.dpi.clamp(96, 768) as i32 + 48) / 96)).max(0);
        ok &= FillRect(dc, &area, background) != 0;
        ok &= SetTextColor(dc, COLORREF(0x00eaf1f4)).0 != CLR_INVALID;
        let mut text: Vec<u16> = format!(
            "方案 {} / {}    Enter 确认    空格切换    Esc 取消",
            frame.candidate + 1,
            frame.total
        )
        .encode_utf16()
        .collect();
        ok &= DrawTextW(
            dc,
            &mut text,
            &mut area,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        ) > 0;
        ok &= GdiFlush().as_bool();
        if !old.0.is_null() {
            let _ = SelectObject(dc, old);
        }
        let _ = DeleteObject(font);
        let _ = DeleteObject(background);
        let _ = DeleteObject(block);
        ok
    }
}

#[derive(Default)]
pub(super) struct Preview {
    window: Owned,
    dim: Owned,
    dim_class: Option<HINSTANCE>,
    class: Option<HINSTANCE>,
    bounds: Option<Rect>,
}

impl Preview {
    /// candidate 从零开始；所有矩形均为屏幕物理像素。
    pub fn show(&mut self, work: Rect, targets: &[Rect], candidate: usize, total: usize) -> bool {
        if total == 0
            || candidate >= total
            || targets.is_empty()
            || work.width <= 0
            || work.height <= 0
            || work.x.checked_add(work.width).is_none()
            || work.y.checked_add(work.height).is_none()
            || targets.iter().any(|r| local_rect(work, *r).is_none())
        {
            return false;
        }
        if self.bounds.is_some_and(|r| r != work) && !self.close() {
            return false;
        }
        FRAME.with(|cell| {
            *cell.borrow_mut() = Some(Frame {
                work,
                targets: targets.to_vec(),
                candidate,
                total,
                painted: false,
                dpi: 96,
            })
        });
        let hwnd = match self.window.live() {
            Some(hwnd) => hwnd,
            None => match self.create(work) {
                Some(hwnd) => hwnd,
                None => {
                    let _ = self.close();
                    return false;
                }
            },
        };
        FRAME.with(|cell| {
            if let Some(frame) = cell.borrow_mut().as_mut() {
                frame.dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                frame.painted = false;
            }
        });
        // 两层都带 WS_EX_TRANSPARENT。先绘制下层，否则首帧可能被延后，
        // 即使 RedrawWindow 返回成功也拿不到本轮预览的绘制回执。
        let Some(dim) = self.dim.live() else {
            return false;
        };
        if !unsafe { RedrawWindow(dim, None, None, RDW_INVALIDATE | RDW_UPDATENOW) }.as_bool() {
            return false;
        }
        let redrawn =
            unsafe { RedrawWindow(hwnd, None, None, RDW_INVALIDATE | RDW_UPDATENOW) }.as_bool();
        redrawn && self.visible()
    }

    fn create(&mut self, r: Rect) -> Option<HWND> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return None;
            }
            self.class = Some(instance);
            let dim_class = WNDCLASSW {
                lpfnWndProc: Some(dim_proc),
                hInstance: instance,
                lpszClassName: DIM_CLASS,
                ..Default::default()
            };
            if RegisterClassW(&dim_class) == 0 {
                return None;
            }
            self.dim_class = Some(instance);
            let dim = CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                DIM_CLASS,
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
            self.dim = Owned::bind(dim).ok()?;
            SetLayeredWindowAttributes(dim, COLORREF(0), 102, LWA_ALPHA).ok()?;
            SetWindowPos(
                dim,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW,
            )
            .ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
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
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_COLORKEY).ok()?;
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

    pub fn visible(&self) -> bool {
        let Some(hwnd) = self.window.live() else {
            return false;
        };
        let Some(dim) = self.dim.live() else {
            return false;
        };
        let Some(bounds) = self.bounds else {
            return false;
        };
        let mut actual = RECT::default();
        (unsafe {
            IsWindowVisible(dim).as_bool()
                && !IsIconic(dim).as_bool()
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && GetForegroundWindow() != hwnd
                && GetWindowRect(hwnd, &mut actual).is_ok()
                && actual
                    == RECT {
                        left: bounds.x,
                        top: bounds.y,
                        right: bounds.x + bounds.width,
                        bottom: bounds.y + bounds.height,
                    }
        }) && FRAME.with(|cell| cell.borrow().as_ref().is_some_and(|f| f.painted))
    }

    pub fn close(&mut self) -> bool {
        if !self.window.close() || !self.dim.close() {
            return false;
        }
        if let Some(instance) = self.class {
            if unsafe { UnregisterClassW(CLASS, instance) }.is_err() {
                return false;
            }
            self.class = None;
        }
        if let Some(instance) = self.dim_class {
            if unsafe { UnregisterClassW(DIM_CLASS, instance) }.is_err() {
                return false;
            }
            self.dim_class = None;
        }
        self.bounds = None;
        FRAME.with(|cell| *cell.borrow_mut() = None);
        true
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stacked_members_share_one_readout_in_selection_order() {
        let a = Rect {
            x: 0,
            y: 0,
            width: 300,
            height: 200,
        };
        let b = Rect { x: 300, ..a };
        assert_eq!(member_label(&[a, b, a], 0).as_deref(), Some("1 + 3"));
        assert_eq!(member_label(&[a, b, a], 1).as_deref(), Some("2"));
        assert_eq!(member_label(&[a, b, a], 2), None);
    }
    #[test]
    fn clips_physical_coordinates_on_secondary_monitor() {
        let work = Rect {
            x: -1920,
            y: 100,
            width: 1920,
            height: 1000,
        };
        let target = Rect {
            x: -2000,
            y: 120,
            width: 400,
            height: 300,
        };
        assert_eq!(
            local_rect(work, target),
            Some(RECT {
                left: 0,
                top: 20,
                right: 320,
                bottom: 320
            })
        );
        assert!(local_rect(work, Rect { x: 1, ..target }).is_none());
        assert!(local_rect(
            work,
            Rect {
                width: i32::MAX,
                x: 1,
                ..target
            }
        )
        .is_none());
    }
}
