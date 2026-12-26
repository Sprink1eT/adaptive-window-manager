//! 仅回应用户的主动操作。不取外部窗口标题或图像，不拦截点击。
use super::signal::{Card, Mark, Motion, Style};
pub use super::signal::{Reply, PREVIOUS};
use crate::window_overlay::show_window_no_activate;
use std::{cell::Cell, ptr, time::Instant};
use windows::{
    core::w,
    Win32::{
        Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::*,
        },
    },
};

unsafe fn style(mark: Mark) -> Style {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    if SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        contrast.cbSize,
        Some(ptr::from_mut(&mut contrast).cast()),
        Default::default(),
    )
    .is_ok()
        && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    {
        let rgb = |index| {
            let [r, g, b, _] = GetSysColor(index).to_le_bytes();
            [r, g, b].map(f32::from)
        };
        return Style {
            mark,
            paper: rgb(COLOR_WINDOW),
            edge: rgb(COLOR_WINDOWTEXT),
            text: rgb(COLOR_WINDOWTEXT),
            chip: rgb(COLOR_HIGHLIGHT),
            stroke: rgb(COLOR_HIGHLIGHTTEXT),
        };
    }
    Style::light(mark)
}

// 一个回执只创建一次内存画布。DC 销毁后再释放选入的字形和位图，包括创建中途失败的分支。
struct Canvas {
    dc: HDC,
    font: HFONT,
    bitmap: HBITMAP,
    bits: *mut std::ffi::c_void,
    text: Vec<u8>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.bitmap);
        }
    }
}

impl Canvas {
    unsafe fn prepare(
        work: RECT,
        frame: RECT,
        dpi: u32,
        mark: Mark,
        msg: &str,
    ) -> Option<(Self, Card)> {
        let mut surface = Self {
            dc: CreateCompatibleDC(None),
            font: CreateFontW(
                -((12 * dpi as i32 + 48) / 96),
                0,
                0,
                0,
                550,
                0,
                0,
                0,
                DEFAULT_CHARSET.0.into(),
                0,
                0,
                ANTIALIASED_QUALITY.0.into(),
                0,
                w!("Microsoft YaHei UI"),
            ),
            bitmap: HBITMAP::default(),
            bits: ptr::null_mut(),
            text: Vec::new(),
        };
        let dc = surface.dc;
        if dc.is_invalid()
            || surface.font.is_invalid()
            || SelectObject(dc, surface.font).is_invalid()
        {
            return None;
        }
        let edges = |r: RECT| [r.left, r.top, r.right, r.bottom];
        let (mut line, card) = mark.fit(msg, |candidate| {
            let line: Vec<_> = candidate.encode_utf16().collect();
            let mut size = SIZE::default();
            if !GetTextExtentPoint32W(dc, &line, &mut size).as_bool() {
                return None;
            }
            let card = Card::new(edges(work), edges(frame), dpi, size.cx)?;
            Some((line, card))
        })?;
        let (w, h) = (card.bounds.width, card.bounds.height);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        surface.bitmap =
            CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut surface.bits, None, 0).ok()?;
        if surface.bits.is_null() || SelectObject(dc, surface.bitmap).is_invalid() {
            return None;
        }
        // 只栅格化自己的黑底白字。32 位顶向下 DIB 每行正好 w 个像素。
        let len = w as usize * h as usize;
        ptr::write_bytes(surface.bits.cast::<u32>(), 0, len);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xffffff));
        let (left, right) = card.text_insets();
        let mut rect = RECT {
            left,
            top: 0,
            right: w - right,
            bottom: h,
        };
        if DrawTextW(
            dc,
            &mut line,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        ) == 0
            || !GdiFlush().as_bool()
        {
            return None;
        }
        let glyphs = std::slice::from_raw_parts(surface.bits.cast::<u32>(), len);
        surface.text = glyphs.iter().map(|&pixel| pixel as u8).collect();
        // 按实际有墨的上下边缘居中，避开不同字体上留白的差异。
        let top = surface.text.iter().position(|&v| v > 16)? / w as usize;
        let bottom = surface.text.iter().rposition(|&v| v > 16)? / w as usize;
        let offset = ((top + bottom + 1) as i32 - h).div_euclid(2);
        surface
            .text
            .rotate_left(offset.rem_euclid(h) as usize * w as usize);
        Some((surface, card))
    }
}

