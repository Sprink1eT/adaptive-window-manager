//! `--auto` 各阶段：全部经真实生产运行时判定，示例只作只读断言。

use std::time::Duration;

use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{convert_stored_geometry, CurrentMonitor, StoredGeometry};
use wm_store::ManualGeometry;
use wm_win::window_actions::enumerate_monitors;

use super::{within, Ctx};
use crate::ffi::TestWindow;

fn good_record(ctx: &Ctx) -> ManualGeometry {
    let monitor = ctx.monitor.clone().expect("探针显示器信息");
    ManualGeometry {
        app_key: ctx.app_key.clone().expect("探针应用键"),
        offset_x: 120,
        offset_y: 90,
        width: 880,
        height: 620,
        dpi: monitor.dpi.expect("探针 DPI"),
        monitor_key: monitor.monitor_key.clone(),
    }
}

fn put_good(ctx: &mut Ctx) {
    let record = good_record(ctx);
    ctx.rt()
        .put_auto_fit_manual_geometry(&record)
        .expect("良好记录应落库");
    ctx.rt().seed_auto_fit_policy_from_store();
}

fn undo_depth(ctx: &Ctx) -> u32 {
    ctx.rt()
        .undo_state_ipc()
        .map(|s| s.history_depth)
        .unwrap_or(0)
}

/// 几何边界建窗前真实空闲等待：未达标直接判该检查失败，绝不建窗冒充通过。
fn wait_idle_or_fail(ctx: &mut Ctx, check: &str) -> bool {
    let report = crate::idle::wait_real_idle(
        crate::idle::REQUIRED_IDLE_MS,
        crate::idle::IDLE_WAIT_TIMEOUT,
    );
    let age_text = crate::idle::format_age_ms(report.age_ms);
    if report.satisfied {
        println!(
            "{check} idle_wait_ok=true idle_waited_ms={} idle_age_ms={age_text}",
            report.waited_ms
        );
        true
    } else {
        ctx.check(
            check,
            false,
            &format!(
                "idle_wait_ok=false idle_waited_ms={} idle_age_ms={age_text} idle_timed_out={} idle_query_failed={}",
                report.waited_ms, report.timed_out, report.query_failed
            ),
        );
        false
    }
}

/// 探针：启用生产观察，创建靶窗取得应用键与显示器信息，预置良好记录。
pub(super) fn phase_probe(ctx: &mut Ctx) {
    assert!(ctx.enable_dev(), "开发开关应经环境入口启用");
    let mut probe = TestWindow::create_target(60, 60, 520, 360);
    let info = ctx.wait_new_window("探针窗出现");
    let monitor = ctx.monitor.clone().expect("探针显示器信息");
    println!(
        "探针：serial={} app_key={:?} monitor_key={} dpi={:?} work_area={:?}",
        info.serial, ctx.app_key, monitor.monitor_key, monitor.dpi, monitor.work_area
    );
    ctx.good_target = Some(Rect {
        x: monitor.work_area.x + 120,
        y: monitor.work_area.y + 90,
        width: 880,
        height: 620,
    });
    probe.destroy();
    ctx.drain_events_quiet(Duration::from_millis(600));
    ctx.drain_outcomes_quiet(Duration::from_millis(200));
    put_good(ctx);
}

/// 默认关闭：有缓存也不写窗、零撤销（观察停止，故以独占窗口外框断言未动）。
pub(super) fn phase_default_off(ctx: &mut Ctx) {
    ctx.disable_dev();
    let mut win = TestWindow::create_target(300, 250, 520, 360);
    let edges_before = win.edges();
    std::thread::sleep(Duration::from_millis(900));
    ctx.drain_outcomes_quiet(Duration::from_millis(200));
    let can_undo = ctx
        .rt()
        .undo_state_ipc()
        .map(|s| s.can_undo)
        .unwrap_or(true);
    ctx.check(
        "default_off",
        win.edges() == edges_before && !can_undo,
        "关闭时零写入、零撤销、外框未变",
    );
    win.destroy();
    ctx.drain_events_quiet(Duration::from_millis(300));
}

/// 显式启用：连续三次新开适配并逐次撤销回原矩形。
pub(super) fn phase_adapt_undo_rounds(ctx: &mut Ctx) {
    assert!(ctx.enable_dev(), "重新启用应成功");
    for round in 1..=3 {
        let log_mark = ctx.log_mark();
        let mut win = TestWindow::create_target(320, 260, 520, 360);
        let info = ctx.wait_new_window("启用态新窗");
        let pre_rect = info.rect.expect("应有适配前矩形");
        let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(10), "启用态适配判定");
        let target = ctx.good_target.expect("良好目标");
        let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
        let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
        let discover_signals = crate::diag::format_signals(&info.signals);
        ctx.check(
            &format!("adapt_{round}"),
            outcome.adapted && within(ctx.visible(&info.identity), target),
            &format!(
                "round=adapt_{round} serial={} outcome_kind={} reason={} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} 回读应达预期几何 {target:?}，实际 {outcome:?}",
                info.serial, outcome.outcome_kind, outcome.reason_code
            ),
        );
        let undo_result = ctx.rt().execute_auto_fit_undo_last();
        let readback_ok = within(ctx.visible(&info.identity), pre_rect);
        let undo_call = match &undo_result {
            Ok(_) => "ok".to_owned(),
            Err(error) => format!("err:{}", adaptive_wm::runtime::ipc_error_code(error)),
        };
        let undo_ok = undo_result.is_ok() && readback_ok;
        ctx.check(
            &format!("undo_{round}"),
            undo_ok,
            &format!(
                "round=undo_{round} serial={} undo_call={undo_call} readback_ok={readback_ok} 撤销应逐次还原原矩形",
                info.serial
            ),
        );
        win.destroy();
        ctx.drain_events_quiet(Duration::from_millis(400));
        ctx.drain_outcomes_quiet(Duration::from_millis(150));
    }
}

