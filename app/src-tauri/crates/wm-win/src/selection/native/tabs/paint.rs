//! WndProc 只画本窗的脱敏投影，绝不接收或分发组操作。
use super::{layout::segment, Error, Owned};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use wm_core::frame_geometry::Rect;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Paint {
    pub private: Vec<bool>,
    pub current: Option<usize>,
    pub menu: Option<super::menu::Page>,
    pub preview: Option<usize>,
    pub vertical: bool,
    pub line: bool,
}

const CLASS: PCWSTR = w!("AdaptiveWM_SelectionGroup");
thread_local! {
    static VIEWS:RefCell<HashMap<usize,Paint>>=RefCell::default();
}

pub(super) struct Class(Option<HINSTANCE>);
impl Class {
    pub fn register() -> Result<Self, Error> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).map_err(|_| Error::Receiver)?.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hCursor: LoadCursorW(None, IDC_HAND).map_err(|_| Error::Receiver)?,
                hInstance: instance,
                lpszClassName: CLASS,
                style: CS_DROPSHADOW,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::Receiver);
            }
            Ok(Self(Some(instance)))
        }
    }
    pub fn create(&self) -> Result<Owned, Error> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                self.0.ok_or(Error::Receiver)?,
                None,
            )
        }
        .map_err(|_| Error::Receiver)?;
        Ok(Owned(Some(hwnd)))
    }
    pub fn close(&mut self) -> bool {
        if let Some(instance) = self.0 {
            if unsafe { UnregisterClassW(CLASS, instance) }.is_err() {
                return false;
            }
            self.0 = None;
        }
        true
    }
}
impl Drop for Class {
    fn drop(&mut self) {
        self.close();
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            let ok = std::panic::catch_unwind(|| {
                let mut r = RECT::default();
                let paint = VIEWS.with(|v| v.borrow().get(&(hwnd.0 as usize)).cloned());
                !dc.0.is_null()
                    && unsafe { GetClientRect(hwnd, &mut r) }.is_ok()
                    && paint.is_some_and(|p| draw(dc, r, &p))
            })
            .unwrap_or(false);
            if !unsafe { EndPaint(hwnd, &ps) }.as_bool() || !ok {
                forget(hwnd);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            forget(hwnd);
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}
fn forget(hwnd: HWND) {
    VIEWS.with(|v| {
        v.borrow_mut().remove(&(hwnd.0 as usize));
    });
}

pub(super) fn present(hwnd: HWND, r: Rect, paint: &Paint) -> Result<(), Error> {
    let before = unsafe { GetForegroundWindow() };
    VIEWS.with(|v| v.borrow_mut().insert(hwnd.0 as usize, paint.clone()));
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            r.x,
            r.y,
            r.width,
            r.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(|_| Error::Receiver)?;
        if !RedrawWindow(hwnd, None, None, RDW_INVALIDATE | RDW_UPDATENOW).as_bool()
            || !painted(hwnd)
            || GetForegroundWindow() != before
        {
            return Err(Error::Receiver);
        }
    }
    Ok(())
}
pub(super) fn painted(hwnd: HWND) -> bool {
    VIEWS.with(|v| v.borrow().contains_key(&(hwnd.0 as usize)))
}

// 与 ui/tokens.ts 的浅色表面、分隔线、墨色一致，Win32 颜色以 BGR 存储。
const INK: COLORREF = COLORREF(0x191b1c);
const PAPER: COLORREF = COLORREF(0xffffff);
const MUTED: COLORREF = COLORREF(0xe7edef);
fn draw(dc: HDC, r: RECT, p: &Paint) -> bool {
    unsafe {
        let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
        let mut ok = SetDCBrushColor(dc, if p.line { INK } else { PAPER }) != COLORREF(CLR_INVALID)
            && FillRect(dc, &r, brush) != 0;
        if p.line {
            return ok;
        }
        ok &= SetDCBrushColor(dc, COLORREF(0xd7dfe2)) != COLORREF(CLR_INVALID)
            && FrameRect(dc, &r, brush) != 0;
        let n = if p.menu.is_some() { 2 } else { p.private.len() };
        let length = if p.vertical { r.bottom } else { r.right };
        for i in 0..n {
            let (lo, hi) = segment(length, i, n);
            let mut block = if p.vertical {
                RECT {
                    left: 3,
                    top: lo,
                    right: r.right - 3,
                    bottom: hi,
                }
            } else {
                RECT {
                    left: lo,
                    top: 3,
                    right: hi,
                    bottom: r.bottom - 3,
                }
            };
            let current = p.current == Some(i);
            let removing = p.menu.is_some_and(|page| {
                matches!(
                    (page, i),
                    (super::menu::Page::Choices, 1) | (super::menu::Page::Confirm, 0)
                )
            });
            let (fg, bg) = if removing {
                (PAPER, COLORREF(0x352fc6))
            } else if current {
                (PAPER, INK)
            } else {
                (INK, MUTED)
            };
            ok &= SetDCBrushColor(dc, bg) != COLORREF(CLR_INVALID)
                && FillRect(dc, &block, brush) != 0;
            if p.menu.is_none() && p.private[i] {
                let hatch = CreateHatchBrush(
                    HS_BDIAGONAL,
                    if current {
                        COLORREF(0x555555)
                    } else {
                        COLORREF(0xbbbbbb)
                    },
                );
                ok &= SetBkMode(dc, TRANSPARENT) != 0
                    && !hatch.0.is_null()
                    && FillRect(dc, &block, hatch) != 0;
                if !hatch.0.is_null() {
                    ok &= DeleteObject(hatch).as_bool();
                }
            }
            if p.preview == Some(i) {
                ok &= SetDCBrushColor(dc, INK) != COLORREF(CLR_INVALID)
                    && FrameRect(dc, &block, brush) != 0;
            }
            let text = if let Some(page) = p.menu {
                page.labels()[i].into()
            } else if current || p.preview == Some(i) {
                format!("{}/{n}", i + 1)
            } else {
                (i + 1).to_string()
            };
            let mut wide: Vec<_> = text.encode_utf16().collect();
            ok &= SetBkMode(dc, TRANSPARENT) != 0
                && SetTextColor(dc, fg) != COLORREF(CLR_INVALID)
                && DrawTextW(
                    dc,
                    &mut wide,
                    &mut block,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                ) > 0;
        }
        ok && GdiFlush().as_bool()
    }
}
