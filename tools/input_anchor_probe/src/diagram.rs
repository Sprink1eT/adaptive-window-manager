//! 纯确定性矢量对照图渲染器：
//! - 仅接收 `DetectionOutcome` 与匿名统计 `TreeStats`，绝不接收真值、文本或截屏数据。
//! - 显式标注“未核实候选（非生产 Verified）”与“最新回复可见=false”，并区分“仅找到输入框”与“找到面板候选”。

use crate::model::{DetectionOutcome, Rect, TreeStats};

/// 单个面板的匿名渲染输入。
pub struct DiagramPanel {
    pub scenario_code: &'static str,
    pub title: &'static str,
    pub outcome: DetectionOutcome,
    pub stats: TreeStats,
}

/// 渲染 3 列网格的合成结构对照 SVG（不含截图，仅绘固定外框与检测结果）。
pub fn render_comparison_svg(mode_label: &str, viewport: Rect, panels: &[DiagramPanel]) -> String {
    let cols = 3usize;
    let rows = panels.len().div_ceil(cols).max(1);
    let panel_w = 320.0_f64;
    let panel_h = 213.0_f64;
    let gap_x = 24.0_f64;
    let gap_y = 66.0_f64;
    let margin_x = 24.0_f64;
    let header_h = 68.0_f64;
    let footer_h = 28.0_f64;

    let canvas_w = margin_x * 2.0 + cols as f64 * panel_w + (cols.saturating_sub(1)) as f64 * gap_x;
    let canvas_h =
        header_h + rows as f64 * panel_h + (rows.saturating_sub(1)) as f64 * gap_y + footer_h;

    let scale_x = panel_w / viewport.width.max(1) as f64;
    let scale_y = panel_h / viewport.height.max(1) as f64;

    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{canvas_w:.0}\" height=\"{canvas_h:.0}\" viewBox=\"0 0 {canvas_w:.0} {canvas_h:.0}\" font-family=\"ui-sans-serif, system-ui, sans-serif\">\n"
    ));
    out.push_str(&format!(
        "  <rect width=\"{canvas_w:.0}\" height=\"{canvas_h:.0}\" fill=\"#f8fafc\"/>\n"
    ));
    out.push_str(&format!(
        "  <text x=\"{margin_x:.0}\" y=\"28\" font-size=\"15\" font-weight=\"700\" fill=\"#0f172a\">Issue #350 Input-Anchor Detection ({}) — Fixed {}x{} Frame</text>\n",
        escape_xml(mode_label),
        viewport.width,
        viewport.height
    ));
    out.push_str(&format!(
        "  <text x=\"{margin_x:.0}\" y=\"49\" font-size=\"11\" fill=\"#475569\">Unverified candidates only (production_verified=false, latest_reply_visible=false). Rendered strictly from detector outputs — no ground truth or screenshots.</text>\n"
    ));

    for (idx, panel) in panels.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let ox = margin_x + col as f64 * (panel_w + gap_x);
        let oy = header_h + row as f64 * (panel_h + gap_y);

        out.push_str(&format!(
            "  <text x=\"{ox:.1}\" y=\"{:.1}\" font-size=\"11\" font-weight=\"600\" fill=\"#1e293b\">{}</text>\n",
            oy - 10.0,
            escape_xml(panel.title)
        ));
        out.push_str(&format!(
            "  <rect x=\"{ox:.1}\" y=\"{oy:.1}\" width=\"{panel_w:.1}\" height=\"{panel_h:.1}\" fill=\"#ffffff\" stroke=\"#64748b\" stroke-width=\"1.5\"/>\n"
        ));

        match &panel.outcome {
            DetectionOutcome::Candidate {
                panel_bounds,
                input_bounds,
                upper_adjacent_bounds,
                signals,
            } => {
                let px = ox + panel_bounds.x as f64 * scale_x;
                let py = oy + panel_bounds.y as f64 * scale_y;
                let pw = panel_bounds.width as f64 * scale_x;
                let ph = panel_bounds.height as f64 * scale_y;

                out.push_str(&format!(
                    "  <rect x=\"{px:.1}\" y=\"{py:.1}\" width=\"{pw:.1}\" height=\"{ph:.1}\" fill=\"#dbeafe\" fill-opacity=\"0.65\" stroke=\"#2563eb\" stroke-width=\"2\" stroke-dasharray=\"6,3\"/>\n"
                ));

                if upper_adjacent_bounds.is_valid() {
                    let ux = ox + upper_adjacent_bounds.x as f64 * scale_x;
                    let uy = oy + upper_adjacent_bounds.y as f64 * scale_y;
                    let uw = upper_adjacent_bounds.width as f64 * scale_x;
                    let uh = upper_adjacent_bounds.height as f64 * scale_y;
                    out.push_str(&format!(
                        "  <rect x=\"{ux:.1}\" y=\"{uy:.1}\" width=\"{uw:.1}\" height=\"{uh:.1}\" fill=\"none\" stroke=\"#60a5fa\" stroke-width=\"1\" stroke-dasharray=\"3,3\"/>\n"
                    ));
                }

                let ix = ox + input_bounds.x as f64 * scale_x;
                let iy = oy + input_bounds.y as f64 * scale_y;
                let iw = input_bounds.width as f64 * scale_x;
                let ih = input_bounds.height as f64 * scale_y;
                out.push_str(&format!(
                    "  <rect x=\"{ix:.1}\" y=\"{iy:.1}\" width=\"{iw:.1}\" height=\"{ih:.1}\" fill=\"#2563eb\" fill-opacity=\"0.85\" stroke=\"#1d4ed8\" stroke-width=\"1.2\"/>\n"
                ));

                let label_x = px + pw / 2.0;
                let label_y = (py + 22.0).min(oy + panel_h - 40.0);
                out.push_str(&format!(
                    "  <text x=\"{label_x:.1}\" y=\"{label_y:.1}\" text-anchor=\"middle\" font-size=\"10\" font-weight=\"700\" fill=\"#1e3a8a\">CANDIDATE (unverified)</text>\n"
                ));
                out.push_str(&format!(
                    "  <text x=\"{label_x:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"9\" fill=\"#1e40af\">{} | y={}%</text>\n",
                    label_y + 13.0,
                    signals.panel_source.as_code(),
                    signals.edit_center_y_pct
                ));
            }
            DetectionOutcome::Unknown {
                reason,
                located_input_bounds,
            } => {
                if let Some(input_bounds) = located_input_bounds {
                    let ix = ox + input_bounds.x as f64 * scale_x;
                    let iy = oy + input_bounds.y as f64 * scale_y;
                    let iw = input_bounds.width as f64 * scale_x;
                    let ih = input_bounds.height as f64 * scale_y;
                    out.push_str(&format!(
                        "  <rect x=\"{ix:.1}\" y=\"{iy:.1}\" width=\"{iw:.1}\" height=\"{ih:.1}\" fill=\"#f59e0b\" fill-opacity=\"0.7\" stroke=\"#b45309\" stroke-width=\"1.2\"/>\n"
                    ));
                }
                let cx = ox + panel_w / 2.0;
                let cy = oy + panel_h / 2.0;
                out.push_str(&format!(
                    "  <text x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"12\" font-weight=\"700\" fill=\"#64748b\">UNKNOWN</text>\n",
                    cy - 4.0
                ));
                out.push_str(&format!(
                    "  <text x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"9.5\" fill=\"#475569\">{}</text>\n",
                    cy + 12.0,
                    escape_xml(&reason.display_label())
                ));
                if located_input_bounds.is_some() {
                    out.push_str(&format!(
                        "  <text x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"9\" fill=\"#b45309\">INPUT ONLY (no chat candidate)</text>\n",
                        cy + 26.0
                    ));
                }
            }
        }

        let meta_y = oy + panel_h + 15.0;
        let meta = format!(
            "{} | view={} | edits={} | doc={} | panes={}",
            panel.scenario_code,
            panel.stats.walker_view.as_code(),
            panel.stats.edit_nodes,
            panel.stats.document_descendants,
            panel.stats.subpane_nodes
        );
        out.push_str(&format!(
            "  <text x=\"{ox:.1}\" y=\"{meta_y:.1}\" font-size=\"8.8\" fill=\"#64748b\">{}</text>\n",
            escape_xml(&meta)
        ));
    }

    out.push_str("</svg>\n");
    out
}

