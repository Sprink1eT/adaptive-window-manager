//! 自建靶窗门面（示例专用）：创建/销毁全部经 `TargetUiThread`
//! 在建窗同线程执行（见 `ui_thread` 模块），主线程只收发同步命令应答。
//! 不注入合成输入或操作外部窗口，托管模式仅在准备阶段激活自建对照窗。
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::Arc;
use wm_win::window_snapshot::WindowIdentity;

use super::ui_thread::{
    new_independent_ui_thread, ui_thread, CreateReq, HitTestMode, TargetUiThread, UiCallError,
};

#[path = "hosted_target_style.rs"]
mod hosted_target_style;
use super::{hosted_gate::OwnedTarget, ui_native::contrast::Receipt};
use hosted_target_style::HOSTED_TARGET_EX_STYLE;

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
    /// 独立线程窗（焦点对照窗）：销毁后同步关停其独立 UI 线程，零残留。
    independent_ui: bool,
    contrast_generation: Option<usize>,
}

impl TestWindow {
    /// 创建不激活靶窗（STATIC 类，与既有隔离示例一致，不抢焦点）。
    pub fn create_target(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::create(
            false,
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

    /// 托管靶窗先隐藏，核实身份并登记后才显现。
    pub(super) fn create_hosted_target(x: i32, y: i32) -> Self {
        Self::create(
            false,
            "STATIC",
            "",
            WS_OVERLAPPEDWINDOW,
            HOSTED_TARGET_EX_STYLE,
            x,
            y,
            520,
            360,
        )
    }

    pub(super) fn create_contrast_target(
        x: i32,
        y: i32,
        generation: usize,
    ) -> Result<Self, &'static str> {
        let ui = ui_thread();
        let hwnd = ui.create_contrast(
            CreateReq {
                prompt_class: false,
                class: String::new(),
                text: String::new(),
                style: WS_OVERLAPPEDWINDOW,
                ex_style: HOSTED_TARGET_EX_STYLE,
                x,
                y,
                width: 520,
                height: 360,
            },
            generation,
        )?;
        Ok(Self {
            hwnd,
            ui,
            destroyed: false,
            independent_ui: false,
            contrast_generation: Some(generation),
        })
    }

    pub(super) fn bind_contrast(&self, identity: WindowIdentity) -> Option<OwnedTarget> {
        self.ui
            .bind_contrast(self.hwnd, self.contrast_generation?, identity)
    }

    pub(super) fn show_contrast(&self) -> bool {
        self.contrast_generation
            .is_some_and(|generation| self.ui.show_contrast(self.hwnd, generation))
    }

    pub(super) fn close_contrast(
        &mut self,
        owned: Option<OwnedTarget>,
    ) -> Result<Receipt, &'static str> {
        let generation = self
            .contrast_generation
            .take()
            .ok_or("contrast_generation")?;
        self.destroyed = true;
        self.ui.close_contrast(self.hwnd, generation, owned)
    }

    pub(super) fn show_hosted(&self, stamp: usize) -> bool {
        self.ui.show_hosted(self.hwnd, stamp).unwrap_or(false)
    }

    pub(super) fn destroy_hosted(&mut self, stamp: usize) -> bool {
        self.destroyed = true;
        let destroyed = self.ui.destroy_hosted(self.hwnd, stamp).unwrap_or(false);
        let stopped = !self.independent_ui || self.ui.shutdown();
        destroyed && stopped
    }

