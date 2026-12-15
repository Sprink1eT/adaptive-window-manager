//! #168 隔离自动验收（仅供主管理在测量锁下显式运行，执行者只编译不运行）：
//! 仅观察/写入本进程自建靶窗（钩子 `idProcess` = 本进程），隔离临时库，
//! 绝不触碰外部用户窗、绝不注入任何合成输入（前台对照只用系统前台 API）。
//!
//! 模式：`--auto` 全自动机械验收；`--manual-drag` 人工拖动配合（见 manual 模块）。
#[path = "auto_fit_check/ffi.rs"]
mod ffi;
#[path = "auto_fit_check/harness.rs"]
mod harness;
#[path = "auto_fit_check/manual.rs"]
mod manual;

use std::path::PathBuf;
use std::time::Duration;

use wm_core::frame_geometry::Rect;
use wm_core::monitor_geometry::{convert_stored_geometry, CurrentMonitor, StoredGeometry};
use wm_store::ManualGeometry;
use wm_win::window_actions::enumerate_monitors;

use harness::{visible_of, within, Harness, Outcome};

use ffi::TestWindow;

fn temp_root(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "AdaptiveWM-auto-fit-check-{tag}-{}",
        std::process::id()
    ))
}

fn check(failures: &mut Vec<String>, name: &str, cond: bool, detail: &str) {
    if cond {
        println!("PASS {name}：{detail}");
    } else {
        println!("FAIL {name}：{detail}");
        failures.push(format!("{name}:{detail}"));
    }
}

