//! 自动适配提示窗托管层（#170）：动态建窗、不激活显示、定时隐藏。
//!
//! 平台保证归原生端：窗口以 transparent/decorations=false/skip_taskbar/
//! always_on_top/resizable=false/shadow=false/visible=false 创建，禁用初始和后续聚焦（同
//! index.html，宽 320 逻辑像素，主屏工作区右下角）；Windows 下另加
//! WS_EX_NOACTIVATE 并以 SWP_NOACTIVATE|SWP_SHOWWINDOW 显示，绝不激活、
//! 不夺输入焦点（前端视图亦禁 focus，与本层共同兑现 ADR 0008）。
//! 层级 2 实色表面无模糊是前端材质（ADR 0010），本层不设任何窗口效果。

use std::sync::Arc;
use std::time::Duration;

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use wm_core::frame_geometry::Rect;

use crate::ipc::auto_fit::{
    AutoFitToastPhase, AutoFitToastSnapshot, ReportToastSurfaceEmptyRequest,
    ReportToastSurfaceEmptyResponse, ReportToastSurfaceEmptyResult,
};
use crate::ipc::error::IpcError;

use super::auto_fit_toast::ToastEffects;
use super::auto_fit_toast_surface::{ToastHideFallback, ToastWatermark};
use super::demo_actions::WindowBackend;
use super::logging::{emit_auto_fit_toast_validated, now_ms, RuntimeLogger};
use super::toast_main_dispatch::{
    dispatch_fallback, dispatch_issued_toast, run_on_main_blocking, wait_on_main,
    MAIN_THREAD_TIMEOUT,
};
use super::{AppRuntime, StorePort};

/// 提示窗标签（与 capabilities/auto-fit-toast.json 及契约授权矩阵一致）。
pub(crate) const AUTO_FIT_TOAST_WINDOW_LABEL: &str = "auto-fit-toast";
/// 提示窗宽（逻辑像素，ADR 0010）。
pub(crate) const TOAST_WINDOW_WIDTH_LOGICAL: f64 = 320.0;
/// 双失败卡含反馈在紧凑布局下高 140，保留原宿主高度，不扩大透明区域。
pub(crate) const TOAST_WINDOW_HEIGHT_LOGICAL: f64 = 144.0;
/// 距工作区右/下边缘的逻辑留白。
pub(super) const TOAST_MARGIN_LOGICAL: f64 = 12.0;
/// 到期看护轮询间隔（毫秒）。
const EXPIRY_POLL_MS: u64 = 100;
/// 到期看护最多轮询次数（覆盖 60s 硬上限并留余量）。
const EXPIRY_MAX_POLLS: u32 = 700;