/// 关→重开不追溯已有窗，其后新窗才适配。
pub(super) fn phase_reopen(ctx: &mut Ctx) {
    ctx.disable_dev();
    let mut existing = TestWindow::create_target(360, 280, 520, 360);
    let edges_before = existing.edges();
    std::thread::sleep(Duration::from_millis(700));
    assert!(ctx.enable_dev(), "重开应成功");
    std::thread::sleep(Duration::from_millis(900));
    ctx.check(
        "no_retroactive",
        existing.edges() == edges_before,
        "重开后已有窗零追溯写入",
    );
    let log_mark = ctx.log_mark();
    let mut fresh = TestWindow::create_target(380, 300, 520, 360);
    let info = ctx.wait_new_window("重开后新窗");
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(10), "重开后适配判定");
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx.check(
        "after_reopen_new",
        outcome.adapted,
        &format!(
            "round=after_reopen_new serial={} outcome_kind={} reason={} adapted={} changed={} elapsed_ms={} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} 重开只处理之后的新窗",
            info.serial,
            outcome.outcome_kind,
            outcome.reason_code,
            outcome.adapted,
            outcome.changed,
            outcome.elapsed_ms
        ),
    );
    let _ = ctx.rt().execute_auto_fit_undo_last();
    existing.destroy();
    fresh.destroy();
    ctx.drain_events_quiet(Duration::from_millis(400));
    ctx.drain_outcomes_quiet(Duration::from_millis(150));
}

/// 空缓存（隔离空库模拟应用 B）：主运行时先停观察，B 验收后销毁，
/// 再重启主运行时观察（种子就绪），后续阶段方可继续（P1-4）。
pub(super) fn phase_empty_b(ctx: &mut Ctx) {
    ctx.disable_dev();
    let mut ctx_b = Ctx::new("b");
    assert!(ctx_b.enable_dev(), "B 运行时应启用");
    let log_mark = ctx_b.log_mark();
    let mut win_b = TestWindow::create_target(420, 320, 520, 360);
    let edges_before = win_b.edges();
    let info = ctx_b.wait_new_window("空缓存新窗");
    let outcome = ctx_b.wait_outcome(info.serial, Duration::from_secs(10), "空缓存判定");
    let edges_same = win_b.edges() == edges_before;
    let probe_reason = ctx_b.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx_b.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx_b.check(
        "empty_cache_b",
        !outcome.adapted && outcome.reason_code == "no_cached_geometry" && edges_same,
        &format!(
            "round=empty_cache_b serial={} outcome_kind={} reason={} adapted={} edges_same={edges_same} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} 空缓存保持原状（隔离空库模拟应用 B）",
            info.serial, outcome.outcome_kind, outcome.reason_code, outcome.adapted
        ),
    );
    win_b.destroy();
    let (b_failures, b_cleaned) = ctx_b.finish();
    ctx.failures.extend(b_failures);
    ctx.check("empty_cache_b_cleanup", b_cleaned, "B 临时根删除核验");
    // 主运行时重启观察（105 号修复）：新种子基线登记当前窗口为已有窗。
    assert!(ctx.enable_dev(), "主运行时应重启观察");
    ctx.drain_events_quiet(Duration::from_millis(800));
    ctx.drain_outcomes_quiet(Duration::from_millis(200));
}