fn run_auto() -> i32 {
    wm_win::ensure_per_monitor_v2_aware();
    println!(
        "隔离自动验收 #168 --auto：仅本进程自建靶窗 + 隔离临时库，绝不触碰外部窗口、绝不注入输入。"
    );
    let mut failures: Vec<String> = Vec::new();
    let root1 = temp_root("main");
    let root2 = temp_root("b");
    let mut harness = Harness::new(&root1.join("adaptive-wm.db"));
    harness.start_observation();

    // 前置探针：取得本进程应用键与所在显示器信息后销毁。
    let mut probe = TestWindow::create_target(60, 60, 520, 360);
    let _ = harness.wait_outcome(Duration::from_secs(10), "探针窗出现", |o| {
        matches!(o, Outcome::Skipped(_) | Outcome::Adapted { .. })
    });
    let probe_info = harness.last_new.clone().expect("探针应产出新窗上下文");
    let probe_monitor = harness.last_monitor.clone().expect("探针应取得显示器信息");
    let app_key = probe_info.app_key.clone().expect("探针应取得应用键");
    println!(
        "探针：app_key={app_key} monitor_key={} dpi={:?} work_area={:?}",
        probe_monitor.monitor_key, probe_monitor.dpi, probe_monitor.work_area
    );
    probe.destroy();
    harness.drain_quiet(Duration::from_millis(700));

    let cur_dpi = probe_monitor.dpi.expect("探针 DPI 应可核实");
    let work = probe_monitor.work_area;
    let good_record = ManualGeometry {
        app_key: app_key.clone(),
        offset_x: 120,
        offset_y: 90,
        width: 880,
        height: 620,
        dpi: cur_dpi,
        monitor_key: probe_monitor.monitor_key.clone(),
    };
    let good_target = Rect {
        x: work.x + 120,
        y: work.y + 90,
        width: 880,
        height: 620,
    };
    harness.put_and_seed(good_record.clone());

    // 1) 开发开关默认关闭：有缓存也不写窗、零撤销。
    let mut a1 = TestWindow::create_target(300, 250, 520, 360);
    let out1 = harness.wait_outcome(Duration::from_secs(10), "关闭态新窗判定", |o| {
        matches!(o, Outcome::Skipped(_))
    });
    let a1_info = harness.last_new.clone().expect("关闭态新窗上下文");
    harness.drain_quiet(Duration::from_millis(500));
    check(
        &mut failures,
        "default_off",
        matches!(&out1, Outcome::Skipped(c) if c == "switch_disabled")
            && harness.writes == 0
            && !harness.can_undo()
            && within(
                visible_of(&a1_info.identity),
                a1_info.rect.expect("应有原矩形"),
            ),
        "关闭时零写入、零撤销、原矩形未变",
    );
    a1.destroy();
    harness.drain_quiet(Duration::from_millis(400));

    // 2) 显式启用：连续三次新开适配 + 逐次撤销。
    harness.set_dev(true);
    for round in 1..=3 {
        let mut win = TestWindow::create_target(320, 260, 520, 360);
        let out = harness.wait_outcome(Duration::from_secs(10), "启用态适配", |o| {
            matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
        });
        let info = harness.last_new.clone().expect("适配窗上下文");
        let pre_rect = info.rect.expect("应有适配前矩形");
        let adapted_ok = matches!(out, Outcome::Adapted { .. })
            && within(visible_of(&info.identity), good_target);
        check(
            &mut failures,
            &format!("adapt_{round}"),
            adapted_ok,
            &format!("回读应达预期几何 {good_target:?}，实际判定 {out:?}"),
        );
        let undo_ok = harness.undo_last() && within(visible_of(&info.identity), pre_rect);
        check(
            &mut failures,
            &format!("undo_{round}"),
            undo_ok,
            "撤销应逐次还原原位置与尺寸",
        );
        win.destroy();
        harness.drain_quiet(Duration::from_millis(400));
    }
    let missed = harness
        .adapt_elapsed
        .iter()
        .filter(|ms| **ms >= 100)
        .count();
    println!(
        "事件到回读耗时(ms)：{:?}（<100ms 目标未达次数={missed}，单列不计失败）",
        harness.adapt_elapsed
    );

    // 3) 关→重开不追溯已有窗，其后新窗才适配。
    harness.set_dev(false);
    let mut a_off = TestWindow::create_target(360, 280, 520, 360);
    let _ = harness.wait_outcome(Duration::from_secs(10), "关闭态窗登记", |o| {
        matches!(o, Outcome::Skipped(_))
    });
    let off_info = harness.last_new.clone().expect("关闭态窗上下文");
    let writes_before = harness.writes;
    harness.set_dev(true);
    harness.drain_quiet(Duration::from_millis(900));
    check(
        &mut failures,
        "no_retroactive",
        harness.writes == writes_before
            && within(
                visible_of(&off_info.identity),
                off_info.rect.expect("应有原矩形"),
            ),
        "重开后已有窗保持原状、零追溯写入",
    );
    let mut a_new = TestWindow::create_target(380, 300, 520, 360);
    let out_new = harness.wait_outcome(Duration::from_secs(10), "重开后新窗适配", |o| {
        matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
    });
    check(
        &mut failures,
        "after_reopen_new",
        matches!(out_new, Outcome::Adapted { .. }),
        "重开只处理之后的新窗",
    );
    let _ = harness.undo_last();
    a_off.destroy();
    a_new.destroy();
    harness.drain_quiet(Duration::from_millis(400));

    // 4) 空缓存（隔离空库模拟无缓存应用 B）：同进程 exe 同键，跨应用隔离
    //    由 wm-core 策略与 wm-store 单测覆盖，此处验空缓存整链跳过。
    harness.stop_observation();
    let mut harness_b = Harness::new(&root2.join("adaptive-wm.db"));
    harness_b.start_observation();
    harness_b.set_dev(true);
    let mut win_b = TestWindow::create_target(420, 320, 520, 360);
    let out_b = harness_b.wait_outcome(Duration::from_secs(10), "空缓存新窗判定", |o| {
        matches!(o, Outcome::Skipped(_))
    });
    let b_info = harness_b.last_new.clone().expect("B 窗上下文");
    check(
        &mut failures,
        "empty_cache_b",
        matches!(&out_b, Outcome::Skipped(c) if c == "no_cached_geometry")
            && harness_b.writes == 0
            && within(
                visible_of(&b_info.identity),
                b_info.rect.expect("应有原矩形"),
            ),
        "空缓存保持原状（隔离空库模拟应用 B）",
    );
    win_b.destroy();
    harness_b.stop_observation();

    // 5) 原屏离线：记录指向不存在的显示器 → 跳过、零写入、撤销栈深度不变。
    let offline_depth = harness.undo.summary().history_depth;
    let mut offline_record = good_record.clone();
    offline_record.monitor_key = "mon_deadbeefdeadbeef".to_owned();
    harness.put_and_seed(offline_record);
    let mut win_off = TestWindow::create_target(440, 340, 520, 360);
    let out_off = harness.wait_outcome(Duration::from_secs(10), "离线屏新窗判定", |o| {
        matches!(o, Outcome::Skipped(_))
    });
    let off2_info = harness.last_new.clone().expect("离线窗上下文");
    check(
        &mut failures,
        "monitor_offline",
        matches!(&out_off, Outcome::Skipped(c) if c == "monitor_offline")
            && harness.undo.summary().history_depth == offline_depth
            && within(
                visible_of(&off2_info.identity),
                off2_info.rect.expect("应有原矩形"),
            ),
        "拔屏（键不存在）跳过且不回退、不夹紧",
    );
    win_off.destroy();
    harness.put_and_seed(good_record.clone());
    harness.drain_quiet(Duration::from_millis(400));

    // 6) 混合 DPI 双向换算可达 + 超 1px 越界跳过。
    let seed_dpi = if cur_dpi > 96 { 96 } else { 144 };
    let seed_w = ((i64::from(work.width) / 2) * i64::from(seed_dpi) / i64::from(cur_dpi)) as i32;
    let seed_h = ((i64::from(work.height) / 2) * i64::from(seed_dpi) / i64::from(cur_dpi)) as i32;
    let mixed_record = ManualGeometry {
        app_key: app_key.clone(),
        offset_x: 0,
        offset_y: 0,
        width: seed_w.max(1),
        height: seed_h.max(1),
        dpi: seed_dpi,
        monitor_key: probe_monitor.monitor_key.clone(),
    };
    let expected_mixed = convert_stored_geometry(
        StoredGeometry {
            offset_x: 0,
            offset_y: 0,
            width: mixed_record.width,
            height: mixed_record.height,
            record_dpi: seed_dpi,
        },
        &mixed_record.monitor_key,
        &enumerate_monitors()
            .into_iter()
            .map(|m| CurrentMonitor {
                monitor_key: m.monitor_key,
                work_area: m.work_area,
                dpi: m.dpi,
            })
            .collect::<Vec<_>>(),
    )
    .expect("混合 DPI 预期几何应可换算");
    harness.put_and_seed(mixed_record);
    let mut win_mix = TestWindow::create_target(300, 200, 520, 360);
    let out_mix = harness.wait_outcome(Duration::from_secs(10), "混合 DPI 适配", |o| {
        matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
    });
    let mix_info = harness.last_new.clone().expect("混合 DPI 窗上下文");
    check(
        &mut failures,
        "mixed_dpi",
        matches!(out_mix, Outcome::Adapted { .. })
            && within(visible_of(&mix_info.identity), expected_mixed),
        &format!("{seed_dpi}->{cur_dpi} 回读应达预期 {expected_mixed:?}"),
    );
    let _ = harness.undo_last();
    win_mix.destroy();
    harness.drain_quiet(Duration::from_millis(400));

    let mut edge_record = good_record.clone();
    edge_record.offset_x = work.width - 100 + 1;
    edge_record.offset_y = 0;
    edge_record.width = 100;
    edge_record.height = 100;
    harness.put_and_seed(edge_record);
    let mut win_edge = TestWindow::create_target(300, 200, 520, 360);
    let out_edge = harness.wait_outcome(Duration::from_secs(10), "越界新窗判定", |o| {
        matches!(o, Outcome::Skipped(_))
    });
    check(
        &mut failures,
        "one_px_out",
        matches!(&out_edge, Outcome::Skipped(c) if c == "out_of_work_area"),
        "超 1px 越界跳过不夹紧",
    );
    win_edge.destroy();
    harness.put_and_seed(good_record.clone());
    harness.drain_quiet(Duration::from_millis(400));

    // 7) 前台/焦点不被夺走：独立活跃输入靶窗对照。
    let mut active = ffi::TestWindow::create_button(900, 120, 220, 80);
    let _ = harness.wait_outcome(Duration::from_secs(10), "活跃靶窗出现", |o| {
        matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
    });
    let set_ok = ffi::try_activate(active.handle());
    std::thread::sleep(Duration::from_millis(250));
    let fg_before = ffi::foreground_window();
    let focus_before = ffi::focus_window();
    let mut win_focus = TestWindow::create_target(300, 200, 520, 360);
    let out_focus = harness.wait_outcome(Duration::from_secs(10), "焦点对照适配", |o| {
        matches!(o, Outcome::Adapted { .. } | Outcome::Skipped(_))
    });
    let fg_after = ffi::foreground_window();
    let focus_after = ffi::focus_window();
    check(
        &mut failures,
        "focus_kept",
        matches!(out_focus, Outcome::Adapted { .. })
            && fg_before.same(&fg_after)
            && focus_before.same(&focus_after)
            && !fg_after.same(&win_focus.handle()),
        &format!("适配后前台/焦点与适配前一致且非靶窗（置前台被系统接受={set_ok}）"),
    );
    // 等待期交互现查（未触碰键鼠的程序内对照；真实冲突见 --manual-drag）。
    if let Some(info) = harness.last_new.clone() {
        let wait_state = harness
            .runtime
            .as_ref()
            .and_then(|rt| rt.wait_interaction_state(&info.window).ok());
        println!("等待期交互现查（未注入输入）：{wait_state:?}（Observed 多为运行期真实键鼠活动，属如实记录）");
    }
    let _ = harness.undo_last();
    win_focus.destroy();
    active.destroy();
    harness.drain_quiet(Duration::from_millis(400));

    // 清理：停观察、断言零监听，临时库目录回收。
    let stopped = harness.stop_observation();
    check(
        &mut failures,
        "shutdown_clean",
        stopped,
        "退出后零监听/零窗口",
    );
    drop(harness);
    let _ = std::fs::remove_dir_all(&root1);
    let _ = std::fs::remove_dir_all(&root2);

    if failures.is_empty() {
        println!("隔离自动验收 --auto：全部通过（事件到回读耗时单列见上）");
        println!("未验项：等待期真实交互冲突与手动拖动结束分支见 --manual-drag（人工配合）。");
        0
    } else {
        println!(
            "隔离自动验收 --auto：失败 {} 项：{failures:?}",
            failures.len()
        );
        1
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = if args.iter().any(|a| a == "--manual-drag") {
        manual::run()
    } else {
        run_auto()
    };
    std::process::exit(code);
}
