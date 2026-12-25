//! 脱敏报告序列化：零外部依赖输出 JSON 与 Markdown 摘要，绝不包含本机路径、文本内容或凭据。

use crate::diagram::render_ascii_panel;
use crate::fixtures::{ChosenRegion, ExpectedTarget, ScenarioId, Verdict};
use crate::model::{DetectionOutcome, Rect, SnapshotStatus, TimingBreakdown, TreeStats};

#[derive(Clone, Debug)]
pub struct RuntimeInfo {
    pub execution_mode: &'static str,
    pub host_available: bool,
    pub runtime_source: &'static str,
    pub runtime_hresult: Option<String>,
    pub desktop_preflight_ok: bool,
    pub dpi_pmv2_ok: bool,
    pub job_object_assigned: bool,
    pub job_pid_verification_ok: bool,
    pub owned_pid_count: usize,
    pub same_window_reused: bool,
    pub runner_image: Option<String>,
    pub git_head: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CleanupReport {
    pub controller_closed: bool,
    pub host_window_destroyed: bool,
    pub children_exited_gracefully: bool,
    pub temp_profile_removed: bool,
    pub lock_released: bool,
}

#[derive(Clone, Debug)]
pub struct ScenarioReport {
    pub id: ScenarioId,
    pub expected: ExpectedTarget,
    pub snapshot_status: SnapshotStatus,
    pub attempts: usize,
    pub timing: TimingBreakdown,
    pub outcome: DetectionOutcome,
    pub chosen_region: ChosenRegion,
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
    pub fn to_sanitized_json(&self) -> String {
        let mut s = String::new();
        s.push_str("{\n");
        s.push_str("  \"issue\": 350,\n");
        s.push_str("  \"production_verified\": false,\n");
        s.push_str("  \"latest_reply_visible\": false,\n");
        s.push_str(&format!(
            "  \"viewport\": {{\"width\": {}, \"height\": {}}},\n",
            self.viewport.width, self.viewport.height
        ));
        s.push_str(&format!(
            "  \"total_elapsed_ms\": {},\n",
            self.total_elapsed_ms
        ));
        s.push_str("  \"runtime\": {\n");
        s.push_str(&format!(
            "    \"execution_mode\": \"{}\",\n",
            escape_json(self.runtime.execution_mode)
        ));
        s.push_str(&format!(
            "    \"host_available\": {},\n",
            self.runtime.host_available
        ));
        s.push_str(&format!(
            "    \"runtime_source\": \"{}\",\n",
            escape_json(self.runtime.runtime_source)
        ));
        s.push_str(&format!(
            "    \"runtime_hresult\": {},\n",
            opt_str_json(self.runtime.runtime_hresult.as_deref())
        ));
        s.push_str(&format!(
            "    \"desktop_preflight_ok\": {},\n",
            self.runtime.desktop_preflight_ok
        ));
        s.push_str(&format!(
            "    \"dpi_pmv2_ok\": {},\n",
            self.runtime.dpi_pmv2_ok
        ));
        s.push_str(&format!(
            "    \"job_object_assigned\": {},\n",
            self.runtime.job_object_assigned
        ));
        s.push_str(&format!(
            "    \"job_pid_verification_ok\": {},\n",
            self.runtime.job_pid_verification_ok
        ));
        s.push_str(&format!(
            "    \"owned_pid_count\": {},\n",
            self.runtime.owned_pid_count
        ));
        s.push_str(&format!(
            "    \"same_window_reused\": {},\n",
            self.runtime.same_window_reused
        ));
        s.push_str(&format!(
            "    \"runner_image\": {},\n",
            opt_str_json(self.runtime.runner_image.as_deref())
        ));
        s.push_str(&format!(
            "    \"git_head\": {}\n",
            opt_str_json(self.runtime.git_head.as_deref())
        ));
        s.push_str("  },\n");

        s.push_str("  \"cleanup\": {\n");
        s.push_str(&format!(
            "    \"controller_closed\": {},\n",
            self.cleanup.controller_closed
        ));
        s.push_str(&format!(
            "    \"host_window_destroyed\": {},\n",
            self.cleanup.host_window_destroyed
        ));
        s.push_str(&format!(
            "    \"children_exited_gracefully\": {},\n",
            self.cleanup.children_exited_gracefully
        ));
        s.push_str(&format!(
            "    \"temp_profile_removed\": {},\n",
            self.cleanup.temp_profile_removed
        ));
        s.push_str(&format!(
            "    \"lock_released\": {}\n",
            self.cleanup.lock_released
        ));
        s.push_str("  },\n");

        s.push_str("  \"scenarios\": [\n");
        for (idx, sc) in self.scenarios.iter().enumerate() {
            let comma = if idx + 1 < self.scenarios.len() {
                ","
            } else {
                ""
            };
            s.push_str("    {\n");
            s.push_str(&format!("      \"id\": \"{}\",\n", sc.id.as_code()));
            s.push_str(&format!(
                "      \"expected_content\": {},\n",
                opt_rect_json(sc.expected.content_side)
            ));
            s.push_str(&format!(
                "      \"expected_sidebar\": {},\n",
                opt_rect_json(sc.expected.sidebar)
            ));
            s.push_str(&format!(
                "      \"snapshot_status\": \"{}\",\n",
                sc.snapshot_status.as_code()
            ));
            s.push_str(&format!("      \"attempts\": {},\n", sc.attempts));
            s.push_str(&format!(
                "      \"timing\": {{\"page_wait_ms\": {}, \"structure_read_ms\": {}, \"retry_wait_ms\": {}, \"detect_us\": {}, \"detect_ms\": {}, \"total_ms\": {}}},\n",
                sc.timing.page_wait_ms,
                sc.timing.structure_read_ms,
                sc.timing.retry_wait_ms,
                sc.timing.detect_us,
                sc.timing.detect_ms,
                sc.timing.total_ms
            ));
            s.push_str(&format!(
                "      \"chosen_region\": \"{}\",\n",
                sc.chosen_region.as_code()
            ));
            s.push_str(&format!(
                "      \"verdict\": \"{}\",\n",
                sc.verdict.as_code()
            ));
            s.push_str(&format!(
                "      \"input_located\": {},\n",
                sc.outcome.input_located()
            ));
            s.push_str(&format!(
                "      \"panel_located\": {},\n",
                sc.outcome.panel_located()
            ));
            s.push_str("      \"latest_reply_visible\": false,\n");
            s.push_str(&format!(
                "      \"iou\": {},\n",
                sc.iou
                    .map_or_else(|| "null".to_string(), |v| format!("{v:.3}"))
            ));
            match &sc.outcome {
                DetectionOutcome::Candidate {
                    panel_bounds,
                    input_bounds,
                    upper_adjacent_bounds,
                    signals,
                } => {
                    s.push_str(&format!(
                        "      \"outcome\": {{\"kind\": \"candidate\", \"verified\": false, \"panel_bounds\": {}, \"input_bounds\": {}, \"upper_adjacent_bounds\": {}, \"signals\": {{\"edit_control_type\": {}, \"panel_source\": \"{}\", \"edit_center_y_pct\": {}, \"above_height_px\": {}, \"below_height_px\": {}, \"total_edit_count\": {}, \"bottom_edit_count\": {}, \"top_edit_count\": {}, \"scrollable_sibling_count\": {}}}}},\n",
                        rect_json(*panel_bounds),
                        rect_json(*input_bounds),
                        rect_json(*upper_adjacent_bounds),
                        signals.edit_control_type,
                        signals.panel_source.as_code(),
                        signals.edit_center_y_pct,
                        signals.above_height_px,
                        signals.below_height_px,
                        signals.total_edit_count,
                        signals.bottom_edit_count,
                        signals.top_edit_count,
                        signals.scrollable_sibling_count
                    ));
                }
                DetectionOutcome::Unknown {
                    reason,
                    located_input_bounds,
                } => {
                    s.push_str(&format!(
                        "      \"outcome\": {{\"kind\": \"unknown\", \"reason\": \"{}\", \"label\": \"{}\", \"located_input_bounds\": {}}},\n",
                        reason.as_code(),
                        escape_json(&reason.display_label()),
                        opt_rect_json(*located_input_bounds)
                    ));
                }
            }
            let hist = sc
                .stats
                .control_type_histogram
                .iter()
                .map(|(ct, count)| format!("[{ct}, {count}]"))
                .collect::<Vec<_>>()
                .join(", ");
            s.push_str(&format!(
                "      \"stats\": {{\"total_nodes\": {}, \"visible_nodes\": {}, \"document_descendants\": {}, \"control_view_document_descendants\": {}, \"raw_view_document_descendants\": {}, \"edit_nodes\": {}, \"control_view_edit_nodes\": {}, \"raw_view_edit_nodes\": {}, \"scrollable_nodes\": {}, \"subpane_nodes\": {}, \"walker_view\": \"{}\", \"max_depth\": {}, \"truncated\": {}, \"control_type_histogram\": [{hist}]}}\n",
                sc.stats.total_nodes,
                sc.stats.visible_nodes,
                sc.stats.document_descendants,
                sc.stats.control_view_document_descendants,
                sc.stats.raw_view_document_descendants,
                sc.stats.edit_nodes,
                sc.stats.control_view_edit_nodes,
                sc.stats.raw_view_edit_nodes,
                sc.stats.scrollable_nodes,
                sc.stats.subpane_nodes,
                sc.stats.walker_view.as_code(),
                sc.stats.max_depth,
                sc.stats.truncated
            ));
            s.push_str(&format!("    }}{comma}\n"));
        }
        s.push_str("  ]\n");
        s.push_str("}\n");
        s
    }

