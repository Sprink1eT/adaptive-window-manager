//! 确定性合成对照图（SVG）生成器：
//! 仅接收 `DetectionOutcome` 与匿名统计，类型签名中不包含任何真值，保证图示完全由检测结果驱动。

use crate::model::{DetectionOutcome, Rect, TreeStats};

/// 单个面板绘图输入：刻意不包含真值矩形，防止预设答案混入对照图。
#[derive(Clone, Debug)]
pub struct DiagramPanel {
    pub scenario_code: &'static str,
    pub title: &'static str,
    pub outcome: DetectionOutcome,
    pub stats: TreeStats,
}

/// 渲染 2x2 对比图，展示固定外框下各场景的未验证候选边界或未知结果。
pub fn render_comparison_svg(mode_label: &str, viewport: Rect, panels: &[DiagramPanel]) -> String {
    let scale = 0.40_f64;
    let frame_w = ((viewport.width.max(1) as f64) * scale).round() as i32;
    let frame_h = ((viewport.height.max(1) as f64) * scale).round() as i32;

    let margin_x = 28;
    let header_h = 74;
    let cell_w = frame_w + 36;
    let cell_h = frame_h + 74;
    let gap_x = 20;
    let gap_y = 20;

    let cols = 2usize;
    let rows = panels.len().div_ceil(cols).max(1);
    let svg_w = margin_x * 2 + (cols as i32) * cell_w + ((cols - 1) as i32) * gap_x;
    let svg_h = header_h + (rows as i32) * cell_h + ((rows.saturating_sub(1)) as i32) * gap_y + 24;

    let mut svg = String::with_capacity(6144);
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{svg_w}\" height=\"{svg_h}\" viewBox=\"0 0 {svg_w} {svg_h}\">\n"
    ));
    svg.push_str(
        "  <defs>\n\
         \x20   <pattern id=\"unknownHatch\" width=\"10\" height=\"10\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(45)\">\n\
         \x20     <line x1=\"0\" y1=\"0\" x2=\"0\" y2=\"10\" stroke=\"#cbd5e1\" stroke-width=\"2\"/>\n\
         \x20   </pattern>\n\
         \x20 </defs>\n",
    );
    svg.push_str(&format!(
        "  <rect x=\"0\" y=\"0\" width=\"{svg_w}\" height=\"{svg_h}\" fill=\"#f8fafc\"/>\n"
    ));
    svg.push_str(&format!(
        "  <text x=\"{margin_x}\" y=\"30\" font-family=\"monospace\" font-size=\"16\" font-weight=\"700\" fill=\"#0f172a\">Web Region Probe (#348) — Non-Text Structural Detection</text>\n"
    ));
    svg.push_str(&format!(
        "  <text x=\"{margin_x}\" y=\"52\" font-family=\"monospace\" font-size=\"12\" fill=\"#475569\">Mode: {} | Viewport: {}x{} | Unverified candidate only (not production Verified)</text>\n",
        escape_xml(mode_label),
        viewport.width,
        viewport.height
    ));

    for (idx, panel) in panels.iter().enumerate() {
        let col = (idx % cols) as i32;
        let row = (idx / cols) as i32;
        let card_x = margin_x + col * (cell_w + gap_x);
        let card_y = header_h + row * (cell_h + gap_y);
        let box_x = card_x + 18;
        let box_y = card_y + 34;

        svg.push_str(&format!(
            "  <g id=\"panel-{}\">\n",
            escape_xml(panel.scenario_code)
        ));
        svg.push_str(&format!(
            "    <rect x=\"{card_x}\" y=\"{card_y}\" width=\"{cell_w}\" height=\"{cell_h}\" rx=\"8\" fill=\"#ffffff\" stroke=\"#cbd5e1\" stroke-width=\"1\"/>\n"
        ));
        svg.push_str(&format!(
            "    <text x=\"{box_x}\" y=\"{}\" font-family=\"monospace\" font-size=\"13\" font-weight=\"700\" fill=\"#1e293b\">{} ({})</text>\n",
            card_y + 22,
            escape_xml(panel.title),
            escape_xml(panel.scenario_code)
        ));
        // 固定外框
        svg.push_str(&format!(
            "    <rect x=\"{box_x}\" y=\"{box_y}\" width=\"{frame_w}\" height=\"{frame_h}\" fill=\"#f1f5f9\" stroke=\"#334155\" stroke-width=\"2\"/>\n"
        ));

        match &panel.outcome {
            DetectionOutcome::Candidate { bounds, signals } => {
                let cx = box_x + ((bounds.x as f64) * scale).round() as i32;
                let cy = box_y + ((bounds.y as f64) * scale).round() as i32;
                let cw = ((bounds.width.max(1) as f64) * scale).round() as i32;
                let ch = ((bounds.height.max(1) as f64) * scale).round() as i32;
                let view_txt = signals
                    .vertical_view_size
                    .map_or_else(|| "n/a".to_string(), |v| format!("{v:.1}%"));

                svg.push_str(&format!(
                    "    <rect x=\"{cx}\" y=\"{cy}\" width=\"{cw}\" height=\"{ch}\" fill=\"#dbeafe\" fill-opacity=\"0.78\" stroke=\"#1d4ed8\" stroke-width=\"2\" stroke-dasharray=\"6,4\"/>\n"
                ));
                svg.push_str(&format!(
                    "    <text x=\"{}\" y=\"{}\" font-family=\"monospace\" font-size=\"12\" font-weight=\"700\" fill=\"#1e3a8a\">CANDIDATE (unverified)</text>\n",
                    cx + 10,
                    cy + 24
                ));
                svg.push_str(&format!(
                    "    <text x=\"{}\" y=\"{}\" font-family=\"monospace\" font-size=\"11\" fill=\"#1e40af\">rect=({},{},{}x{})</text>\n",
                    cx + 10,
                    cy + 44,
                    bounds.x,
                    bounds.y,
                    bounds.width,
                    bounds.height
                ));
                svg.push_str(&format!(
                    "    <text x=\"{}\" y=\"{}\" font-family=\"monospace\" font-size=\"11\" fill=\"#1e40af\">ct={} view={} w={}%</text>\n",
                    cx + 10,
                    cy + 62,
                    signals.control_type,
                    view_txt,
                    signals.width_ratio_pct
                ));
            }
            DetectionOutcome::Unknown(reason) => {
                let label = format!("UNKNOWN ({})", reason.display_label());
                svg.push_str(&format!(
                    "    <rect x=\"{box_x}\" y=\"{box_y}\" width=\"{frame_w}\" height=\"{frame_h}\" fill=\"url(#unknownHatch)\"/>\n"
                ));
                svg.push_str(&format!(
                    "    <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"36\" rx=\"6\" fill=\"#ffffff\" fill-opacity=\"0.92\" stroke=\"#64748b\" stroke-width=\"1\"/>\n",
                    box_x + 34,
                    box_y + frame_h / 2 - 18,
                    frame_w - 68
                ));
                svg.push_str(&format!(
                    "    <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"monospace\" font-size=\"12\" font-weight=\"700\" fill=\"#475569\">{}</text>\n",
                    box_x + frame_w / 2,
                    box_y + frame_h / 2 + 4,
                    escape_xml(&label)
                ));
            }
        }

        svg.push_str(&format!(
            "    <text x=\"{box_x}\" y=\"{}\" font-family=\"monospace\" font-size=\"11\" fill=\"#475569\">nodes={} vis={} scroll={} subpanes={} depth={}</text>\n",
            box_y + frame_h + 22,
            panel.stats.total_nodes,
            panel.stats.visible_nodes,
            panel.stats.scrollable_nodes,
            panel.stats.scrollable_subpanes,
            panel.stats.max_depth
        ));
        svg.push_str("  </g>\n");
    }

    svg.push_str("</svg>\n");
    svg
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
