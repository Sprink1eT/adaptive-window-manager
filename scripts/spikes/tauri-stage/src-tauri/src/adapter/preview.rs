//! 悬停预览：原生辅窗 + DWM 缩略图。用原生窗而不是第二个 WebView，是因为 DWM 缩略图本来就需要
//! 一个目标 HWND，原生窗零 WebView 开销；代价是失败降级时的图标也得用 GDI 画。
//! 辅窗在自己的线程里跑消息循环；调用方用 SendMessage 同步拿结果，不碰 UI 线程。
use super::winid::{is_protected, to_hwnd};
use std::sync::Mutex;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const MSG_SHOW: u32 = WM_APP + 1;
const MSG_HIDE: u32 = WM_APP + 2;
const MSG_QUIT: u32 = WM_APP + 3;

/// 预览结果：缩略图 / 降级为图标 / 失败（连图标都没画出来）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Thumbnail,
    IconFallback,
}

#[derive(Clone)]
pub struct ShowCmd {
    pub src: isize,
    /// 预览窗锚点竖边与顶边（屏幕物理像素）：to_right 时是面板右缘+间距（预览向右展开），
    /// 否则是面板左缘-间距（预览向左展开，原屏幕边缘摆法）
    pub anchor: i32,
    pub to_right: bool,
    pub anchor_top: i32,
    pub work: RECT,
    pub max_w: i32,
    pub max_h: i32,
    pub pad: i32,
    pub fallback_w: i32,
    pub fallback_h: i32,
    pub icon_px: i32,
    pub dark: bool,
    /// 注入故障：强制走降级
    pub inject_thumb_failure: bool,
}

struct State {
    hwnd: isize,
    cmd: Option<ShowCmd>,
    thumb: isize,
    fallback_src: Option<isize>,
    dark: bool,
}

static STATE: Mutex<State> = Mutex::new(State { hwnd: 0, cmd: None, thumb: 0, fallback_src: None, dark: true });