/// 原屏离线：记录指向不存在的显示器 → 跳过、撤销深度不变（不回退不夹紧）。
pub(super) fn phase_offline(ctx: &mut Ctx) {
    let depth_before = undo_depth(ctx);
    let mut record = good_record(ctx);
    record.monitor_key = "mon_deadbeefdeadbeef".to_owned();
    ctx.rt()
        .put_auto_fit_manual_geometry(&record)
        .expect("离线记录应落库");
    ctx.rt().seed_auto_fit_policy_from_store();
    if !wait_idle_or_fail(ctx, "monitor_offline") {
        put_good(ctx);
        return;
    }
    let log_mark = ctx.log_mark();
    let mut win = TestWindow::create_target(440, 340, 520, 360);
    let edges_before = win.edges();
    let info = ctx.wait_new_window("离线屏新窗");
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(10), "离线屏判定");
    let depth_after = undo_depth(ctx);
    let edges_same = win.edges() == edges_before;
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx.check(
        "monitor_offline",
        !outcome.adapted
            && outcome.reason_code == "monitor_offline"
            && depth_after == depth_before
            && edges_same,
        &format!(
            "round=monitor_offline serial={} outcome_kind={} reason={} adapted={} changed={} undo_depth_before={depth_before} undo_depth_after={depth_after} edges_same={edges_same} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} 拔屏（键不存在）跳过且不回退、不夹紧",
            info.serial,
            outcome.outcome_kind,
            outcome.reason_code,
            outcome.adapted,
            outcome.changed
        ),
    );
    win.destroy();
    put_good(ctx);
    ctx.drain_events_quiet(Duration::from_millis(400));
}

/// 混合 DPI：以异 DPI 预置记录，回读应达纯换算预期（双向口径在单测覆盖）。
pub(super) fn phase_mixed_dpi(ctx: &mut Ctx) {
    let monitor = ctx.monitor.clone().expect("显示器信息");
    let cur_dpi = monitor.dpi.expect("当前 DPI");
    let work = monitor.work_area;
    let seed_dpi = if cur_dpi > 96 { 96 } else { 144 };
    let seed_w = ((i64::from(work.width) / 2) * i64::from(seed_dpi) / i64::from(cur_dpi)) as i32;
    let seed_h = ((i64::from(work.height) / 2) * i64::from(seed_dpi) / i64::from(cur_dpi)) as i32;
    let record = ManualGeometry {
        app_key: ctx.app_key.clone().expect("应用键"),
        offset_x: 0,
        offset_y: 0,
        width: seed_w.max(1),
        height: seed_h.max(1),
        dpi: seed_dpi,
        monitor_key: monitor.monitor_key.clone(),
    };
    let expected = convert_stored_geometry(
        StoredGeometry {
            offset_x: 0,
            offset_y: 0,
            width: record.width,
            height: record.height,
            record_dpi: seed_dpi,
        },
        &record.monitor_key,
        &current_monitors(),
    )
    .expect("混合 DPI 预期应可换算");
    ctx.rt()
        .put_auto_fit_manual_geometry(&record)
        .expect("混合记录应落库");
    ctx.rt().seed_auto_fit_policy_from_store();
    if !wait_idle_or_fail(ctx, "mixed_dpi") {
        put_good(ctx);
        return;
    }
    let log_mark = ctx.log_mark();
    let mut win = TestWindow::create_target(300, 200, 520, 360);
    let info = ctx.wait_new_window("混合 DPI 新窗");
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(10), "混合 DPI 判定");
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx.check(
        "mixed_dpi",
        outcome.adapted && within(ctx.visible(&info.identity), expected),
        &format!(
            "round=mixed_dpi serial={} outcome_kind={} reason={} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} {seed_dpi}->{cur_dpi} 回读应达预期 {expected:?}，实际 {outcome:?}",
            info.serial, outcome.outcome_kind, outcome.reason_code
        ),
    );
    let _ = ctx.rt().execute_auto_fit_undo_last();
    win.destroy();
    put_good(ctx);
    ctx.drain_events_quiet(Duration::from_millis(400));
}

fn current_monitors() -> Vec<CurrentMonitor> {
    enumerate_monitors()
        .into_iter()
        .map(|m| CurrentMonitor {
            monitor_key: m.monitor_key,
            work_area: m.work_area,
            dpi: m.dpi,
        })
        .collect()
}

/// 超 1px 越界：换算后右缘超出工作区 → 跳过不夹紧。
pub(super) fn phase_edge(ctx: &mut Ctx) {
    let monitor = ctx.monitor.clone().expect("显示器信息");
    let work = monitor.work_area;
    let mut record = good_record(ctx);
    record.offset_x = work.width - 100 + 1;
    record.offset_y = 0;
    record.width = 100;
    record.height = 100;
    ctx.rt()
        .put_auto_fit_manual_geometry(&record)
        .expect("越界记录应落库");
    ctx.rt().seed_auto_fit_policy_from_store();
    if !wait_idle_or_fail(ctx, "one_px_out") {
        put_good(ctx);
        return;
    }
    let log_mark = ctx.log_mark();
    let mut win = TestWindow::create_target(300, 200, 520, 360);
    let edges_before = win.edges();
    let info = ctx.wait_new_window("越界新窗");
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(10), "越界判定");
    let edges_same = win.edges() == edges_before;
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx.check(
        "one_px_out",
        !outcome.adapted && outcome.reason_code == "out_of_work_area" && edges_same,
        &format!(
            "round=one_px_out serial={} outcome_kind={} reason={} adapted={} edges_same={edges_same} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} 超 1px 越界跳过不夹紧",
            info.serial, outcome.outcome_kind, outcome.reason_code, outcome.adapted
        ),
    );
    win.destroy();
    put_good(ctx);
    ctx.drain_events_quiet(Duration::from_millis(400));
}
