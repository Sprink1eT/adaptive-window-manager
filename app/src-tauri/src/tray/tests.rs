//! 托盘纯逻辑单测：暂停图标派生与退出收敛驱动包装。
//!
//! 图标派生只测像素数组（不碰真实窗口图标），退出收敛注入假钩子
//! 断言「只触发一次、退出码不被篡改」，全部脱离 Tauri 主线程运行。

use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::image::Image;
use wm_core::tray::{ExitDecision, ExitTrigger};

use super::icon::{derive_paused_rgba, TrayIcons};
use super::menu_plan::{tray_menu_plan, TrayMenuPlanItem};
use super::{
    tray_dispatch_for_id, tray_tooltip, TrayDispatch, MENU_ID_AUTO_FIT, MENU_ID_FIRST_PLACEMENT,
};

/// 记录退出码与日志行的假钩子组合（收敛门测试专用替身）。
struct GateProbe {
    exits: Arc<Mutex<Vec<i32>>>,
    logs: Arc<Mutex<Vec<String>>>,
}

impl GateProbe {
    fn new() -> Self {
        Self {
            exits: Arc::new(Mutex::new(Vec::new())),
            logs: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn gate(&self) -> super::ExitGate {
        let exits = self.exits.clone();
        let logs = self.logs.clone();
        super::ExitGate::with_hooks(
            || {},
            move |code, _, line, _| {
                logs.lock().unwrap().push(line);
                exits.lock().unwrap().push(code);
            },
        )
    }
}

#[test]
fn paused_icon_preserves_alpha_and_pure_white() {
    let rgba = [
        0xFF, 0xFF, 0xFF, 0xFF, // 纯白高光
        0x6D, 0x6B, 0xF5, 0x80, // 靛蓝像素（半透明）
        0x10, 0x20, 0x30, 0x00, // 全透明像素
    ];
    let paused = derive_paused_rgba(&rgba);
    assert_eq!(&paused[0..4], [0xFF, 0xFF, 0xFF, 0xFF], "纯白必须保留");
    assert_eq!(paused[7], 0x80, "alpha 必须逐像素保留");
    assert_eq!(&paused[8..12], &rgba[8..12], "透明像素原样保留");
}

#[test]
fn paused_icon_maps_indigo_plate_to_cold_gray_endpoints() {
    // 设计文档第 4 节端点：上端与下端应精确映射到冷灰两端。
    let top = derive_paused_rgba(&[0x6D, 0x6B, 0xF5, 0xFF]);
    let bottom = derive_paused_rgba(&[0x3F, 0x37, 0xC9, 0xFF]);
    assert_eq!(&top[0..3], [0xA3, 0xA8, 0xB4], "靛蓝上端 -> 冷灰上端");
    assert_eq!(&bottom[0..3], [0x5F, 0x65, 0x73], "靛蓝下端 -> 冷灰下端");
    assert_ne!(&top[0..3], &[0x6D, 0x6B, 0xF5], "暂停态必须与活跃态可区分");
    // 中间蓝通道应落在冷灰区间内（R<G<B 的冷灰序），且比两端都居中。
    let middle = derive_paused_rgba(&[0x56, 0x51, 0xDF, 0xFF]);
    assert!(
        middle[0] < middle[1] && middle[1] < middle[2],
        "冷灰应保持 R<G<B: {middle:?}"
    );
    assert!(middle[0] < top[0] && middle[0] > bottom[0], "中间色应居中");
}

#[test]
fn paused_icon_maps_window_layers_to_design_grays() {
    // 设计文档第 4 节：窗口=白色向底板下端混合，暂停态保持同比例混合灰底。
    let middle = derive_paused_rgba(&[0xBA, 0xB7, 0xEC, 0xFF]);
    let back = derive_paused_rgba(&[0x88, 0x83, 0xDE, 0xFF]);
    let dot = derive_paused_rgba(&[0xDC, 0xDB, 0xF5, 0xFF]);
    assert_eq!(&middle[0..3], [0xC5, 0xC8, 0xCD], "窗口中层 -> #C5C8CD");
    assert_eq!(&back[0..3], [0x9C, 0xA0, 0xA8], "窗口后层 -> #9CA0A8");
    assert_eq!(&dot[0..3], [0xE2, 0xE3, 0xE6], "圆点中层 -> #E2E3E6");
    // 三层灰阶必须由亮到暗可区分，且都比底板上端灰更亮（层级不倒置）。
    assert!(middle[0] > back[0], "中层须亮于后层");
    assert!(back[0] >= 0xA3 - 8, "后层约与底板上端同亮（设计表口径）");
}

#[test]
fn paused_icon_tolerates_abnormal_length() {
    assert!(derive_paused_rgba(&[]).is_empty());
    // 不足一个像素的尾巴原样带过，不 panic、长度不变。
    let short = [0x6D, 0x6B, 0xF5];
    assert_eq!(derive_paused_rgba(&short), short);
    let with_tail = [0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x02];
    let paused = derive_paused_rgba(&with_tail);
    assert_eq!(paused.len(), with_tail.len());
    assert_eq!(&paused[4..], &[0x01, 0x02], "尾巴字节原样保留");
}

#[test]
fn tray_icons_cache_paused_derivation_and_keep_active() {
    let source = Image::new_owned(vec![0x6D, 0x6B, 0xF5, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], 2, 1);
    let icons = TrayIcons::from_default_window_icon(&source);
    let first = icons.paused();
    let second = icons.paused();
    assert_eq!(first.rgba(), second.rgba(), "重复取暂停图标应命中缓存");
    assert_eq!(&first.rgba()[0..3], [0xA3, 0xA8, 0xB4]);
    assert_eq!(first.width(), 2);
    assert_eq!(first.height(), 1);
    assert_eq!(
        icons.active().rgba(),
        source.rgba(),
        "活跃图标必须与源逐字节一致"
    );
}

#[test]
fn tray_menu_exit_wins_timeout_keeps_zero_and_fires_once() {
    let probe = GateProbe::new();
    let gate = probe.gate();
    assert_eq!(
        gate.request_exit(ExitTrigger::TrayMenu),
        ExitDecision::BeginExit { exit_code: 0 }
    );
    assert_eq!(
        gate.request_exit(ExitTrigger::TrayRegistrationTimeout),
        ExitDecision::AlreadyExiting
    );
    assert_eq!(*probe.exits.lock().unwrap(), [0], "只许真实退出一次");
    assert_eq!(probe.logs.lock().unwrap().len(), 1, "只许记一行退出日志");
}

#[test]
fn tray_init_failure_wins_menu_exit_keeps_one_and_fires_once() {
    let probe = GateProbe::new();
    let gate = probe.gate();
    assert_eq!(
        gate.request_exit(ExitTrigger::TrayInitFailed),
        ExitDecision::BeginExit { exit_code: 1 }
    );
    assert_eq!(
        gate.request_exit(ExitTrigger::TrayMenu),
        ExitDecision::AlreadyExiting
    );
    assert_eq!(*probe.exits.lock().unwrap(), [1], "只许真实退出一次");
    assert!(gate.is_exiting());
}

#[test]
fn exit_gate_reentry_is_idempotent_for_all_triggers() {
    let probe = GateProbe::new();
    let gate = probe.gate();
    gate.request_exit(ExitTrigger::TrayMenu);
    for trigger in [
        ExitTrigger::TrayMenu,
        ExitTrigger::TrayRegistrationTimeout,
        ExitTrigger::TrayInitFailed,
    ] {
        assert_eq!(
            gate.request_exit(trigger),
            ExitDecision::AlreadyExiting,
            "{trigger:?} 重入必须幂等"
        );
    }
    assert_eq!(*probe.exits.lock().unwrap(), [0]);
    assert_eq!(probe.logs.lock().unwrap().len(), 1);
}

#[test]
fn deadline_is_recorded_once_and_late_drain_does_not_replace_it() {
    let just_before = Instant::now();
    let deadline = just_before + Duration::from_secs(1);
    let mut pending = super::ExitState::default();
    assert!(!pending.record_deadline(deadline, just_before));
    assert!(pending.record_deadline(deadline, deadline));
    let drained_at = deadline + Duration::from_millis(1);
    pending.drained_at = Some(drained_at);
    assert!(!pending.record_deadline(deadline, drained_at));
    assert_eq!(pending.deadline_reported_at, Some(deadline));

    let mut early = super::ExitState {
        drained_at: Some(just_before),
        ..Default::default()
    };
    assert!(!early.record_deadline(deadline, deadline));
}

#[test]
fn failed_drain_records_unconfirmed_even_when_the_log_cannot_start() {
    let attempt = super::ExitAttempt {
        deadline: Instant::now() + Duration::from_secs(5),
        progress: Arc::new(super::ExitProgress::default()),
        log: Arc::new(|_| panic!("日志启动失败时不应调用日志器")),
        spawn: |_, _| Err(std::io::Error::other("Fake 日志线程不可用")),
    };
    let (_writer, receipt) = mpsc::channel();
    let failed_at = Instant::now();
    attempt.finish(Err(Box::new("Fake drain panic")), receipt, || {
        panic!("清理失败不得退出");
    });
    let state = attempt.progress.state.lock().unwrap();
    assert!(state.drained_at.is_none());
    let (reason, recorded_at) = state.first_failure.unwrap();
    assert_eq!(reason, "drain_failed");
    assert!(recorded_at >= failed_at);
}

#[test]
fn late_drain_records_deadline_even_when_the_watcher_and_log_never_started() {
    let deadline = Instant::now() - Duration::from_millis(1);
    let attempt = super::ExitAttempt {
        deadline,
        progress: Arc::new(super::ExitProgress::default()),
        log: Arc::new(|_| panic!("日志启动失败时不应调用日志器")),
        spawn: |_, _| Err(std::io::Error::other("Fake 后台线程不可用")),
    };
    attempt.start_watch();
    let (_writer, receipt) = mpsc::channel();
    let mut exited = false;
    attempt.finish(Ok(None), receipt, || exited = true);
    let state = attempt.progress.state.lock().unwrap();
    assert!(exited);
    assert_eq!(state.first_failure.unwrap().0, "monitor_start_failed");
    assert!(state.drained_at.unwrap() >= deadline);
    assert_eq!(state.deadline_reported_at, state.drained_at);
    assert!(matches!(
        state.deadline_log,
        Some(super::DeadlineLog::StartFailed)
    ));
}

#[test]
fn exit_log_wait_respects_the_remaining_budget() {
    let start = Instant::now();
    let deadline = start + Duration::from_millis(15);
    let (_request_writer, request_log) = mpsc::channel();
    let (_drain_writer, drain_log) = mpsc::channel();
    assert_eq!(
        super::wait_for_exit_logs(deadline, None, request_log, Some(drain_log)),
        None
    );
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(15));
    assert!(elapsed < Duration::from_secs(1));
}

#[test]
fn blocked_deadline_log_is_unacknowledged_after_a_single_bounded_wait() {
    let start = Instant::now();
    let (_deadline_writer, deadline_log) = mpsc::channel();
    let (_request_writer, request_log) = mpsc::channel();
    let (_drain_writer, drain_log) = mpsc::channel();
    assert_eq!(
        super::wait_for_exit_logs(start, Some(deadline_log), request_log, Some(drain_log)),
        Some(false)
    );
    let elapsed = start.elapsed();
    assert!(elapsed >= super::EXIT_LOG_BUDGET);
    assert!(elapsed < Duration::from_secs(1));
}

#[test]
fn late_drain_cannot_overtake_deadline_log_handoff() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct HandoffGate {
        reached: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    }
    static HANDOFF_GATE: Mutex<Option<HandoffGate>> = Mutex::new(None);

