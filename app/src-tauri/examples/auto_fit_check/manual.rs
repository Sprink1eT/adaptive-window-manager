//! `--manual-drag` 人工配合验收（#168 / #178）：真实手拖验证生产运行时
//! 捕获 `ManualMoveSizeEnded` 与等待期交互冲突，绝不以程序移动冒充手拖。
//! 步骤（窗体提示同步显示）：拖第一扇窗松开验写库；第二扇窗 4 秒内拖标题栏
//! 验等待期跳过；第三扇不触碰验命中手调几何并撤销。
use std::time::{Duration, Instant};

use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{convert_stored_geometry, CurrentMonitor, StoredGeometry};
use wm_win::window_actions::enumerate_monitors;
use wm_win::window_observation::ObservationEvent;

use super::{within, Ctx, WindowInfo};
use crate::ffi::TestWindow;

/// STEP 1 异步落库有界等待：事件旁路先于生产工作线程写库到达，
/// 短间隔只读轮询等待落库（不放宽判据，超时仍如实判失败）。
const STORE_SYNC_TIMEOUT: Duration = Duration::from_secs(2);
const STORE_SYNC_POLL: Duration = Duration::from_millis(20);
/// STEP 2/3 建窗前真实空闲等待上限（等待期冲突与干净命中的发现期防线）。
const MANUAL_IDLE_TIMEOUT: Duration = Duration::from_secs(15);

