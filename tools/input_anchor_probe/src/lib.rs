//! Issue #350 独立隔离实验：短对话与长侧栏的输入区结构锚定与同构搜索反例。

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
use crate::fixtures::{
    all_scenarios, evaluate_scenario, synthetic_snapshot_with_shape, SyntheticTreeShape, VIEWPORT,
};
use crate::model::TimingBreakdown;
use crate::report::{CleanupReport, ProbeReport, RuntimeInfo, ScenarioReport};

/// 纯离线模拟运行：零真实窗口、零 UIA，仅用合成匿名结构树验证检测、反例与对照图渲染。
pub fn run_offline_simulation(shape: SyntheticTreeShape) -> (ProbeReport, String) {
    let total_start = Instant::now();
    let mut scenario_reports = Vec::new();
    let mut panels = Vec::new();
    let mode_label = match shape {
        SyntheticTreeShape::WithContainers => "offline-sim-containers",
        SyntheticTreeShape::PrunedStaticContainers => "offline-sim-pruned",
    };

    for fixture in all_scenarios() {
        let sc_start = Instant::now();
        let snapshot = synthetic_snapshot_with_shape(fixture.id, shape);
        let detect_start = Instant::now();
        let (outcome, stats) = detect_from_snapshot(&snapshot);
        let detect_dur = detect_start.elapsed();
        // 核对真值严格发生在检测完成后，且绝不传入 DiagramPanel。
        let (chosen_region, verdict, iou) = evaluate_scenario(fixture.expected, &outcome);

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
            timing: TimingBreakdown {
                page_wait_ms: 0,
                structure_read_ms: 0,
                retry_wait_ms: 0,
                detect_us: detect_dur.as_micros() as u64,
                detect_ms: detect_dur.as_millis() as u64,
                total_ms: sc_start.elapsed().as_millis() as u64,
            },
            outcome,
            chosen_region,
            verdict,
            iou,
            stats,
        });
    }

    let report = ProbeReport {
        viewport: VIEWPORT,
        runtime: RuntimeInfo {
            execution_mode: mode_label,
            host_available: false,
            runtime_source: "synthetic",
            runtime_hresult: None,
            desktop_preflight_ok: false,
            dpi_pmv2_ok: false,
            job_object_assigned: false,
            job_pid_verification_ok: false,
            owned_pid_count: 0,
            same_window_reused: false,
            runner_image: None,
            git_head: None,
        },
        scenarios: scenario_reports,
        cleanup: CleanupReport {
            controller_closed: false,
            host_window_destroyed: false,
            children_exited_gracefully: false,
            temp_profile_removed: false,
            lock_released: false,
        },
        total_elapsed_ms: total_start.elapsed().as_millis() as u64,
    };

    let svg = render_comparison_svg(mode_label, VIEWPORT, &panels);
    (report, svg)
}