    fn pause_log_spawn(name: &'static str, task: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
        let gate = HANDOFF_GATE.lock().unwrap().take().unwrap();
        let _ = gate.reached.send(());
        let _ = gate.release.recv_timeout(Duration::from_secs(2));
        let (ran, finished) = mpsc::channel();
        super::spawn_shutdown_task(
            name,
            Box::new(move || {
                task();
                let _ = ran.send(());
            }),
        )?;
        // 让此用例只依赖受控交接顺序，独立用例核对日志迟迟无回执时的上限。
        finished
            .recv_timeout(Duration::from_secs(2))
            .map_err(std::io::Error::other)
    }

    let (reached, spawn_waiting) = mpsc::channel();
    let (allow_spawn, release) = mpsc::channel();
    *HANDOFF_GATE.lock().unwrap() = Some(HandoffGate { reached, release });
    let logged = Arc::new(AtomicBool::new(false));
    let log_callback = logged.clone();
    let attempt = super::ExitAttempt {
        deadline: Instant::now() - Duration::from_millis(1),
        progress: Arc::new(super::ExitProgress::default()),
        log: Arc::new(move |line| {
            assert!(line.contains("reason=deadline"));
            log_callback.store(true, Ordering::Release);
        }),
        spawn: pause_log_spawn,
    };
    let watch = attempt.clone();
    let watcher = std::thread::spawn(move || watch.watch());
    assert_eq!(spawn_waiting.recv_timeout(Duration::from_secs(2)), Ok(()));

