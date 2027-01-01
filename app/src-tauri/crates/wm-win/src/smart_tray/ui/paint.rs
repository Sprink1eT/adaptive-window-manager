//! 只替换标准控件的客户区绘制。键盘、鼠标捕获、复选状态、滚动和通知都由原生控件处理。
mod chrome;
pub(super) mod motion;
mod widgets;

use super::{
    layout::{fonts, view},
    surface::{blend, inset, Box4, Color, Mark, Palette, Surface, LIGHT},
    *,
};
use windows::Win32::{
    Foundation::{COLORREF, SIZE},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        Input::KeyboardAndMouse::{
            GetFocus, IsWindowEnabled, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    },
};

thread_local! {
    static THEME:Cell<Palette>=const{Cell::new(LIGHT)};
    static HOT:Cell<(i32,isize)>=const{Cell::new((0,-1))};
}

fn bgr(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

// Windows 把应用和任务栏配色分开。只在建窗和系统通知时读当前用户的应用偏好。
unsafe fn application_theme() -> Option<u32> {
    use windows::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
    };

    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        windows::core::w!("AppsUseLightTheme"),
        RRF_RT_REG_DWORD,
        None,
        Some(std::ptr::from_mut(&mut value).cast()),
        Some(&mut size),
    );
    (status == ERROR_SUCCESS && size == size_of::<u32>() as u32).then_some(value)
}

fn high_contrast_enabled() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::from_mut(&mut contrast).cast()),
            Default::default(),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

pub(super) unsafe fn theme() {
    let high = high_contrast_enabled();
    motion::configure(high);
    THEME.set(if high {
        let sys = |i| bgr(GetSysColor(i));
        let ink = sys(COLOR_WINDOWTEXT);
        let paper = sys(COLOR_WINDOW);
        Palette {
            paper,
            base: paper,
            ink,
            quiet: ink,
            edge: ink,
            focus: sys(COLOR_HIGHLIGHT),
            link: ink,
            on: sys(COLOR_HIGHLIGHTTEXT),
            disabled: sys(COLOR_GRAYTEXT),
            high: true,
            dark: false,
        }
    } else {
        Palette::application(application_theme())
    });
}

unsafe fn apply_backdrop_attrs(hwnd: HWND, dark: bool, high_contrast: bool) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    // 只请求主窗口原生非客户区材质。旧系统不支持该属性时保留标准标题栏。
    let dark = windows::Win32::Foundation::BOOL::from(dark);
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        std::ptr::from_ref(&dark).cast(),
        std::mem::size_of_val(&dark) as u32,
    );
    let material = if high_contrast {
        DWMSBT_NONE
    } else {
        DWMSBT_MAINWINDOW
    };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_SYSTEMBACKDROP_TYPE,
        std::ptr::from_ref(&material).cast(),
        std::mem::size_of_val(&material) as u32,
    );
}

pub(super) unsafe fn backdrop(hwnd: HWND) {
    let p = THEME.get();
    apply_backdrop_attrs(hwnd, p.dark, p.high);
}

/// 按当前 Windows 应用深浅色和高对比状态，为外部宿主窗口设置非客户区暗色标题栏与云母材质。
/// 仅作用于非客户区，不支持的系统自动保持标准标题栏。
pub fn apply_system_backdrop(raw_hwnd: usize) {
    if raw_hwnd == 0 {
        return;
    }
    let high = high_contrast_enabled();
    let dark = !high && unsafe { application_theme() } == Some(0);
    unsafe {
        apply_backdrop_attrs(HWND(raw_hwnd as *mut std::ffi::c_void), dark, high);
    }
}

pub(super) fn outer(id: i32) -> bool {
    matches!(
        id,
        0 | 1
            | 17
            | groups::PAGE
            | groups::STATUS_ID
            | BRAND
            | HOME
            | APPS
            | STATUS
            | BADGE
            | TOGGLE
            | key_page::OPEN
            | key_page::SUMMARY
            | TRAY
            | EXIT
            | 300
            | 301
            | key_page::BACK
            | key_page::STATUS
            | key_page::SAVE
    )
}