/// 纯几何：按主屏工作区与缩放算提示窗物理矩形（右下角，边距 12 逻辑像素）。
/// 缩放异常回退 1.0；窗比工作区大时夹紧到工作区左上角，不越出屏幕。
pub(crate) fn toast_position_physical(work_area: Rect, scale_factor: f64) -> Rect {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let margin = (TOAST_MARGIN_LOGICAL * scale).round() as i32;
    let fit = |logical: f64, available: i32| {
        ((logical * scale).round() as i32).clamp(1, available.saturating_sub(margin).max(1))
    };
    let width = fit(TOAST_WINDOW_WIDTH_LOGICAL, work_area.width);
    let height = fit(TOAST_WINDOW_HEIGHT_LOGICAL, work_area.height);
    let x = (work_area.x + work_area.width - margin - width).max(work_area.x);
    let y = (work_area.y + work_area.height - margin - height).max(work_area.y);
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn full_stack_fits_above_work_area_margin() {
    let area = Rect {
        x: -1920,
        y: 40,
        width: 1920,
        height: 1000,
    };
    for scale in [1.0_f64, 1.25, 1.5, 2.0] {
        let rect = toast_position_physical(area, scale);
        let margin = (12.0 * scale).round() as i32;
        // 双失败卡含发送失败说明，实测各高 68，卡间距 4。
        assert!(rect.height >= (140.0 * scale).ceil() as i32);
        assert_eq!(rect.width, (320.0 * scale).round() as i32);
        assert_eq!(rect.x + rect.width, -margin);
        assert_eq!(rect.y + rect.height, 1040 - margin);
    }
    let small = Rect {
        height: 120,
        ..area
    };
    let rect = toast_position_physical(small, 1.0);
    assert!(rect.y >= small.y && rect.y + rect.height <= small.y + small.height - 12);
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 已注入的 Tauri 句柄（无则托管全部短路，单测/无窗装配不受影响）。
    pub(crate) fn app_handle(&self) -> Option<tauri::AppHandle<tauri::Wry>> {
        self.inner
            .handle_emitter
            .as_ref()
            .and_then(|emitter| emitter.app_handle())
    }

    /// 执行一轮提示副作用：先独立调度失联兜底，再逐条定向发射事件。
    pub(crate) fn apply_toast_effects(&self, effects: &ToastEffects) {
        if let Some(handle) = self.app_handle() {
            if let Some(timer) = effects.fallback {
                self.schedule_toast_hide_fallback(timer);
            }
            if let Some(watermark) = effects.confirmed_empty {
                // 恢复收尾可能由主线程驱动，只投递，不同步等待自己。
                let runtime = self.clone();
                let app = handle.clone();
                if handle
                    .run_on_main_thread(move || {
                        let _ = runtime.hide_if_current_on_main(&app, watermark, None);
                    })
                    .is_err()
                {
                    self.lock_toast_service()
                        .surface
                        .height
                        .cancel_hide(watermark);
                }
            }
            for snapshot in &effects.emits {
                emit_auto_fit_toast_validated(&handle, snapshot, &*self.inner.logger);
            }
        }
    }

    fn schedule_toast_hide_fallback(&self, timer: ToastHideFallback) {
        let runtime = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(
                timer.deadline_ms.saturating_sub(now_ms()),
            ));
            if runtime
                .lock_toast_service()
                .toast_hide_fallback_due(timer, now_ms())
            {
                if let Some(handle) = runtime.app_handle() {
                    let app = handle.clone();
                    let logger = runtime.inner.logger.clone();
                    if dispatch_fallback(
                        |job| handle.run_on_main_thread(job).ok(),
                        move || {
                            let _ =
                                runtime.hide_if_current_on_main(&app, timer.watermark, Some(timer));
                        },
                    )
                    .is_none()
                    {
                        logger.log("auto fit toast fallback failed reason=dispatch");
                    }
                }
            }
        });
    }

    /// 签发后托管：建窗（若无）+ 不激活显示 + 起到期看护线程。
    pub(crate) fn host_issued_toast(&self, toast_id: &str, toast_seq: u64, effects: ToastEffects) {
        let Some(handle) = self.app_handle() else {
            return;
        };
        self.spawn_toast_expiry_watcher(toast_id.to_owned(), toast_seq);
        let runtime = self.clone();
        let effects_runtime = self.clone();
        let app = handle.clone();
        if let Err(effects) = dispatch_issued_toast(
            |job| handle.run_on_main_thread(job).ok(),
            move || runtime.show_toast_on_main(&app, Some(toast_seq)).1,
            move |effects| effects_runtime.apply_toast_effects(&effects),
            effects,
        ) {
            self.apply_toast_effects(&effects);
        }
    }

    /// 到期看护：轮询推进 shown → expired（对每次 hold/release 都按最新截止重判），
    /// 提示被取代/转终态/会话无此轮次时自行退出，绝不空转常驻。
    fn spawn_toast_expiry_watcher(&self, toast_id: String, toast_seq: u64) {
        let runtime = self.clone();
        std::thread::spawn(move || {
            for _ in 0..EXPIRY_MAX_POLLS {
                std::thread::sleep(Duration::from_millis(EXPIRY_POLL_MS));
                if runtime.expire_auto_fit_toast_if_due() {
                    break;
                }
                let latest = runtime.lock_toast_service().latest();
                match latest {
                    Some(snapshot)
                        if snapshot.toast_id == toast_id
                            && snapshot.toast_seq == toast_seq
                            && snapshot.phase == crate::ipc::auto_fit::AutoFitToastPhase::Shown => {
                    }
                    _ => break,
                }
            }
        });
    }

    /// 建窗（若不存在）并在主线程不激活显示；无句柄/失败记日志返回 false。
    pub(crate) fn ensure_and_show_toast_window(&self) -> bool {
        let Some(handle) = self.app_handle() else {
            return false;
        };
        let runtime = self.clone();
        run_on_main_blocking(&handle, move |app| {
            let (shown, latest) = runtime.show_toast_on_main(app, None);
            if let Some(snapshot) = latest {
                emit_auto_fit_toast_validated(app, &snapshot, &*runtime.inner.logger);
            }
            shown
        })
        .unwrap_or(false)
    }

    fn show_toast_on_main(
        &self,
        app: &tauri::AppHandle,
        expected_seq: Option<u64>,
    ) -> (bool, Option<AutoFitToastSnapshot>) {
        if self.shutting_down() {
            return (false, None);
        }
        let Some(window) = app
            .get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL)
            .or_else(|| self.build_toast_height_host(app, &toast_window_config()))
        else {
            self.inner.logger.log("auto fit toast window build failed");
            return (false, None);
        };
        #[cfg(windows)]
        let rect = toast_rect_for_app(app);
        let mut service = self.lock_toast_service();
        let latest = service.latest();
        if self.shutting_down()
            || expected_seq.is_some_and(|seq| {
                !latest.as_ref().is_some_and(|snapshot| {
                    snapshot.toast_seq == seq
                        && matches!(
                            snapshot.phase,
                            AutoFitToastPhase::Shown | AutoFitToastPhase::UndoFailed
                        )
                })
            })
        {
            return (false, None);
        }
        // 已显示的新卡只需快照唤醒重测，避免每轮先闪回初始高度。
        if service.surface.height.active() {
            return (true, latest);
        }
        if !show_toast_window_on_main(
            &window,
            #[cfg(windows)]
            rect,
            &*self.inner.logger,
        ) {
            return (false, None);
        }
        service.surface.height.shown();
        (true, latest)
    }

    /// 验收示例入口（#170 Phase 2）：只托管显示提示窗，不签发任何提示状态。
    pub fn show_auto_fit_toast_window(&self) -> bool {
        self.ensure_and_show_toast_window()
    }

    pub fn report_toast_surface_empty_ipc(
        &self,
        request: &ReportToastSurfaceEmptyRequest,
    ) -> Result<ReportToastSurfaceEmptyResponse, IpcError> {
        let mut effects = ToastEffects::default();
        let (mut response, watermark) = {
            let mut service = self.lock_toast_service();
            let response = service.report_toast_surface_empty(request, now_ms(), &mut effects);
            (response, service.toast_watermark())
        };
        self.apply_toast_effects(&effects);
        if response.result == ReportToastSurfaceEmptyResult::Hidden
            && !self.hide_toast_surface(watermark)?
        {
            response.result = ReportToastSurfaceEmptyResult::StaleState;
            response.toast = self.lock_toast_service().latest();
        }
        Ok(response)
    }

    /// 主线程复核与原生隐藏之间保留提示锁，新一轮无法插入两者之间。
    fn hide_toast_surface(&self, watermark: ToastWatermark) -> Result<bool, IpcError> {
        let Some(handle) = self.app_handle() else {
            return Ok(self.lock_toast_service().can_hide_toast_surface(watermark));
        };
        let runtime = self.clone();
        let app = handle.clone();
        let mut submitted = false;
        let result = wait_on_main(
            |job| {
                handle.run_on_main_thread(job).ok()?;
                submitted = true;
                Some(())
            },
            move || runtime.hide_if_current_on_main(&app, watermark, None),
            MAIN_THREAD_TIMEOUT,
            false,
        );
        if !submitted {
            self.lock_toast_service()
                .surface
                .height
                .cancel_hide(watermark);
        }
        result.ok_or_else(IpcError::internal)?
    }

    fn hide_if_current_on_main(
        &self,
        app: &tauri::AppHandle,
        watermark: ToastWatermark,
        fallback: Option<ToastHideFallback>,
    ) -> Result<bool, IpcError> {
        let mut service = self.lock_toast_service();
        let can_hide = match fallback {
            Some(timer) => service.toast_hide_fallback_due(timer, now_ms()),
            None => service.can_hide_toast_surface(watermark),
        };
        if !can_hide {
            service.surface.height.cancel_hide(watermark);
            return Ok(false);
        }
        service.surface.height.begin_hide(watermark);
        if !hide_toast_window_on_main(app, &*self.inner.logger) {
            service.surface.height.cancel_hide(watermark);
            return Err(IpcError::internal());
        }
        service.surface.height.hidden();
        Ok(true)
    }

    /// 主线程直达开主窗（托盘「打开适窗」菜单回调专用）：菜单事件本就跑在
    /// 主线程，若再经 run_on_main_thread 投递并同步等待会自等死锁到超时，
    /// 故此处直接在本线程执行同一 open_main_window_on_main 核心逻辑。
    /// 后台线程一律走 open_main_window() 的投递版本，绝不混用。
    pub fn open_main_window_direct(&self) -> bool {
        let Some(handle) = self.app_handle() else {
            return false;
        };
        open_main_window_on_main(&handle, &*self.inner.logger)
    }

    /// 打开并聚焦主窗（open_main_for_undo 的原生动作）：在主线程按 tauri.conf
    /// 主窗参数建窗（若不存在），恢复并聚焦主窗，绝不触碰提示窗。
    /// 公开供隔离验收示例（Phase 2）与命令层共用同一原生路径。
    pub fn open_main_window(&self) -> bool {
        let Some(handle) = self.app_handle() else {
            return false;
        };
        let logger: Arc<dyn RuntimeLogger> = self.inner.logger.clone();
        run_on_main_blocking(&handle, move |app| open_main_window_on_main(app, &*logger))
            .unwrap_or(false)
    }
}

