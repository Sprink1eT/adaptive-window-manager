//! 文档高度上报到主线程的二次核验与原生定位。

use std::time::Instant;

use tauri::Manager;
use wm_core::frame_geometry::Rect;

use crate::ipc::error::IpcError;
use crate::ipc::toast_height::{
    ReportToastSurfaceHeightRequest, ReportToastSurfaceHeightResponse, ToastHeightResult,
};

use super::auto_fit_toast::AutoFitToastService;
use super::demo_actions::WindowBackend;
use super::logging::now_ms;
use super::toast_height_state::HeightWrite;
#[cfg(windows)]
use super::toast_height_state::{toast_height_rect, HeightRefresh, ToastGeometry};
use super::toast_main_dispatch::run_height_on_main;
use super::toast_window::AUTO_FIT_TOAST_WINDOW_LABEL;
use super::{AppRuntime, StorePort};

impl AutoFitToastService {
    fn check_height_watermark(
        &self,
        request: &ReportToastSurfaceHeightRequest,
    ) -> Result<(), ToastHeightResult> {
        if request.session_id != self.session_id
            || (request.last_toast_seq, request.last_revision) != self.toast_watermark()
        {
            return Err(ToastHeightResult::StaleState);
        }
        Ok(())
    }

    pub(super) fn accept_height_report(
        &mut self,
        request: &ReportToastSurfaceHeightRequest,
        now: u64,
    ) -> Result<HeightWrite, ToastHeightResult> {
        self.check_height_watermark(request)?;
        let write = self.surface.height.accept(request)?;
        if self.toast_height_hide_due(now) {
            return Err(ToastHeightResult::Inactive);
        }
        Ok(write)
    }

    pub(super) fn recheck_height_report(
        &mut self,
        request: &ReportToastSurfaceHeightRequest,
        write: HeightWrite,
        now: u64,
    ) -> Result<(), ToastHeightResult> {
        self.check_height_watermark(request)?;
        self.surface.height.recheck(request, write)?;
        if self.toast_height_hide_due(now) {
            return Err(ToastHeightResult::Inactive);
        }
        Ok(())
    }
}

impl<B: WindowBackend + 'static, S: StorePort + 'static> AppRuntime<B, S> {
    pub(crate) fn report_toast_surface_height_ipc(
        &self,
        host: u64,
        request: ReportToastSurfaceHeightRequest,
    ) -> Result<ReportToastSurfaceHeightResponse, IpcError> {
        let reservation = {
            let mut service = self.lock_toast_service();
            if service.surface.height.host.map(|(id, _)| id) != Some(host) || self.shutting_down() {
                return Ok(ReportToastSurfaceHeightResponse {
                    result: ToastHeightResult::StaleState,
                });
            }
            service.accept_height_report(&request, now_ms())
        };
        let result = match reservation {
            Ok(write) => {
                let app = self.app_handle().ok_or_else(IpcError::internal)?;
                let runtime = self.clone();
                run_height_on_main(&app, move |app, deadline| {
                    runtime.write_height_on_main(app, host, &request, write, deadline)
                })
                .ok_or_else(|| {
                    self.inner
                        .logger
                        .log("toast surface height outcome=internal reason=dispatch");
                    IpcError::internal()
                })??
            }
            Err(result) => result,
        };
        Ok(ReportToastSurfaceHeightResponse { result })
    }

