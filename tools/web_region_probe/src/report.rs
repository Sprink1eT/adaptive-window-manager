//! 脱敏报告输出模块：手写零依赖 JSON 与 Markdown 摘要序列化器。
//! 绝不输出本机路径、用户名、窗口标题或页面文本，仅记录匿名计数、几何边界、耗时与清理状态。

use crate::fixtures::{is_expected_behavior, ExpectedOutcome, ScenarioId, Verdict};
use crate::model::{DetectionOutcome, Rect, SnapshotStatus, TreeStats};

#[derive(Clone, Debug)]
pub struct RuntimeInfo {
    pub execution_mode: &'static str,
    pub host_available: bool,
    pub runtime_source: &'static str,
    pub runtime_hresult: Option<String>,
    pub desktop_preflight_ok: bool,
    pub dpi_pmv2_ok: bool,
    pub job_object_assigned: bool,
    pub owned_pid_count: usize,
    pub same_window_reused: bool,
    pub runner_image: Option<String>,
    pub git_head: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CleanupReport {
    pub controller_closed: bool,
    pub host_window_destroyed: bool,
    pub temp_profile_removed: bool,
    pub lock_released: bool,
}

#[derive(Clone, Debug)]
pub struct ScenarioReport {
    pub id: ScenarioId,
    pub expected: ExpectedOutcome,
    pub snapshot_status: SnapshotStatus,
    pub attempts: usize,
    pub elapsed_ms: u64,
    pub outcome: DetectionOutcome,
    pub verdict: Verdict,
    pub iou: Option<f64>,
    pub stats: TreeStats,
}

#[derive(Clone, Debug)]
pub struct ProbeReport {
    pub viewport: Rect,
    pub runtime: RuntimeInfo,
    pub scenarios: Vec<ScenarioReport>,
    pub cleanup: CleanupReport,
    pub total_elapsed_ms: u64,
}

impl ProbeReport {
    /// 生成脱敏 JSON 报告，供终端与 CI 日志审阅。
    pub fn to_sanitized_json(&self) -> String {
        let mut out = String::with_capacity(4096);
        out.push_str("{\n");
        out.push_str("  \"experiment\": \"issue-348-web-region-probe\",\n");
        out.push_str("  \"production_verified\": false,\n");
        out.push_str("  \"note\": \"Unverified structural candidate only; never implies production Verified or ChatGPT support.\",\n");
        out.push_str(&format!(
            "  \"viewport\": {{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}},\n",
            self.viewport.x, self.viewport.y, self.viewport.width, self.viewport.height
        ));
        out.push_str("  \"runtime\": {\n");
        out.push_str(&format!(
            "    \"execution_mode\": {},\n",
            json_str(self.runtime.execution_mode)
        ));
        out.push_str(&format!(
            "    \"host_available\": {},\n",
            self.runtime.host_available
        ));
        out.push_str(&format!(
            "    \"runtime_source\": {},\n",
            json_str(self.runtime.runtime_source)
        ));
        out.push_str(&format!(
            "    \"runtime_hresult\": {},\n",
            json_opt_str(self.runtime.runtime_hresult.as_deref())
        ));
        out.push_str(&format!(
            "    \"desktop_preflight_ok\": {},\n",
            self.runtime.desktop_preflight_ok
        ));
        out.push_str(&format!(
            "    \"dpi_pmv2_ok\": {},\n",
            self.runtime.dpi_pmv2_ok
        ));
        out.push_str(&format!(
            "    \"job_object_assigned\": {},\n",
            self.runtime.job_object_assigned
        ));
        out.push_str(&format!(
            "    \"owned_pid_count\": {},\n",
            self.runtime.owned_pid_count
        ));
        out.push_str(&format!(
            "    \"same_window_reused\": {},\n",
            self.runtime.same_window_reused
        ));
        out.push_str(&format!(
            "    \"runner_image\": {},\n",
            json_opt_str(self.runtime.runner_image.as_deref())
        ));
        out.push_str(&format!(
            "    \"git_head\": {}\n",
            json_opt_str(self.runtime.git_head.as_deref())
        ));
        out.push_str("  },\n");

        out.push_str("  \"scenarios\": [\n");
        for (idx, sc) in self.scenarios.iter().enumerate() {
            out.push_str("    {\n");
            out.push_str(&format!(
                "      \"scenario\": {},\n",
                json_str(sc.id.as_code())
            ));
            out.push_str(&format!(
                "      \"expected\": {},\n",
                format_expected_json(sc.expected)
            ));
            out.push_str(&format!(
                "      \"snapshot_status\": {},\n",
                json_str(sc.snapshot_status.as_code())
            ));
            out.push_str(&format!("      \"attempts\": {},\n", sc.attempts));
            out.push_str(&format!("      \"elapsed_ms\": {},\n", sc.elapsed_ms));
            out.push_str(&format!(
                "      \"verdict\": {},\n",
                json_str(sc.verdict.as_code())
            ));
            out.push_str(&format!(
                "      \"matches_expected\": {},\n",
                is_expected_behavior(sc.expected, sc.verdict)
            ));
            out.push_str(&format!("      \"iou\": {},\n", json_opt_f64(sc.iou)));
            out.push_str(&format!(
                "      \"outcome\": {},\n",
                format_outcome_json(&sc.outcome)
            ));
            out.push_str(&format!(
                "      \"stats\": {}\n",
                format_stats_json(&sc.stats)
            ));
            if idx + 1 < self.scenarios.len() {
                out.push_str("    },\n");
            } else {
                out.push_str("    }\n");
            }
        }
        out.push_str("  ],\n");

        out.push_str("  \"cleanup\": {\n");
        out.push_str(&format!(
            "    \"controller_closed\": {},\n",
            self.cleanup.controller_closed
        ));
        out.push_str(&format!(
            "    \"host_window_destroyed\": {},\n",
            self.cleanup.host_window_destroyed
        ));
        out.push_str(&format!(
            "    \"temp_profile_removed\": {},\n",
            self.cleanup.temp_profile_removed
        ));
        out.push_str(&format!(
            "    \"lock_released\": {}\n",
            self.cleanup.lock_released
        ));
        out.push_str("  },\n");
        out.push_str(&format!(
            "  \"total_elapsed_ms\": {}\n",
            self.total_elapsed_ms
        ));
        out.push_str("}\n");
        out
    }

