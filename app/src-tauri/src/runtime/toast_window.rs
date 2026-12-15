//! 自动适配提示窗托管层（#170）：动态建窗、不激活显示、定时隐藏。
//!
//! 平台保证归原生端：窗口以 transparent/decorations=false/skip_taskbar/
//! always_on_top/resizable=false/shadow=false/visible=false 创建（同
//! index.html，宽 320 逻辑像素，主屏工作区右下角）；Windows 下另加
//! WS_EX_NOACTIVATE 并以 SWP_NOACTIVATE|SWP_SHOWWINDOW 显示，绝不激活、
//! 不夺输入焦点（前端视图亦禁 focus，与本层共同兑现 ADR 0008）。
//! 层级 2 实色表面无模糊是前端材质（ADR 0010），本层不设任何窗口效果。

use std::sync::Arc;
use std::time::Duration;

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use wm_core::frame_geometry::Rect;

use super::auto_fit_toast::{ToastEffects, ToastHideRequest};
use super::demo_actions::WindowBackend;
use super::logging::{emit_auto_fit_toast_validated, RuntimeLogger};
use super::{AppRuntime, StorePort};

/// 提示窗标签（与 capabilities/auto-fit-toast.json 及契约授权矩阵一致）。
pub(crate) const AUTO_FIT_TOAST_WINDOW_LABEL: &str = "auto-fit-toast";
/// 提示窗宽（逻辑像素，ADR 0010）。
pub(crate) const TOAST_WINDOW_WIDTH_LOGICAL: f64 = 320.0;
/// 提示窗初始高（逻辑像素）：失败态文案较长，留出可读高度且不越右下角。
pub(crate) const TOAST_WINDOW_HEIGHT_LOGICAL: f64 = 144.0;
/// 距工作区右/下边缘的逻辑留白。
const TOAST_MARGIN_LOGICAL: f64 = 12.0;
/// 主线程投递等待上限：建窗/显隐必须在主线程完成，后台只等这一小段。
const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(5);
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
    let width = ((TOAST_WINDOW_WIDTH_LOGICAL * scale).round() as i32).max(1);
    let height = ((TOAST_WINDOW_HEIGHT_LOGICAL * scale).round() as i32).max(1);
    let margin = (TOAST_MARGIN_LOGICAL * scale).round() as i32;
    let x = (work_area.x + work_area.width - margin - width).max(work_area.x);
    let y = (work_area.y + work_area.height - margin - height).max(work_area.y);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// 延迟隐藏守卫：当前最新提示三元组与隐藏目标全等且已是可藏终态才真藏；
/// 新提示已取代（seq 变）或同轮已转常驻失败态时旧隐藏绝不盖新显示。
pub(crate) fn should_hide_now(
    current: Option<((String, u64, u64), crate::ipc::auto_fit::AutoFitToastPhase)>,
    target: &(String, u64, u64),
) -> bool {
    match current {
        Some((key, phase)) => {
            key == *target
                && matches!(
                    phase,
                    crate::ipc::auto_fit::AutoFitToastPhase::Consumed
                        | crate::ipc::auto_fit::AutoFitToastPhase::Expired
                        | crate::ipc::auto_fit::AutoFitToastPhase::Closed
                        | crate::ipc::auto_fit::AutoFitToastPhase::Superseded
                )
        }
        None => false,
    }
}

