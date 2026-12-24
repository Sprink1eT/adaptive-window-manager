//! 样例与真值模块：与 `detector` 完全隔离。
//! - HTML 样例仅含纯几何占位块（零外链、零脚本、零文本、零语义属性），左右面板标签完全对称。
//! - 真值仅用于检测完成后的 `evaluate_scenario` 结果核对，绝不输入识别器或对照图。

use crate::model::{DetectionOutcome, Rect, SnapshotStatus, StructuralNode, TreeSnapshot};

/// 固定客户区外框尺寸，换边前后严格保持不变。
pub const VIEWPORT: Rect = Rect {
    x: 0,
    y: 0,
    width: 960,
    height: 640,
};

/// 命中判定的交并比门槛。
pub const HIT_IOU_THRESHOLD: f64 = 0.70;

/// UIA 常见控件类型常量，仅用于离线合成样例树模拟。
pub const UIA_CONTROL_WINDOW: i32 = 50032;
pub const UIA_CONTROL_DOCUMENT: i32 = 50030;
pub const UIA_CONTROL_GROUP: i32 = 50026;
pub const UIA_CONTROL_PANE: i32 = 50033;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenarioId {
    LeftChat,
    RightChat,
    AmbiguousPair,
    MissingCues,
}

impl ScenarioId {
    pub const ALL: [ScenarioId; 4] = [
        ScenarioId::LeftChat,
        ScenarioId::RightChat,
        ScenarioId::AmbiguousPair,
        ScenarioId::MissingCues,
    ];

    pub const fn as_code(self) -> &'static str {
        match self {
            Self::LeftChat => "left_chat",
            Self::RightChat => "right_chat",
            Self::AmbiguousPair => "ambiguous_pair",
            Self::MissingCues => "missing_cues",
        }
    }

    pub const fn panel_title(self) -> &'static str {
        match self {
            Self::LeftChat => "Before: Scrollable Pane Left",
            Self::RightChat => "After: Scrollable Pane Right",
            Self::AmbiguousPair => "Control: Identical Pair",
            Self::MissingCues => "Control: Missing Scroll Cues",
        }
    }
}

/// 样例真值：只在检测完成后核对结果，永不传入检测逻辑。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpectedOutcome {
    SinglePane(Rect),
    ExpectUnknown,
}

/// 核对判定，直接对应 Issue #348 A1/A2 口径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Hit,
    Misclassified,
    Unknown,
    Untested,
}

impl Verdict {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Misclassified => "misclassified",
            Self::Unknown => "unknown",
            Self::Untested => "untested",
        }
    }
}

/// 单个评测场景：包含离线 HTML 样例与隔离真值。
#[derive(Clone, Debug)]
pub struct ScenarioFixture {
    pub id: ScenarioId,
    pub html: String,
    pub expected: ExpectedOutcome,
}

/// 返回本实验的全部 4 个固定外框场景。
pub fn all_scenarios() -> Vec<ScenarioFixture> {
    ScenarioId::ALL.into_iter().map(build_scenario).collect()
}