fn toast_window_config() -> tauri::utils::config::WindowConfig {
    tauri::utils::config::WindowConfig {
        label: AUTO_FIT_TOAST_WINDOW_LABEL.into(),
        url: WebviewUrl::App("index.html".into()),
        title: "自适应窗口管理器".into(),
        transparent: true,
        decorations: false,
        shadow: false,
        resizable: false,
        skip_taskbar: true,
        always_on_top: true,
        visible: false,
        // 隐藏不阻止 WebView2 初始化时主动请求焦点。原生窗也须从创建时起就不可激活。
        focus: false,
        focusable: false,
        width: TOAST_WINDOW_WIDTH_LOGICAL,
        height: TOAST_WINDOW_HEIGHT_LOGICAL,
        ..Default::default()
    }
}

#[cfg(test)]
#[test]
fn cold_toast_neither_requests_nor_accepts_focus() {
    let config = toast_window_config();
    assert_eq!(config.label, AUTO_FIT_TOAST_WINDOW_LABEL);
    assert!(!config.visible);
    assert!(!config.focus, "WebView 初始化时不可主动请求焦点");
    assert!(!config.focusable, "原生窗创建时就必须拒绝激活");
}

/// 主线程不激活显示：算主屏工作区矩形，Windows 走标记样式 + 不激活 SetWindowPos，
/// 其余平台回退 Tauri show（仅编译兜底，产品平台为 Windows）。
fn show_toast_window_on_main(
    window: &tauri::WebviewWindow,
    #[cfg(windows)] rect: Rect,
    logger: &dyn RuntimeLogger,
) -> bool {
    #[cfg(windows)]
    match window.hwnd() {
        Ok(hwnd) => match wm_win::window_overlay::show_window_no_activate(hwnd.0 as isize, rect) {
            Ok(()) => wm_win::window_overlay::overlay_visible(hwnd.0 as isize),
            Err(code) => {
                logger.log(&format!("auto fit toast show failed code={code}"));
                false
            }
        },
        Err(_) => {
            logger.log("auto fit toast hwnd unavailable");
            false
        }
    }
    #[cfg(not(windows))]
    {
        let _ = logger;
        window.show().is_ok()
    }
}

