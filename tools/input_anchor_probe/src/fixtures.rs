//! 实验样例与真值核对模块：严格与 `detector.rs` 隔离。
//! - 所有 HTML 均为纯几何占位块，空 `<title></title>`，零文字、零 `aria-*`、零 `id`/`name`、零脚本、零外链。
//! - 真值（`ExpectedTarget`）仅在检测完全结束后由 `evaluate_scenario` 使用，绝不传入检测器或示意图。

use crate::model::{
    DetectionOutcome, Rect, SnapshotStatus, StructuralNode, TreeSnapshot, UIA_CONTROL_DOCUMENT,
    UIA_CONTROL_EDIT, UIA_CONTROL_GROUP, UIA_CONTROL_PANE,
};

/// 固定宿主客户区视口（物理像素）。
pub const VIEWPORT: Rect = Rect {
    x: 0,
    y: 0,
    width: 960,
    height: 640,
};

/// IoU 命中阈值。
pub const HIT_IOU_THRESHOLD: f64 = 0.70;

const UIA_CONTROL_WINDOW: i32 = 50032;

/// Issue #350 的 9 个隔离测试场景。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenarioId {
    ShortChatLeft,
    ShortChatRight,
    SidebarSearchLeftChat,
    SidebarSearchRightChat,
    BothSidesEditable,
    OnlySidebarTopSearch,
    NoInputBox,
    StructuralTwinBottomSearch,
    OnlySidebarBottomSearch,
}

impl ScenarioId {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::ShortChatLeft => "short_chat_left",
            Self::ShortChatRight => "short_chat_right",
            Self::SidebarSearchLeftChat => "sidebar_search_left_chat",
            Self::SidebarSearchRightChat => "sidebar_search_right_chat",
            Self::BothSidesEditable => "both_sides_editable",
            Self::OnlySidebarTopSearch => "only_sidebar_top_search",
            Self::NoInputBox => "no_input_box",
            Self::StructuralTwinBottomSearch => "structural_twin_bottom_search",
            Self::OnlySidebarBottomSearch => "only_sidebar_bottom_search",
        }
    }

    pub const fn panel_title(self) -> &'static str {
        match self {
            Self::ShortChatLeft => "1. Short chat left + scrollable sidebar right",
            Self::ShortChatRight => "2. Short chat right + scrollable sidebar left",
            Self::SidebarSearchLeftChat => "3. Left chat + right sidebar top search",
            Self::SidebarSearchRightChat => "4. Right chat + left sidebar top search",
            Self::BothSidesEditable => "5. Both sides bottom editable",
            Self::OnlySidebarTopSearch => "6. Only sidebar top search",
            Self::NoInputBox => "7. No input box (scrollable sidebar only)",
            Self::StructuralTwinBottomSearch => "8. Structural twin (bottom search swaps goal)",
            Self::OnlySidebarBottomSearch => "9. Only sidebar bottom search (failure case)",
        }
    }
}

/// 仅供检测后核对使用的真值定义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedTarget {
    pub content_side: Option<Rect>,
    pub sidebar: Option<Rect>,
}

/// 识别器输出与真值比对后的归类区域（显式区分误把侧栏当正文）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChosenRegion {
    ContentSide,
    Sidebar,
    OtherRegion,
    Unknown,
    Untested,
}

impl ChosenRegion {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::ContentSide => "content_side",
            Self::Sidebar => "sidebar",
            Self::OtherRegion => "other_region",
            Self::Unknown => "unknown",
            Self::Untested => "untested",
        }
    }
}

/// 单个场景最终判定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Hit,
    ExpectedUnknown,
    MisclassifiedSidebar,
    MisclassifiedWrongSide,
    UnexpectedUnknown,
    Untested,
}

