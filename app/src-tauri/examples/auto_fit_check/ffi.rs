//! 本地 Win32 声明与自建靶窗封装（示例专用）。
//!
//! 本包未直接依赖 `windows` crate，故按既有本地声明先例以
//! `#[link(name = "user32")]` 声明所需 API；只创建本进程靶窗，
//! 绝不注入任何合成输入（无 SendInput 类调用）。
#![allow(dead_code)]

use std::ffi::c_void;

/// 不透明窗口句柄包装（仅本示例内流转自建窗句柄）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Wnd(pub *mut c_void);

impl Wnd {
    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }
    /// 与另一句柄是否同一窗口（焦点/前台未被夺走的判据）。
    pub fn same(&self, other: &Wnd) -> bool {
        self.0 == other.0
    }
}

#[repr(C)]
struct RectEdges {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> *mut c_void;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn IsWindow(hwnd: *mut c_void) -> i32;
    fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
    fn SetWindowPos(
        hwnd: *mut c_void,
        insert_after: *mut c_void,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, rect: *mut RectEdges) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn GetFocus() -> *mut c_void;
    fn SetFocus(hwnd: *mut c_void) -> *mut c_void;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
}

pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOZORDER: u32 = 0x0004;
const SW_SHOW: i32 = 5;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 本进程自建靶窗：析构必毁窗，显式销毁后断言句柄失效。
pub struct TestWindow {
    hwnd: Wnd,
    destroyed: bool,
}

impl TestWindow {
    /// 创建不激活靶窗（STATIC 类，与既有隔离示例一致，不抢焦点）。
    pub fn create_target(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::create(
            "STATIC",
            "",
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            WS_EX_NOACTIVATE,
            x,
            y,
            width,
            height,
        )
    }

    /// 创建带提示文本的可拖动窗（人工配合模式用；静态文本绘于窗体内）。
    pub fn create_prompt(text: &str, x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::create(
            "STATIC",
            text,
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            x,
            y,
            width,
            height,
        )
    }

    /// 创建可获焦的活跃窗（BUTTON 类，前台/焦点对照用）。
    pub fn create_button(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::create(
            "BUTTON",
            "input-target",
            WS_VISIBLE | WS_BORDER | WS_TABSTOP,
            0,
            x,
            y,
            width,
            height,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create(
        class: &str,
        text: &str,
        style: u32,
        ex_style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Self {
        let class_w = wide(class);
        let text_w = wide(text);
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_w.as_ptr(),
                text_w.as_ptr(),
                style,
                x,
                y,
                width,
                height,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert!(!hwnd.is_null(), "创建隔离靶窗失败 class={class}");
        Self {
            hwnd: Wnd(hwnd),
            destroyed: false,
        }
    }

    pub fn handle(&self) -> Wnd {
        self.hwnd
    }

    pub fn is_alive(&self) -> bool {
        unsafe { IsWindow(self.hwnd.0) != 0 }
    }

    /// 外框四边（left, top, right, bottom）。
    pub fn edges(&self) -> (i32, i32, i32, i32) {
        let mut rect = RectEdges {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let ok = unsafe { GetWindowRect(self.hwnd.0, std::ptr::from_mut(&mut rect)) };
        assert!(ok != 0, "读取靶窗外框失败");
        (rect.left, rect.top, rect.right, rect.bottom)
    }

    pub fn show(&self) {
        unsafe {
            ShowWindow(self.hwnd.0, SW_SHOW);
        }
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        unsafe {
            DestroyWindow(self.hwnd.0);
        }
        self.destroyed = true;
        assert!(!self.is_alive(), "销毁后自建靶窗句柄必须已失效");
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        if !self.destroyed {
            unsafe {
                DestroyWindow(self.hwnd.0);
            }
            self.destroyed = true;
        }
    }
}

/// 当前前台窗口（仅与自建窗句柄比对相等性，不记录归属）。
pub fn foreground_window() -> Wnd {
    Wnd(unsafe { GetForegroundWindow() })
}

/// 尝试把自建活跃窗置前台并聚焦；返回系统是否接受（受系统前台锁限制时为假）。
pub fn try_activate(hwnd: Wnd) -> bool {
    let foregrounded = unsafe { SetForegroundWindow(hwnd.0) != 0 };
    unsafe {
        SetFocus(hwnd.0);
    }
    foregrounded
}

/// 当前焦点窗口（仅与自建窗句柄比对相等性）。
pub fn focus_window() -> Wnd {
    Wnd(unsafe { GetFocus() })
}
