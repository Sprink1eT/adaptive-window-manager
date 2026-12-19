//! 提示宿主的主线程调度。普通窗口任务可以迟到，高度任务过期后不能再写。

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::auto_fit_toast::ToastEffects;
use crate::ipc::auto_fit::AutoFitToastSnapshot;

/// 主线程投递等待上限，独立的显示和隐藏兜底无需等待。
pub(super) const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(5);

type MainThreadJob = Box<dyn FnOnce() + Send>;

pub(super) fn wait_on_main<T: Send + 'static>(
    post: impl FnOnce(MainThreadJob) -> Option<()>,
    work: impl FnOnce() -> T + Send + 'static,
    timeout: Duration,
    cancel_on_timeout: bool,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    use std::sync::atomic::{AtomicBool, Ordering};
    let pending = Arc::new(AtomicBool::new(true));
    let queued = pending.clone();
    post(Box::new(move || {
        if queued.swap(false, Ordering::AcqRel) {
            let _ = tx.send(work());
        }
    }))?;
    let result = rx.recv_timeout(timeout).ok();
    if cancel_on_timeout {
        // 高度超时后不能让尚未开始的旧报告或重算迟到写窗。
        pending.store(false, Ordering::Release);
    }
    result
}

/// 在主线程执行一段窗口操作并同步等结果。
pub(super) fn run_on_main_blocking<T: Send + 'static>(
    handle: &tauri::AppHandle,
    work: impl FnOnce(&tauri::AppHandle) -> T + Send + 'static,
) -> Option<T> {
    run_on_main(handle, work, false)
}

pub(super) fn run_height_on_main<T: Send + 'static>(
    handle: &tauri::AppHandle,
    work: impl FnOnce(&tauri::AppHandle, Instant) -> T + Send + 'static,
) -> Option<T> {
    let deadline = Instant::now() + MAIN_THREAD_TIMEOUT;
    run_on_main(handle, move |app| work(app, deadline), true)
}

fn run_on_main<T: Send + 'static>(
    handle: &tauri::AppHandle,
    work: impl FnOnce(&tauri::AppHandle) -> T + Send + 'static,
    cancel_on_timeout: bool,
) -> Option<T> {
    let app = handle.clone();
    wait_on_main(
        |job| handle.run_on_main_thread(job).ok(),
        move || work(&app),
        MAIN_THREAD_TIMEOUT,
        cancel_on_timeout,
    )
}

pub(super) fn dispatch_fallback(
    post: impl FnOnce(MainThreadJob) -> Option<()>,
    hide: impl FnOnce() + Send + 'static,
) -> Option<()> {
    // 兜底只有一次。主线程迟到时仍执行，由隐藏动作复核原计时器。
    post(Box::new(hide))
}

pub(super) fn dispatch_issued_toast(
    post: impl FnOnce(MainThreadJob) -> Option<()>,
    show: impl FnOnce() -> Option<AutoFitToastSnapshot> + Send + 'static,
    publish: impl FnOnce(ToastEffects) + Send + 'static,
    effects: ToastEffects,
) -> Result<(), ToastEffects> {
    let on_dispatch_failure = effects.clone();
    post(Box::new(move || {
        // 显示与通知共用一条主线程任务，保持旧轮终态先于最新水位。
        publish(effects_after_issued_show(effects, show()));
    }))
    .ok_or_else(|| effects_after_issued_show(on_dispatch_failure, None))
}

fn effects_after_issued_show(
    mut effects: ToastEffects,
    displayed: Option<AutoFitToastSnapshot>,
) -> ToastEffects {
    // issue 的最后一项是尚待确认显示的签发快照，其余状态与定时副作用照常送达。
    effects.emits.pop();
    effects.emits.extend(displayed);
    effects
}

#[cfg(test)]
mod delayed_toast_dispatch_tests {
    use super::*;
    use crate::runtime::auto_fit_toast::AutoFitToastService;
    use std::sync::{mpsc, Mutex};

