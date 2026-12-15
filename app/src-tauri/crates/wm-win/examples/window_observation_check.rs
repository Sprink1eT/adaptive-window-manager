//! 由主管在测量锁下显式运行的隔离观察检查：只创建/观察本进程自建靶窗
//! （钩子 `idProcess` 仅传本进程 PID，操作系统层屏蔽一切外部窗口），
//! 绝不注入任何合成输入（无 SendInput 类调用），不碰任何外部窗口。
//! 链路：启动前已有窗跳过 → 重显跳过 → 新建窗识别 → 销毁重建换代 →
//! 程序性写入归类 → 无标记变化归 Unknown → shutdown 后零事件 → 全部毁窗断言。
#[cfg(windows)]
mod check {
    use std::collections::HashMap;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE,
        SWP_NOZORDER, SW_HIDE, SW_SHOW, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use wm_core::auto_fit_policy::{GeometrySource, WaitInteractionState};
    use wm_win::ensure_per_monitor_v2_aware;
    use wm_win::window_observation::{
        ObservationConfig, ObservationEvent, ObservationSink, ObservationSkipReason,
        ObservedWindow, WindowObservationRuntime,
    };

    /// 事件转发到主检查线程：本示例只在此通道统计脱敏事件种类。
    struct ChannelSink {
        tx: Sender<ObservationEvent>,
    }

    impl ObservationSink for ChannelSink {
        fn on_observation(&self, event: &ObservationEvent) {
            let _ = self.tx.send(event.clone());
        }
    }

    /// 本进程自建靶窗（STATIC 标准窗口类 + NOACTIVATE 不抢焦点，与既有隔离示例一致）。
    struct TestWindow {
        hwnd: HWND,
        x: i32,
        destroyed: bool,
    }

    impl TestWindow {
        fn create(x: i32) -> Self {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!(""),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    x,
                    60,
                    520,
                    360,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("创建隔离靶窗失败");
            Self {
                hwnd,
                x,
                destroyed: false,
            }
        }
        fn destroy(&mut self) {
            if self.destroyed {
                return;
            }
            unsafe { DestroyWindow(self.hwnd) }.expect("销毁隔离靶窗失败");
            self.destroyed = true;
            assert!(
                !unsafe { IsWindow(self.hwnd) }.as_bool(),
                "销毁后自建靶窗句柄必须已失效（零窗口残留）"
            );
        }
        fn set_visible(&self, visible: bool) {
            let cmd = if visible { SW_SHOW } else { SW_HIDE };
            let _ = unsafe { ShowWindow(self.hwnd, cmd) };
        }
        fn move_by(&mut self, dx: i32, dy: i32) {
            self.x += dx;
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    None,
                    self.x,
                    60 + dy,
                    520,
                    360,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .expect("程序性移动隔离靶窗失败");
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            if self.destroyed {
                return;
            }
            let _ = unsafe { DestroyWindow(self.hwnd) };
            self.destroyed = true;
        }
    }
    /// 脱敏事件统计：只记种类码计数，不记任何标识、路径或标题。
    #[derive(Default)]
    struct Summary {
        counts: HashMap<&'static str, usize>,
    }

    impl Summary {
        fn record(&mut self, event: &ObservationEvent) {
            *self.counts.entry(event.kind_code()).or_insert(0) += 1;
        }