pub fn build_scenario(id: ScenarioId) -> ScenarioFixture {
    match id {
        ScenarioId::LeftChat => ScenarioFixture {
            id,
            html: build_two_pane_html(
                PaneSpec {
                    width_px: 640,
                    scrollable: true,
                    block_count: 16,
                    bg_hex: "#f8fafc",
                    block_hex: "#cbd5e1",
                },
                PaneSpec {
                    width_px: 320,
                    scrollable: false,
                    block_count: 4,
                    bg_hex: "#eef2f6",
                    block_hex: "#d8dee9",
                },
            ),
            expected: ExpectedOutcome::SinglePane(Rect {
                x: 0,
                y: 0,
                width: 640,
                height: 640,
            }),
        },
        ScenarioId::RightChat => ScenarioFixture {
            id,
            html: build_two_pane_html(
                PaneSpec {
                    width_px: 320,
                    scrollable: false,
                    block_count: 4,
                    bg_hex: "#eef2f6",
                    block_hex: "#d8dee9",
                },
                PaneSpec {
                    width_px: 640,
                    scrollable: true,
                    block_count: 16,
                    bg_hex: "#f8fafc",
                    block_hex: "#cbd5e1",
                },
            ),
            expected: ExpectedOutcome::SinglePane(Rect {
                x: 320,
                y: 0,
                width: 640,
                height: 640,
            }),
        },
        ScenarioId::AmbiguousPair => ScenarioFixture {
            id,
            html: build_two_pane_html(
                PaneSpec {
                    width_px: 480,
                    scrollable: true,
                    block_count: 16,
                    bg_hex: "#f8fafc",
                    block_hex: "#cbd5e1",
                },
                PaneSpec {
                    width_px: 480,
                    scrollable: true,
                    block_count: 16,
                    bg_hex: "#f8fafc",
                    block_hex: "#cbd5e1",
                },
            ),
            expected: ExpectedOutcome::ExpectUnknown,
        },
        ScenarioId::MissingCues => ScenarioFixture {
            id,
            html: build_two_pane_html(
                PaneSpec {
                    width_px: 640,
                    scrollable: false,
                    block_count: 4,
                    bg_hex: "#f8fafc",
                    block_hex: "#cbd5e1",
                },
                PaneSpec {
                    width_px: 320,
                    scrollable: false,
                    block_count: 4,
                    bg_hex: "#eef2f6",
                    block_hex: "#d8dee9",
                },
            ),
            expected: ExpectedOutcome::ExpectUnknown,
        },
    }
}

/// 仅在检测完成后用隔离真值核对识别结果，并返回 `(Verdict, Option<iou>)`。
pub fn evaluate_scenario(
    expected: ExpectedOutcome,
    outcome: &DetectionOutcome,
) -> (Verdict, Option<f64>) {
    match expected {
        ExpectedOutcome::SinglePane(truth) => match outcome {
            DetectionOutcome::Candidate { bounds, .. } => {
                let iou = bounds.iou(truth);
                if iou >= HIT_IOU_THRESHOLD {
                    (Verdict::Hit, Some(iou))
                } else {
                    (Verdict::Misclassified, Some(iou))
                }
            }
            DetectionOutcome::Unknown(_) => (Verdict::Unknown, None),
        },
        ExpectedOutcome::ExpectUnknown => match outcome {
            DetectionOutcome::Candidate { .. } => (Verdict::Misclassified, None),
            DetectionOutcome::Unknown(_) => (Verdict::Unknown, None),
        },
    }
}

/// 判断 A2 对照场景是否遵守“分不清时返回未知而不乱选”。
pub fn is_expected_behavior(expected: ExpectedOutcome, verdict: Verdict) -> bool {
    match expected {
        ExpectedOutcome::SinglePane(_) => verdict == Verdict::Hit,
        ExpectedOutcome::ExpectUnknown => verdict == Verdict::Unknown,
    }
}

struct PaneSpec {
    width_px: u32,
    scrollable: bool,
    block_count: usize,
    bg_hex: &'static str,
    block_hex: &'static str,
}

/// 生成完全对称、无文本、无脚本、无语义标记、无外链的纯几何双栏 HTML。
fn build_two_pane_html(left: PaneSpec, right: PaneSpec) -> String {
    let mut html = String::with_capacity(4096);
    html.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title></title>");
    html.push_str(
        "<style>\
         *{box-sizing:border-box;margin:0;padding:0;}\
         html,body{width:100%;height:100%;overflow:hidden;background:#ffffff;}\
         .f{display:flex;width:100%;height:100%;overflow:hidden;}\
         .b{height:72px;margin:8px;border-radius:6px;}\
         </style></head><body><div class=\"f\">",
    );
    append_pane_html(&mut html, &left);
    append_pane_html(&mut html, &right);
    html.push_str("</div></body></html>");
    html
}

fn append_pane_html(out: &mut String, spec: &PaneSpec) {
    let overflow_y = if spec.scrollable { "scroll" } else { "hidden" };
    out.push_str(&format!(
        "<div style=\"flex:0 0 {}px;width:{}px;height:100%;overflow-x:hidden;overflow-y:{};background:{};border-right:1px solid #cbd5e1;\">",
        spec.width_px, spec.width_px, overflow_y, spec.bg_hex
    ));
    for _ in 0..spec.block_count {
        out.push_str(&format!(
            "<div class=\"b\" style=\"background:{};\"></div>",
            spec.block_hex
        ));
    }
    out.push_str("</div>");
}

