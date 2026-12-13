//! 由主管显式运行的隔离提权检查：只查本进程与自建窗口，绝不枚举或碰他人窗口。
//!
//! 本示例严禁调用任何获取外部 HWND 的 API（枚举、按名查找、前台窗口等）；
//! 所有 HWND 都来自本进程刚创建的隔离窗口，退出前全部销毁。
//! 执行者只编译、不运行（任务 82 红线）。

#[cfg(windows)]
mod check {
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindow, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use wm_core::frame_geometry::Rect;
    use wm_win::elevation::{
        check_identity_elevation, check_window_elevation, self_process_privilege, ElevationCheck,
    };
    use wm_win::ensure_per_monitor_v2_aware;
    use wm_win::window_snapshot::{read_window_snapshot, SnapshotError, WindowFrame};
    use wm_win::window_write::{
        write_window_rect, WindowWriteLogEntry, WindowWriteLogger, WriteOutcome,
    };

    struct TestWindow(Option<HWND>);

    impl TestWindow {
        fn create(x: i32) -> Self {
            // 带边框的标准窗口类，样式含 NOACTIVATE 不抢焦点。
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

    /// 写入日志直接打到控制台，验证注入接口真的被调用；只打混淆标识。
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

    fn visible_of(hwnd: HWND) -> Rect {
        match read_window_snapshot(hwnd).expect("读取隔离窗口失败").frame {
            WindowFrame::Current(frame) => frame.visible,
            WindowFrame::Minimized { .. } => panic!("预期当前可见边框"),
        }
    }

    pub(super) fn run() {
        assert_eq!(ensure_per_monitor_v2_aware(), 0, "隔离工具设置 PMv2 失败");
        println!("提示：运行期间请勿键入，个别自建窗口场景可能短暂获得焦点。");

        // 本进程权限：只打印级别名、RID 与 UIAccess，不打印 PID。
        let privilege = self_process_privilege().expect("读取本进程权限失败");
        println!(
            "本进程完整性级别：{}（RID={:#06x}）ui_access={}",
            privilege.integrity.tier_name(),
            privilege.integrity.raw(),
            privilege.ui_access
        );

        let mut win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = read_window_snapshot(hwnd).expect("读取隔离窗口失败");

        // 按窗口与按已核实身份两种入口，都应判本进程自建窗口为可写。
        let by_window = check_window_elevation(hwnd);
        println!("自建窗口 check_window_elevation：{by_window:?}");
        assert_eq!(by_window, ElevationCheck::Writable);

        let by_identity =
            check_identity_elevation(hwnd, &before.identity).expect("按身份复核自建窗口失败");
        println!("自建窗口 check_identity_elevation：{by_identity:?}");
        assert_eq!(by_identity, ElevationCheck::Writable);
        println!("场景「自建窗口提权检查」：通过");

        // 接入 82 后的写入路径应能正常移动自建窗口。
        let visible = visible_of(hwnd);
        let target = Rect {
            x: visible.x + 40,
            y: visible.y + 30,
            width: visible.width + 120,
            height: visible.height + 80,
        };
        let logger = PrintLogger;
        let outcome = write_window_rect(hwnd, &before.identity, target, &logger);
        println!(
            "场景「自建窗口按目标写入」目标={target:?} 回读={:?} 判定={outcome:?}",
            outcome.actual()
        );
        assert!(
            matches!(outcome, WriteOutcome::Succeeded { .. }),
            "自建窗口写入应成功: {outcome:?}"
        );
        println!("场景「自建窗口按目标写入」：通过");

        // 销毁后复核必须归已消失，绝不能误报成提权窗口；随后确认零残留。
        win.close();
        assert!(!unsafe { IsWindow(hwnd) }.as_bool(), "自建窗口应已销毁");

        let gone_by_window = check_window_elevation(hwnd);
        println!("已销毁窗口 check_window_elevation：{gone_by_window:?}");
        assert_eq!(gone_by_window, ElevationCheck::ProcessGone);

        let gone_by_identity = check_identity_elevation(hwnd, &before.identity);
        println!("已销毁窗口 check_identity_elevation：{gone_by_identity:?}");
        assert_eq!(gone_by_identity, Err(SnapshotError::WindowGone));

        println!("资源清理：通过（自建窗口已销毁，无残留）");
        println!("提权隔离检查：全部通过");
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
