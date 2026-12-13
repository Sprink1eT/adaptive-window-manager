//! 由主管显式运行的隔离窗口写入检查：只动本进程自建窗口，绝不碰他人窗口。

#[cfg(windows)]
mod check {
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindow, IsWindowVisible, ShowWindow, SW_HIDE,
        SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use wm_core::frame_geometry::Rect;
    use wm_core::window_write::{rect_delta, SkipReason};
    use wm_win::ensure_per_monitor_v2_aware;
    use wm_win::window_snapshot::{read_window_snapshot, WindowFrame, WindowSnapshot, WindowState};
    use wm_win::window_write::{
        write_window_rect, WindowWriteLogEntry, WindowWriteLogger, WriteOutcome, WriteRejectReason,
    };

    struct TestWindow(Option<HWND>);

    impl TestWindow {
        fn create(x: i32) -> Self {
            // 用带边框的标准窗口类，既能最大化也能最小化；样式含 NOACTIVATE 不抢焦点。
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!(""),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    x,
                    60,
                    640,
                    420,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("创建隔离窗口失败");
            Self(Some(hwnd))
        }

        fn hwnd(&self) -> HWND {
            self.0.expect("隔离窗口已经销毁")
        }

        fn close(&mut self) {
            unsafe { DestroyWindow(self.hwnd()) }.expect("销毁隔离窗口失败");
            self.0 = None;
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            if let Some(hwnd) = self.0 {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
    }

    /// 把每次写入的日志条目直接打到控制台，验证注入接口真的被调用。
    struct PrintLogger;

    impl WindowWriteLogger for PrintLogger {
        fn record_window_write(&self, entry: &WindowWriteLogEntry) {
            println!(
                "  日志 log_id={:#018x} target={:?} actual={:?} outcome={:?}({})",
                entry.window_log_id,
                entry.target,
                entry.actual,
                entry.outcome,
                entry.outcome.reason_code()
            );
        }
    }

    fn snapshot(hwnd: HWND) -> WindowSnapshot {
        read_window_snapshot(hwnd).expect("读取隔离窗口失败")
    }

    fn visible_of(snapshot: &WindowSnapshot) -> Rect {
        match snapshot.frame {
            WindowFrame::Current(frame) => frame.visible,
            WindowFrame::Minimized { .. } => panic!("预期当前可见边框"),
        }
    }

    fn report(name: &str, target: Rect, outcome: &WriteOutcome) {
        let delta = outcome.actual().map(|actual| rect_delta(actual, target));
        println!(
            "场景「{name}」目标={target:?} 回读={:?} 差值={delta:?} 判定={outcome:?}",
            outcome.actual()
        );
    }

    fn shifted(visible: Rect, dx: i32, dy: i32, dw: i32, dh: i32) -> Rect {
        Rect {
            x: visible.x + dx,
            y: visible.y + dy,
            width: visible.width + dw,
            height: visible.height + dh,
        }
    }

    fn scene_normal(logger: &dyn WindowWriteLogger) -> HWND {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = snapshot(hwnd);
        let target = shifted(visible_of(&before), 40, 30, 120, 80);
        let outcome = write_window_rect(hwnd, &before.identity, target, logger);
        report("正常移动和缩放", target, &outcome);
        assert!(
            matches!(outcome, WriteOutcome::Succeeded { .. }),
            "正常写入应成功: {outcome:?}"
        );
        println!("场景「正常移动和缩放」：通过");
        hwnd
    }

    fn scene_maximized(logger: &dyn WindowWriteLogger) -> HWND {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        };
        let before = snapshot(hwnd);
        assert_eq!(before.state, WindowState::Maximized);
        let target = shifted(visible_of(&before), 120, 90, -900, -650);
        let outcome = write_window_rect(hwnd, &before.identity, target, logger);
        report("最大化后设置", target, &outcome);
        assert!(
            matches!(outcome, WriteOutcome::Succeeded { .. }),
            "最大化还原后写入应成功: {outcome:?}"
        );
        assert_eq!(snapshot(hwnd).state, WindowState::Normal);
        println!("场景「最大化后设置」：通过");
        hwnd
    }