        fn count(&self, kind: &str) -> usize {
            self.counts.get(kind).copied().unwrap_or(0)
        }
    }
    fn event_window(event: &ObservationEvent) -> Option<ObservedWindow> {
        match event {
            ObservationEvent::NewWindowAppeared { window, .. }
            | ObservationEvent::ManualMoveSizeEnded { window, .. }
            | ObservationEvent::GeometryChanged { window, .. }
            | ObservationEvent::WindowDestroyed { window } => Some(*window),
            ObservationEvent::Skipped { window, .. } => *window,
        }
    }
    fn wait_for(
        rx: &Receiver<ObservationEvent>,
        summary: &mut Summary,
        timeout: Duration,
        what: &str,
        mut pred: impl FnMut(&ObservationEvent) -> bool,
    ) -> ObservationEvent {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "等待「{what}」超时（判定漏报或竞态边界）"
            );
            match rx.recv_timeout(remaining) {
                Ok(event) => {
                    let hit = pred(&event);
                    summary.record(&event);
                    if hit {
                        return event;
                    }
                }
                Err(error) => panic!("等待「{what}」时通道异常: {error:?}"),
            }
        }
    }

    fn drain_quiet(
        rx: &Receiver<ObservationEvent>,
        summary: &mut Summary,
        quiet: Duration,
    ) -> Vec<ObservationEvent> {
        let mut collected = Vec::new();
        loop {
            match rx.recv_timeout(quiet) {
                Ok(event) => {
                    summary.record(&event);
                    collected.push(event);
                }
                Err(_) => return collected,
            }
        }
    }

    fn assert_no_new(events: &[ObservationEvent], context: &str) {
        for event in events {
            assert!(
                !matches!(event, ObservationEvent::NewWindowAppeared { .. }),
                "{context} 不得报告新窗，实际事件: kind={}",
                event.kind_code()
            );
        }
    }

    fn is_reshow_skip(event: &ObservationEvent) -> bool {
        matches!(
            event,
            ObservationEvent::Skipped {
                reason: ObservationSkipReason::ReshownExistingWindow
                    | ObservationSkipReason::DuplicateEvent
                    | ObservationSkipReason::ExistingAtStartup,
                ..
            }
        )
    }

    pub(super) fn run() {
        assert_eq!(ensure_per_monitor_v2_aware(), 0, "隔离工具设置 PMv2 失败");
        println!("隔离窗口观察检查：仅本进程自建靶窗（idProcess=本进程），不触碰任何外部窗口。");
        println!(
            "提示：运行期间请勿操作键盘/鼠标（含移动鼠标），否则等待期交互判定会如实计为已发生。"
        );
        let mut summary = Summary::default();
        let (tx, rx) = channel::<ObservationEvent>();
        let sink = Arc::new(ChannelSink { tx });
        let mut preexisting = TestWindow::create(40);
        let config = ObservationConfig::for_process(std::process::id());
        let mut runtime =
            WindowObservationRuntime::new(config, sink).expect("观察运行时应启动（钩子装载）");

        // 场景 1：启动前已有窗不报告为新窗（种子基线）。
        let seeded = drain_quiet(&rx, &mut summary, Duration::from_millis(700));
        assert_no_new(&seeded, "启动种子基线后");
        println!("场景「启动前已有窗跳过」：通过");

        // 场景 2：已有窗隐藏后重显仍跳过，不追溯适配。
        preexisting.set_visible(false);
        std::thread::sleep(Duration::from_millis(200));
        preexisting.set_visible(true);
        let _ = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "已有窗重显跳过",
            is_reshow_skip,
        );
        assert_no_new(
            &drain_quiet(&rx, &mut summary, Duration::from_millis(500)),
            "已有窗重显后",
        );
        println!("场景「已有窗重显跳过」：通过");

        // 场景 3：新建靶窗必须被识别为刚出现的新窗。
        let mut target1 = TestWindow::create(620);
        let appeared = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "新建靶窗出现",
            |e| matches!(e, ObservationEvent::NewWindowAppeared { .. }),
        );
        let instance1 = event_window(&appeared).expect("新窗事件应带实例引用");
        println!("场景「新建靶窗识别」：通过");

        // 场景 4：新窗隐藏重显与重复 SHOW 不得二次报告为新窗。
        target1.set_visible(false);
        std::thread::sleep(Duration::from_millis(200));
        target1.set_visible(true);
        let _ = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "新窗重显跳过",
            is_reshow_skip,
        );
        assert_no_new(
            &drain_quiet(&rx, &mut summary, Duration::from_millis(500)),
            "新窗重显后",
        );
        println!("场景「重复/重显不二次报告」：通过");

        // 场景 5：销毁旧靶窗后同槽新建必须带新代次报告。
        target1.destroy();
        let _ = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "旧靶窗销毁",
            |e| matches!(e, ObservationEvent::WindowDestroyed { window } if *window == instance1),
        );
        let mut target2 = TestWindow::create(1200);
        let appeared2 = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "重建靶窗出现",
            |e| matches!(e, ObservationEvent::NewWindowAppeared { .. }),
        );
        let instance2 = event_window(&appeared2).expect("重建新窗应带实例引用");
        assert_ne!(
            instance2, instance1,
            "销毁重建实例必须可区分（窗口序列号或代次变化）"
        );
        println!("场景「销毁重建识别为新实例」：通过");

        // 场景 6：发现后未操作键鼠（未触碰键鼠前提下），等待期交互应为无交互。
        let wait_state = runtime
            .wait_interaction_state(&instance2)
            .expect("等待期交互查询应应答");
        assert_eq!(wait_state, WaitInteractionState::NoInteraction);
        println!("场景「等待期无交互判定」：通过");

        // 场景 7：先登记自写保护再程序性 SetWindowPos → 归类 Programmatic，非手动。
        assert!(
            runtime
                .mark_programmatic_write(&instance2)
                .expect("自写保护登记应应答"),
            "应找到 instance2 并登记保护窗"
        );
        target2.move_by(90, 40);
        let _ = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "程序性写入归类",
            |e| {
                matches!(
                    e,
                    ObservationEvent::GeometryChanged {
                        source: GeometrySource::Programmatic,
                        ..
                    }
                )
            },
        );
        assert_no_new(
            &drain_quiet(&rx, &mut summary, Duration::from_millis(600)),
            "程序性写入后",
        );
        println!("场景「程序性写入与手动完成区分」：通过");

        // 场景 8：保护窗过期后同类 SetWindowPos 无手动周期佐证 → Unknown 失败关闭。
        std::thread::sleep(Duration::from_millis(1_700));
        target2.move_by(70, 30);
        let _ = wait_for(
            &rx,
            &mut summary,
            Duration::from_secs(8),
            "无佐证变化归 Unknown",
            |e| {
                matches!(
                    e,
                    ObservationEvent::GeometryChanged {
                        source: GeometrySource::Unknown,
                        ..
                    }
                )
            },
        );
        assert_eq!(
            summary.count("manual_move_size_ended"),
            0,
            "程序性路径绝不能冒充手动完成"
        );
        println!("场景「无法区分时归 Unknown 跳过」：通过");

        // 边界记录：真实手动拖动周期结束需真实指针拖动（输入注入被本示例明令禁止），
        // 该路径由 Fake 单测完整覆盖（MOVESIZESTART→LOCATIONCHANGE→MOVESIZEEND），
        // 真机拖动复验列为本示例未验项，不得以本示例通过冒充拖动路径已验。
        println!(
            "边界「手动拖动周期结束」：未验（禁注入输入；Fake 单测已覆盖，待真机手动拖动补验）"
        );

        // 场景 9：shutdown 幂等且零残留——此后新建靶窗零事件（监听与线程均已收尾）。
        runtime.shutdown().expect("首次 shutdown 应应答");
        assert!(runtime.is_shutdown());
        runtime.shutdown().expect("重复 shutdown 应为空操作");
        assert!(runtime.is_shutdown());
        let mut target3 = TestWindow::create(40);
        let after = drain_quiet(&rx, &mut summary, Duration::from_millis(800));
        assert!(
            after.is_empty(),
            "shutdown 后不得再有任何观察事件，实际 {} 条",
            after.len()
        );
        println!("场景「shutdown 后零监听/零线程」：通过");

        // 清理：全部自建靶窗在本进程内销毁并断言句柄失效。
        target3.destroy();
        target2.destroy();
        preexisting.destroy();
        println!("资源清理：通过（3 个存活靶窗句柄全部销毁，另 1 个已在此前销毁）");

        for kind in [
            "new_window_appeared",
            "manual_move_size_ended",
            "geometry_changed",
            "window_destroyed",
            "skipped",
        ] {
            println!("统计 kind={kind} count={}", summary.count(kind));
        }
        println!(
            "竞态边界：种子先行关闭基线竞态；瞬间销毁可能漏报；无 MOVESIZESTART 佐证一律 Unknown。"
        );
        println!("窗口观察隔离检查：全部通过");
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
