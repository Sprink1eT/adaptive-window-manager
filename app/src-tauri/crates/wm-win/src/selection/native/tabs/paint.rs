//! WndProc 只画本窗的脱敏投影，绝不接收或分发组操作。
use super::{layer::Settings, layout::MenuLayout, menu::Page, Error, Owned};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("AdaptiveWM_SelectionGroup");
type View = (Page, usize, MenuLayout);
thread_local! {
    static VIEWS:RefCell<HashMap<usize,View>>=RefCell::default();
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
    pub fn create(&self, style: WINDOW_EX_STYLE) -> Result<Owned, Error> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | style,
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
        Owned::bind(hwnd)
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
        WM_PAINT if painted(hwnd) => {
            let mut ps = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(hwnd, &mut ps) };
            let ok = std::panic::catch_unwind(|| {
                let mut r = RECT::default();
                let paint = VIEWS.with(|v| v.borrow().get(&(hwnd.0 as usize)).copied());
                !dc.0.is_null()
                    && unsafe { GetClientRect(hwnd, &mut r) }.is_ok()
                    && paint.is_some_and(|p| draw(dc, r, p))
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

pub(super) fn present(
    hwnd: HWND,
    layout: MenuLayout,
    page: Page,
    index: usize,
) -> Result<(), Error> {
    let r = layout.bounds;
    VIEWS.with(|v| {
        v.borrow_mut()
            .insert(hwnd.0 as usize, (page, index, layout))
    });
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
            || GetForegroundWindow() == hwnd
        {
            return Err(Error::Receiver);
        }
    }
    Ok(())
}
pub(super) fn painted(hwnd: HWND) -> bool {
    VIEWS.with(|v| v.borrow().contains_key(&(hwnd.0 as usize)))
}

// WM_PAINT 含提前返回和异常保护。先退选再释放，不能把创建的字体留在绘图上下文。
struct MenuFont {
    dc: HDC,
    font: HFONT,
    old: HGDIOBJ,
}

impl MenuFont {
    fn select(dc: HDC, height: i32) -> Option<Self> {
        unsafe {
            let font = CreateFontW(
                -height,
                0,
                0,
                0,
                400,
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
            if font.is_invalid() {
                return None;
            }
            let old = SelectObject(dc, font);
            if old.is_invalid() {
                let _ = DeleteObject(font);
                return None;
            }
            Some(Self { dc, font, old })
        }
    }
}

impl Drop for MenuFont {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.font);
        }
    }
}

// 两行与命中使用相同的分隔带，先说明要移出的序号，解散另页确认。
fn draw(dc: HDC, r: RECT, (page, index, layout): View) -> bool {
    let Some(_font) = MenuFont::select(dc, layout.font) else {
        return false;
    };
    unsafe {
        let high = Settings::read().contrast.is_some();
        let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
        let ink = if high {
            COLORREF(GetSysColor(COLOR_WINDOWTEXT))
        } else {
            COLORREF(0x232221)
        };
        let paper = if high {
            COLORREF(GetSysColor(COLOR_WINDOW))
        } else {
            COLORREF(0xfafafa)
        };
        let mut ok =
            SetDCBrushColor(dc, paper) != COLORREF(CLR_INVALID) && FillRect(dc, &r, brush) != 0;
        ok &= SetDCBrushColor(dc, if high { ink } else { COLORREF(0xcccac9) })
            != COLORREF(CLR_INVALID)
            && FrameRect(dc, &r, brush) != 0;
        for (i, label) in page.labels(index).into_iter().enumerate() {
            let row = layout.rows[i];
            let mut block = RECT {
                left: row.x,
                top: row.y,
                right: row.x + row.width,
                bottom: row.y + row.height,
            };
            let destructive = matches!((page, i), (Page::Choices, 1) | (Page::Confirm, 0));
            let color = if destructive && !high {
                COLORREF(0x352fb5)
            } else {
                ink
            };
            let mut wide: Vec<_> = label.encode_utf16().collect();
            ok &= SetBkMode(dc, TRANSPARENT) != 0
                && SetTextColor(dc, color) != COLORREF(CLR_INVALID)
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
