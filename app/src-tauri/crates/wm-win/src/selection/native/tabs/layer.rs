//! 仅给自有的 WS_EX_NOACTIVATE 组签提交像素。动画复用同一张 DIB，不读窗口表面。
use super::{
    surface::{Contrast, Digits, Surface},
    Error,
};
use std::ptr;
use windows::core::w;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::*,
    },
};
use wm_core::frame_geometry::Rect;

#[derive(Default, Clone, Copy, Eq, PartialEq)]
pub(super) struct Settings {
    pub contrast: Option<Contrast>,
    pub animate: bool,
}
impl Settings {
    pub fn read() -> Self {
        let mut high = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let mut motion = BOOL(0);
        unsafe {
            let contrast = (SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                high.cbSize,
                Some(ptr::from_mut(&mut high).cast()),
                Default::default(),
            )
            .is_err()
                || high.dwFlags.contains(HCF_HIGHCONTRASTON))
            .then(|| {
                let rgb = |index| GetSysColor(index).swap_bytes() >> 8;
                Contrast {
                    paper: rgb(COLOR_WINDOW),
                    ink: rgb(COLOR_WINDOWTEXT),
                    active: rgb(COLOR_HIGHLIGHT),
                    on_active: rgb(COLOR_HIGHLIGHTTEXT),
                }
            });
            let animate = contrast.is_none()
                && SystemParametersInfoW(
                    SPI_GETCLIENTAREAANIMATION,
                    0,
                    Some(ptr::from_mut(&mut motion).cast()),
                    Default::default(),
                )
                .is_ok()
                && motion.as_bool();
            Self { contrast, animate }
        }
    }
}

struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    font: HFONT,
    bits: *mut std::ffi::c_void,
    width: i32,
    height: i32,
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.bitmap);
        }
    }
}
impl Bitmap {
    fn new(width: i32, height: i32) -> Result<Self, Error> {
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err(Error::Receiver);
        }
        unsafe {
            let mut out = Self {
                dc: CreateCompatibleDC(None),
                bitmap: HBITMAP::default(),
                font: HFONT::default(),
                bits: ptr::null_mut(),
                width,
                height,
            };
            if out.dc.is_invalid() {
                return Err(Error::Receiver);
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            out.bitmap = CreateDIBSection(out.dc, &info, DIB_RGB_COLORS, &mut out.bits, None, 0)
                .map_err(|_| Error::Receiver)?;
            if out.bits.is_null() || SelectObject(out.dc, out.bitmap).is_invalid() {
                return Err(Error::Receiver);
            }
            ptr::write_bytes(out.bits.cast::<u32>(), 0, (width * height) as usize);
            Ok(out)
        }
    }
    fn pixels(&mut self) -> &mut [u32] {
        // 正向、32 位 BI_RGB 的每行正好 width 个 u32，画布存活且 GDI 字形已刷出。
        unsafe {
            std::slice::from_raw_parts_mut(self.bits.cast(), (self.width * self.height) as usize)
        }
    }
}

fn digits(thick: i32) -> Result<Digits, Error> {
    let scale = |n| (n * thick + 12) / 24;
    let (width, height) = (scale(6), scale(14));
    let mut b = Bitmap::new(width * 11, height)?;
    unsafe {
        b.font = CreateFontW(
            -scale(11),
            width,
            0,
            0,
            700,
            0,
            0,
            0,
            DEFAULT_CHARSET.0.into(),
            0,
            0,
            ANTIALIASED_QUALITY.0.into(),
            0,
            w!("Consolas"),
        );
        if b.font.is_invalid()
            || SelectObject(b.dc, b.font).is_invalid()
            || SetBkMode(b.dc, TRANSPARENT) == 0
            || SetTextColor(b.dc, COLORREF(0xffffff)) == COLORREF(CLR_INVALID)
        {
            return Err(Error::Receiver);
        }
        for (i, glyph) in "0123456789/".encode_utf16().enumerate() {
            let left = i as i32 * width;
            let mut cell = RECT {
                left,
                top: 0,
                right: left + width,
                bottom: height,
            };
            if DrawTextW(
                b.dc,
                &mut [glyph],
                &mut cell,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
            ) == 0
            {
                return Err(Error::Receiver);
            }
        }
        if !GdiFlush().as_bool() {
            return Err(Error::Receiver);
        }
    }
    // 用实际墨迹居中，避免字体行框自身留白使读数偏上。
    let stride = b.width as usize;
    let mut masks: Vec<_> = b.pixels().iter().map(|&p| p as u8).collect();
    let top = masks.iter().position(|&p| p != 0).ok_or(Error::Receiver)? / stride;
    let bottom = masks.iter().rposition(|&p| p != 0).ok_or(Error::Receiver)? / stride;
    masks.rotate_left(stride * top);
    masks.rotate_right(stride * ((height as usize - 1 - (bottom - top)) / 2));
    Ok(Digits {
        width,
        height,
        masks,
    })
}

pub(super) struct Layer {
    bitmap: Bitmap,
    digits: Digits,
}
impl Layer {
    pub fn new(r: Rect, line: bool) -> Result<Self, Error> {
        Ok(Self {
            bitmap: Bitmap::new(r.width, r.height)?,
            digits: if line {
                Digits::default()
            } else {
                digits(r.width.min(r.height))?
            },
        })
    }
    pub fn present(
        &mut self,
        hwnd: HWND,
        r: Rect,
        surface: Surface<'_>,
        show: bool,
    ) -> Result<(), Error> {
        let b = &mut self.bitmap;
        if (b.width, b.height) != (r.width, r.height) {
            return Err(Error::Receiver);
        }
        surface.draw(&self.digits, b.pixels(), r.width, r.height);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x: r.x, y: r.y }),
                Some(&SIZE {
                    cx: r.width,
                    cy: r.height,
                }),
                b.dc,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|_| Error::Receiver)?;
            if show {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                )
                .map_err(|_| Error::Receiver)?;
            }
            if GetForegroundWindow() == hwnd {
                return Err(Error::Receiver);
            }
        }
        Ok(())
    }
}

// HICON 由资源读取端持有。两次绘制都只写入本线程的定长内存画布。
pub(super) fn rasterize(handle: HICON, side: i32) -> Option<super::icon::Icon> {
    let mut image = Bitmap::new(side, side).ok()?;
    let mut pass = |color| {
        image.pixels().fill(color);
        unsafe {
            DrawIconEx(
                image.dc,
                0,
                0,
                handle,
                side,
                side,
                0,
                None,
                DI_NORMAL | DI_NOMIRROR,
            )
            .ok()?;
            GdiFlush().as_bool().then(|| image.pixels().to_vec())
        }
    };
    super::icon::Icon::decode(side, &pass(0xff000000)?, &pass(0xffffffff)?)
}