fn background(id: i32, p: Palette) -> Color {
    if id == 0
        || matches!(
            id,
            BRAND | HOME | APPS | key_page::OPEN | groups::PAGE | BADGE | TOGGLE | TRAY | EXIT
        )
    {
        p.base
    } else {
        p.paper
    }
}

pub(super) unsafe fn colors(dc: HDC, ctrl: HWND) -> LRESULT {
    let p = THEME.get();
    let id = GetDlgCtrlID(ctrl);
    let ink = match id {
        5 | 20 | TRIAL_HINT => p.link,
        19
        | INTRO
        | COMPARISON
        | key_page::SUMMARY
        | GUIDE
        | COUNT
        | SCOPE
        | RECENT_APP
        | 301
        | 305 => p.quiet,
        _ => p.ink,
    };
    let bg = COLORREF(bgr(background(id, p)));
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, bg);
    SetTextColor(dc, COLORREF(bgr(ink)));
    SetDCBrushColor(dc, bg);
    LRESULT(GetStockObject(DC_BRUSH).0 as isize)
}

pub(super) unsafe fn hook(ctrl: HWND) -> bool {
    SetWindowSubclass(ctrl, Some(child), 1, 0).as_bool()
}

unsafe fn invalidate(hwnd: HWND, id: i32) {
    if key_page::FIELDS.contains(&id) {
        if let Ok(parent) = GetParent(hwnd) {
            let _ = InvalidateRect(parent, None, false);
        }
    } else {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe extern "system" fn child(
    hwnd: HWND,
    event: u32,
    w: WPARAM,
    l: LPARAM,
    uid: usize,
    _: usize,
) -> LRESULT {
    const WM_MOUSELEAVE: u32 = 0x02a3;
    let id = GetDlgCtrlID(hwnd);
    let edit = key_page::FIELDS.contains(&id);
    match event {
        WM_PAINT | WM_PRINTCLIENT if !edit => return render(hwnd, event, w, id),
        WM_ERASEBKGND if !edit => return LRESULT(1),
        WM_MOUSEMOVE => {
            if !motion::inside(hwnd, l) {
                if HOT.with(|hot| input::leave(hot, id)) {
                    motion::pointer(hwnd, id, false);
                    invalidate(hwnd, id);
                }
                return DefSubclassProc(hwnd, event, w, l);
            };
            let hit = if id == LIST {
                SendMessageW(hwnd, LB_ITEMFROMPOINT, WPARAM(0), l).0
            } else {
                0
            };
            if HOT.get() != (id, hit) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    ..Default::default()
                };
                if HOT.get().0 == id || TrackMouseEvent(&mut track).is_ok() {
                    HOT.with(|hot| {
                        input::enter(hot, (id, hit), |dirty| {
                            if dirty == id {
                                invalidate(hwnd, id);
                            } else if let Ok(old) =
                                GetParent(hwnd).and_then(|p| GetDlgItem(p, dirty))
                            {
                                motion::pointer(old, dirty, false);
                                invalidate(old, dirty);
                            }
                        })
                    });
                }
            }
            if HOT.get().0 == id {
                motion::pointer(hwnd, id, true);
            }
        }
        WM_MOUSELEAVE | WM_NCDESTROY | WM_SHOWWINDOW | WM_ENABLE => {
            if event == WM_MOUSELEAVE {
                motion::pointer(hwnd, id, false);
            } else {
                motion::remove(hwnd, id);
            }
            if HOT.with(|hot| input::leave(hot, id)) {
                invalidate(hwnd, id);
            }
            if event == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(hwnd, Some(child), uid);
            }
        }
        _ => {}
    }
    let scrolled = id == LIST
        && matches!(
            event,
            WM_VSCROLL
                | WM_MOUSEWHEEL
                | LB_SETTOPINDEX
                | LB_SETCURSEL
                | LB_SETITEMHEIGHT
                | WM_KEYDOWN
        );
    if (scrolled || (id == LIST && event == LB_RESETCONTENT)) && HOT.get().0 == LIST {
        HOT.set((0, -1));
    }
    let result = DefSubclassProc(hwnd, event, w, l);
    if scrolled {
        if let Ok(parent) = GetParent(hwnd) {
            refresh_buttons(parent);
        }
    }
    // 原生 BUTTON 仍是按下态的唯一来源。同步收回经典主题直接画出的按压底色。
    if matches!(
        event,
        BM_SETSTATE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_KILLFOCUS
            | WM_KEYDOWN
            | WM_KEYUP
            | WM_CANCELMODE
    ) && motion::press(hwnd, id)
    {
        let _ = RedrawWindow(
            hwnd,
            None,
            None,
            RDW_NOERASE | RDW_INVALIDATE | RDW_UPDATENOW,
        );
        return result;
    }
    // 经典主题可能直接向 DC 画出按下或焦点，等原控件完成状态转换后再刷新。
    if matches!(event, WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE)
        || (!edit
            && matches!(
                event,
                WM_SETTEXT
                    | BM_SETSTATE
                    | BM_SETCHECK
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_CAPTURECHANGED
                    | WM_KEYDOWN
                    | WM_KEYUP
                    | WM_CHAR
                    | LB_SETCURSEL
                    | LB_SETTOPINDEX
                    | WM_MOUSEWHEEL
                    | WM_VSCROLL
            ))
    {
        invalidate(hwnd, id);
    }
    result
}

