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
    AutoFitToastPhase, ReportToastSurfaceEmptyRequest, ReportToastSurfaceEmptyResponse,
    ReportToastSurfaceEmptyResult,
};
use crate::ipc::error::IpcError;

use super::auto_fit_toast::ToastEffects;
use super::auto_fit_toast_surface::{ToastHideFallback, ToastWatermark};
use super::demo_actions::WindowBackend;
use super::logging::{emit_auto_fit_toast_validated, now_ms, RuntimeLogger};
use super::{AppRuntime, StorePort};

/// 提示窗标签（与 capabilities/auto-fit-toast.json 及契约授权矩阵一致）。
pub(crate) const AUTO_FIT_TOAST_WINDOW_LABEL: &str = "auto-fit-toast";
/// 提示窗宽（逻辑像素，ADR 0010）。
pub(crate) const TOAST_WINDOW_WIDTH_LOGICAL: f64 = 320.0;
/// 双失败卡含反馈在紧凑布局下高 140，保留原宿主高度，不扩大透明区域。
pub(crate) const TOAST_WINDOW_HEIGHT_LOGICAL: f64 = 144.0;
/// 距工作区右/下边缘的逻辑留白。
const TOAST_MARGIN_LOGICAL: f64 = 12.0;
/// 主线程投递等待上限：建窗/显隐必须在主线程完成，后台只等这一小段。
pub(super) const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(5);
/// 到期看护轮询间隔（毫秒）。
const EXPIRY_POLL_MS: u64 = 100;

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

