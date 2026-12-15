//! 自定义可拖提示窗类与命中自检（#168 L2 人工夹具返修）：
//! 系统 STATIC 类无非客户区处理导致无法拖动/缩放，故每 UI 线程注册
//! 独立提示窗类，仅接管 WM_PAINT 绘制，其余全交 DefWindowProcW；
//! 命中自检只读同步查询，绝不注入输入、不动窗、不切前台。

use std::ffi::c_void;

use super::ui_thread::HitTestMode;

const WM_PAINT: u32 = 0x000F;
const WM_NCHITTEST: u32 = 0x0084;
const HTCLIENT: isize = 1;
const HTCAPTION: isize = 2;
const HTLEFT: isize = 10;
const HTRIGHT: isize = 11;
const HTBOTTOM: isize = 15;
const HTTRANSPARENT: isize = -1;
const DT_LEFT: u32 = 0;
const DT_WORDBREAK: u32 = 0x0010;
const COLOR_WINDOW_BRUSH: usize = 6;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RectPaint {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ScreenPoint {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default)]
struct PaintStruct {
    hdc: *mut c_void,
    erase: i32,
    rc_paint: RectPaint,
    restore: i32,
    inc_update: i32,
    reserved: [u8; 32],
}

type WndProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

#[repr(C)]
struct WndClassPrompt {
    style: u32,
    wndproc: Option<WndProc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn BeginPaint(hwnd: *mut c_void, paint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: *mut c_void, paint: *const PaintStruct) -> i32;
    fn FillRect(hdc: *mut c_void, rect: *const RectPaint, brush: *mut c_void) -> i32;
    fn GetWindowTextW(hwnd: *mut c_void, text: *mut u16, max: i32) -> i32;
    fn DrawTextW(
        hdc: *mut c_void,
        text: *const u16,
        len: i32,
        rect: *mut RectPaint,
        format: u32,
    ) -> i32;
    fn LoadCursorW(instance: *mut c_void, cursor: *const u16) -> *mut c_void;
    fn RegisterClassW(class: *const WndClassPrompt) -> u16;
    fn UnregisterClassW(class_name: *const u16, instance: *mut c_void) -> i32;
    fn SendMessageW(hwnd: *mut c_void, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn GetWindowRect(hwnd: *mut c_void, rect: *mut RectPaint) -> i32;
    fn GetClientRect(hwnd: *mut c_void, rect: *mut RectPaint) -> i32;
    fn ClientToScreen(hwnd: *mut c_void, point: *mut ScreenPoint) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: *mut c_void, attr: u32, value: *mut c_void, size: u32) -> i32;
}

/// 客户区绘制提示文本：系统窗背景 + 窗口标题文本按客户区排版换行绘制（四周留 16px）。
fn paint_prompt(hwnd: *mut c_void) {
    let mut paint = PaintStruct::default();
    let hdc = unsafe { BeginPaint(hwnd, std::ptr::from_mut(&mut paint)) };
    if !hdc.is_null() {
        let rect = paint.rc_paint;
        unsafe {
            FillRect(
                hdc,
                std::ptr::addr_of!(rect),
                COLOR_WINDOW_BRUSH as *mut c_void,
            );
        }
        let mut buffer = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        if len > 0 {
            // 排版矩形取完整客户区再缩进留白（不用局部重绘的 rc_paint，防换行错位）。
            let mut text_rect = RectPaint::default();
            if unsafe { GetClientRect(hwnd, std::ptr::from_mut(&mut text_rect)) } != 0 {
                text_rect.left = text_rect.left.saturating_add(16);
                text_rect.top = text_rect.top.saturating_add(16);
                text_rect.right = text_rect.right.saturating_sub(16).max(text_rect.left);
                text_rect.bottom = text_rect.bottom.saturating_sub(16).max(text_rect.top);
                unsafe {
                    DrawTextW(
                        hdc,
                        buffer.as_ptr(),
                        len,
                        std::ptr::from_mut(&mut text_rect),
                        DT_LEFT | DT_WORDBREAK,
                    );
                }
            }
        }
    }
    unsafe {
        EndPaint(hwnd, std::ptr::addr_of!(paint));
    }
}

