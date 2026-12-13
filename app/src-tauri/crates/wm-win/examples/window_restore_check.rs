//! 由主管显式运行的隔离撤销恢复检查：只动本进程自建窗口，绝不碰他人窗口。
//!
//! 执行者只编译、不运行（任务 83b 红线）。本示例不枚举窗口、不查前台窗、
//! 不出现真实微信或管理员窗；所有 HWND 都来自刚创建的隔离窗口，
//! 退出前全部销毁并断言 `IsWindow == false`。

#[cfg(windows)]
mod check {
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindow, ShowWindow, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED,
        WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use wm_core::frame_geometry::Rect;
    use wm_core::undo_history::UndoHistory;
    use wm_core::window_write::{classify_readback, demo_fit_target_rect, ReadbackVerdict};
    use wm_win::ensure_per_monitor_v2_aware;
    use wm_win::monitor::window_work_area;
    use wm_win::process_privacy::{
        evaluate_privacy_check, query_window_process_name, PrivacyCheckVerdict, ProcessNameQuery,
    };
    use wm_win::window_restore::{
        restore_window_snapshot, RestoreFailureReason, RestoreOutcome, WindowRestoreLogEntry,
        WindowRestoreLogger,
    };
    use wm_win::window_snapshot::{read_window_snapshot, WindowFrame, WindowSnapshot, WindowState};
    use wm_win::window_write::{
        write_window_rect, WindowWriteLogEntry, WindowWriteLogger, WriteOutcome,
    };

    struct TestWindow {
        /// 句柄数值，窗口销毁后也保留，供结束时统一核查 `IsWindow == false`。
        raw: HWND,
        live: Option<HWND>,
    }

    impl TestWindow {
        fn create(x: i32) -> Self {
            // 带边框的标准窗口类，既能最大化也能最小化；样式含 NOACTIVATE 不抢焦点。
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
            Self {
                raw: hwnd,
                live: Some(hwnd),
            }
        }

        fn hwnd(&self) -> HWND {
            self.live.expect("隔离窗口已经销毁")
        }

