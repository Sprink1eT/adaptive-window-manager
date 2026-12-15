//! 自建靶窗门面（示例专用）：创建/销毁/激活全部经 `TargetUiThread`
//! 在建窗同线程执行（见 `ui_thread` 模块），主线程只收发同步命令应答。
//! 绝不注入任何合成输入（无 SendInput 类调用），不碰外部窗口。
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::Arc;

use super::ui_thread::{ui_thread, ActivateOutcome, CreateReq, TargetUiThread, UiCallError};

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

pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

#[link(name = "user32")]
extern "system" {
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn IsWindow(hwnd: *mut c_void) -> i32;
}

/// 本进程自建靶窗：归 UI 线程所有；显式销毁后断言句柄失效，
/// 析构兜底同样经 UI 线程同步销毁（panic 路径不残留窗口）。
pub struct TestWindow {
    hwnd: Wnd,
    ui: Arc<TargetUiThread>,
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
        // 全部建窗发生在 UI 消息泵线程内（跨线程同步应答）。
        let ui = ui_thread();
        let hwnd = ui
            .create(CreateReq {
                class: class.to_owned(),
                text: text.to_owned(),
                style,
                ex_style,
                x,
                y,
                width,
                height,
            })
            .expect("创建隔离靶窗失败");
        Self {
            hwnd,
            ui,
            destroyed: false,
        }
    }

    pub fn handle(&self) -> Wnd {
        self.hwnd
    }

    pub fn is_alive(&self) -> bool {
        unsafe { IsWindow(self.hwnd.0) != 0 }
    }

    /// 外框四边（left, top, right, bottom），经 UI 线程读取。
    pub fn edges(&self) -> (i32, i32, i32, i32) {
        match self.ui.edges(self.hwnd) {
            Ok(edges) => edges,
            Err(_) => panic!("UI 线程已退出，无法读取靶窗外框"),
        }
    }

    pub fn show(&self) {
        self.ui.show(self.hwnd);
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        // 同线程销毁；UI 线程已退出时窗口随线程消亡，直接兜底确认。
        let _ = self.ui.destroy(self.hwnd);
        if self.is_alive() {
            unsafe {
                DestroyWindow(self.hwnd.0);
            }
        }
        self.destroyed = true;
        assert!(!self.is_alive(), "销毁后自建靶窗句柄必须已失效");
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        if !self.destroyed {
            let _ = self.ui.destroy(self.hwnd);
            if self.is_alive() {
                unsafe {
                    DestroyWindow(self.hwnd.0);
                }
            }
            self.destroyed = true;
        }
    }
}

/// 关闭全局 UI 线程（残留窗口先毁、帖子退出、注销类、join）。
pub fn shutdown_target_ui_thread() {
    crate::ui_thread::shutdown_target_ui_thread();
}

/// 当前前台窗口（在 UI 线程读取，仅与自建窗句柄比对相等性）；
/// 通道故障经 `UiCallError` 明示，绝不吞成空句柄。
pub fn foreground_window() -> Result<Wnd, UiCallError> {
    ui_thread().foreground()
}

/// 尝试把自建活跃窗置前台并聚焦（建窗同线程执行，焦点才准确落位），
/// 返回结构化结果区分通道故障与置前台被拒。
pub fn try_activate(hwnd: Wnd) -> Result<ActivateOutcome, UiCallError> {
    ui_thread().activate(hwnd)
}

/// 当前焦点窗口（在建窗同线程读取，仅与自建窗句柄比对相等性）；
/// 通道故障经 `UiCallError` 明示，绝不吞成空句柄。
pub fn focus_window() -> Result<Wnd, UiCallError> {
    ui_thread().focus()
}