/// 在主线程执行一段窗口操作并同步等结果（建窗/show/hide 都只许主线程碰）。
fn run_on_main_blocking<F>(handle: &tauri::AppHandle<tauri::Wry>, work: F) -> bool
where
    F: FnOnce(&tauri::AppHandle<tauri::Wry>) -> bool + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    let app = handle.clone();
    let dispatched = handle.run_on_main_thread(move || {
        let _ = tx.send(work(&app));
    });
    dispatched.is_ok() && rx.recv_timeout(MAIN_THREAD_TIMEOUT).unwrap_or(false)
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    /// 已注入的 Tauri 句柄（无则托管全部短路，单测/无窗装配不受影响）。
    pub(crate) fn app_handle(&self) -> Option<tauri::AppHandle<tauri::Wry>> {
        self.inner
            .handle_emitter
            .as_ref()
            .and_then(|emitter| emitter.app_handle())
    }

    /// 执行一轮提示副作用：逐条定向发射事件，末尾如有隐藏要求起延迟隐藏线程。
    pub(crate) fn apply_toast_effects(&self, effects: &ToastEffects) {
        if effects.emits.is_empty() && effects.hide.is_none() {
            return;
        }
        if let Some(handle) = self.app_handle() {
            for snapshot in &effects.emits {
                emit_auto_fit_toast_validated(&handle, snapshot, &*self.inner.logger);
            }
        }
        if let Some(hide) = &effects.hide {
            self.schedule_toast_hide(hide.clone());
        }
    }

    /// 延迟隐藏：宽限到期后先在后台比对三元组，仍是目标终态才回主线程真藏。
    pub(crate) fn schedule_toast_hide(&self, request: ToastHideRequest) {
        let runtime = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(request.delay_ms));
            let current = runtime.lock_toast_service().latest_key();
            if should_hide_now(current, &request.key) {
                runtime.hide_toast_window();
            }
        });
    }

    /// 签发后托管：建窗（若无）+ 不激活显示 + 起到期看护线程。
    pub(crate) fn host_issued_toast(&self, toast_id: &str, toast_seq: u64) {
        if self.ensure_and_show_toast_window() {
            self.spawn_toast_expiry_watcher(toast_id.to_owned(), toast_seq);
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
        let logger: Arc<dyn RuntimeLogger> = self.inner.logger.clone();
        run_on_main_blocking(&handle, move |app| show_toast_window_on_main(app, &*logger))
    }

    /// 验收示例入口（#170 Phase 2）：只托管显示提示窗，不签发任何提示状态。
    pub fn show_auto_fit_toast_window(&self) -> bool {
        self.ensure_and_show_toast_window()
    }

    /// 真藏托管窗（主线程、不激活）；无窗时幂等成功语义返回 false 表示无可藏。
    pub(crate) fn hide_toast_window(&self) -> bool {
        let Some(handle) = self.app_handle() else {
            return false;
        };
        let logger: Arc<dyn RuntimeLogger> = self.inner.logger.clone();
        run_on_main_blocking(&handle, move |app| hide_toast_window_on_main(app, &*logger))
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
    /// 主窗参数建窗（若不存在），只 show + set_focus 主窗，绝不触碰提示窗。
    /// 公开供隔离验收示例（Phase 2）与命令层共用同一原生路径。
    pub fn open_main_window(&self) -> bool {
        let Some(handle) = self.app_handle() else {
            return false;
        };
        let logger: Arc<dyn RuntimeLogger> = self.inner.logger.clone();
        run_on_main_blocking(&handle, move |app| open_main_window_on_main(app, &*logger))
    }
}

/// 主线程建窗/取窗：同 index.html，契约规定的全部窗口标志一次到位。
fn ensure_toast_window_on_main(app: &tauri::AppHandle<tauri::Wry>) -> Option<tauri::WebviewWindow> {
    if let Some(window) = app.get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL) {
        return Some(window);
    }
    WebviewWindowBuilder::new(
        app,
        AUTO_FIT_TOAST_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("自适应窗口管理器")
    .transparent(true)
    .decorations(false)
    .shadow(false)
    .resizable(false)
    .skip_taskbar(true)
    .always_on_top(true)
    .visible(false)
    .inner_size(TOAST_WINDOW_WIDTH_LOGICAL, TOAST_WINDOW_HEIGHT_LOGICAL)
    .build()
    .ok()
}

/// 主线程不激活显示：算主屏工作区矩形，Windows 走标记样式 + 不激活 SetWindowPos，
/// 其余平台回退 Tauri show（仅编译兜底，产品平台为 Windows）。
fn show_toast_window_on_main(
    app: &tauri::AppHandle<tauri::Wry>,
    logger: &dyn RuntimeLogger,
) -> bool {
    let Some(window) = ensure_toast_window_on_main(app) else {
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
        return false;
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
    }
    #[cfg(not(windows))]
    let _ = app;
    window.hide().is_ok()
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
    window.show().is_ok() && window.set_focus().is_ok()
}