struct Signal {
    hwnd: HWND,
    front: HWND,
    canvas: Canvas,
    card: Card,
    style: Style,
    start: Instant,
    animate: bool,
    previous: Option<Motion>,
}

impl Signal {
    unsafe fn refresh(&mut self) -> Option<()> {
        if self.front != GetForegroundWindow() {
            return None;
        }
        let motion = Motion::at(self.start.elapsed().as_millis(), self.animate)?;
        // 停留期间只检查归属和过期，不重绘。系统关闭动画时直接显示完整回执。
        if self.previous != Some(motion) {
            let c = &self.canvas;
            let pixels = std::slice::from_raw_parts_mut(c.bits.cast::<u32>(), c.text.len());
            self.card.draw(&self.style, motion, &c.text, pixels);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: (255. * motion.visibility).round() as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if self.front != GetForegroundWindow() {
                return None;
            }
            let size = SIZE {
                cx: self.card.bounds.width,
                cy: self.card.bounds.height,
            };
            UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                Some(&size),
                c.dc,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .ok()?;
            self.previous = Some(motion);
        }
        let interval = if motion == Motion::OPEN { 64 } else { 16 };
        (SetTimer(self.hwnd, 1, interval, None) != 0).then_some(())
    }
}

thread_local! {
    static ACTIVE: Cell<Option<Signal>> = const { Cell::new(None) };
}

pub unsafe fn show(origin: HWND, reply: Reply<'_>) -> Option<HWND> {
    if let Some(previous) = ACTIVE.take() {
        let _ = DestroyWindow(previous.hwnd);
    }
    let instance = HINSTANCE(GetModuleHandleW(None).ok()?.0);
    let class = w!("AdaptiveWM.ManualFeedback");
    let _ = RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class,
        ..Default::default()
    });
    let front = GetForegroundWindow();
    let monitor = MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut dy) = (0, 0);
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy).ok()?;
    if !(96..=768).contains(&dpi) || dy != dpi || !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    // 写后回读期间用户可能已切窗。此时只在工作区上缘说明归属，不把旧尺寸贴在新窗口旁。
    let switched = !origin.0.is_null() && front != origin;
    let mut frame = RECT::default();
    if switched {
        frame = info.rcWork;
    } else {
        DwmGetWindowAttribute(
            front,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            ptr::from_mut(&mut frame).cast(),
            size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    let (mark, caption) = reply.caption(switched);
    let (canvas, card) = Canvas::prepare(info.rcWork, frame, dpi, mark, caption)?;
    let bounds = card.bounds;
    let mut motion = BOOL(0);
    let animate = SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        Some(ptr::from_mut(&mut motion).cast()),
        Default::default(),
    )
    .is_ok()
        && motion.as_bool();
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
        class,
        None,
        WS_POPUP,
        bounds.x,
        bounds.y,
        bounds.width,
        bounds.height,
        None,
        None,
        instance,
        None,
    )
    .ok()?;
    let mut signal = Signal {
        hwnd,
        front,
        canvas,
        card,
        style: style(mark),
        start: Instant::now(),
        animate,
        previous: None,
    };
    if signal.refresh().is_none() || show_window_no_activate(hwnd.0 as isize, bounds).is_err() {
        let _ = DestroyWindow(hwnd);
        return None;
    }
    ACTIVE.set(Some(signal));
    Some(hwnd)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    if msg == WM_DESTROY {
        let _ = KillTimer(hwnd, 1);
    }
    if (msg == WM_TIMER && w.0 == 1) || msg == WM_NCDESTROY {
        if let Some(mut signal) = ACTIVE.take() {
            if hwnd != signal.hwnd {
                ACTIVE.set(Some(signal));
            } else if msg == WM_TIMER {
                if signal.refresh().is_some() {
                    ACTIVE.set(Some(signal));
                } else {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}