        fn close(&mut self) {
            unsafe { DestroyWindow(self.hwnd()) }.expect("销毁隔离窗口失败");
            self.live = None;
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            if let Some(hwnd) = self.live {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
    }

    struct PrintWriteLogger;

    impl WindowWriteLogger for PrintWriteLogger {
        fn record_window_write(&self, entry: &WindowWriteLogEntry) {
            println!(
                "  写入日志 log_id={:#018x} target={:?} actual={:?} kind={} code={}",
                entry.window_log_id,
                entry.target,
                entry.actual,
                entry.outcome.outcome_kind(),
                entry.outcome.reason_code()
            );
        }
    }

    struct PrintRestoreLogger;

    impl WindowRestoreLogger for PrintRestoreLogger {
        fn record_window_restore(&self, entry: &WindowRestoreLogEntry) {
            println!(
                "  恢复日志 log_id={:#018x} target_state={:?} target_visible={:?} outcome={:?} code={}",
                entry.window_log_id,
                entry.target_state,
                entry.target_visible,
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

    /// 居中 75% 目标：先查所在显示器工作区，再用纯函数算。
    fn fit_target(hwnd: HWND, snapshot: &WindowSnapshot) -> Rect {
        let work_area = window_work_area(hwnd, &snapshot.identity).expect("查工作区失败");
        println!("  工作区 work_area={work_area:?}");
        demo_fit_target_rect(work_area).expect("居中 75% 目标应合法")
    }

    /// 驱动一次 76 撤销：undo → restore → 按结果 confirm，成功才算通过。
    fn undo_once(
        history: &mut UndoHistory<wm_win::window_snapshot::WindowIdentity, WindowSnapshot>,
        hwnd: HWND,
        write_logger: &dyn WindowWriteLogger,
        restore_logger: &dyn WindowRestoreLogger,
    ) -> RestoreOutcome {
        history.undo().expect("开始撤销");
        let (token, _key, pending) = history.next_item().expect("取下一项");
        let pending = *pending;
        let outcome = restore_window_snapshot(hwnd, &pending, write_logger, restore_logger);
        history
            .confirm(&token, outcome.is_succeeded())
            .expect("确认恢复结果");
        outcome
    }

    fn scene_normal(
        write_logger: &dyn WindowWriteLogger,
        restore_logger: &dyn WindowRestoreLogger,
    ) -> TestWindow {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = snapshot(hwnd);
        assert_eq!(before.state, WindowState::Normal);
        let target = fit_target(hwnd, &before);

        let mut history = UndoHistory::default();
        let token = history.begin().expect("开始待决组");
        history
            .record(&token, before.identity, before)
            .expect("记录原快照");
        let first = write_window_rect(hwnd, &before.identity, target, write_logger);
        println!("场景「普通窗写入居中75%」判定={first:?}");
        assert!(
            matches!(first, WriteOutcome::Succeeded { changed: true, .. }),
            "首次写入应真改动: {first:?}"
        );
        assert!(first.counts_as_affected());
        let affected = if first.counts_as_affected() {
            vec![before.identity]
        } else {
            Vec::new()
        };
        history.commit(&token, &affected).expect("提交受影响子集");

        // 二次同目标写：普通态已在容差内，必须 changed=false 且不入栈。
        let second = write_window_rect(hwnd, &before.identity, target, write_logger);
        println!("场景「二次同目标写入」判定={second:?}");
        assert!(
            matches!(second, WriteOutcome::Succeeded { changed: false, .. }),
            "二次写入应无操作成功: {second:?}"
        );
        assert!(!second.counts_as_affected());
        assert_eq!(second.outcome_kind(), "unchanged");

        let outcome = undo_once(&mut history, hwnd, write_logger, restore_logger);
        assert!(
            matches!(
                outcome,
                RestoreOutcome::Succeeded {
                    actual_state: WindowState::Normal,
                    ..
                }
            ),
            "撤销应恢复普通态: {outcome:?}"
        );
        let after = snapshot(hwnd);
        assert_eq!(
            classify_readback(visible_of(&before), visible_of(&after)),
            ReadbackVerdict::WithinTolerance,
            "撤销后应回到原矩形（容差内）"
        );
        println!("场景「普通窗撤销回原矩形」：通过");
        win
    }

    fn scene_state_undo(
        state: WindowState,
        write_logger: &dyn WindowWriteLogger,
        restore_logger: &dyn WindowRestoreLogger,
    ) -> TestWindow {
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let show_cmd = match state {
            WindowState::Maximized => SW_SHOWMAXIMIZED,
            WindowState::Minimized => SW_SHOWMINIMIZED,
            WindowState::Normal => panic!("本场景只接受最大化/最小化"),
        };
        unsafe {
            let _ = ShowWindow(hwnd, show_cmd);
        }
        let before = snapshot(hwnd);
        assert_eq!(before.state, state);
        let target = fit_target(hwnd, &before);
        let mut history = UndoHistory::default();
        let token = history.begin().expect("开始待决组");
        history
            .record(&token, before.identity, before)
            .expect("记录原快照");
        let outcome = write_window_rect(hwnd, &before.identity, target, write_logger);
        println!("场景「{state:?}窗写入」判定={outcome:?}");
        assert!(
            matches!(outcome, WriteOutcome::Succeeded { changed: true, .. }),
            "写入应真改动: {outcome:?}"
        );
        let affected = if outcome.counts_as_affected() {
            vec![before.identity]
        } else {
            Vec::new()
        };
        history.commit(&token, &affected).expect("提交受影响子集");
        let restored = undo_once(&mut history, hwnd, write_logger, restore_logger);
        assert!(
            matches!(restored, RestoreOutcome::Succeeded { actual_state, .. } if actual_state == state),
            "撤销应恢复原状态: {restored:?}"
        );
        let after = snapshot(hwnd);
        assert_eq!(after.state, state);
        assert_eq!(
            after.placement.normal_rect, before.placement.normal_rect,
            "rcNormalPosition 必须恢复一致"
        );
        println!("场景「{state:?}撤销回原状态」：通过");
        win
    }
    fn scene_destroyed(
        write_logger: &dyn WindowWriteLogger,
        restore_logger: &dyn WindowRestoreLogger,
    ) -> TestWindow {
        let mut win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = snapshot(hwnd);
        win.close();
        assert!(!unsafe { IsWindow(hwnd) }.as_bool());
        let outcome = restore_window_snapshot(hwnd, &before, write_logger, restore_logger);
        println!("场景「销毁后撤销」判定={outcome:?}");
        assert_eq!(
            outcome,
            RestoreOutcome::Failed {
                reason: RestoreFailureReason::WindowGone
            }
        );
        println!("场景「销毁后撤销返 WindowGone」：通过");
        win
    }

    fn scene_identity_mismatch(
        write_logger: &dyn WindowWriteLogger,
        restore_logger: &dyn WindowRestoreLogger,
    ) -> (TestWindow, TestWindow) {
        let first = TestWindow::create(60);
        let second = TestWindow::create(760);
        let (first_hwnd, second_hwnd) = (first.hwnd(), second.hwnd());
        let first_before = snapshot(first_hwnd);
        let second_before = snapshot(second_hwnd);
        let visible_before = visible_of(&first_before);
        let outcome =
            restore_window_snapshot(first_hwnd, &second_before, write_logger, restore_logger);
        println!("场景「异窗令牌撤销」判定={outcome:?}");
        assert_eq!(
            outcome,
            RestoreOutcome::Failed {
                reason: RestoreFailureReason::IdentityMismatch
            }
        );
        assert_eq!(
            visible_of(&snapshot(first_hwnd)),
            visible_before,
            "身份不符时原窗矩形不应被改动"
        );
        println!("场景「异窗令牌撤销返 IdentityMismatch」：通过");
        (first, second)
    }

    fn scene_privacy_simulation() -> TestWindow {
        // 把本示例自身进程的 basename 加入隔离名单，模拟隐私应用跳过；
        // 只用到刚剥好的 basename，完整路径从不出现在这条链上。
        let win = TestWindow::create(60);
        let hwnd = win.hwnd();
        let before = snapshot(hwnd);
        let query = query_window_process_name(hwnd, &before.identity);
        let ProcessNameQuery::Resolved { executable_name } = &query else {
            panic!("自建窗口进程名应可查: {query:?}");
        };
        println!("  自建进程 basename={executable_name}");
        assert_eq!(
            evaluate_privacy_check(&query, std::slice::from_ref(executable_name)),
            PrivacyCheckVerdict::SkippedPrivacyApp
        );
        assert_eq!(
            evaluate_privacy_check(&query, &[]),
            PrivacyCheckVerdict::Allowed,
            "空名单时本进程不应被误判隐私（除非恰好叫微信）"
        );
        println!("场景「隔离隐私名单模拟」：通过");
        win
    }

    pub(super) fn run() {
        assert_eq!(ensure_per_monitor_v2_aware(), 0, "隔离工具设置 PMv2 失败");
        // 最大化/最小化与还原可能短暂获得焦点，运行期间请勿键入。
        println!("提示：运行期间请勿键入，个别自建窗口场景可能短暂获得焦点。");
        let write_logger = PrintWriteLogger;
        let restore_logger = PrintRestoreLogger;
        let mut created: Vec<TestWindow> = Vec::new();
        let mut handles: Vec<HWND> = Vec::new();
        for win in [
            scene_normal(&write_logger, &restore_logger),
            scene_state_undo(WindowState::Maximized, &write_logger, &restore_logger),
            scene_state_undo(WindowState::Minimized, &write_logger, &restore_logger),
            scene_destroyed(&write_logger, &restore_logger),
        ] {
            handles.push(win.raw);
            created.push(win);
        }
        let (first, second) = scene_identity_mismatch(&write_logger, &restore_logger);
        handles.push(first.hwnd());
        handles.push(second.hwnd());
        created.push(first);
        created.push(second);
        let privacy_win = scene_privacy_simulation();
        handles.push(privacy_win.hwnd());
        created.push(privacy_win);

        // 全部自建窗口先销毁，再断言每个句柄值都已不存在（复用值的所有者
        // 窗口也一并在此列表内，关完后才核查，不会误报复用中的新窗）。
        for win in &mut created {
            if let Some(hwnd) = win.live {
                win.close();
                assert!(!unsafe { IsWindow(hwnd) }.as_bool(), "自建窗口应已销毁");
            }
        }
        for hwnd in &handles {
            assert!(
                !unsafe { IsWindow(*hwnd) }.as_bool(),
                "结束时全部自建窗口句柄应已销毁"
            );
        }
        println!(
            "资源清理：通过（{} 个自建窗口句柄全部销毁，无残留）",
            handles.len()
        );
        println!("窗口恢复隔离检查：全部通过");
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
