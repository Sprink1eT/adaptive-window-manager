//! 只在自己的窗口绘制两个缩略图。预览数据随进程退出销毁。
use super::comparison::Comparison;
use std::sync::OnceLock;
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};
use wm_core::frame_geometry::Rect;

static PREVIEW: OnceLock<Comparison> = OnceLock::new();
const INK: u32 = 0x193731;
const MUTED: u32 = 0x50645f;
const GREEN: u32 = 0x116953;

pub fn show(data: Comparison) -> Result<(), ()> {
    let area = data.sample.area;
    let scaled = |n| n * data.sample.dpi as i32 / 96;
    let width = scaled(940).min(area.width);
    let height = scaled(540).min(area.height);
    PREVIEW.set(data).map_err(|_| ())?;
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).map_err(|_| ())?.0);
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(|_| ())?,
            lpszClassName: w!("AdaptiveWM.ReadOnlyPreview"),
            style: CS_HREDRAW | CS_VREDRAW,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(());
        }
        let _own_window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!("适窗   /   文件资源管理器   ·   只读预览"),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_VISIBLE,
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
            None,
            None,
            instance,
            None,
        )
        .map_err(|_| ())?;
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => return Err(()),
                0 => return Ok(()),
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match event {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut bounds = RECT::default();
            if !dc.0.is_null() && GetClientRect(hwnd, &mut bounds).is_ok() {
                if let Some(data) = PREVIEW.get() {
                    draw(dc, bounds, data);
                }
            }
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, event, w, l),
    }
}

fn rgb(value: u32) -> COLORREF {
    COLORREF(value.swap_bytes() >> 8)
}

fn block(dc: HDC, rect: RECT, color: u32, radius: i32) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        if brush.0.is_null() {
            return;
        }
        if radius == 0 {
            FillRect(dc, &rect, brush);
        } else {
            let region =
                CreateRoundRectRgn(rect.left, rect.top, rect.right, rect.bottom, radius, radius);
            if !region.0.is_null() {
                let _ = FillRgn(dc, region, brush);
                let _ = DeleteObject(region);
            }
        }
        let _ = DeleteObject(brush);
    }
}

// 绘制坐标以 920 × 490 设计区域为基准，窗口与工作区则按实测比例映射。
struct Canvas {
    dc: HDC,
    scale: f64,
    x: i32,
    y: i32,
}

impl Canvas {
    fn px(&self, n: i32) -> i32 {
        (f64::from(n) * self.scale).round() as i32
    }
    fn rect(&self, x: i32, y: i32, width: i32, height: i32) -> RECT {
        RECT {
            left: self.x + self.px(x),
            top: self.y + self.px(y),
            right: self.x + self.px(x + width),
            bottom: self.y + self.px(y + height),
        }
    }

    fn label(&self, mut rect: RECT, text: &str, size: i32, color: u32) {
        let mut chars: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let font = CreateFontW(
                -self.px(size),
                0,
                0,
                0,
                if size >= 18 { 600 } else { 400 },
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
                return;
            }
            let old = SelectObject(self.dc, font);
            SetTextColor(self.dc, rgb(color));
            DrawTextW(
                self.dc,
                &mut chars,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
            let _ = DeleteObject(font);
        }
    }

    fn panel(&self, data: &Comparison, x: i32, frame: Rect, title: &str, accent: u32) {
        self.label(self.rect(x, 88, 414, 34), title, 18, accent);
        let space = self.rect(x, 128, 414, 232);
        block(self.dc, space, 0xeaf0ed, self.px(15));
        let (left, top, right, bottom) = data.bounds();
        let ratio = ((f64::from(space.right - space.left) - 2.0) / (right - left))
            .min((f64::from(space.bottom - space.top) - 2.0) / (bottom - top));
        let project = |r: Rect| {
            let ox = f64::from(space.left + space.right) / 2.0
                + (f64::from(r.x) - (left + right) / 2.0) * ratio;
            let oy = f64::from(space.top + space.bottom) / 2.0
                + (f64::from(r.y) - (top + bottom) / 2.0) * ratio;
            RECT {
                left: ox.round() as i32,
                top: oy.round() as i32,
                right: (ox + f64::from(r.width) * ratio).round() as i32,
                bottom: (oy + f64::from(r.height) * ratio).round() as i32,
            }
        };
        let desktop = project(data.sample.area);
        block(self.dc, desktop, 0xd1e3dd, self.px(10));
        let window = project(frame);
        block(self.dc, window, accent, self.px(9));
        let border = self.px(2).max(1);
        // 只标示外框和标题栏，不画无法核实的侧栏或内容。
        let inner = RECT {
            left: window.left + border,
            top: window.top + self.px(12),
            right: window.right - border,
            bottom: window.bottom - border,
        };
        block(self.dc, inner, 0xffffff, self.px(5));
        self.label(self.rect(x, 365, 414, 36), &data.dimensions(frame), 15, INK);
    }
}

fn draw(dc: HDC, bounds: RECT, data: &Comparison) {
    let scale = (f64::from(bounds.right) / 920.).min(f64::from(bounds.bottom) / 490.);
    if scale <= 0. {
        return;
    }
    let c = Canvas {
        dc,
        scale,
        x: (bounds.right - (920. * scale) as i32) / 2,
        y: (bounds.bottom - (490. * scale) as i32) / 2,
    };
    block(dc, bounds, 0xfafcfb, 0);
    unsafe {
        SetBkMode(dc, TRANSPARENT);
    }
    let area = data.sample.area;
    c.label(c.rect(32, 15, 856, 45), data.headline, 26, INK);
    c.label(
        c.rect(32, 57, 856, 28),
        &format!(
            "文件资源管理器     /     工作区 {} × {} px     /     缩放 {}%",
            area.width,
            area.height,
            (data.sample.dpi * 100 + 48) / 96
        ),
        15,
        MUTED,
    );
    c.panel(data, 32, data.sample.frame, "现在的窗口", 0x516984);
    c.panel(data, 474, data.suggested, "适窗的视觉参考", GREEN);
    block(dc, c.rect(32, 414, 856, 53), 0xe4f3ec, c.px(14));
    c.label(
        c.rect(48, 414, 822, 53),
        "仅比较外框，无法判断侧栏和文件列表是否完整。原窗口未改动。",
        16,
        GREEN,
    );
}