    fn write_height_on_main(
        &self,
        app: &tauri::AppHandle,
        host: u64,
        request: &ReportToastSurfaceHeightRequest,
        write: HeightWrite,
        deadline: Instant,
    ) -> Result<ToastHeightResult, IpcError> {
        let current = app.get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL);
        #[cfg(windows)]
        let layout = current_work_area();
        let mut service = self.lock_toast_service();
        if self.shutting_down() || current.is_none() {
            return Ok(ToastHeightResult::Inactive);
        }
        let current = current.expect("提示窗存在已核验");
        if !service.surface.height.host.is_some_and(|(id, resources)| {
            id == host
                && resources.is_some_and(|resources| {
                    super::toast_height_host::current_caller(
                        current.as_ref(),
                        current.as_ref(),
                        resources,
                    )
                })
        }) {
            return Ok(ToastHeightResult::StaleState);
        }
        if let Err(result) = service.recheck_height_report(request, write, now_ms()) {
            return Ok(result);
        }
        #[cfg(windows)]
        {
            let changed =
                self.position_toast_host(&current, layout, request.content_height, deadline)?;
            if matches!(
                changed,
                ToastHeightResult::Applied | ToastHeightResult::Limited
            ) {
                let state = &mut service.surface.height;
                state.content_height = Some(request.content_height);
                state
                    .geometry
                    .record_verified(ToastGeometry::key(layout.ok(), request.content_height));
                if !state.watching_geometry {
                    state.watching_geometry = true;
                    self.watch_toast_work_area();
                }
            }
            Ok(changed)
        }
        #[cfg(not(windows))]
        {
            let _ = (current, deadline);
            Err(IpcError::internal())
        }
    }

    #[cfg(windows)]
    fn position_toast_host(
        &self,
        window: &tauri::WebviewWindow,
        layout: WorkAreaLayout,
        content_height: i32,
        deadline: Instant,
    ) -> Result<ToastHeightResult, IpcError> {
        use wm_win::window_overlay::{overlay_rect, overlay_visible, position_overlay_no_activate};
        let failure = |reason: &str| {
            self.queue_toast_height_log(format!(
                "toast surface height outcome=internal reason={reason}"
            ));
            IpcError::internal()
        };
        if Instant::now() >= deadline {
            return Err(failure("deadline"));
        }
        let hwnd = window.hwnd().map_err(|_| failure("hwnd"))?.0 as isize;
        if !overlay_visible(hwnd) {
            return Ok(ToastHeightResult::Inactive);
        }
        let (work, scale) = layout.map_err(failure)?;
        let (rect, result) =
            toast_height_rect(work, scale, content_height).map_err(|_| failure("geometry"))?;
        let changed = verify_rect(
            rect,
            || overlay_rect(hwnd).map_err(|code| failure(&format!("readback_{code}"))),
            |rect| {
                if Instant::now() >= deadline {
                    return Err(failure("deadline"));
                }
                position_overlay_no_activate(hwnd, rect)
                    .map_err(|code| failure(&format!("position_{code}")))
            },
            |readback| {
                self.queue_toast_height_log(format!(
                    "toast surface height outcome=internal reason=rect_mismatch target={rect:?} readback={readback:?}"
                ));
                IpcError::internal()
            },
        )?;
        if Instant::now() >= deadline {
            return Err(failure("deadline"));
        }
        self.queue_toast_height_log(format!(
            "toast surface height outcome={result:?} changed={changed} target={rect:?} readback={rect:?}"
        ));
        Ok(result)
    }

    #[cfg(windows)]
    fn queue_toast_height_log(&self, message: String) {
        // 主线程只处理矩形与回读。运行时日志会访问磁盘，交给阻塞线程池。
        let logger = self.inner.logger.clone();
        tauri::async_runtime::spawn_blocking(move || logger.log(&message));
    }

    /// Tauri 可直接通知 DPI 变化。任务栏调整工作区没有对应事件，补可见期低频读取。
    #[cfg(windows)]
    pub(super) fn queue_toast_geometry_refresh(&self, host: u64) {
        let runtime = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let target = {
                let service = runtime.lock_toast_service();
                service.surface.height.refresh_target(Some(host))
            };
            if let (Some(app), Some(target)) = (runtime.app_handle(), target) {
                runtime.run_geometry_refresh(&app, target);
            }
        });
    }

    #[cfg(windows)]
    fn watch_toast_work_area(&self) {
        let runtime = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let app = runtime.app_handle();
            let target = {
                let mut service = runtime.lock_toast_service();
                let hiding_due = service.toast_height_hide_due(now_ms());
                let state = &mut service.surface.height;
                if app.is_none() || hiding_due || runtime.shutting_down() {
                    state.watching_geometry = false;
                    return;
                }
                let Some(target) = state.refresh_target(None) else {
                    state.watching_geometry = false;
                    return;
                };
                target
            };
            if let Some(app) = app {
                runtime.run_geometry_refresh(&app, target);
            }
        });
    }

    #[cfg(windows)]
    fn run_geometry_refresh(&self, app: &tauri::AppHandle, target: HeightRefresh) {
        let runtime = self.clone();
        // 一次超时只取消本次尚未开工的尝试，下个监测周期仍重新探测。
        let _ = run_height_on_main(app, move |app, deadline| {
            runtime.refresh_toast_layout(app, &target, deadline);
        });
    }

    #[cfg(windows)]
    fn refresh_toast_layout(
        &self,
        app: &tauri::AppHandle,
        target: &HeightRefresh,
        deadline: Instant,
    ) {
        let Some(window) = app.get_webview_window(AUTO_FIT_TOAST_WINDOW_LABEL) else {
            return;
        };
        let layout = current_work_area();
        let mut service = self.lock_toast_service();
        if self.shutting_down() || service.toast_height_hide_due(now_ms()) {
            return;
        }
        let state = &mut service.surface.height;
        if state.refresh_target(Some(target.host)).as_ref() != Some(target) {
            return;
        }
        if !state
            .host
            .and_then(|(_, resources)| resources)
            .is_some_and(|resources| {
                super::toast_height_host::current_caller(
                    window.as_ref(),
                    window.as_ref(),
                    resources,
                )
            })
        {
            return;
        }
        let key = ToastGeometry::key(layout.ok(), target.content_height);
        state.geometry.refresh(key, || {
            self.position_toast_host(&window, layout, target.content_height, deadline)
        });
    }
}

