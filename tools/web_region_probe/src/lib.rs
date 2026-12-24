//! Issue #348 独立隔离实验：换边网页容器的非文本结构识别。

pub mod detector;
pub mod diagram;
pub mod fixtures;
pub mod model;
pub mod report;
#[cfg(windows)]
pub mod win_probe;

use std::time::Instant;

use crate::detector::detect_from_snapshot;
use crate::diagram::{render_comparison_svg, DiagramPanel};
use crate::fixtures::{all_scenarios, evaluate_scenario, synthetic_snapshot, VIEWPORT};
use crate::report::{CleanupReport, ProbeReport, RuntimeInfo, ScenarioReport};

/// 纯离线模拟运行：零真实窗口、零 UIA，仅用合成匿名结构树验证检测、核对与对照图渲染。
pub fn run_offline_simulation() -> (ProbeReport, String) {
    let start = Instant::now();
    let mut scenario_reports = Vec::new();
    let mut panels = Vec::new();

    for fixture in all_scenarios() {
        let sc_start = Instant::now();
        let snapshot = synthetic_snapshot(fixture.id);
        let (outcome, stats) = detect_from_snapshot(&snapshot);
        // 核对真值严格发生在检测完成后，且绝不传入 DiagramPanel。
        let (verdict, iou) = evaluate_scenario(fixture.expected, &outcome);

        panels.push(DiagramPanel {
            scenario_code: fixture.id.as_code(),
            title: fixture.id.panel_title(),
            outcome: outcome.clone(),
            stats: stats.clone(),
        });

        scenario_reports.push(ScenarioReport {
            id: fixture.id,
            expected: fixture.expected,
            snapshot_status: snapshot.status,
            attempts: 1,
            elapsed_ms: sc_start.elapsed().as_millis() as u64,
            outcome,
            verdict,
            iou,
            stats,
        });
    }

    let report = ProbeReport {
        viewport: VIEWPORT,
        runtime: RuntimeInfo {
            execution_mode: "offline-sim",
            host_available: false,
            runtime_source: "synthetic",
            runtime_hresult: None,
            desktop_preflight_ok: false,
            dpi_pmv2_ok: false,
            job_object_assigned: false,
            owned_pid_count: 0,
            same_window_reused: false,
            runner_image: None,
            git_head: None,
        },
        scenarios: scenario_reports,
        cleanup: CleanupReport {
            controller_closed: false,
            host_window_destroyed: false,
            temp_profile_removed: false,
            lock_released: false,
        },
        total_elapsed_ms: start.elapsed().as_millis() as u64,
    };

    let svg = render_comparison_svg("offline-sim", VIEWPORT, &panels);
    (report, svg)
}
