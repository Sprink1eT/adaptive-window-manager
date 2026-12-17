//! 三阶段编排（#170 Phase 2）：焦点基线+播种、适配签发+绑定撤销、
//! 失败常驻+开主窗收尾。全部经真实生产运行时判定，示例只作只读断言。

use std::time::Duration;

use tauri::Manager;
use wm_core::frame_geometry::Rect;
use wm_store::ManualGeometry;
use wm_win::window_actions::{snapshot_for_identity, snapshot_monitor_info};

use super::{foreground, is_visible, visible_rect, within, Ctx};

#[cfg(windows)]
pub(super) fn focus_baseline(ctx: &mut Ctx) -> usize {
    // 焦点基线：BUTTON 对照窗，请操作者点击并保持，20 秒轮询等前台落定。
    let button = ctx.create(
        0x0000_0080, // WS_EX_TOOLWINDOW：焦点对照窗无业务适配资格。
        "BUTTON",
        "focus-baseline",
        0x0080_0000 | 0x0001_0000,
        40,
        40,
        240,
        44,
    );
    let identity = super::ui::owned_identity(button).expect("焦点对照窗核身失败");
    let initial = foreground();
    assert!(ctx.ui.show(button, identity).is_some() && foreground() == initial);
    println!("请点击按钮窗并保持不动（等待前台基线，最多 20 秒）…");
    wait_foreground(ctx, button);
    button
}

pub(super) fn wait_foreground(ctx: &Ctx, baseline: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while std::time::Instant::now() < deadline && foreground() != baseline {
        ctx.require_active();
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(foreground() == baseline, "等待基线窗成为前台超时");
}

pub(super) fn seed(ctx: &mut Ctx) -> wm_win::monitor::MonitorInfo {
    // 播种手动几何：探针窗取应用键/显示器键/DPI 后落库并种子策略缓存。
    let (probe_hwnd, probe) = ctx.create_target(Rect {
        x: 60,
        y: 120,
        width: 520,
        height: 360,
    });
    let (serial, probe_identity, app_key) = ctx.wait_new(probe.identity);
    let outcome = ctx.wait_outcome(serial);
    assert!(
        !outcome.adapted && outcome.reason_code == "no_cached_geometry",
        "播种前探针未得到明确无缓存结果"
    );
    assert!(
        ctx.runtime.auto_fit_toast_state_ipc().is_none(),
        "播种前已有提示"
    );
    assert!(
        ctx.runtime
            .undo_state_ipc()
            .is_ok_and(|state| state.history_depth == 0),
        "播种前已有撤销组"
    );
    let monitor = snapshot_monitor_info(&snapshot_for_identity(&probe_identity).expect("探针快照"))
        .expect("探针显示器信息");
    ctx.require_quiet();
    assert!(
        ctx.ui.destroy(probe_hwnd, probe_identity)
            && super::ui::owned_identity(probe_hwnd).is_none(),
        "播种探针未确认销毁"
    );
    ctx.require_quiet();
    ctx.runtime
        .put_auto_fit_manual_geometry(&ManualGeometry {
            app_key: app_key.clone(),
            offset_x: 120,
            offset_y: 90,
            width: 880,
            height: 620,
            dpi: monitor.dpi.expect("探针 DPI"),
            monitor_key: monitor.monitor_key.clone(),
        })
        .expect("手动几何应落库");
    ctx.runtime.seed_auto_fit_policy_from_store();
    monitor
}

#[cfg(windows)]
pub(super) fn adapt_and_undo(
    ctx: &mut Ctx,
    handle: &tauri::AppHandle<tauri::Wry>,
    baseline: usize,
    monitor: &wm_win::monitor::MonitorInfo,
) {
    // 阶段 A/B：第二窗被适配签提示，基线焦点不被夺。
    let (_, target) = ctx.create_target(Rect {
        x: 150,
        y: 150,
        width: 380,
        height: 280,
    });
    let (serial, identity, _) = ctx.wait_new(target.identity);
    ctx.wait_adapted(serial);
    let toast = ctx.runtime.auto_fit_toast_state_ipc();
    ctx.check("toast_issued", toast.is_some(), "适配成功应签发提示");
    let snap = toast.expect("上行已断言签发");
    ctx.check(
        "toast_not_foreground",
        foreground() == baseline,
        "签提示后前台仍是基线窗",
    );
    let toast_hwnd = handle
        .get_webview_window("auto-fit-toast")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as usize)
        .unwrap_or(0);
    let toast_visible = is_visible(toast_hwnd);
    ctx.check(
        "toast_visible_noactivate",
        toast_visible && foreground() != toast_hwnd,
        "提示窗可见且未夺前台",
    );
    let wire = serde_json::to_value(&snap).unwrap();
    let text = wire.to_string();
    ctx.check(
        "toast_no_leak_keys",
        !text.contains("windowId") && !text.contains("reasonCode"),
        "提示线缆零 windowId/reasonCode",
    );
    let expected = Rect {
        x: monitor.work_area.x + 120,
        y: monitor.work_area.y + 90,
        width: 880,
        height: 620,
    };
    ctx.check(
        "adapted_rect",
        within(visible_rect(&identity), expected),
        "靶窗已适配到播种矩形",
    );
    ctx.require_quiet();
    let wm_win::window_snapshot::WindowFrame::Current(original) = target.frame else {
        unreachable!("建窗夹具已经核实当前框")
    };
    // 绑定撤销只撤本组并回原位。
    let resp = ctx
        .runtime
        .undo_auto_fit_toast_ipc(&adaptive_wm::ipc::auto_fit::UndoAutoFitToastRequest {
            session_id: snap.session_id.clone(),
            toast_id: snap.toast_id.clone(),
            undo_token: snap.undo_token.clone(),
            expected_revision: snap.revision,
        })
        .expect("绑定撤销应成功");
    ctx.check(
        "bound_undo",
        resp.result == adaptive_wm::ipc::auto_fit::UndoAutoFitToastResult::Undone,
        "只撤绑定组",
    );
    std::thread::sleep(Duration::from_millis(300));
    ctx.check(
        "restored_rect",
        within(visible_rect(&identity), original.visible),
        "撤销后回创建矩形",
    );
    ctx.check(
        "foreground_kept",
        foreground() == baseline,
        "撤销后前台仍是基线窗",
    );
}