struct Line {
    text: Vec<u16>,
    font: HFONT,
    rect: Box4,
    ink: Color,
    align: DRAW_TEXT_FORMAT,
}

struct Page {
    sheet: Surface,
    lines: Vec<Line>,
    palette: Palette,
}

impl Page {
    fn label(&mut self, s: &str, font: HFONT, rect: Box4, ink: Color, align: DRAW_TEXT_FORMAT) {
        self.lines.push(Line {
            text: s.encode_utf16().collect(),
            font,
            rect,
            ink,
            align,
        });
    }

    unsafe fn flush(&mut self, dst: HDC) {
        let (w, h) = (self.sheet.width, self.sheet.height);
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
        let dc = CreateCompatibleDC(dst);
        let bitmap = CreateCompatibleBitmap(dst, w, h);
        let old = SelectObject(dc, bitmap);
        let out = if old.is_invalid() { dst } else { dc };
        let state = SaveDC(out);
        SetDIBitsToDevice(
            out,
            0,
            0,
            w as u32,
            h as u32,
            0,
            0,
            0,
            h as u32,
            self.sheet.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        );
        SetBkMode(out, TRANSPARENT);
        for line in &mut self.lines {
            SelectObject(out, line.font);
            SetTextColor(out, COLORREF(bgr(line.ink)));
            let [x, y, width, height] = line.rect;
            let mut rect = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            DrawTextW(
                out,
                &mut line.text,
                &mut rect,
                if line.align == DT_WORDBREAK {
                    DT_WORDBREAK | DT_NOPREFIX
                } else {
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | line.align
                },
            );
        }
        let _ = RestoreDC(out, state);
        if !old.is_invalid() {
            let _ = BitBlt(dst, 0, 0, w, h, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
        }
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap);
    }
}

pub(super) unsafe fn render(hwnd: HWND, event: u32, w: WPARAM, id: i32) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();
    let dc = if event == WM_PAINT {
        BeginPaint(hwnd, &mut ps)
    } else {
        HDC(w.0 as _)
    };
    let mut r = RECT::default();
    if !dc.is_invalid() && GetClientRect(hwnd, &mut r).is_ok() && r.right > 0 && r.bottom > 0 {
        let palette = THEME.get();
        let mut page = Page {
            sheet: Surface::new(r.right, r.bottom, background(id, palette)),
            lines: Vec::new(),
            palette,
        };
        match id {
            0 => page.shell(hwnd),
            LIST => page.rows(hwnd),
            _ => page.control(hwnd, id, dc),
        }
        page.flush(dc);
    }
    if event == WM_PAINT {
        let _ = EndPaint(hwnd, &ps);
    }
    LRESULT(0)
}