    pub fn to_markdown_summary(&self) -> String {
        let mut md = String::new();
        md.push_str(&format!(
            "## Issue #350 Input-Anchor Probe (`{}`)\n\n",
            self.runtime.execution_mode
        ));
        md.push_str(&format!(
            "- Runtime: `{}`, host_available=`{}`, desktop_preflight=`{}`, dpi_pmv2=`{}`, job_assigned=`{}`, job_pid_verified=`{}`, owned_pids=`{}`, same_window_reused=`{}`\n",
            self.runtime.runtime_source,
            self.runtime.host_available,
            self.runtime.desktop_preflight_ok,
            self.runtime.dpi_pmv2_ok,
            self.runtime.job_object_assigned,
            self.runtime.job_pid_verification_ok,
            self.runtime.owned_pid_count,
            self.runtime.same_window_reused
        ));
        md.push_str(&format!(
            "- Cleanup: controller_closed=`{}`, host_window_destroyed=`{}`, children_exited_gracefully=`{}`, temp_profile_removed=`{}`, lock_released=`{}`\n",
            self.cleanup.controller_closed,
            self.cleanup.host_window_destroyed,
            self.cleanup.children_exited_gracefully,
            self.cleanup.temp_profile_removed,
            self.cleanup.lock_released
        ));
        md.push_str(&format!(
            "- Total elapsed: `{}ms` | `production_verified=false` | `latest_reply_visible=false`\n\n",
            self.total_elapsed_ms
        ));
        md.push_str("| Scenario | Schematic | Region | Verdict | Input / Panel / Reply | View (ctrl/raw doc, edits) | Wait / Read / Retry / Detect | Attempts |\n");
        md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");
        for sc in &self.scenarios {
            let ascii = render_ascii_panel(&sc.outcome, self.viewport);
            md.push_str(&format!(
                "| `{}` | `{}` | `{}` | `{}` | `{}` / `{}` / `false` | `{}` ({}/{}, {} edits) | `{}ms` / `{}ms` / `{}ms` / `{}us` | `{}` |\n",
                sc.id.as_code(),
                ascii,
                sc.chosen_region.as_code(),
                sc.verdict.as_code(),
                sc.outcome.input_located(),
                sc.outcome.panel_located(),
                sc.stats.walker_view.as_code(),
                sc.stats.control_view_document_descendants,
                sc.stats.raw_view_document_descendants,
                sc.stats.edit_nodes,
                sc.timing.page_wait_ms,
                sc.timing.structure_read_ms,
                sc.timing.retry_wait_ms,
                sc.timing.detect_us,
                sc.attempts
            ));
        }
        md
    }
}

fn rect_json(r: Rect) -> String {
    format!(
        "{{\"x\": {}, \"y\": {}, \"width\": {}, \"height\": {}}}",
        r.x, r.y, r.width, r.height
    )
}

fn opt_rect_json(r: Option<Rect>) -> String {
    r.map_or_else(|| "null".to_string(), rect_json)
}

fn opt_str_json(s: Option<&str>) -> String {
    s.map_or_else(|| "null".to_string(), |v| format!("\"{}\"", escape_json(v)))
}

fn escape_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}