/// 主线程不激活隐藏：Windows 走 SWP_HIDEWINDOW|SWP_NOACTIVATE，其余回退 hide。
fn hide_toast_window_on_main(
    app: &tauri::AppHandle<tauri::Wry>,
    logger: &dyn RuntimeLogger,
) -> bool {
    let Some(window) = app.get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL) else {
        return true;
    };
    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            return match wm_win::window_overlay::hide_window_no_activate(hwnd.0 as isize) {
                Ok(()) => true,
                Err(code) => {
                    logger.log(&format!("auto fit toast hide failed code={code}"));
                    false
                }
            };
        }
        logger.log("auto fit toast hide hwnd unavailable");
        false
    }
    #[cfg(not(windows))]
    {
        let _ = logger;
        window.hide().is_ok()
    }
}

/// 按主屏工作区算的提示窗物理矩形；无显示器信息回退左上角原点窗尺寸。
fn toast_rect_for_app(app: &tauri::AppHandle<tauri::Wry>) -> Rect {
    match app.primary_monitor() {
        Ok(Some(monitor)) => {
            let area = monitor.work_area();
            let scale = monitor.scale_factor();
            toast_position_physical(
                Rect {
                    x: area.position.x,
                    y: area.position.y,
                    width: i32::try_from(area.size.width).unwrap_or(0),
                    height: i32::try_from(area.size.height).unwrap_or(0),
                },
                scale,
            )
        }
        _ => Rect {
            x: 0,
            y: 0,
            width: TOAST_WINDOW_WIDTH_LOGICAL as i32,
            height: TOAST_WINDOW_HEIGHT_LOGICAL as i32,
        },
    }
}