impl Verdict {
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::ExpectedUnknown => "expected_unknown",
            Self::MisclassifiedSidebar => "misclassified_sidebar",
            Self::MisclassifiedWrongSide => "misclassified_wrong_side",
            Self::UnexpectedUnknown => "unexpected_unknown",
            Self::Untested => "untested",
        }
    }
}

pub struct ScenarioFixture {
    pub id: ScenarioId,
    pub html: String,
    pub expected: ExpectedTarget,
}

const LEFT_WIDE: Rect = Rect {
    x: 0,
    y: 0,
    width: 640,
    height: 640,
};
const RIGHT_NARROW: Rect = Rect {
    x: 640,
    y: 0,
    width: 320,
    height: 640,
};
const LEFT_NARROW: Rect = Rect {
    x: 0,
    y: 0,
    width: 320,
    height: 640,
};
const RIGHT_WIDE: Rect = Rect {
    x: 320,
    y: 0,
    width: 640,
    height: 640,
};

pub fn all_scenarios() -> Vec<ScenarioFixture> {
    vec![
        ScenarioFixture {
            id: ScenarioId::ShortChatLeft,
            html: build_html(PaneSpec::ShortChat, PaneSpec::LongScrollable, false),
            expected: ExpectedTarget {
                content_side: Some(LEFT_WIDE),
                sidebar: Some(RIGHT_NARROW),
            },
        },
        ScenarioFixture {
            id: ScenarioId::ShortChatRight,
            html: build_html(PaneSpec::LongScrollable, PaneSpec::ShortChat, false),
            expected: ExpectedTarget {
                content_side: Some(RIGHT_WIDE),
                sidebar: Some(LEFT_NARROW),
            },
        },
        ScenarioFixture {
            id: ScenarioId::SidebarSearchLeftChat,
            html: build_html(PaneSpec::ShortChat, PaneSpec::SidebarTopSearch, false),
            expected: ExpectedTarget {
                content_side: Some(LEFT_WIDE),
                sidebar: Some(RIGHT_NARROW),
            },
        },
        ScenarioFixture {
            id: ScenarioId::SidebarSearchRightChat,
            html: build_html(PaneSpec::SidebarTopSearch, PaneSpec::ShortChat, false),
            expected: ExpectedTarget {
                content_side: Some(RIGHT_WIDE),
                sidebar: Some(LEFT_NARROW),
            },
        },
        ScenarioFixture {
            id: ScenarioId::BothSidesEditable,
            html: build_html(PaneSpec::ShortChat, PaneSpec::ShortChat, true),
            expected: ExpectedTarget {
                content_side: None,
                sidebar: None,
            },
        },
        ScenarioFixture {
            id: ScenarioId::OnlySidebarTopSearch,
            html: build_html(PaneSpec::StaticReadOnly, PaneSpec::SidebarTopSearch, false),
            expected: ExpectedTarget {
                content_side: None,
                sidebar: Some(RIGHT_NARROW),
            },
        },
        ScenarioFixture {
            id: ScenarioId::NoInputBox,
            html: build_html(PaneSpec::StaticReadOnly, PaneSpec::LongScrollable, false),
            expected: ExpectedTarget {
                content_side: None,
                sidebar: Some(RIGHT_NARROW),
            },
        },
        ScenarioFixture {
            id: ScenarioId::StructuralTwinBottomSearch,
            // 故意与 ShortChatLeft 使用完全相同的 HTML，仅交换用户真实任务目标，证明同构反例无法靠纯结构区分。
            html: build_html(PaneSpec::ShortChat, PaneSpec::LongScrollable, false),
            expected: ExpectedTarget {
                content_side: Some(RIGHT_NARROW),
                sidebar: Some(LEFT_WIDE),
            },
        },
        ScenarioFixture {
            id: ScenarioId::OnlySidebarBottomSearch,
            html: build_html(
                PaneSpec::StaticReadOnly,
                PaneSpec::SidebarBottomSearch,
                false,
            ),
            expected: ExpectedTarget {
                content_side: None,
                sidebar: Some(RIGHT_NARROW),
            },
        },
    ]
}