    #[test]
    fn toast_height_delayed_fallback_rechecks_timer_watermark_and_blockers() {
        for invalidated in ["none", "new_round", "blocked", "replaced_timer"] {
            let mut service = AutoFitToastService::new("session".into(), 1_000);
            let mut effects = ToastEffects::default();
            let first = service.issue(1, 1, None, 1_000, &mut effects);
            assert!(service.expire_if_due(61_000, &mut effects));
            let timer = effects.fallback.unwrap();
            let service = Arc::new(Mutex::new(service));
            let (hidden, observed) = mpsc::channel();
            let mut queued = None;
            let pending_service = service.clone();
            dispatch_fallback(
                |job| {
                    queued = Some(job);
                    Some(())
                },
                move || {
                    if pending_service
                        .lock()
                        .unwrap()
                        .toast_hide_fallback_due(timer, timer.deadline_ms + 6_000)
                    {
                        hidden.send(()).unwrap();
                    }
                },
            )
            .unwrap();
            match invalidated {
                "new_round" => {
                    service
                        .lock()
                        .unwrap()
                        .issue(2, 1, None, timer.deadline_ms + 1, &mut effects);
                }
                "replaced_timer" => {
                    use super::super::auto_fit_toast_surface::ToastHideBlocker;
                    let mut service = service.lock().unwrap();
                    service.block_toast_surface_hide(&first.toast_id, ToastHideBlocker::Restoring);
                    service.unblock_toast_surface_hide(
                        &first.toast_id,
                        timer.deadline_ms + 1,
                        &mut effects,
                    );
                    let replacement = effects.fallback.unwrap();
                    assert_eq!(replacement.watermark, timer.watermark);
                    assert_ne!(replacement, timer);
                }
                "blocked" => {
                    use super::super::auto_fit_toast_surface::ToastHideBlocker;
                    service
                        .lock()
                        .unwrap()
                        .block_toast_surface_hide(&first.toast_id, ToastHideBlocker::Restoring);
                }
                _ => {}
            }
            queued.unwrap()();
            assert_eq!(
                observed.try_recv().is_ok(),
                invalidated == "none",
                "{invalidated}"
            );
        }
    }

    #[test]
    fn toast_height_already_started_show_publishes_only_when_display_finishes() {
        let mut service = AutoFitToastService::new("session".into(), 1_000);
        let mut effects = ToastEffects::default();
        service.issue(1, 1, None, 1_000, &mut effects);
        let mut issued = ToastEffects::default();
        let current = service.issue(2, 1, None, 2_000, &mut issued);
        let old = issued.emits[0].clone();
        let mut latest = current;
        latest.revision += 1;
        let expected = latest.clone();

        let (started, showing) = mpsc::channel();
        let (finish, continue_show) = mpsc::channel();
        let (published, observed) = mpsc::channel();
        let mut worker = None;
        dispatch_issued_toast(
            |job| {
                worker = Some(std::thread::spawn(job));
                showing.recv().unwrap();
                Some(())
            },
            move || {
                started.send(()).unwrap();
                continue_show.recv().unwrap();
                Some(latest)
            },
            move |effects| published.send(effects.emits).unwrap(),
            issued,
        )
        .unwrap();
        let early = observed.try_recv();
        finish.send(()).unwrap();
        worker.unwrap().join().unwrap();
        assert!(early.is_err(), "显示未完成时提前发快照");
        assert_eq!(observed.try_recv().unwrap(), vec![old, expected]);
        assert!(observed.try_recv().is_err());
    }

    #[test]
    fn toast_height_dispatch_timeout_cancels_report_but_does_not_prevent_next_refresh() {
        use crate::ipc::error::IpcError;
        use crate::ipc::toast_height::{ReportToastSurfaceHeightRequest, ToastHeightResult};

        let mut service = AutoFitToastService::new("session".into(), 1_000);
        let snapshot = service.issue(1, 1, None, 1_000, &mut ToastEffects::default());
        let epoch = "0123456789abcdef0123456789abcdef"
            .to_owned()
            .try_into()
            .unwrap();
        service.surface.height.start_document(epoch);
        service.surface.height.shown();
        let mut request = ReportToastSurfaceHeightRequest {
            session_id: snapshot.session_id,
            surface_epoch: service.surface.height.epoch().unwrap(),
            last_toast_seq: snapshot.toast_seq,
            last_revision: snapshot.revision,
            layout_seq: 1,
            content_height: 68,
        };
        assert!(service.accept_height_report(&request, 1_000).is_ok());
        let (would_write, writes) = mpsc::channel();
        let mut queued = None;
        let error = wait_on_main(
            |job| {
                queued = Some(job);
                Some(())
            },
            move || would_write.send(()).unwrap(),
            Duration::ZERO,
            true,
        )
        .ok_or_else(IpcError::internal)
        .unwrap_err();
        assert_eq!(serde_json::to_value(error).unwrap()["code"], "internal");
        queued.unwrap()();
        assert!(writes.try_recv().is_err());
        assert_eq!(
            service.accept_height_report(&request, 1_000).err(),
            Some(ToastHeightResult::StaleState)
        );

        request.layout_seq += 1;
        assert!(service.accept_height_report(&request, 1_000).is_ok());
        let next = wait_on_main(
            |job| {
                job();
                Some(())
            },
            || "geometry refreshed",
            Duration::ZERO,
            true,
        );
        assert_eq!(next, Some("geometry refreshed"));
    }