    let progress = attempt.progress.clone();
    let (drained, drain_returned) = mpsc::channel();
    let (exit, exited) = mpsc::channel();
    let drain = std::thread::spawn(move || {
        let (_writer, request_receipt) = mpsc::channel();
        let _ = drained.send(());
        attempt.finish(Ok(None), request_receipt, || {
            let _ = exit.send(logged.load(Ordering::Acquire));
        });
    });
    let cleaned = drain_returned.recv_timeout(Duration::from_secs(2));
    let overtook_handoff = exited.recv_timeout(Duration::from_millis(100));
    let _ = allow_spawn.send(());
    watcher.join().unwrap();
    drain.join().unwrap();

    assert_eq!(cleaned, Ok(()));
    assert_eq!(overtook_handoff, Err(mpsc::RecvTimeoutError::Timeout));
    assert_eq!(exited.recv_timeout(Duration::from_secs(2)), Ok(true));
    assert!(matches!(
        progress.state.lock().unwrap().deadline_log,
        Some(super::DeadlineLog::Acknowledged)
    ));
}

#[test]
fn 打开适窗派发映射与全部菜单项启用态锁定() {
    use wm_core::tray::{TrayMenuAction, MENU_ID_OPEN_MAIN};
    // 事件派发：打开适窗走 OpenMain（不经退出门调用方在分发函数内保证），未知 id 忽略。
    assert_eq!(
        tray_dispatch_for_id(MENU_ID_OPEN_MAIN),
        TrayDispatch::OpenMain
    );
    assert_eq!(
        tray_dispatch_for_id(MENU_ID_AUTO_FIT),
        TrayDispatch::AutoFitToggle
    );
    assert_eq!(
        tray_dispatch_for_id(MENU_ID_FIRST_PLACEMENT),
        TrayDispatch::FirstPlacementToggle
    );
    assert_eq!(
        tray_dispatch_for_id("retry_disable_auto_fit"),
        TrayDispatch::RetryDisable
    );
    assert_eq!(tray_dispatch_for_id("undo_last"), TrayDispatch::UndoLast);
    assert_eq!(
        tray_dispatch_for_id("toggle_pause"),
        TrayDispatch::TogglePause
    );
    assert_eq!(tray_dispatch_for_id("quit"), TrayDispatch::Quit);
    assert_eq!(tray_dispatch_for_id(""), TrayDispatch::Ignore);
    assert_eq!(tray_dispatch_for_id("open-main"), TrayDispatch::Ignore);
    assert_eq!(
        TrayMenuAction::from_id(MENU_ID_OPEN_MAIN),
        Some(TrayMenuAction::OpenMain)
    );
    // 启用态：未授权与授权两套计划里每项基础项都必须可用（无灰色占位），
    // 打开适窗恒在退出之前且恒末项仍为退出。
    use wm_core::tray::{build_tray_presentation, TrayRuntimeInputs};
    for checked in [None, Some(true), Some(false)] {
        let presentation = build_tray_presentation(TrayRuntimeInputs {
            mode: wm_core::tray::TrayLaunchMode::Normal,
            has_pauseable_feature: checked.is_some(),
            paused: false,
            can_undo: false,
        });
        let plan = tray_menu_plan(&presentation, checked, checked.map(|_| false));
        for entry in &plan {
            if let TrayMenuPlanItem::Base { enabled, .. } = entry {
                assert!(*enabled, "菜单项必须启用: {entry:?}");
            }
        }
        let actions: Vec<_> = plan
            .iter()
            .filter_map(|entry| match entry {
                TrayMenuPlanItem::Base { action, .. } => Some(*action),
                TrayMenuPlanItem::AutoFit { .. } | TrayMenuPlanItem::FirstPlacement { .. } => None,
            })
            .collect();
        assert_eq!(actions.last(), Some(&TrayMenuAction::Quit));
        assert_eq!(
            actions[actions.len() - 2],
            TrayMenuAction::OpenMain,
            "退出之前恒为打开适窗"
        );
    }
}