    fn scene_minimized(logger: &dyn WindowWriteLogger) -> HWND {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWMINIMIZED);
        };
        let before = snapshot(hwnd);
        assert_eq!(before.state, WindowState::Minimized);
        let target = Rect {
            x: 140,
            y: 100,
            width: 880,
            height: 560,
        };
        let outcome = write_window_rect(hwnd, &before.identity, target, logger);
        report("最小化后设置", target, &outcome);
        assert!(
            matches!(outcome, WriteOutcome::Succeeded { .. }),
            "最小化还原后写入应成功: {outcome:?}"
        );
        assert_eq!(snapshot(hwnd).state, WindowState::Normal);
        println!("场景「最小化后设置」：通过");
        hwnd
    }

    fn scene_below_minimum(logger: &dyn WindowWriteLogger) -> HWND {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = snapshot(hwnd);
        let visible = visible_of(&before);
        let target = Rect {
            x: visible.x,
            y: visible.y,
            width: 8,
            height: 8,
        };
        let outcome = write_window_rect(hwnd, &before.identity, target, logger);
        report("小于最小尺寸被夹住", target, &outcome);
        assert!(
            matches!(outcome, WriteOutcome::Partial { .. }),
            "极小目标应被夹住为部分生效: {outcome:?}"
        );
        println!("场景「小于最小尺寸被夹住」：通过");
        hwnd
    }

    fn scene_hidden(logger: &dyn WindowWriteLogger) -> HWND {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        };
        let before = snapshot(hwnd);
        let target = shifted(visible_of(&before), 30, 20, 60, 40);
        let outcome = write_window_rect(hwnd, &before.identity, target, logger);
        report("隐藏窗口写入", target, &outcome);
        assert_eq!(
            outcome,
            WriteOutcome::Skipped {
                reason: SkipReason::Hidden,
                actual: Some(visible_of(&before))
            }
        );
        assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
        println!("场景「隐藏窗口写入」：通过");
        hwnd
    }

    fn scene_closed(logger: &dyn WindowWriteLogger) -> HWND {
        let mut win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = snapshot(hwnd);
        let target = shifted(visible_of(&before), 40, 30, 120, 80);
        win.close();
        let outcome = write_window_rect(hwnd, &before.identity, target, logger);
        report("窗口关闭后写入", target, &outcome);
        assert_eq!(
            outcome,
            WriteOutcome::Rejected {
                reason: WriteRejectReason::WindowGone
            }
        );
        println!("场景「窗口关闭后写入」：通过");
        hwnd
    }

    fn scene_identity_mismatch(logger: &dyn WindowWriteLogger) -> (HWND, HWND) {
        let first = TestWindow::create(60);
        let second = TestWindow::create(760);
        let (first_hwnd, second_hwnd) = (first.hwnd(), second.hwnd());
        let first_before = snapshot(first_hwnd);
        let second_before = snapshot(second_hwnd);
        let target = shifted(visible_of(&first_before), 40, 30, 120, 80);
        let outcome = write_window_rect(first_hwnd, &second_before.identity, target, logger);
        report("身份令牌不匹配", target, &outcome);
        assert_eq!(
            outcome,
            WriteOutcome::Rejected {
                reason: WriteRejectReason::IdentityMismatch
            }
        );
        assert_eq!(
            visible_of(&snapshot(first_hwnd)),
            visible_of(&first_before),
            "身份不符时窗口矩形不应被改动"
        );
        println!("场景「身份令牌不匹配」：通过");
        (first_hwnd, second_hwnd)
    }

    pub(super) fn run() {
        assert_eq!(ensure_per_monitor_v2_aware(), 0, "隔离工具设置 PMv2 失败");
        let logger = PrintLogger;
        let mut created = vec![
            scene_normal(&logger),
            scene_maximized(&logger),
            scene_minimized(&logger),
            scene_below_minimum(&logger),
            scene_hidden(&logger),
            scene_closed(&logger),
        ];
        let (first, second) = scene_identity_mismatch(&logger);
        created.extend([first, second]);
        for hwnd in &created {
            assert!(
                !unsafe { IsWindow(*hwnd) }.as_bool(),
                "场景结束后自建窗口应已销毁"
            );
        }
        println!(
            "资源清理：通过（{} 个自建窗口全部销毁，无残留）",
            created.len()
        );
        println!("窗口写入隔离检查：全部通过");
    }
}

#[cfg(windows)]
fn main() {
    check::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(1);
}