    #[test]
    fn toast_height_ordinary_main_timeout_does_not_cancel_queued_show_or_open() {
        let (executed, outcome) = mpsc::channel();
        let mut queued = None;
        let result = wait_on_main(
            |job| {
                queued = Some(job);
                Some(())
            },
            move || executed.send(()).unwrap(),
            Duration::ZERO,
            false,
        );
        assert_eq!(result, None);
        queued.unwrap()();
        assert_eq!(outcome.try_recv(), Ok(()));
    }

    #[test]
    fn toast_height_superseded_show_does_not_publish_an_unseen_round() {
        let mut service = AutoFitToastService::new("session".into(), 1_000);
        let a = service.issue(1, 1, None, 1_000, &mut ToastEffects::default());
        let mut b_effects = ToastEffects::default();
        let b = service.issue(2, 1, None, 2_000, &mut b_effects);
        let mut c_effects = ToastEffects::default();
        let c = service.issue(3, 1, None, 3_000, &mut c_effects);
        let a_terminal = b_effects.emits[0].clone();
        let b_terminal = c_effects.emits[0].clone();
        let mut queued = std::collections::VecDeque::new();
        let (publish, received) = mpsc::channel();

        let first = publish.clone();
        dispatch_issued_toast(
            |job| {
                queued.push_back(job);
                Some(())
            },
            || None,
            move |batch| first.send(batch).unwrap(),
            b_effects,
        )
        .unwrap();
        let latest = c.clone();
        dispatch_issued_toast(
            |job| {
                queued.push_back(job);
                Some(())
            },
            move || Some(latest),
            move |batch| publish.send(batch).unwrap(),
            c_effects,
        )
        .unwrap();
        while let Some(job) = queued.pop_front() {
            job();
        }

        assert_eq!(a_terminal.toast_id, a.toast_id);
        assert_eq!(b_terminal.toast_id, b.toast_id);
        assert_eq!(received.try_recv().unwrap().emits, vec![a_terminal]);
        assert_eq!(received.try_recv().unwrap().emits, vec![b_terminal, c]);
    }

    #[test]
    fn toast_height_show_failure_preserves_terminal_and_other_effects_without_shown() {
        let mut service = AutoFitToastService::new("session".into(), 1_000);
        service.issue(1, 1, None, 1_000, &mut ToastEffects::default());
        let mut issued = ToastEffects::default();
        service.issue(2, 1, None, 2_000, &mut issued);
        issued.fallback = Some(super::super::auto_fit_toast_surface::ToastHideFallback {
            watermark: (1, 2),
            deadline_ms: 70_000,
        });
        issued.confirmed_empty = Some((1, 2));
        let mut expected = issued.clone();
        expected.emits.pop();
        let (publish, received) = mpsc::channel();
        dispatch_issued_toast(
            |job| {
                job();
                Some(())
            },
            || None,
            move |batch| publish.send(batch).unwrap(),
            issued,
        )
        .unwrap();
        assert_eq!(received.try_recv().unwrap(), expected);
    }

    #[test]
    fn toast_height_show_dispatch_rejection_preserves_terminal_and_other_effects_without_shown() {
        let mut service = AutoFitToastService::new("session".into(), 1_000);
        service.issue(1, 1, None, 1_000, &mut ToastEffects::default());
        let mut issued = ToastEffects::default();
        service.issue(2, 1, None, 2_000, &mut issued);
        issued.fallback = Some(super::super::auto_fit_toast_surface::ToastHideFallback {
            watermark: (1, 2),
            deadline_ms: 70_000,
        });
        issued.confirmed_empty = Some((1, 2));
        let mut expected = issued.clone();
        expected.emits.pop();
        let failed = dispatch_issued_toast(
            |_| None,
            || panic!("被拒的投递不可显示"),
            |_| panic!("由调用路径保留终态等副作用"),
            issued,
        )
        .unwrap_err();
        assert_eq!(failed, expected);
    }
}