/// 构造纯离线模拟的结构树快照（零窗口、零 UIA），用于离线回归与 A1/A2 逻辑验证。
pub fn synthetic_snapshot(id: ScenarioId) -> TreeSnapshot {
    let panes = match id {
        ScenarioId::LeftChat => vec![
            synthetic_pane(
                Rect {
                    x: 0,
                    y: 0,
                    width: 640,
                    height: 640,
                },
                true,
                16,
            ),
            synthetic_pane(
                Rect {
                    x: 640,
                    y: 0,
                    width: 320,
                    height: 640,
                },
                false,
                4,
            ),
        ],
        ScenarioId::RightChat => vec![
            synthetic_pane(
                Rect {
                    x: 0,
                    y: 0,
                    width: 320,
                    height: 640,
                },
                false,
                4,
            ),
            synthetic_pane(
                Rect {
                    x: 320,
                    y: 0,
                    width: 640,
                    height: 640,
                },
                true,
                16,
            ),
        ],
        ScenarioId::AmbiguousPair => vec![
            synthetic_pane(
                Rect {
                    x: 0,
                    y: 0,
                    width: 480,
                    height: 640,
                },
                true,
                16,
            ),
            synthetic_pane(
                Rect {
                    x: 480,
                    y: 0,
                    width: 480,
                    height: 640,
                },
                true,
                16,
            ),
        ],
        ScenarioId::MissingCues => vec![
            synthetic_pane(
                Rect {
                    x: 0,
                    y: 0,
                    width: 640,
                    height: 640,
                },
                false,
                4,
            ),
            synthetic_pane(
                Rect {
                    x: 640,
                    y: 0,
                    width: 320,
                    height: 640,
                },
                false,
                4,
            ),
        ],
    };

    let doc = StructuralNode {
        control_type: UIA_CONTROL_DOCUMENT,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: Some(100.0),
        children: vec![StructuralNode {
            control_type: UIA_CONTROL_GROUP,
            bounds: VIEWPORT,
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: panes,
        }],
    };

    // 模拟含 Win32 宿主外框（带标题栏负 y 偏移）的真实层级，验证识别器不会在根节点提前剪枝。
    let host_root = StructuralNode {
        control_type: UIA_CONTROL_WINDOW,
        bounds: Rect {
            x: -8,
            y: -31,
            width: VIEWPORT.width + 16,
            height: VIEWPORT.height + 39,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![StructuralNode {
            control_type: UIA_CONTROL_PANE,
            bounds: VIEWPORT,
            is_offscreen: false,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: vec![doc],
        }],
    };

    TreeSnapshot {
        viewport: VIEWPORT,
        root: Some(host_root),
        status: SnapshotStatus::Ok,
        elapsed_ms: 0,
    }
}

fn synthetic_pane(bounds: Rect, scrollable: bool, block_count: usize) -> StructuralNode {
    let mut children = Vec::with_capacity(block_count);
    for idx in 0..block_count {
        let y = bounds.y + 8 + (idx as i32) * 80;
        let is_offscreen = y >= bounds.y + bounds.height;
        children.push(StructuralNode {
            control_type: UIA_CONTROL_GROUP,
            bounds: Rect {
                x: bounds.x + 8,
                y,
                width: (bounds.width - 16).max(16),
                height: 72,
            },
            is_offscreen,
            vertically_scrollable: false,
            vertical_view_size: None,
            children: Vec::new(),
        });
    }

    let content_height = (block_count as f64) * 80.0 + 8.0;
    let view_size = if scrollable && content_height > bounds.height as f64 {
        Some((bounds.height as f64 / content_height) * 100.0)
    } else {
        None
    };

    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds,
        is_offscreen: false,
        vertically_scrollable: scrollable,
        vertical_view_size: view_size,
        children,
    }
}
