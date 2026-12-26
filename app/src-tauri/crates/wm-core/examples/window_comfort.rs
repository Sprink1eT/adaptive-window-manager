//! 单窗舒适尺寸与位置离线对照 HTML 生成器（#358）。
//!
//! 直接调用 `wm_core::layout::window_comfort::evaluate_window_comfort`，
//! 生成零外链、内联 CSS/SVG 的自包含静态对比页（全部为合成示例数据）。
//! 默认输出到系统临时目录，绝不写入仓库。
//!
//! 用法：`cargo run --locked -p wm-core --example window_comfort -- [输出路径.html]`

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use wm_core::frame_geometry::Rect;
use wm_core::layout::window_comfort::{
    evaluate_window_comfort, ComfortInput, ComfortResult, CoupledSizeOption, DecisionKind,
    DensityBias, DisplayConstraints, EvidenceSufficiency, SizeBand, UserPreference,
    VerifiedDisplayConstraints, STANDARD_DPI,
};
use wm_core::layout::Size;

struct Scenario {
    id: &'static str,
    title: &'static str,
    note: &'static str,
    input: ComfortInput,
}

const fn sz(width: i32, height: i32) -> Size {
    Size { width, height }
}

const fn rc(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

const fn band(min_w: i32, min_h: i32, max_w: i32, max_h: i32) -> SizeBand {
    SizeBand {
        min: sz(min_w, min_h),
        max: sz(max_w, max_h),
    }
}

const fn coupled(
    min_w: i32,
    min_h: i32,
    max_w: i32,
    max_h: i32,
    label: &'static str,
) -> CoupledSizeOption {
    CoupledSizeOption {
        min: sz(min_w, min_h),
        max: sz(max_w, max_h),
        label,
    }
}

fn px_to_dip(px: i32, dpi: u32) -> i32 {
    ((i64::from(px) * i64::from(STANDARD_DPI) + i64::from(dpi) / 2) / i64::from(dpi)) as i32
}

fn decision_style(kind: DecisionKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        DecisionKind::KeepOriginal => ("保持原样", "badge-keep", "#15803d"),
        DecisionKind::AdjustPositionOnly => ("仅改位置", "badge-pos", "#0369a1"),
        DecisionKind::AdjustSizeAndPosition => ("调整尺寸", "badge-both", "#4f46e5"),
        DecisionKind::VisualSuggestionOnly => ("仅视觉建议", "badge-visual", "#b45309"),
        DecisionKind::CannotFitOrConflict => ("冲突/无法容纳", "badge-conflict", "#b91c1c"),
    }
}

fn evidence_label(ev: EvidenceSufficiency) -> &'static str {
    match ev {
        EvidenceSufficiency::Sufficient => "已核实约束",
        EvidenceSufficiency::InsufficientVisualOnly => "约束未知（仅视觉参考）",
        EvidenceSufficiency::Conflicting => "证据冲突",
    }
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn verified(
    min_usable: Size,
    max_useful: Option<Size>,
    preferred_band: Option<SizeBand>,
    coupled_options: Vec<CoupledSizeOption>,
) -> DisplayConstraints {
    DisplayConstraints::Verified(VerifiedDisplayConstraints {
        min_usable,
        max_useful,
        preferred_band,
        coupled_options,
    })
}