#[test]
fn 未授权菜单计划仅打开适窗与退出() {
    use wm_core::tray::{build_tray_presentation, TrayRuntimeInputs};
    let presentation = build_tray_presentation(TrayRuntimeInputs {
        mode: wm_core::tray::TrayLaunchMode::Normal,
        has_pauseable_feature: false,
        paused: false,
        can_undo: false,
    });
    let plan = tray_menu_plan(&presentation, None, None);
    assert_eq!(
        plan,
        vec![
            TrayMenuPlanItem::Base {
                action: wm_core::tray::TrayMenuAction::OpenMain,
                label: "打开适窗",
                enabled: true,
            },
            TrayMenuPlanItem::Base {
                action: wm_core::tray::TrayMenuAction::Quit,
                label: "退出",
                enabled: true,
            },
        ],
        "未授权不生成任何自动适配占位项，打开适窗仍恒在退出之前"
    );
    assert_eq!(tray_tooltip(&presentation, None, None), "自适应窗口管理器");
}

#[test]
fn 授权菜单插入勾选项且tooltip双维度可辨识() {
    use wm_core::tray::{build_tray_presentation, TrayMenuAction, TrayRuntimeInputs};
    let make = |paused: bool, can_undo: bool| {
        build_tray_presentation(TrayRuntimeInputs {
            mode: wm_core::tray::TrayLaunchMode::AcceptanceDemo,
            has_pauseable_feature: true,
            paused,
            can_undo,
        })
    };
    // 顺序：撤销（验收）→ 自动适配 → 首次摆放体验 → 暂停/恢复 → 打开适窗 → 退出。
    let demo = make(false, true);
    let plan = tray_menu_plan(&demo, Some(true), Some(false));
    assert_eq!(
        plan[0],
        TrayMenuPlanItem::Base {
            action: TrayMenuAction::UndoLast,
            label: "撤销上一步",
            enabled: true,
        }
    );
    assert_eq!(plan[1], TrayMenuPlanItem::AutoFit { checked: true });
    assert_eq!(
        plan[2],
        TrayMenuPlanItem::FirstPlacement {
            checked: false,
            enabled: true,
        }
    );
    assert!(matches!(
        plan[3],
        TrayMenuPlanItem::Base {
            action: TrayMenuAction::TogglePause,
            ..
        }
    ));
    assert_eq!(
        plan[4],
        TrayMenuPlanItem::Base {
            action: TrayMenuAction::OpenMain,
            label: "打开适窗",
            enabled: true,
        }
    );
    let off_plan = tray_menu_plan(&make(false, false), Some(false), Some(false));
    assert_eq!(
        off_plan[1],
        TrayMenuPlanItem::FirstPlacement {
            checked: false,
            enabled: false,
        }
    );
    let fp_on_plan = tray_menu_plan(&make(false, false), Some(true), Some(true));
    assert_eq!(
        fp_on_plan[1],
        TrayMenuPlanItem::FirstPlacement {
            checked: true,
            enabled: true,
        }
    );
    assert_eq!(MENU_ID_AUTO_FIT, "toggle_auto_fit");
    assert_eq!(MENU_ID_FIRST_PLACEMENT, "toggle_first_placement");
    assert_eq!(
        TrayMenuAction::from_id(wm_core::tray::MENU_ID_OPEN_MAIN),
        Some(TrayMenuAction::OpenMain),
        "打开适窗 id 往返一致（分发与呈现共用同一常量）"
    );
    // tooltip 四组合互不相同且两维度都在，开启首次摆放时注明。
    let on = tray_tooltip(&make(false, false), Some(true), Some(false));
    let on_fp = tray_tooltip(&make(false, false), Some(true), Some(true));
    let on_paused = tray_tooltip(&make(true, false), Some(true), Some(true));
    let off = tray_tooltip(&make(false, false), Some(false), Some(false));
    let off_paused = tray_tooltip(&make(true, false), Some(false), Some(false));
    assert_eq!(on, "自适应窗口管理器（自动适配：开）");
    assert_eq!(on_fp, "自适应窗口管理器（自动适配：开，首次摆放体验）");
    assert_eq!(on_paused, "自适应窗口管理器（自动适配：开，已暂停）");
    assert_eq!(off, "自适应窗口管理器（自动适配：关）");
    assert_eq!(off_paused, "自适应窗口管理器（自动适配：关，已暂停）");
    let all = [on, on_fp, on_paused, off, off_paused];
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            assert_ne!(all[i], all[j], "各组合文案必须互不覆盖");
        }
    }
}