/// 在主线程执行一段窗口操作并同步等结果（建窗/show/hide 都只许主线程碰）。
fn run_on_main_blocking<F, T>(handle: &tauri::AppHandle<tauri::Wry>, work: F) -> Option<T>
where
    F: FnOnce(&tauri::AppHandle<tauri::Wry>) -> T + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    let app = handle.clone();
    let dispatched = handle.run_on_main_thread(move || {
        let _ = tx.send(work(&app));
    });
    dispatched.ok()?;
    rx.recv_timeout(MAIN_THREAD_TIMEOUT).ok()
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
            if let (Some(watermark), Some(epoch)) = (
                effects.confirmed_empty,
                effects.confirmed_empty_epoch.clone(),
            ) {
                // 恢复收尾可能由主线程驱动，只投递，不同步等待自己。
                let runtime = self.clone();
                let app = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    let _ = runtime.hide_if_current_on_main(&app, watermark, None, Some(&epoch));
                });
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
                let _ = runtime.hide_toast_surface(timer.watermark, Some(timer), None);
            }
        });
    }

    /// 签发后托管：建窗（若无）+ 不激活显示 + 起到期看护线程。
    pub(crate) fn host_issued_toast(&self, toast_id: &str, toast_seq: u64) {
        let Some(handle) = self.app_handle() else {
            return;
        };
        self.spawn_toast_expiry_watcher(toast_id.to_owned(), toast_seq);
        let runtime = self.clone();
        run_on_main_blocking(&handle, move |app| {
            let current = runtime.lock_toast_service().latest();
            if current.is_some_and(|snapshot| {
                snapshot.toast_seq == toast_seq
                    && matches!(
                        snapshot.phase,
                        AutoFitToastPhase::Shown | AutoFitToastPhase::UndoFailed
                    )
            }) {
                if !runtime.ensure_toast_host_on_main(app) {
                    return false;
                }
                return show_toast_window_on_main(app, &*runtime.inner.logger);
            }
            false
        });
    }

    /// 到期看护：轮询推进 shown → expired（对每次 hold/release 都按最新截止重判），
    /// 提示被取代/转终态/会话无此轮次时自行退出，绝不空转常驻。
    /// #214 起没有 60 秒硬上限，反复悬停可让同一张卡展示更久，所以不再按轮询次数截断，
    /// 只由相位退出。
    fn spawn_toast_expiry_watcher(&self, toast_id: String, toast_seq: u64) {
        let runtime = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(EXPIRY_POLL_MS));
            if runtime.expire_auto_fit_toast_if_due() {
                break;
            }
            let latest = runtime.lock_toast_service().latest();
            match latest {
                Some(snapshot)
                    if snapshot.toast_id == toast_id
                        && snapshot.toast_seq == toast_seq
                        && snapshot.phase == crate::ipc::auto_fit::AutoFitToastPhase::Shown => {}
                _ => break,
            }
        });
    }

    /// 为新宿主注入本代标识；只有构建成功才启用该代及首次同步宽限。
    fn ensure_toast_host_on_main(&self, app: &tauri::AppHandle) -> bool {
        if app
            .get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL)
            .is_some()
        {
            return true;
        }
        let mut bytes = [0_u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            return false;
        }
        let epoch: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        if !self.lock_toast_service().is_new_surface_epoch(&epoch) {
            return false;
        }
        if ensure_toast_window_on_main(app, Some(&epoch)).is_none() {
            return false;
        }
        let mut effects = ToastEffects::default();
        self.lock_toast_service()
            .toast_surface_created(epoch, now_ms(), &mut effects);
        self.apply_toast_effects(&effects);
        true
    }

    /// 建窗（若不存在）并在主线程不激活显示；无句柄/失败记日志返回 false。
    pub(crate) fn ensure_and_show_toast_window(&self) -> bool {
        let Some(handle) = self.app_handle() else {
            return false;
        };
        let runtime = self.clone();
        run_on_main_blocking(&handle, move |app| {
            if !runtime.ensure_toast_host_on_main(app) {
                return false;
            }
            show_toast_window_on_main(app, &*runtime.inner.logger)
        })
        .unwrap_or(false)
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
            && !self.hide_toast_surface(watermark, None, Some(request.surface_epoch.clone()))?
        {
            response.result = ReportToastSurfaceEmptyResult::StaleState;
            response.toast = self.lock_toast_service().latest();
        }
        Ok(response)
    }

    /// 主线程复核与原生隐藏之间保留提示锁，新一轮无法插入两者之间。
    fn hide_toast_surface(
        &self,
        watermark: ToastWatermark,
        fallback: Option<ToastHideFallback>,
        epoch: Option<String>,
    ) -> Result<bool, IpcError> {
        let Some(handle) = self.app_handle() else {
            let service = self.lock_toast_service();
            return Ok(match fallback {
                Some(timer) => service.toast_hide_fallback_due(timer, now_ms()),
                None => {
                    epoch.is_some()
                        && service.current_surface_epoch() == epoch
                        && service.can_hide_toast_surface(watermark)
                }
            });
        };
        let runtime = self.clone();
        run_on_main_blocking(&handle, move |app| {
            runtime.hide_if_current_on_main(app, watermark, fallback, epoch.as_deref())
        })
        .ok_or_else(IpcError::internal)?
    }

    fn hide_if_current_on_main(
        &self,
        app: &tauri::AppHandle,
        watermark: ToastWatermark,
        fallback: Option<ToastHideFallback>,
        epoch: Option<&str>,
    ) -> Result<bool, IpcError> {
        let service = self.lock_toast_service();
        let can_hide = match fallback {
            Some(timer) => service.toast_hide_fallback_due(timer, now_ms()),
            None => epoch
                .is_some_and(|epoch| service.can_hide_toast_surface_for_epoch(watermark, epoch)),
        };
        if !can_hide {
            return Ok(false);
        }
        if !hide_toast_window_on_main(app, &*self.inner.logger) {
            return Err(IpcError::internal());
        }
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

/// 主线程建窗/取窗：同 index.html，契约规定的全部窗口标志一次到位。
fn ensure_toast_window_on_main(
    app: &tauri::AppHandle<tauri::Wry>,
    epoch: Option<&str>,
) -> Option<tauri::WebviewWindow> {
    if let Some(window) = app.get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL) {
        return Some(window);
    }
    let epoch = epoch?;
    let script = format!("Object.defineProperty(window, '__awmSurfaceEpoch', {{ value: '{}', writable: false, configurable: false }});", epoch);
    WebviewWindowBuilder::from_config(app, &toast_window_config())
        .ok()?
        .initialization_script(script)
        .build()
        .ok()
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
    app: &tauri::AppHandle<tauri::Wry>,
    logger: &dyn RuntimeLogger,
) -> bool {
    let Some(window) = ensure_toast_window_on_main(app, None) else {
        logger.log("auto fit toast window build failed");
        return false;
    };
    #[cfg(windows)]
    let rect = toast_rect_for_app(app);
    #[cfg(windows)]
    match window.hwnd() {
        Ok(hwnd) => match wm_win::window_overlay::show_window_no_activate(hwnd.0 as isize, rect) {
            Ok(()) => true,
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