/// 提示窗过程：仅接管绘制，其余标准非客户区交互全交 DefWindowProcW。
unsafe extern "system" fn prompt_window_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    if msg == WM_PAINT {
        paint_prompt(hwnd);
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

fn prompt_class_name() -> Vec<u16> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(
        "AdaptiveWM_AutoFitCheckPrompt_{}_{serial}",
        std::process::id()
    )
    .encode_utf16()
    .chain(std::iter::once(0))
    .collect()
}

/// 已注册的提示窗类：类名与实例句柄随 UI 线程生命周期对称注销。
pub(super) struct PromptClass {
    name: Vec<u16>,
    instance: *mut c_void,
}

impl PromptClass {
    pub(super) fn name_ptr(&self) -> *const u16 {
        self.name.as_ptr()
    }

    pub(super) fn unregister(&self) {
        unsafe {
            UnregisterClassW(self.name.as_ptr(), self.instance);
        }
    }
}

/// 注册本线程提示窗类（箭头光标、系统窗背景、双向重绘样式）。
pub(super) fn register_prompt_class() -> Result<PromptClass, String> {
    let name = prompt_class_name();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), 32512usize as *const u16) };
    let class = WndClassPrompt {
        style: 0x0003,
        wndproc: Some(prompt_window_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        instance,
        icon: std::ptr::null_mut(),
        cursor,
        background: COLOR_WINDOW_BRUSH as *mut c_void,
        menu_name: std::ptr::null(),
        class_name: name.as_ptr(),
    };
    if unsafe { RegisterClassW(std::ptr::addr_of!(class)) } == 0 {
        return Err("register_prompt_class_failed".to_owned());
    }
    Ok(PromptClass { name, instance })
}

struct HitGeometry {
    outer: RectPaint,
    visible: RectPaint,
    client: [i32; 4],
}

fn read_rects(hwnd: *mut c_void) -> Result<HitGeometry, String> {
    let mut outer = RectPaint::default();
    let mut visible = RectPaint::default();
    let mut client = RectPaint::default();
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut visible) as *mut c_void,
            u32::try_from(std::mem::size_of::<RectPaint>()).unwrap_or(0),
        )
    };
    if dwm < 0 {
        return Err("hit_test_dwm_bounds_failed".to_owned());
    }
    if unsafe { GetWindowRect(hwnd, std::ptr::from_mut(&mut outer)) } == 0 {
        return Err("hit_test_get_window_rect_failed".to_owned());
    }
    if unsafe { GetClientRect(hwnd, std::ptr::from_mut(&mut client)) } == 0 {
        return Err("hit_test_client_rect_failed".to_owned());
    }
    let mut top_left = ScreenPoint {
        x: client.left,
        y: client.top,
    };
    let mut bottom_right = ScreenPoint {
        x: client.right,
        y: client.bottom,
    };
    let to_screen = unsafe {
        ClientToScreen(hwnd, std::ptr::from_mut(&mut top_left)) != 0
            && ClientToScreen(hwnd, std::ptr::from_mut(&mut bottom_right)) != 0
    };
    if !to_screen {
        return Err("hit_test_client_to_screen_failed".to_owned());
    }
    Ok(HitGeometry {
        outer,
        visible,
        client: [top_left.x, top_left.y, bottom_right.x, bottom_right.y],
    })
}

fn midpoint(a: i32, b: i32) -> i32 {
    ((i64::from(a) + i64::from(b)) / 2) as i32
}

/// 屏幕点打包为 WM_NCHITTEST 的 lParam：有符号 16 位拼接，溢出显式报错。
fn pack_screen_point(x: i32, y: i32) -> Result<isize, String> {
    let x16 = i16::try_from(x).map_err(|_| "hit_test_coord_overflow".to_owned())?;
    let y16 = i16::try_from(y).map_err(|_| "hit_test_coord_overflow".to_owned())?;
    let bits = u32::from(x16 as u16) | (u32::from(y16 as u16) << 16);
    Ok(bits as usize as isize)
}