/// 严格在检测结束后核对候选区域与真值；绝不回写或影响检测输出。
pub fn evaluate_scenario(
    expected: ExpectedTarget,
    outcome: &DetectionOutcome,
) -> (ChosenRegion, Verdict, Option<f64>) {
    match outcome {
        DetectionOutcome::Unknown { .. } => {
            let verdict = if expected.content_side.is_some() {
                Verdict::UnexpectedUnknown
            } else {
                Verdict::ExpectedUnknown
            };
            (ChosenRegion::Unknown, verdict, None)
        }
        DetectionOutcome::Candidate { panel_bounds, .. } => {
            let content_iou = expected.content_side.map(|gt| panel_bounds.iou(gt));
            let sidebar_iou = expected.sidebar.map(|gt| panel_bounds.iou(gt));

            if let Some(gt) = expected.content_side {
                let iou = panel_bounds.iou(gt);
                if iou >= HIT_IOU_THRESHOLD {
                    return (ChosenRegion::ContentSide, Verdict::Hit, Some(iou));
                }
            }
            if let Some(gt) = expected.sidebar {
                let iou = panel_bounds.iou(gt);
                if iou >= HIT_IOU_THRESHOLD {
                    return (
                        ChosenRegion::Sidebar,
                        Verdict::MisclassifiedSidebar,
                        Some(content_iou.unwrap_or(iou)),
                    );
                }
            }
            (
                ChosenRegion::OtherRegion,
                Verdict::MisclassifiedWrongSide,
                content_iou.or(sidebar_iou),
            )
        }
    }
}

#[derive(Clone, Copy)]
enum PaneSpec {
    ShortChat,
    LongScrollable,
    SidebarTopSearch,
    SidebarBottomSearch,
    StaticReadOnly,
}

