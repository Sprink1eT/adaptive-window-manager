//! `--manual-drag` 人工配合验收（#168 / #178）：真实手拖验证观察器捕获
//! `ManualMoveSizeEnded` 与等待期交互冲突，绝不以程序移动冒充手拖。
//!
//! 步骤（窗体提示同步显示）：
//! 1. 拖动/缩放第一扇提示窗并松开 → 期望写临时库恰一条手动记录；
//! 2. 第二扇窗出现后 4 秒内拖动标题栏 → 期望等待期交互跳过（零写入）；
//! 3. 第三扇窗不触碰 → 期望命中刚手调几何、撤销回原矩形。
use std::time::Duration;

use wm_core::monitor_geometry::{convert_stored_geometry, StoredGeometry};

use crate::ffi::TestWindow;
use crate::harness::{visible_of, within, Harness, Outcome};
use crate::{check, enumerate_monitors, temp_root};
use wm_core::monitor_geometry::CurrentMonitor;

pub(super) fn run() -> i32 {
    wm_win::ensure_per_monitor_v2_aware();
    println!("隔离人工验收 #168 --manual-drag：仅本进程自建提示窗，隔离临时库。");
    println!("请按窗体提示真实拖动/缩放（鼠标拖标题栏或边框），程序不会代拖。");
    let mut failures: Vec<String> = Vec::new();
    let root = temp_root("manual");
    let mut harness = Harness::new(&root.join("adaptive-wm.db"));
    harness.start_observation();
    harness.set_dev(true);

    // 1) 真实手拖第一扇窗 → ManualMoveSizeEnded 写库。
    let mut first = TestWindow::create_prompt(
        "STEP 1: Drag or resize THIS window with the real mouse, then release. \
         (The observer must capture a real manual-move end.)",
        180,
        180,
        760,
        480,
    );
    let manual_outcome =
        harness.wait_outcome(Duration::from_secs(600), "手动调整结束", |o| {
            matches!(o, Outcome::ManualRecorded | Outcome::Skipped(_))
        });
    let stored = harness.store.list_manual_geometry();
    check(
        &mut failures,
        "real_drag_recorded",
        matches!(manual_outcome, Outcome::ManualRecorded) && stored.len() == 1,
        "观察器应捕获真实手动结束并写临时库恰一条",
    );
    println!(
        "手调记录（匿名摘要）：count={} {:?}",
        stored.len(),
        stored
            .first()
            .map(|r| (r.offset_x, r.offset_y, r.width, r.height, r.dpi))
    );
    first.destroy();
    harness.drain_quiet(Duration::from_millis(800));

    if stored.is_empty() {
        println!("失败收尾：第 1 步未记录到手动几何，停止后续步骤。");
        harness.stop_observation();
        drop(harness);
        let _ = std::fs::remove_dir_all(&root);
        return 1;
    }
    let record = stored[0].clone();
    let expected = convert_stored_geometry(
        StoredGeometry {
            offset_x: record.offset_x,
            offset_y: record.offset_y,
            width: record.width,
            height: record.height,
            record_dpi: record.dpi,
        },
        &record.monitor_key,
        &enumerate_monitors()
            .into_iter()
            .map(|m| CurrentMonitor {
                monitor_key: m.monitor_key,
                work_area: m.work_area,
                dpi: m.dpi,
            })
            .collect::<Vec<_>>(),
    )
    .expect("手调记录应可换算到当前显示器");

    // 2) 等待期冲突：新窗出现后 4 秒内真实拖动 → 跳过（零写入）。
    harness.prewrite_delay_ms = 4000;
    let mut second = TestWindow::create_prompt(
        "STEP 2: Within 4 seconds, drag THIS window by its title bar. \
         (Adaptation must be skipped; no program writes.)",
        260,
        240,
        640,
        420,
    );
    let conflict_outcome =
        harness.wait_outcome(Duration::from_secs(600), "等待期冲突判定", |o| {
            matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
        });
    harness.prewrite_delay_ms = 0;
    check(
        &mut failures,
        "wait_conflict_skipped",
        matches!(&conflict_outcome, Outcome::Skipped(c) if c == "user_interacting"),
        "等待期拖动应触发跳过（若显示 Adapted 说明未在 4 秒内真实拖动，请重试）",
    );
    if matches!(conflict_outcome, Outcome::Adapted { .. }) {
        let _ = harness.undo_last();
    }
    second.destroy();
    harness.drain_quiet(Duration::from_millis(800));

    // 3) 干净新窗：命中手调几何 → 撤销回原矩形。
    let mut third = TestWindow::create_prompt(
        "STEP 3: Do not touch this window. (It must jump to your step-1 geometry, then undo.)",
        340,
        300,
        520,
        360,
    );
    let adapt_outcome = harness.wait_outcome(Duration::from_secs(30), "命中手调几何", |o| {
        matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
    });
    let info = harness.last_new.clone().expect("第三扇窗上下文");
    let pre_rect = info.rect.expect("应有适配前矩形");
    check(
        &mut failures,
        "hit_manual_geometry",
        matches!(adapt_outcome, Outcome::Adapted { .. })
            && within(visible_of(&info.identity), expected),
        &format!("回读应达手调几何换算值 {expected:?}"),
    );
    let undo_ok = harness.undo_last() && within(visible_of(&info.identity), pre_rect);
    check(
        &mut failures,
        "undo_restores",
        undo_ok,
        "撤销应还原第三扇窗原矩形",
    );
    third.destroy();
    harness.drain_quiet(Duration::from_millis(600));

    let stopped = harness.stop_observation();
    check(
        &mut failures,
        "shutdown_clean",
        stopped,
        "退出后零监听/零窗口残留",
    );
    drop(harness);
    let _ = std::fs::remove_dir_all(&root);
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