/// 生成无需渲染 SVG 即可一眼看懂的文本示意框（严格由检测结果驱动，不读取真值）。
pub fn render_ascii_panel(outcome: &DetectionOutcome, viewport: Rect) -> String {
    match outcome {
        DetectionOutcome::Candidate {
            panel_bounds,
            input_bounds,
            ..
        } => {
            let mid = viewport.width / 2;
            let on_left = panel_bounds.x + panel_bounds.width / 2 < mid;
            let input_tag = if input_bounds.y + input_bounds.height / 2 >= viewport.height / 2 {
                "bot-edit"
            } else {
                "top-edit"
            };
            if on_left {
                format!(
                    "[CANDIDATE({}x{},{input_tag}) | unchosen]",
                    panel_bounds.width, panel_bounds.height
                )
            } else {
                format!(
                    "[unchosen | CANDIDATE({}x{},{input_tag})]",
                    panel_bounds.width, panel_bounds.height
                )
            }
        }
        DetectionOutcome::Unknown {
            reason,
            located_input_bounds,
        } => {
            if let Some(b) = located_input_bounds {
                let side = if b.x + b.width / 2 < viewport.width / 2 {
                    "L"
                } else {
                    "R"
                };
                format!("[UNKNOWN({}) | input-only:{side}]", reason.display_label())
            } else {
                format!("[UNKNOWN({})]", reason.display_label())
            }
        }
    }
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