fn build_html(left: PaneSpec, right: PaneSpec, equal_width: bool) -> String {
    let (lw, rw) = if equal_width { (480, 480) } else { (640, 320) };
    let (left_w, right_w) = match (left, right) {
        (PaneSpec::LongScrollable, PaneSpec::ShortChat)
        | (PaneSpec::SidebarTopSearch, PaneSpec::ShortChat)
            if !equal_width =>
        {
            (320, 640)
        }
        _ => (lw, rw),
    };

    let left_html = render_pane_html(left, left_w);
    let right_html = render_pane_html(right, right_w);

    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title></title><style>\
        *{{box-sizing:border-box;margin:0;padding:0;}}\
        html,body{{width:960px;height:640px;overflow:hidden;background:#f4f5f7;display:flex;}}\
        .c{{height:640px;display:flex;flex-direction:column;border-right:1px solid #d0d5dd;}}\
        .c:last-child{{border-right:none;}}\
        .sc{{flex:1;overflow-y:scroll;padding:8px;}}\
        .st{{flex:1;overflow:hidden;padding:8px;}}\
        .b{{height:72px;margin-bottom:8px;border-radius:6px;background:#cbd5e1;}}\
        .s{{height:44px;margin-bottom:8px;border-radius:6px;background:#dbeafe;}}\
        .bw{{padding:12px;border-top:1px solid #cbd5e1;background:#eef2f6;}}\
        .tw{{padding:10px;border-bottom:1px solid #cbd5e1;background:#eef2f6;}}\
        textarea{{display:block;width:100%;height:76px;border:1px solid #94a3b8;resize:none;background:#ffffff;}}\
        input{{display:block;width:100%;height:36px;border:1px solid #94a3b8;background:#ffffff;}}\
        </style></head><body>{left_html}{right_html}</body></html>"
    )
}

fn render_pane_html(spec: PaneSpec, width: i32) -> String {
    match spec {
        PaneSpec::ShortChat => format!(
            "<div class=\"c\" style=\"width:{width}px;\"><div class=\"st\"><div class=\"s\"></div><div class=\"s\"></div></div><div class=\"bw\"><textarea></textarea></div></div>"
        ),
        PaneSpec::LongScrollable => {
            let blocks = "<div class=\"b\"></div>".repeat(16);
            format!(
                "<div class=\"c\" style=\"width:{width}px;\"><div class=\"sc\">{blocks}</div></div>"
            )
        }
        PaneSpec::SidebarTopSearch => {
            let blocks = "<div class=\"b\"></div>".repeat(16);
            format!(
                "<div class=\"c\" style=\"width:{width}px;\"><div class=\"tw\"><input type=\"text\"></div><div class=\"sc\">{blocks}</div></div>"
            )
        }
        PaneSpec::SidebarBottomSearch => {
            let blocks = "<div class=\"b\"></div>".repeat(16);
            format!(
                "<div class=\"c\" style=\"width:{width}px;\"><div class=\"sc\">{blocks}</div><div class=\"bw\"><input type=\"text\"></div></div>"
            )
        }
        PaneSpec::StaticReadOnly => format!(
            "<div class=\"c\" style=\"width:{width}px;\"><div class=\"st\"><div class=\"s\"></div><div class=\"s\"></div></div></div>"
        ),
    }
}

/// 合成匿名树快照模式：用于离线同时覆盖“保留父容器”与“Blink 剪枝非滚动包裹层”两种树形。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticTreeShape {
    WithContainers,
    PrunedStaticContainers,
}

pub fn synthetic_snapshot(id: ScenarioId) -> TreeSnapshot {
    synthetic_snapshot_with_shape(id, SyntheticTreeShape::WithContainers)
}

pub fn synthetic_snapshot_with_shape(id: ScenarioId, shape: SyntheticTreeShape) -> TreeSnapshot {
    let doc_children = match id {
        ScenarioId::ShortChatLeft | ScenarioId::StructuralTwinBottomSearch => match shape {
            SyntheticTreeShape::WithContainers => vec![
                short_chat_container(0, 640),
                scrollable_container(640, 320, None),
            ],
            SyntheticTreeShape::PrunedStaticContainers => vec![
                edit_node(12, 552, 616, 76),
                scrollable_container(640, 320, None),
            ],
        },
        ScenarioId::ShortChatRight => match shape {
            SyntheticTreeShape::WithContainers => vec![
                scrollable_container(0, 320, None),
                short_chat_container(320, 640),
            ],
            SyntheticTreeShape::PrunedStaticContainers => vec![
                scrollable_container(0, 320, None),
                edit_node(332, 552, 616, 76),
            ],
        },
        ScenarioId::SidebarSearchLeftChat => match shape {
            SyntheticTreeShape::WithContainers => vec![
                short_chat_container(0, 640),
                sidebar_top_search_container(640, 320),
            ],
            SyntheticTreeShape::PrunedStaticContainers => vec![
                edit_node(12, 552, 616, 76),
                edit_node(650, 10, 300, 36),
                scrollable_subrect(640, 56, 320, 584),
            ],
        },
        ScenarioId::SidebarSearchRightChat => match shape {
            SyntheticTreeShape::WithContainers => vec![
                sidebar_top_search_container(0, 320),
                short_chat_container(320, 640),
            ],
            SyntheticTreeShape::PrunedStaticContainers => vec![
                edit_node(10, 10, 300, 36),
                scrollable_subrect(0, 56, 320, 584),
                edit_node(332, 552, 616, 76),
            ],
        },
        ScenarioId::BothSidesEditable => match shape {
            SyntheticTreeShape::WithContainers => {
                vec![short_chat_container(0, 480), short_chat_container(480, 480)]
            }
            SyntheticTreeShape::PrunedStaticContainers => {
                vec![edit_node(12, 552, 456, 76), edit_node(492, 552, 456, 76)]
            }
        },
        ScenarioId::OnlySidebarTopSearch => match shape {
            SyntheticTreeShape::WithContainers => vec![
                static_container(0, 640),
                sidebar_top_search_container(640, 320),
            ],
            SyntheticTreeShape::PrunedStaticContainers => vec![
                edit_node(650, 10, 300, 36),
                scrollable_subrect(640, 56, 320, 584),
            ],
        },
        ScenarioId::NoInputBox => match shape {
            SyntheticTreeShape::WithContainers => {
                vec![
                    static_container(0, 640),
                    scrollable_container(640, 320, None),
                ]
            }
            SyntheticTreeShape::PrunedStaticContainers => {
                vec![scrollable_container(640, 320, None)]
            }
        },
        ScenarioId::OnlySidebarBottomSearch => match shape {
            SyntheticTreeShape::WithContainers => vec![
                static_container(0, 640),
                sidebar_bottom_search_container(640, 320),
            ],
            SyntheticTreeShape::PrunedStaticContainers => vec![
                scrollable_subrect(640, 0, 320, 580),
                edit_node(652, 592, 296, 36),
            ],
        },
    };

    wrap_in_host_tree(doc_children, SnapshotStatus::Ok)
}

pub fn wrap_in_host_tree(
    doc_children: Vec<StructuralNode>,
    status: SnapshotStatus,
) -> TreeSnapshot {
    let doc = StructuralNode {
        control_type: UIA_CONTROL_DOCUMENT,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: doc_children,
    };
    let pane = StructuralNode {
        control_type: UIA_CONTROL_PANE,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![doc],
    };
    let root = StructuralNode {
        control_type: UIA_CONTROL_WINDOW,
        bounds: VIEWPORT,
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![pane],
    };
    TreeSnapshot {
        viewport: VIEWPORT,
        root: Some(root),
        status,
        elapsed_ms: 0,
    }
}

fn short_chat_container(x: i32, width: i32) -> StructuralNode {
    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x,
            y: 0,
            width,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![edit_node(x + 12, 552, width - 24, 76)],
    }
}

fn static_container(x: i32, width: i32) -> StructuralNode {
    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x,
            y: 0,
            width,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: Vec::new(),
    }
}

fn scrollable_container(x: i32, width: i32, extra_child: Option<StructuralNode>) -> StructuralNode {
    let mut children = Vec::new();
    if let Some(c) = extra_child {
        children.push(c);
    }
    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x,
            y: 0,
            width,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: true,
        vertical_view_size: Some(49.7),
        children,
    }
}

fn scrollable_subrect(x: i32, y: i32, width: i32, height: i32) -> StructuralNode {
    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x,
            y,
            width,
            height,
        },
        is_offscreen: false,
        vertically_scrollable: true,
        vertical_view_size: Some(46.0),
        children: Vec::new(),
    }
}

fn sidebar_top_search_container(x: i32, width: i32) -> StructuralNode {
    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x,
            y: 0,
            width,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![
            edit_node(x + 10, 10, width - 20, 36),
            scrollable_subrect(x, 56, width, 584),
        ],
    }
}

fn sidebar_bottom_search_container(x: i32, width: i32) -> StructuralNode {
    StructuralNode {
        control_type: UIA_CONTROL_GROUP,
        bounds: Rect {
            x,
            y: 0,
            width,
            height: 640,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: vec![
            scrollable_subrect(x, 0, width, 580),
            edit_node(x + 12, 592, width - 24, 36),
        ],
    }
}

fn edit_node(x: i32, y: i32, width: i32, height: i32) -> StructuralNode {
    StructuralNode {
        control_type: UIA_CONTROL_EDIT,
        bounds: Rect {
            x,
            y,
            width,
            height,
        },
        is_offscreen: false,
        vertically_scrollable: false,
        vertical_view_size: None,
        children: Vec::new(),
    }
}