/// 建窗前真实空闲等待：先提示用户松手静默，未达标直接判对应检查失败，
/// 绝不继续建窗、绝不注入输入（复用既有只读 idle 等待，不改生产判定）。
fn wait_manual_idle(ctx: &mut Ctx, check: &str) -> bool {
    println!("{check}：请先松手静默 1-2 秒，待下一提示窗出现后再操作。");
    let report = crate::idle::wait_real_idle(crate::idle::REQUIRED_IDLE_MS, MANUAL_IDLE_TIMEOUT);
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

pub(super) fn run() -> i32 {
    wm_win::ensure_per_monitor_v2_aware();
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    println!("隔离人工验收 --manual-drag：驱动真实生产运行时，仅本进程自建提示窗。");
    println!("请按窗体提示真实拖动/缩放（鼠标拖标题栏或边框），程序不会代拖。");
    let mut ctx = Ctx::new("manual");
    if !step_manual_record(&mut ctx) {
        let (failures, _cleaned) = ctx.finish();
        println!("失败收尾：{failures:?}");
        return 1;
    }
    step_wait_conflict(&mut ctx);
    step_clean_hit(&mut ctx);
    match manual_expected(&ctx) {
        Some(expected) => crate::focus::step_focus_kept(&mut ctx, expected),
        None => ctx.check(
            "focus_kept",
            false,
            "缺少手调记录，无法核对焦点验收预期几何",
        ),
    }
    crate::click_open_diag::run(&mut ctx);
    let (failures, cleaned) = ctx.finish();
    let mut failures = failures;
    if !cleaned {
        failures.push("cleanup:临时根删除未成功".to_owned());
    }
    if failures.is_empty() {
        println!("隔离人工验收 --manual-drag：全部通过");
        0
    } else {
        println!(
            "隔离人工验收 --manual-drag：失败 {} 项：{failures:?}",
            failures.len()
        );
        1
    }
}

/// 第 1 步：真实手拖第一扇提示窗，验生产运行时写手动记录恰一条。
fn step_manual_record(ctx: &mut Ctx) -> bool {
    assert!(ctx.enable_dev(), "应经环境入口启用");
    let mut first = TestWindow::create_prompt(
        "STEP 1: Drag or resize THIS window with the real mouse, then release.",
        180,
        180,
        760,
        480,
    );
    if let Err(summary) = first.verify_draggable_hit_test() {
        ctx.check(
            "real_drag_recorded",
            false,
            &format!("hit_test_failed={summary}"),
        );
        first.destroy();
        ctx.drain_events_quiet(Duration::from_millis(800));
        return false;
    }
    let event = ctx.wait_event(Duration::from_secs(600), "手动调整结束", |e| {
        matches!(e, ObservationEvent::ManualMoveSizeEnded { .. })
    });
    let app_key = match &event {
        ObservationEvent::ManualMoveSizeEnded { app_key, .. } => {
            app_key.as_ref().map(|k| k.as_str().to_owned())
        }
        _ => None,
    };
    let started = Instant::now();
    let stored = loop {
        let current = app_key
            .as_deref()
            .and_then(|key| ctx.rt().get_auto_fit_manual_geometry(key));
        if current.is_some() || started.elapsed() >= STORE_SYNC_TIMEOUT {
            break current;
        }
        let remaining = STORE_SYNC_TIMEOUT.saturating_sub(started.elapsed());
        std::thread::sleep(STORE_SYNC_POLL.min(remaining));
    };
    println!("store_wait_ms={}", started.elapsed().as_millis());
    ctx.check(
        "real_drag_recorded",
        event.kind_code() == "manual_move_size_ended" && stored.is_some(),
        "观察器应捕获真实手动结束并经生产路径写临时库",
    );
    if let Some(rec) = &stored {
        println!(
            "手调记录（匿名摘要）：offset=({},{}) size=({}x{}) dpi={}",
            rec.offset_x, rec.offset_y, rec.width, rec.height, rec.dpi
        );
        ctx.app_key = Some(rec.app_key.clone());
    }
    first.destroy();
    ctx.drain_events_quiet(Duration::from_millis(800));
    ctx.drain_outcomes_quiet(Duration::from_millis(150));
    stored.is_some()
}

/// 人工等待新窗：Skipped 只收集脱敏原因，超时常规判失败并销毁窗口（绝不 panic）。
fn manual_wait_new_window(
    ctx: &mut Ctx,
    win: &mut TestWindow,
    check: &str,
    what: &str,
) -> Option<(WindowInfo, Vec<&'static str>)> {
    match ctx.try_wait_new_window(Duration::from_secs(10), what) {
        Ok(found) => Some(found),
        Err(skipped) => {
            ctx.check(
                check,
                false,
                &format!("observed_skipped={skipped:?} 等待新窗超时或通道关闭"),
            );
            win.destroy();
            ctx.drain_events_quiet(Duration::from_millis(400));
            None
        }
    }
}

/// 第 2 步：等待期冲突——新窗出现后 4 秒内真实拖动标题栏，验跳过零写入。
fn step_wait_conflict(ctx: &mut Ctx) {
    if !wait_manual_idle(ctx, "wait_conflict_skipped") {
        ctx.rt().set_auto_fit_prewrite_delay_ms(0);
        return;
    }
    ctx.rt().set_auto_fit_prewrite_delay_ms(4000);
    let log_mark = ctx.log_mark();
    let mut second = TestWindow::create_prompt(
        "STEP 2: Within 4 seconds, drag THIS window by its title bar.",
        260,
        240,
        640,
        420,
    );
    if let Err(summary) = second.verify_draggable_hit_test() {
        ctx.check(
            "wait_conflict_skipped",
            false,
            &format!("hit_test_failed={summary}"),
        );
        ctx.rt().set_auto_fit_prewrite_delay_ms(0);
        second.destroy();
        ctx.drain_events_quiet(Duration::from_millis(800));
        ctx.drain_outcomes_quiet(Duration::from_millis(200));
        return;
    }
    let (info, skipped) =
        match manual_wait_new_window(ctx, &mut second, "wait_conflict_skipped", "等待期冲突新窗")
        {
            Some(found) => found,
            None => {
                ctx.rt().set_auto_fit_prewrite_delay_ms(0);
                ctx.drain_outcomes_quiet(Duration::from_millis(200));
                return;
            }
        };
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(600), "等待期冲突判定");
    ctx.rt().set_auto_fit_prewrite_delay_ms(0);
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx.check(
        "wait_conflict_skipped",
        !outcome.adapted && outcome.reason_code == "user_interacting",
        &format!(
            "round=wait_conflict_skipped serial={} outcome_kind={} reason={} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} observed_skipped={skipped:?} 等待期拖动应触发跳过（若显示 adapted 说明未在 4 秒内真实拖动，请重试）",
            info.serial, outcome.outcome_kind, outcome.reason_code
        ),
    );
    if outcome.adapted {
        let _ = ctx.rt().execute_auto_fit_undo_last();
    }
    second.destroy();
    ctx.drain_events_quiet(Duration::from_millis(800));
    ctx.drain_outcomes_quiet(Duration::from_millis(200));
}

