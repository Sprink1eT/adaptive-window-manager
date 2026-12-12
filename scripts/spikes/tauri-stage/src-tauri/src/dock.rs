//! 切换坞窗口（WebView）：只覆盖可交互范围的非激活小窗。收起 40×64，展开 208×(16+行数×44)，
//! 右缘贴工作区右边缘、垂直居中。尺寸全部来自共用令牌（逻辑像素），按 DPI 只换算一次。
use crate::config::log;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WS_CAPTION, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

pub const LABEL: &str = "dock";

/// 令牌里与几何有关的部分（逻辑像素）。
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub collapsed_w: f64,
    pub collapsed_h: f64,
    pub expanded_w: f64,
    pub padding: f64,
    pub row_h: f64,
    pub preview_gap: f64,
    pub preview_max_w: f64,
    pub preview_max_h: f64,
}

impl Geometry {
    pub fn from_tokens(t: &serde_json::Value) -> Geometry {
        let n = |p: &str, d: f64| t.pointer(p).and_then(|v| v.as_f64()).unwrap_or(d);
        Geometry {
            collapsed_w: n("/collapsed/width_logical", 40.0),
            collapsed_h: n("/collapsed/height_logical", 64.0),
            expanded_w: n("/geometry/expanded_panel/width_logical", 208.0),
            padding: n("/geometry/expanded_panel/padding_logical", 8.0),
            row_h: n("/geometry/expanded_panel/row_height_logical", 44.0),
            preview_gap: n("/geometry/preview/gap_to_panel_logical", 8.0),
            preview_max_w: n("/geometry/preview/max_width_logical", 300.0),
            preview_max_h: n("/geometry/preview/max_height_logical", 180.0),
        }
    }
    /// 逻辑 → 物理像素，四舍五入（每个长度只换算一次）。
    pub fn px(v: f64, scale: f64) -> i32 {
        (v * scale + 0.5).floor() as i32
    }
    pub fn expanded_h(&self, rows: usize) -> f64 {
        2.0 * self.padding + rows as f64 * self.row_h
    }
}

/// 主显示器工作区（物理像素）。任务栏不在其中，坞因此不会侵入任务栏。
pub fn work_area() -> RECT {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(m, &mut info);
    }
    info.rcWork
}

/// 坞矩形（屏幕物理像素）：右缘贴工作区右缘，垂直居中。
/// 运行时摆位已改走 logic::anchor 的纯函数，这里仅作单测里“旧几何不回归”的参照。
#[allow(dead_code)]
pub fn rect_for(work: RECT, w_px: i32, h_px: i32) -> RECT {
    let top = (work.top + work.bottom - h_px) / 2;
    RECT { left: work.right - w_px, top, right: work.right, bottom: top + h_px }
}

pub fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("dock.html".into()))
        .title("切换坞")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .inner_size(40.0, 64.0)
        .build()?;
    apply_no_activate(&win)?;
    Ok(win)
}

/// 不抢焦点（NOACTIVATE）、不进 Alt+Tab（TOOLWINDOW）。tao 在 show 之后会改回样式，所以显示前后各设一次。
pub fn apply_no_activate(win: &WebviewWindow) -> tauri::Result<()> {
    let hwnd = HWND(win.hwnd()?.0);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | want) & !(WS_EX_APPWINDOW.0 as isize));
        // 云母/亚克力会把 DWM 框架延伸进客户区，窗口若残留标题栏样式，就会画出系统标题栏（实测出现“切换坞 ✕”）
        let st = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let bars = (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) as isize;
        if st & bars != 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, st & !bars);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }
    Ok(())
}

/// 一次 SetWindowPos 同时改位置与大小并显示；`radius_px>0` 时把窗口裁成圆角（供云母/玻璃背景使用）。
pub fn place(app: &AppHandle, r: RECT, radius_px: i32) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let Ok(hwnd) = win.hwnd() else { return };
    let hwnd = HWND(hwnd.0);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        if radius_px > 0 {
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius_px * 2, radius_px * 2);
            SetWindowRgn(hwnd, Some(rgn), true);
        } else {
            SetWindowRgn(hwnd, None, true);
        }
    }
    let _ = apply_no_activate(&win);
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.hide();
        log("坞 隐藏");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tokens() -> serde_json::Value {
        json!({ "collapsed": { "width_logical": 40, "height_logical": 64 },
                "geometry": { "expanded_panel": { "width_logical": 208, "padding_logical": 8, "row_height_logical": 44 },
                              "preview": { "gap_to_panel_logical": 8, "max_width_logical": 300, "max_height_logical": 180 } } })
    }

    #[test]
    fn geometry_matches_fixture_driver_at_100_percent() {
        let g = Geometry::from_tokens(&tokens());
        let work = RECT { left: 0, top: 0, right: 2560, bottom: 1392 };
        let (w, h) = (Geometry::px(g.expanded_w, 1.0), Geometry::px(g.expanded_h(4), 1.0));
        let r = rect_for(work, w, h);
        // driver.py geometry 的输出：面板 (2352, 600, 2560, 792)
        assert_eq!((r.left, r.top, r.right, r.bottom), (2352, 600, 2560, 792));
        let c = rect_for(work, Geometry::px(g.collapsed_w, 1.0), Geometry::px(g.collapsed_h, 1.0));
        assert_eq!((c.left, c.top, c.right, c.bottom), (2520, 664, 2560, 728));
    }

    /// 125% / 150% 只能做几何模拟，不等于真机通过：逻辑长度先算再整体换算一次（四舍五入）。
    #[test]
    fn geometry_scales_once_at_125_and_150_percent() {
        let g = Geometry::from_tokens(&tokens());
        assert_eq!((Geometry::px(g.expanded_w, 1.25), Geometry::px(g.expanded_h(4), 1.25)), (260, 240));
        assert_eq!((Geometry::px(g.expanded_w, 1.5), Geometry::px(g.expanded_h(4), 1.5)), (312, 288));
        assert_eq!((Geometry::px(g.collapsed_w, 1.25), Geometry::px(g.collapsed_h, 1.25)), (50, 80));
    }

    #[test]
    fn closing_a_member_shrinks_panel_height_formula() {
        let g = Geometry::from_tokens(&tokens());
        assert_eq!((g.expanded_h(4), g.expanded_h(3)), (192.0, 148.0));
    }
}