fn build_scenarios() -> Vec<Scenario> {
    let wqhd = rc(0, 0, 2560, 1400);
    let fhd_150 = rc(0, 0, 1920, 1040);
    let same_outer = rc(120, 90, 980, 860);

    vec![
        Scenario {
            id: "S1",
            title: "2560×1400 @ 100% — 合成文件列表（过窄需扩宽）",
            note: "当前宽度低于已核实的双栏可读下限，应扩宽到可行区间并重新居中。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: rc(80, 110, 680, 860),
                dpi: 96,
                app_min_size: Some(sz(520, 360)),
                display_constraints: verified(
                    sz(1040, 680),
                    Some(sz(1960, 1220)),
                    Some(band(1240, 780, 1680, 1060)),
                    vec![
                        coupled(1040, 680, 1380, 960, "紧凑双栏"),
                        coupled(1440, 840, 1840, 1140, "宽裕三栏"),
                    ],
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S1B",
            title: "1920×1080 @ 100% — 合成列表（只需补宽）",
            note: "已核实舒适宽度为 1200–1360、高度为 720–920。1200×900 和 1280×820 同分，前者保留原高且少改 80 像素宽。",
            input: ComfortInput {
                work_area: rc(0, 0, 1920, 1080),
                current_frame: rc(540, 80, 760, 900),
                dpi: 96,
                app_min_size: Some(sz(640, 400)),
                display_constraints: verified(
                    sz(720, 440),
                    Some(sz(1540, 1010)),
                    Some(band(1200, 720, 1360, 920)),
                    Vec::new(),
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S2",
            title: "2560×1400 @ 100% — 合成网页阅读（已在舒适区间）",
            note: "尺寸与位置均落在已核实舒适带内，应保持原样不扰动。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: rc(560, 150, 1440, 980),
                dpi: 96,
                app_min_size: Some(sz(500, 400)),
                display_constraints: verified(
                    sz(960, 640),
                    Some(sz(1920, 1280)),
                    Some(band(1180, 820, 1680, 1120)),
                    Vec::new(),
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S3",
            title: "2560×1400 @ 100% — 合成笔记（尺寸合适但贴边）",
            note: "宽高在已核实舒适区间内，但紧贴左上边缘，应仅改位置不改宽高。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: rc(4, 6, 1260, 920),
                dpi: 96,
                app_min_size: Some(sz(480, 360)),
                display_constraints: verified(
                    sz(840, 620),
                    Some(sz(1700, 1240)),
                    Some(band(1080, 760, 1460, 1060)),
                    Vec::new(),
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S4A",
            title: "2560×1400 @ 100% — 同外框对照 A：多栏约束",
            note: "与 S4B 使用完全相同的初始外框，但要求多栏耦合布局，因此扩大宽度。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: same_outer,
                dpi: 96,
                app_min_size: Some(sz(500, 400)),
                display_constraints: verified(
                    sz(1320, 780),
                    Some(sz(2100, 1260)),
                    None,
                    vec![coupled(1380, 820, 1920, 1180, "多栏并行")],
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S4B",
            title: "2560×1400 @ 100% — 同外框对照 B：单栏阅读约束",
            note: "与 S4A 使用完全相同的初始外框；单栏尺寸已可用，只需调整位置。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: same_outer,
                dpi: 96,
                app_min_size: Some(sz(420, 360)),
                display_constraints: verified(
                    sz(760, 600),
                    Some(sz(1400, 1240)),
                    Some(band(880, 740, 1220, 1080)),
                    Vec::new(),
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S5",
            title: "2560×1400 @ 100% — 未知展示约束（仅有应用最小值）",
            note: "缺少展示条件证据，结果必须标注为仅视觉参考，不可宣称缩小安全或“这样就好”。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: rc(160, 120, 720, 500),
                dpi: 96,
                app_min_size: Some(sz(480, 320)),
                display_constraints: DisplayConstraints::Unknown,
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S6",
            title: "1920×1040 @ 150% — 高缩放与窄工作区",
            note: "DPI 150% 下以逻辑 DIPs 评估有效阅读空间，并展示紧凑可用档位。",
            input: ComfortInput {
                work_area: fhd_150,
                current_frame: rc(60, 50, 960, 720),
                dpi: 144,
                app_min_size: Some(sz(720, 540)),
                display_constraints: verified(
                    sz(1200, 780),
                    Some(sz(1800, 980)),
                    Some(band(1320, 820, 1680, 960)),
                    Vec::new(),
                ),
                preference: UserPreference {
                    density_bias: DensityBias::Compact,
                    ..UserPreference::default()
                },
            },
        },
        Scenario {
            id: "S7A",
            title: "2560×1400 @ 100% — 越界窗口拉回工作区",
            note: "尺寸已可用但右/下边超出工作区，保持原宽高并整体拉回。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: rc(1720, 720, 1220, 920),
                dpi: 96,
                app_min_size: Some(sz(500, 400)),
                display_constraints: verified(
                    sz(960, 680),
                    Some(sz(1800, 1220)),
                    Some(band(1080, 760, 1560, 1080)),
                    Vec::new(),
                ),
                preference: UserPreference::default(),
            },
        },
        Scenario {
            id: "S7B",
            title: "2560×1400 @ 100% — 证据冲突（最小可用尺寸大于工作区）",
            note: "已知约束无法同时满足时必须报冲突，绝不伪造空间或强行裁切。",
            input: ComfortInput {
                work_area: wqhd,
                current_frame: rc(400, 220, 1200, 820),
                dpi: 96,
                app_min_size: Some(sz(800, 600)),
                display_constraints: verified(sz(2800, 900), None, None, Vec::new()),
                preference: UserPreference::default(),
            },
        },
    ]
}

fn render_svg(work_area: Rect, orig: Rect, rec: Rect, rec_stroke: &str) -> String {
    let svg_w = 460.0_f64;
    let scale = svg_w / f64::from(work_area.width);
    let svg_h = f64::from(work_area.height) * scale;
    let pad = 28.0;
    let map = |r: Rect| {
        (
            pad + f64::from(r.x - work_area.x) * scale,
            pad + f64::from(r.y - work_area.y) * scale,
            f64::from(r.width) * scale,
            f64::from(r.height) * scale,
        )
    };
    let (ox, oy, ow, oh) = map(orig);
    let (rx, ry, rw, rh) = map(rec);
    // 原窗可能越界。按三框并集留出绘图空间，避免把越界的虚线原框裁掉。
    let x = pad.min(ox).min(rx) - pad;
    let y = pad.min(oy).min(ry) - pad;
    let vw = (pad + svg_w).max(ox + ow).max(rx + rw) + pad - x;
    let vh = (pad + svg_h).max(oy + oh).max(ry + rh) + pad - y;
    format!(
        r##"<svg viewBox="{x:.1} {y:.1} {vw:.1} {vh:.1}" class="stage" role="img" aria-label="工作区对比图">
  <rect x="{pad}" y="{pad}" width="{svg_w:.1}" height="{svg_h:.1}" rx="6" fill="#f1f5f9" stroke="#94a3b8" stroke-width="1.5"/>
  <rect x="{ox:.1}" y="{oy:.1}" width="{ow:.1}" height="{oh:.1}" rx="4" fill="rgba(100,116,139,0.16)" stroke="#64748b" stroke-width="1.5" stroke-dasharray="6 4"/>
  <rect x="{rx:.1}" y="{ry:.1}" width="{rw:.1}" height="{rh:.1}" rx="4" fill="rgba(79,70,229,0.14)" stroke="{rec_stroke}" stroke-width="2.2"/>
</svg>"##,
    )
}

fn render_card(scenario: &Scenario, result: &ComfortResult) -> String {
    let dpi = scenario.input.dpi;
    let scale_pct = (dpi * 100 + STANDARD_DPI / 2) / STANDARD_DPI;
    let (orig, rec) = (result.original_frame, result.recommended_frame);
    let (om, rm) = (result.original_margins, result.recommended_margins);
    let (d_label, d_cls, rec_stroke) = decision_style(result.decision);

    let mut options_html = String::new();
    if result.evidence == EvidenceSufficiency::InsufficientVisualOnly {
        options_html.push_str("<span class=\"muted\">尚未核实，视觉建议不计入可用尺寸</span>");
    } else if result.usable_options.is_empty() {
        options_html.push_str("<span class=\"muted\">无可用档位</span>");
    } else {
        for opt in result.usable_options.iter().take(6) {
            let tag = opt
                .coupled_label
                .map_or(String::new(), |l| format!(" · {}", escape_html(l)));
            let _ = write!(
                options_html,
                "<span class=\"chip\">{}×{} px（{}×{} DIP）{}</span>",
                opt.size.width,
                opt.size.height,
                opt.logical_size.width,
                opt.logical_size.height,
                tag
            );
        }
        if result.usable_options.len() > 6 {
            let _ = write!(
                options_html,
                "<span class=\"muted\">+{} 个更多档位</span>",
                result.usable_options.len() - 6
            );
        }
    }

    let idemp = evaluate_window_comfort(&ComfortInput {
        current_frame: rec,
        ..scenario.input.clone()
    })
    .expect("idempotency re-eval");
    let idemp_note = match idemp.decision {
        DecisionKind::KeepOriginal if idemp.recommended_frame == rec => "通过（二次计算保持不变）",
        DecisionKind::CannotFitOrConflict => "冲突场景维持不调整",
        _ => "需核查（二次计算仍变化）",
    };

    format!(
        r#"<section class="card">
  <header class="card-head">
    <div><div class="scenario-id">{id} · {scale_pct}% ({dpi} DPI)</div><h2>{title}</h2></div>
    <div class="badges"><span class="badge {d_cls}">{d_label}</span><span class="badge badge-evidence">{ev}</span></div>
  </header>
  <p class="note">{note}</p>
  <div class="grid">
    <div>{svg}<div class="legend"><span><i class="sw sw-orig"></i>原框（虚线）</span><span><i class="sw sw-rec"></i>建议框（实线）</span></div></div>
    <div>
      <div class="reason"><strong>原因：</strong>{reason}</div>
      <dl>
        <dt>原框</dt><dd>{ow}×{oh} px（{odw}×{odh} DIP） @ ({ox}, {oy}) · 边距 L{ol} T{ot} R{or_} B{ob}</dd>
        <dt>建议</dt><dd>{rw}×{rh} px（{rdw}×{rdh} DIP） @ ({rx}, {ry}) · 边距 L{rl} T{rt} R{rr} B{rb}</dd>
        <dt>再次计算</dt><dd>{idemp_note}</dd>
        <dt>可用尺寸</dt><dd class="chips">{options_html}</dd>
      </dl>
    </div>
  </div>
</section>"#,
        id = scenario.id,
        title = escape_html(scenario.title),
        ev = evidence_label(result.evidence),
        note = escape_html(scenario.note),
        svg = render_svg(scenario.input.work_area, orig, rec, rec_stroke),
        reason = escape_html(&result.reason_summary),
        ow = orig.width,
        oh = orig.height,
        odw = px_to_dip(orig.width, dpi),
        odh = px_to_dip(orig.height, dpi),
        ox = orig.x,
        oy = orig.y,
        ol = om.left,
        ot = om.top,
        or_ = om.right,
        ob = om.bottom,
        rw = rec.width,
        rh = rec.height,
        rdw = px_to_dip(rec.width, dpi),
        rdh = px_to_dip(rec.height, dpi),
        rx = rec.x,
        ry = rec.y,
        rl = rm.left,
        rt = rm.top,
        rr = rm.right,
        rb = rm.bottom,
    )
}

fn render_html() -> String {
    let mut cards = String::new();
    for scenario in &build_scenarios() {
        let result = evaluate_window_comfort(&scenario.input).expect("scenario should be valid");
        cards.push_str(&render_card(scenario, &result));
    }
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
<title>适窗 #358 单窗舒适尺寸与位置离线对照</title><style>
:root{{color-scheme:light;font-family:"Segoe UI","Microsoft YaHei",sans-serif}}
body{{margin:0;background:#f8fafc;color:#0f172a;line-height:1.5}}
.wrap{{max-width:1120px;margin:0 auto;padding:28px 20px 56px}}
h1{{font-size:24px;margin:0 0 8px}}
.disclaimer{{background:#fef3c7;border:1px solid #f59e0b;color:#78350f;border-radius:8px;padding:10px 14px;font-size:13px;margin-bottom:22px}}
.card{{background:#fff;border:1px solid #e2e8f0;border-radius:12px;padding:18px 20px;margin-bottom:18px}}
.card-head{{display:flex;justify-content:space-between;align-items:flex-start;gap:12px;flex-wrap:wrap}}
.scenario-id{{font-size:12px;color:#64748b;font-weight:600}} h2{{font-size:17px;margin:2px 0 0}}
.badges{{display:flex;gap:8px;flex-wrap:wrap}} .badge{{font-size:12px;font-weight:600;padding:3px 10px;border-radius:999px}}
.badge-keep{{background:#dcfce7;color:#166534}} .badge-pos{{background:#e0f2fe;color:#075985}}
.badge-both{{background:#e0e7ff;color:#3730a3}} .badge-visual{{background:#fef3c7;color:#92400e}}
.badge-conflict{{background:#fee2e2;color:#991b1b}} .badge-evidence{{background:#f1f5f9;color:#334155}}
.note{{font-size:13px;color:#475569;margin:8px 0 12px}}
.grid{{display:grid;grid-template-columns:minmax(320px,490px) 1fr;gap:20px;align-items:start}}
@media(max-width:820px){{.grid{{grid-template-columns:1fr}}}}
.stage{{width:100%;height:auto;display:block}}
.legend{{display:flex;gap:16px;font-size:12px;color:#475569;margin-top:4px;padding-left:8px}}
.sw{{display:inline-block;width:14px;height:10px;vertical-align:middle;margin-right:5px;border-radius:2px}}
.sw-orig{{border:1.5px dashed #64748b;background:rgba(100,116,139,0.16)}}
.sw-rec{{border:2px solid #4f46e5;background:rgba(79,70,229,0.14)}}
.reason{{background:#f8fafc;border-left:3px solid #4f46e5;padding:8px 12px;font-size:13px;margin-bottom:10px;border-radius:0 6px 6px 0}}
dl{{margin:0;display:grid;grid-template-columns:76px 1fr;gap:6px 10px;font-size:13px}}
dt{{color:#64748b;font-weight:600}} dd{{margin:0}}
.chips{{display:flex;flex-wrap:wrap;gap:6px}}
.chip{{background:#f1f5f9;border:1px solid #cbd5e1;border-radius:6px;padding:2px 8px;font-size:12px}}
.muted{{color:#64748b;font-size:12px}}
</style></head><body><div class="wrap">
<h1>适窗 #358 · 单窗舒适尺寸与位置离线对照</h1>
<div class="disclaimer">合成数据说明：本页面全部工作区、窗口外框与展示约束均为离线合成示例，用于验证 ADR 0021 的纯逻辑决策与可视化对比，不代表真实应用支持度或真机体验结论。</div>
{cards}</div></body></html>"#
    )
}

fn main() {
    let output_path = env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| env::temp_dir().join("awm-358-window-comfort.html"));
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create output directory");
        }
    }
    fs::write(&output_path, render_html()).expect("write comparison html");
    println!("{}", output_path.display());
}