/// 第 3 步：干净新窗命中手调几何，撤销回原矩形。
fn step_clean_hit(ctx: &mut Ctx) {
    let app_key = ctx.app_key.clone().expect("第 1 步应用键");
    let Some(record) = ctx.rt().get_auto_fit_manual_geometry(&app_key) else {
        ctx.check("hit_manual_geometry", false, "缺少手调记录，无法核对");
        return;
    };
    let Some(expected) = convert_stored_geometry(
        StoredGeometry {
            offset_x: record.offset_x,
            offset_y: record.offset_y,
            width: record.width,
            height: record.height,
            record_dpi: record.dpi,
        },
        &record.monitor_key,
        &current_monitors(),
    )
    .ok() else {
        ctx.check("hit_manual_geometry", false, "手调记录不可换算到当前显示器");
        return;
    };
    if !wait_manual_idle(ctx, "hit_manual_geometry") {
        return;
    }
    let log_mark = ctx.log_mark();
    let mut third =
        TestWindow::create_prompt("STEP 3: Do not touch this window.", 340, 300, 520, 360);
    let (info, skipped) =
        match manual_wait_new_window(ctx, &mut third, "hit_manual_geometry", "命中手调几何新窗")
        {
            Some(found) => found,
            None => return,
        };
    let pre_rect = info.rect.expect("应有适配前矩形");
    let outcome = ctx.wait_outcome(info.serial, Duration::from_secs(30), "命中判定");
    let probe_reason = ctx.probe_reason(log_mark, info.serial, &outcome.reason_code);
    let probe_interaction = ctx.probe_interaction(log_mark, info.serial);
    let discover_signals = crate::diag::format_signals(&info.signals);
    ctx.check(
        "hit_manual_geometry",
        outcome.adapted && within(ctx.visible(&info.identity), expected),
        &format!(
            "round=hit_manual_geometry serial={} outcome_kind={} reason={} probe_reason={probe_reason} probe_interaction={probe_interaction} discover_signals={discover_signals} observed_skipped={skipped:?} 回读应达手调几何换算值 {expected:?}，实际 {outcome:?}",
            info.serial, outcome.outcome_kind, outcome.reason_code
        ),
    );
    let undo_ok = ctx.rt().execute_auto_fit_undo_last().is_ok()
        && within(ctx.visible(&info.identity), pre_rect);
    ctx.check("undo_restores", undo_ok, "撤销应还原第三扇窗原矩形");
    third.destroy();
    ctx.drain_events_quiet(Duration::from_millis(600));
}

/// 第 4 步预期几何：与第 3 步同口径，按第 1 步记录换算到当前显示器。
fn manual_expected(ctx: &Ctx) -> Option<Rect> {
    let app_key = ctx.app_key.as_deref()?;
    let record = ctx.rt().get_auto_fit_manual_geometry(app_key)?;
    convert_stored_geometry(
        StoredGeometry {
            offset_x: record.offset_x,
            offset_y: record.offset_y,
            width: record.width,
            height: record.height,
            record_dpi: record.dpi,
        },
        &record.monitor_key,
        &current_monitors(),
    )
    .ok()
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