    /// 创建真正可拖动可缩放的提示窗：自定义顶层窗类标准非客户区处理，
    /// 标题与客户区同步展示步骤说明（人工配合模式用）。
    pub fn create_prompt(text: &str, x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::create(
            true,
            "",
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
            false,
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

    /// 创建焦点对照窗：在本进程新建的独立 UI 线程实例上以自定义顶层窗
    /// 类建窗（标题栏与客户区同显提示），与目标窗不共享同一线程焦点队列，
    /// 随窗销毁同步关停独立线程。此人工验收入口由用户点击激活。
    pub fn create_focus_control(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::create_prompt_independent(
            "STEP 4: Click THIS window once, then hands off (stay still ~2s).",
            x,
            y,
            width,
            height,
        )
    }

    /// 在独立 UI 线程实例上以自定义提示窗类建任意文案顶层窗（诊断触发窗用），
    /// 随窗销毁同步关停独立线程；焦点只能来自用户真实点击或按键。
    pub fn create_prompt_independent(text: &str, x: i32, y: i32, width: i32, height: i32) -> Self {
        let ui = new_independent_ui_thread().expect("独立 UI 线程应启动");
        Self::create_with(
            ui,
            true,
            true,
            "",
            text,
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            0,
            x,
            y,
            width,
            height,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create(
        prompt_class: bool,
        class: &str,
        text: &str,
        style: u32,
        ex_style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Self {
        Self::create_with(
            ui_thread(),
            false,
            prompt_class,
            class,
            text,
            style,
            ex_style,
            x,
            y,
            width,
            height,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_with(
        ui: Arc<TargetUiThread>,
        independent_ui: bool,
        prompt_class: bool,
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
        let hwnd = ui
            .create(CreateReq {
                prompt_class,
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
            independent_ui,
            contrast_generation: None,
        }
    }

    /// 托管 VM 专用，主动激活已知的独立自建对照窗，供后续无激活断言。
    pub(super) fn focus_hosted_control(&self) -> bool {
        self.independent_ui && self.ui.focus_hosted_control(self.hwnd).unwrap_or(false)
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

    /// 本窗 UI 线程口径的只读前台回读（通道故障经 `UiCallError` 明示）。
    pub fn foreground_hwnd(&self) -> Result<Wnd, UiCallError> {
        self.ui.foreground()
    }

    /// 本窗 UI 线程口径的只读焦点回读（通道故障经 `UiCallError` 明示）。
    pub fn focus_hwnd(&self) -> Result<Wnd, UiCallError> {
        self.ui.focus()
    }

    /// 只读命中自检（可拖动可缩放）：任一失败返回脱敏摘要，通道失败归一为通道码。
    pub fn verify_draggable_hit_test(&self) -> Result<(), String> {
        self.verify_hit_test(HitTestMode::Draggable)
    }

    /// 只读命中自检（可点击获焦）：核验标题栏与客户区命中。
    pub fn verify_clickable_hit_test(&self) -> Result<(), String> {
        self.verify_hit_test(HitTestMode::Clickable)
    }

    fn verify_hit_test(&self, mode: HitTestMode) -> Result<(), String> {
        match self.ui.hit_test(self.hwnd, mode) {
            Ok(Ok(_summary)) => Ok(()),
            Ok(Err(message)) => Err(message),
            Err(error) => Err(error.code().to_owned()),
        }
    }

    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        if self.contrast_generation.is_some() {
            let _ = self.close_contrast(None);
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
        if self.independent_ui {
            self.ui.shutdown();
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        if self.contrast_generation.is_some() {
            let _ = self.close_contrast(None);
        }
        if !self.destroyed {
            let _ = self.ui.destroy(self.hwnd);
            if self.is_alive() {
                unsafe {
                    DestroyWindow(self.hwnd.0);
                }
            }
            self.destroyed = true;
            if self.independent_ui {
                self.ui.shutdown();
            }
        }
    }
}

/// 关闭全局 UI 线程（残留窗口先毁、帖子退出、注销类、join）。
pub fn shutdown_target_ui_thread() -> bool {
    crate::ui_thread::shutdown_target_ui_thread()
}

/// 当前前台窗口（在 UI 线程读取，仅与自建窗句柄比对相等性）；
/// 通道故障经 `UiCallError` 明示，绝不吞成空句柄。
pub fn foreground_window() -> Result<Wnd, UiCallError> {
    ui_thread().foreground()
}

/// 当前焦点窗口（在建窗同线程读取，仅与自建窗句柄比对相等性）；
/// 通道故障经 `UiCallError` 明示，绝不吞成空句柄。
pub fn focus_window() -> Result<Wnd, UiCallError> {
    ui_thread().focus()
}