    /// 生成适合写入 `$GITHUB_STEP_SUMMARY` 的脱敏 Markdown 摘要。
    pub fn to_markdown_summary(&self) -> String {
        let mut md = String::with_capacity(2048);
        md.push_str("## Issue #348 Isolated Web Region Probe Summary\n\n");
        md.push_str(&format!(
            "- Mode: `{}` | Host available: `{}` | Runtime source: `{}`",
            self.runtime.execution_mode, self.runtime.host_available, self.runtime.runtime_source
        ));
        if let Some(hr) = &self.runtime.runtime_hresult {
            md.push_str(&format!(" (`{hr}`)"));
        }
        md.push('\n');
        md.push_str(&format!(
            "- Viewport: `{}x{}` | Same window reused: `{}` | Owned PIDs: `{}` | Total elapsed: `{} ms`\n",
            self.viewport.width,
            self.viewport.height,
            self.runtime.same_window_reused,
            self.runtime.owned_pid_count,
            self.total_elapsed_ms
        ));
        md.push_str(&format!(
            "- Cleanup: controller_closed=`{}`, host_window_destroyed=`{}`, temp_profile_removed=`{}`, lock_released=`{}`\n",
            self.cleanup.controller_closed,
            self.cleanup.host_window_destroyed,
            self.cleanup.temp_profile_removed,
            self.cleanup.lock_released
        ));
        md.push_str(
            "- Disclaimer: All detections are unverified structural candidates only (never production `Verified`, and never imply ChatGPT or external app support).\n\n",
        );

        md.push_str(
            "| Scenario | Verdict | Outcome | IoU | Nodes (vis/scroll/subpanes) | DocDesc (ctrl/raw, view) | Attempts | Elapsed (ms) |\n",
        );
        md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");
        for sc in &self.scenarios {
            let outcome_desc = match &sc.outcome {
                DetectionOutcome::Candidate { bounds, signals } => format!(
                    "candidate({},{},{}x{}, ct={}, w={}%)",
                    bounds.x,
                    bounds.y,
                    bounds.width,
                    bounds.height,
                    signals.control_type,
                    signals.width_ratio_pct
                ),
                DetectionOutcome::Unknown(reason) => format!("unknown({})", reason.display_label()),
            };
            let iou_desc = sc
                .iou
                .map_or_else(|| "-".to_string(), |v| format!("{v:.3}"));
            md.push_str(&format!(
                "| `{}` | `{}` | `{}` | {} | {} ({}/{}/{}) | {} ({}/{}, `{}`) | {} | {} |\n",
                sc.id.as_code(),
                sc.verdict.as_code(),
                outcome_desc,
                iou_desc,
                sc.stats.total_nodes,
                sc.stats.visible_nodes,
                sc.stats.scrollable_nodes,
                sc.stats.scrollable_subpanes,
                sc.stats.document_descendants,
                sc.stats.control_view_document_descendants,
                sc.stats.raw_view_document_descendants,
                sc.stats.walker_view.as_code(),
                sc.attempts,
                sc.elapsed_ms
            ));
        }

        md
    }
}

fn format_expected_json(expected: ExpectedOutcome) -> String {
    match expected {
        ExpectedOutcome::SinglePane(r) => format!(
            "{{\"kind\":\"single_pane\",\"rect\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}}}",
            r.x, r.y, r.width, r.height
        ),
        ExpectedOutcome::ExpectUnknown => "{\"kind\":\"expect_unknown\"}".to_string(),
    }
}

fn format_outcome_json(outcome: &DetectionOutcome) -> String {
    match outcome {
        DetectionOutcome::Candidate { bounds, signals } => format!(
            "{{\"kind\":\"candidate\",\"verified\":false,\"bounds\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}},\"signals\":{{\"control_type\":{},\"vertically_scrollable\":{},\"vertical_view_size\":{},\"visible_child_count\":{},\"stacked_child_rows\":{},\"width_ratio_pct\":{}}}}}",
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            signals.control_type,
            signals.vertically_scrollable,
            json_opt_f64(signals.vertical_view_size),
            signals.visible_child_count,
            signals.stacked_child_rows,
            signals.width_ratio_pct
        ),
        DetectionOutcome::Unknown(reason) => format!(
            "{{\"kind\":\"unknown\",\"reason\":{},\"detail\":{}}}",
            json_str(reason.as_code()),
            json_str(&reason.display_label())
        ),
    }
}

fn format_stats_json(stats: &TreeStats) -> String {
    let mut hist = String::from("[");
    for (idx, (ct, count)) in stats.control_type_histogram.iter().enumerate() {
        if idx > 0 {
            hist.push(',');
        }
        hist.push_str(&format!("[{ct},{count}]"));
    }
    hist.push(']');
    format!(
        "{{\"total_nodes\":{},\"visible_nodes\":{},\"scrollable_nodes\":{},\"scrollable_subpanes\":{},\"document_descendants\":{},\"control_view_document_descendants\":{},\"raw_view_document_descendants\":{},\"walker_view\":{},\"max_depth\":{},\"truncated\":{},\"control_type_histogram\":{}}}",
        stats.total_nodes,
        stats.visible_nodes,
        stats.scrollable_nodes,
        stats.scrollable_subpanes,
        stats.document_descendants,
        stats.control_view_document_descendants,
        stats.raw_view_document_descendants,
        json_str(stats.walker_view.as_code()),
        stats.max_depth,
        stats.truncated,
        hist
    )
}

fn json_opt_f64(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.3}"),
        _ => "null".to_string(),
    }
}

fn json_opt_str(value: Option<&str>) -> String {
    match value {
        Some(s) => json_str(s),
        None => "null".to_string(),
    }
}

fn json_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