fn send_hit(hwnd: *mut c_void, x: i32, y: i32) -> Result<isize, String> {
    let packed = pack_screen_point(x, y)?;
    Ok(unsafe { SendMessageW(hwnd, WM_NCHITTEST, 0, packed) })
}

fn dedup_sorted(mut values: Vec<i32>) -> Vec<i32> {
    values.sort_unstable();
    values.dedup();
    values
}

/// 单边命中核验：至少一点命中期望边且所有样点均非穿透。
fn check_edge(
    hwnd: *mut c_void,
    samples: &[(i32, i32)],
    expected: isize,
    edge: &str,
) -> Result<(), String> {
    let mut any_expected = false;
    let mut any_transparent = false;
    for &(x, y) in samples {
        let hit = send_hit(hwnd, x, y)?;
        any_expected |= hit == expected;
        any_transparent |= hit == HTTRANSPARENT;
    }
    if any_expected && !any_transparent {
        Ok(())
    } else {
        Err(format!(
            "hit_test_{edge}_failed expected_any={expected} transparent_seen={any_transparent}"
        ))
    }
}

/// 只读命中自检：DPI 无关物理像素采样核验标题栏/客户区/可缩放边缘。
/// 调用方须在建窗同 UI 线程执行；失败返回脱敏摘要（仅命中码与布尔）。
pub(super) fn verify_hit_test(hwnd_raw: usize, mode: HitTestMode) -> Result<String, String> {
    let hwnd = hwnd_raw as *mut c_void;
    if hwnd.is_null() {
        return Err("hit_test_null_window".to_owned());
    }
    let geo = read_rects(hwnd)?;
    let [cl, ct, cr, cb] = geo.client;
    if ct <= geo.visible.top + 4 {
        return Err("hit_test_caption_area_invalid".to_owned());
    }
    let caption_x = midpoint(geo.visible.left, geo.visible.right);
    let caption_y = midpoint(geo.visible.top, ct);
    if send_hit(hwnd, caption_x, caption_y)? != HTCAPTION {
        return Err("hit_test_caption_failed expect=2".to_owned());
    }
    if send_hit(hwnd, midpoint(cl, cr), midpoint(ct, cb))? != HTCLIENT {
        return Err("hit_test_client_failed expect=1".to_owned());
    }
    if mode == HitTestMode::Clickable {
        return Ok("caption=2 client=1".to_owned());
    }
    check_scaling_edges(hwnd, &geo)?;
    Ok("caption=2 client=1 right=11 bottom=15 left=10".to_owned())
}

/// 三边可缩放命中：逐边多物理样点，要求至少一点命中且无穿透点。
fn check_scaling_edges(hwnd: *mut c_void, geo: &HitGeometry) -> Result<(), String> {
    let mid_y = midpoint(geo.visible.top, geo.visible.bottom);
    let mid_x = midpoint(geo.visible.left, geo.visible.right);
    let right_xs = dedup_sorted(vec![
        geo.visible.right - 1,
        geo.visible.right,
        midpoint(geo.visible.right, geo.outer.right),
        geo.outer.right - 1,
    ]);
    let right: Vec<(i32, i32)> = right_xs.iter().map(|&x| (x, mid_y)).collect();
    check_edge(hwnd, &right, HTRIGHT, "right")?;
    let bottom_ys = dedup_sorted(vec![
        geo.visible.bottom - 1,
        geo.visible.bottom,
        midpoint(geo.visible.bottom, geo.outer.bottom),
        geo.outer.bottom - 1,
    ]);
    let bottom: Vec<(i32, i32)> = bottom_ys.iter().map(|&y| (mid_x, y)).collect();
    check_edge(hwnd, &bottom, HTBOTTOM, "bottom")?;
    let left_xs = dedup_sorted(vec![
        geo.outer.left,
        midpoint(geo.outer.left, geo.visible.left),
        geo.visible.left,
        geo.visible.left + 1,
    ]);
    let left: Vec<(i32, i32)> = left_xs.iter().map(|&x| (x, mid_y)).collect();
    check_edge(hwnd, &left, HTLEFT, "left")
}