#[cfg(any(windows, test))]
type WorkAreaLayout = Result<(Rect, f64), &'static str>;

#[cfg(windows)]
fn current_work_area() -> WorkAreaLayout {
    monitor_layout(
        wm_win::monitor::primary_monitor_info()
            .map(|monitor| (monitor.work_area, monitor.dpi))
            .map_err(|error| error.reason_code()),
    )
}

#[cfg(any(windows, test))]
fn monitor_layout(reading: Result<(Rect, Option<i32>), &'static str>) -> WorkAreaLayout {
    let (work, dpi) = reading?;
    let dpi = dpi.filter(|dpi| *dpi > 0).ok_or("monitor_dpi")?;
    Ok((work, f64::from(dpi) / 96.0))
}

/// 写前相同则零写入。任何写入都以回读达标为准。
#[cfg(any(windows, test))]
pub(super) fn verify_rect(
    target: Rect,
    mut read: impl FnMut() -> Result<Rect, IpcError>,
    write: impl FnOnce(Rect) -> Result<(), IpcError>,
    mismatch: impl FnOnce(Rect) -> IpcError,
) -> Result<bool, IpcError> {
    if read()? == target {
        return Ok(false);
    }
    write(target)?;
    let readback = read()?;
    if readback != target {
        return Err(mismatch(readback));
    }
    Ok(true)
}

#[cfg(test)]
mod monitor_layout_tests {
    use super::*;
    use std::cell::Cell;

    const WORK: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    fn position_from_readings(
        reading: Result<(Rect, Option<i32>), &'static str>,
        writes: &Cell<u32>,
    ) -> Result<(), IpcError> {
        let (work, scale) = monitor_layout(reading).map_err(|_| IpcError::internal())?;
        let (target, _) = toast_height_rect(work, scale, 68)?;
        let observed = Cell::new(Rect {
            x: 0,
            y: 0,
            width: 400,
            height: 180,
        });
        verify_rect(
            target,
            || Ok(observed.get()),
            |rect| {
                writes.set(writes.get() + 1);
                observed.set(rect);
                Ok(())
            },
            |_| IpcError::internal(),
        )?;
        Ok(())
    }

    #[test]
    fn toast_height_missing_monitor_dpi_refuses_position() {
        let writes = Cell::new(0);
        let result = position_from_readings(Ok((WORK, None)), &writes);
        assert_eq!(writes.get(), 0, "DPI 读取失败，不得按默认 96 进行位置写入");
        let error = result.unwrap_err();
        assert_eq!(serde_json::to_value(error).unwrap()["code"], "internal");
    }

    #[test]
    fn toast_height_missing_work_area_refuses_position() {
        let writes = Cell::new(0);
        let result = position_from_readings(Err("api_failure"), &writes);
        assert_eq!(
            writes.get(),
            0,
            "工作区读取失败，不得按整屏区域进行位置写入"
        );
        let error = result.unwrap_err();
        assert_eq!(serde_json::to_value(error).unwrap()["code"], "internal");
    }

    #[test]
    fn toast_height_monitor_uses_verified_work_area_and_effective_dpi() {
        let verified = monitor_layout(Ok((WORK, Some(120)))).unwrap();
        assert_eq!(verified, (WORK, 1.25));
        assert_eq!(monitor_layout(Ok((WORK, Some(0)))), Err("monitor_dpi"));
        let writes = Cell::new(0);
        position_from_readings(Ok((WORK, Some(120))), &writes).unwrap();
        assert_eq!(writes.get(), 1);
    }
}