/// 主线程开主窗：不存在则按 tauri.conf 的 main 参数（640×420、可调、初始不可见）建窗，
/// 然后 show + set_focus；失败只记日志，绝不回退去激活提示窗。
fn open_main_window_on_main(
    app: &tauri::AppHandle<tauri::Wry>,
    logger: &dyn RuntimeLogger,
) -> bool {
    let window = match app.get_webview_window(crate::ipc::auto_fit::MAIN_WINDOW_LABEL) {
        Some(window) => window,
        None => match WebviewWindowBuilder::new(
            app,
            crate::ipc::auto_fit::MAIN_WINDOW_LABEL,
            WebviewUrl::App("index.html".into()),
        )
        .title("自适应窗口管理器")
        .inner_size(640.0, 420.0)
        .resizable(true)
        .visible(false)
        .build()
        {
            Ok(window) => window,
            Err(_) => {
                logger.log("open main window build failed");
                return false;
            }
        },
    };
    // Windows 上 show 可能保持最小化，set_focus 此时也能返回成功却不激活。
    let Ok(minimized) = window.is_minimized() else {
        return false;
    };
    if minimized && window.unminimize().is_err() {
        return false;
    }
    if window.show().is_err() || window.set_focus().is_err() {
        return false;
    }
    // 键盘焦点可能属于 WebView 子窗，核对顶层前台句柄。
    #[cfg(windows)]
    {
        window
            .hwnd()
            .is_ok_and(|hwnd| wm_win::window_overlay::is_visible_foreground_window(hwnd.0 as isize))
    }
    #[cfg(not(windows))]
    {
        window.is_focused().unwrap_or(false)
    }
}