#[cfg(windows)]
pub(super) fn failure_open(ctx: &mut Ctx, handle: &tauri::AppHandle<tauri::Wry>) {
    // 阶段 C：第三窗适配后销毁靶窗，绑定撤销转失败常驻，再开主窗收尾。
    let (target3, target) = ctx.create_target(Rect {
        x: 170,
        y: 170,
        width: 360,
        height: 260,
    });
    let (serial3, _, _) = ctx.wait_new(target.identity);
    ctx.wait_adapted(serial3);
    let snap3 = ctx
        .runtime
        .auto_fit_toast_state_ipc()
        .expect("第三轮提示应签发");
    ctx.require_quiet();
    assert!(ctx.ui.destroy(target3, target.identity), "未能销毁指定靶窗");
    std::thread::sleep(Duration::from_millis(300));
    ctx.require_quiet();
    let failed = ctx
        .runtime
        .undo_auto_fit_toast_ipc(&adaptive_wm::ipc::auto_fit::UndoAutoFitToastRequest {
            session_id: snap3.session_id.clone(),
            toast_id: snap3.toast_id.clone(),
            undo_token: snap3.undo_token.clone(),
            expected_revision: snap3.revision,
        })
        .expect("失败绑定撤销应回结果枚举");
    ctx.check(
        "undo_failed_persistent",
        failed.result
            == adaptive_wm::ipc::auto_fit::UndoAutoFitToastResult::UndoFailedRetryRequired,
        "毁窗后撤销转常驻失败态（脱敏分类）",
    );
    let failed_snap = failed.toast.clone().expect("失败快照");
    ctx.require_quiet();
    let (opened, should) =
        ctx.runtime
            .open_main_for_undo_ipc(&adaptive_wm::ipc::auto_fit::OpenMainForUndoRequest {
                session_id: failed_snap.session_id.clone(),
                toast_id: failed_snap.toast_id.clone(),
                undo_token: failed_snap.undo_token.clone(),
                expected_revision: failed_snap.revision,
            });
    assert!(
        opened.result == adaptive_wm::ipc::auto_fit::OpenMainForUndoResult::Opened && should,
        "旧三阶段诊断未取得失败态开主窗判定"
    );
    ctx.require_quiet();
    assert!(ctx.runtime.open_main_window(), "主窗打开失败");
    std::thread::sleep(Duration::from_millis(500));
    let main_hwnd = handle
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as usize)
        .unwrap_or(0);
    ctx.require_active();
    assert!(
        super::ui::owned_identity(main_hwnd).is_some() && foreground() == main_hwnd,
        "新建主窗身份或前台回读不符"
    );
    ctx.runtime.execute_abandon_undo().expect("主窗放弃应收尾");
    let closed = ctx.runtime.auto_fit_toast_state_ipc().expect("墓碑应保留");
    ctx.check(
        "closed_after_abandon",
        closed.phase == adaptive_wm::ipc::auto_fit::AutoFitToastPhase::Closed,
        "放弃后失败提示收尾 closed",
    );
}