fn colors(dark: bool) -> (COLORREF, COLORREF) {
    // BGR；背景与描边取自共用令牌 palette 的 window / control_stroke 近似值
    if dark { (COLORREF(0x0020_2020), COLORREF(0x0058_5858)) } else { (COLORREF(0x00F3_F3F3), COLORREF(0x00C8_C8C8)) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        MSG_SHOW => LRESULT(on_show(hwnd) as isize),
        MSG_HIDE => {
            release_thumb();
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(1)
        }
        MSG_QUIT => {
            release_thumb();
            let _ = DestroyWindow(hwnd);
            LRESULT(1)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn release_thumb() {
    let mut st = STATE.lock().unwrap();
    if st.thumb != 0 {
        let _ = unsafe { DwmUnregisterThumbnail(st.thumb) };
        st.thumb = 0;
    }
    st.fallback_src = None;
}

fn on_show(hwnd: HWND) -> i32 {
    release_thumb();
    let Some(cmd) = STATE.lock().unwrap().cmd.clone() else { return 0 };
    // 双保险：受保护窗口无论上层怎么调用，都不创建缩略图
    let want_thumb = !cmd.inject_thumb_failure && !is_protected(cmd.src);
    let thumb = if want_thumb { try_register(hwnd, &cmd) } else { None };
    let (w, h, shown) = match &thumb {
        Some((_, fit)) => (fit.0 + 2 * cmd.pad, fit.1 + 2 * cmd.pad, Shown::Thumbnail),
        None => (cmd.fallback_w, cmd.fallback_h, Shown::IconFallback),
    };
    place(hwnd, &cmd, w, h);
    {
        let mut st = STATE.lock().unwrap();
        st.dark = cmd.dark;
        match &thumb {
            Some((id, _)) => st.thumb = *id,
            None => st.fallback_src = Some(cmd.src),
        }
    }
    if let Some((id, fit)) = thumb {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT { left: cmd.pad, top: cmd.pad, right: cmd.pad + fit.0, bottom: cmd.pad + fit.1 },
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        if unsafe { DwmUpdateThumbnailProperties(id, &props) }.is_err() {
            return 0;
        }
    }
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, true);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    if shown == Shown::Thumbnail { 1 } else { 2 }
}

/// 注册缩略图并按源窗口比例缩放到 max 框内（只缩小不放大）。
fn try_register(hwnd: HWND, cmd: &ShowCmd) -> Option<(isize, (i32, i32))> {
    unsafe {
        let id = DwmRegisterThumbnail(hwnd, to_hwnd(cmd.src)).ok()?;
        let Ok(size) = DwmQueryThumbnailSourceSize(id) else {
            let _ = DwmUnregisterThumbnail(id);
            return None;
        };
        if size.cx <= 0 || size.cy <= 0 {
            let _ = DwmUnregisterThumbnail(id);
            return None;
        }
        let (bw, bh) = (cmd.max_w - 2 * cmd.pad, cmd.max_h - 2 * cmd.pad);
        let scale = (bw as f64 / size.cx as f64).min(bh as f64 / size.cy as f64).min(1.0);
        let fit = (((size.cx as f64 * scale).round() as i32).max(1), ((size.cy as f64 * scale).round() as i32).max(1));
        Some((id, fit))
    }
}

/// 摆位：向远离面板的方向展开（to_right 时左缘贴锚点、否则右缘贴锚点），顶边与面板对齐；
/// 越出工作区时夹回，避开屏幕边缘。
fn place(hwnd: HWND, cmd: &ShowCmd, w: i32, h: i32) {
    let raw_x = if cmd.to_right { cmd.anchor } else { cmd.anchor - w };
    let x = raw_x.clamp(cmd.work.left, (cmd.work.right - w).max(cmd.work.left));
    let y = cmd.anchor_top.clamp(cmd.work.top, (cmd.work.bottom - h).max(cmd.work.top));
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
    }
    crate::config::log(&format!("预览窗 矩形=[{},{},{},{}]", x, y, x + w, y + h));
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let (bg, _) = colors(STATE.lock().unwrap().dark);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let brush = CreateSolidBrush(bg);
        FillRect(dc, &rc, brush);
        let _ = DeleteObject(brush.into());
        let (src, px) = {
            let st = STATE.lock().unwrap();
            (st.fallback_src, st.cmd.as_ref().map_or(32, |c| c.icon_px))
        };
        if let Some(src) = src {
            draw_icon(dc, to_hwnd(src), &rc, px);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn draw_icon(dc: windows::Win32::Graphics::Gdi::HDC, src: HWND, rc: &RECT, px: i32) {
    let mut icon = 0usize;
    SendMessageTimeoutW(src, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut icon));
    if icon != 0 {
        let (x, y) = ((rc.left + rc.right - px) / 2, (rc.top + rc.bottom - px) / 2);
        let _ = DrawIconEx(dc, x, y, HICON(icon as *mut _), px, px, 0, None, DI_NORMAL);
    }
}

/// 启动辅窗线程并等窗口建好。
pub fn spawn() -> isize {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("AWMStackPreview"),
            ..Default::default()
        };
        RegisterClassW(&class);
        // 分层 + 穿透：预览只展示，鼠标事件永远落到下面的窗口；NOACTIVATE + TOOLWINDOW：不抢焦点、不进任务栏
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let hwnd = CreateWindowExW(ex, w!("AWMStackPreview"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, Some(hinst.into()), None)
            .unwrap_or_default();
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, 4);
        let (_, border) = colors(true);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as *const _, 4);
        STATE.lock().unwrap().hwnd = hwnd.0 as isize;
        let _ = tx.send(hwnd.0 as isize);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = DispatchMessageW(&msg);
        }
    });
    rx.recv().unwrap_or(0)
}

fn target() -> Option<HWND> {
    let h = STATE.lock().unwrap().hwnd;
    (h != 0).then(|| to_hwnd(h))
}

pub fn show(cmd: ShowCmd) -> Option<Shown> {
    let hwnd = target()?;
    STATE.lock().unwrap().cmd = Some(cmd);
    match unsafe { SendMessageW(hwnd, MSG_SHOW, None, None) }.0 {
        1 => Some(Shown::Thumbnail),
        2 => Some(Shown::IconFallback),
        _ => None,
    }
}

pub fn hide() {
    if let Some(h) = target() {
        unsafe { SendMessageW(h, MSG_HIDE, None, None) };
    }
}

/// 退出清理：释放缩略图并销毁辅窗，消息循环随之结束。
pub fn shutdown() {
    if let Some(h) = target() {
        unsafe { SendMessageW(h, MSG_QUIT, None, None) };
        STATE.lock().unwrap().hwnd = 0;
    }
}

pub fn is_visible() -> bool {
    target().is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool())
}
