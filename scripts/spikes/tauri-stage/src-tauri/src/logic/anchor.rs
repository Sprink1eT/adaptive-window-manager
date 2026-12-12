//! 分组旁吸附摆位（纯函数）：输入目标矩形、目标状态、工作区、DPI 缩放与逻辑尺寸，
//! 输出胶囊、展开面板、预览守卫区三个物理矩形与选中侧。坐标全是屏幕物理像素。
//! 尺寸与间距全部来自 tokens.json 的逻辑值（`Dims`），在本函数内乘缩放只换算一次。
use crate::logic::appearance::DockAnchor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self { left, top, right, bottom }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn fmt(&self) -> String {
        format!("[{},{},{},{}]", self.left, self.top, self.right, self.bottom)
    }
    fn centered_top(&self, h: i32) -> i32 {
        centered_top((self.top + self.bottom) / 2, h, *self)
    }
}

/// 目标窗口状态：最大化/全屏/最小化/拿不到时吸附退回屏幕边缘（见任务书第 3 条）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetState {
    Normal,
    Maximized,
    Fullscreen,
    Minimized,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
    ScreenEdge,
}

impl Side {
    pub fn label(&self) -> &'static str {
        match self {
            Side::Right => "右侧",
            Side::Left => "左侧",
            Side::ScreenEdge => "屏幕边缘",
        }
    }
}

/// 逻辑像素尺寸（@96 DPI）。`gap` 是坞与目标边框的间距：tokens 里唯一的间距令牌
/// 是 preview.gap_to_panel_logical（8），沿用该值，不写死数字。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dims {
    pub capsule_w: f64,
    pub capsule_h: f64,
    pub panel_w: f64,
    pub panel_h: f64,
    pub preview_w: f64,
    pub preview_h: f64,
    pub gap: f64,
    pub preview_gap: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub capsule: Rect,
    pub panel: Rect,
    pub preview: Rect,
    pub side: Side,
    pub reason: &'static str,
}

fn px(v: f64, scale: f64) -> i32 {
    (v * scale + 0.5).floor() as i32
}

/// 以 `center` 为中心放高 `h`，上下超出工作区时夹回；高度超过工作区时贴顶。
fn centered_top(center: i32, h: i32, work: Rect) -> i32 {
    let hi = (work.bottom - h).max(work.top);
    (center - h / 2).clamp(work.top, hi)
}

fn place_rect(left: i32, top: i32, w: i32, h: i32) -> Rect {
    Rect::new(left, top, left + w, top + h)
}

/// 屏幕边缘摆法（原行为）：右缘贴工作区右缘、垂直居中；预览在面板左侧、顶与面板齐。
fn edge_placement(work: Rect, cap_w: i32, cap_h: i32, panel_w: i32, panel_h: i32, prev_w: i32, prev_h: i32, pgap: i32, reason: &'static str) -> Placement {
    let panel = place_rect(work.right - panel_w, work.centered_top(panel_h), panel_w, panel_h);
    let capsule = place_rect(work.right - cap_w, work.centered_top(cap_h), cap_w, cap_h);
    let prev_left = (panel.left - pgap - prev_w).max(work.left);
    let prev_top = centered_top(panel.top + prev_h / 2, prev_h, work);
    Placement { capsule, panel, preview: place_rect(prev_left, prev_top, prev_w, prev_h), side: Side::ScreenEdge, reason }
}

/// 预览摆位：右侧模式放面板右、左侧模式放面板左，顶边与面板齐；越出工作区时夹回
/// （与 preview.rs 的原生辅窗夹紧口径一致）。
fn preview_rect(panel: Rect, to_right: bool, work: Rect, prev_w: i32, prev_h: i32, pgap: i32) -> Rect {
    let top = centered_top(panel.top + prev_h / 2, prev_h, work);
    let hi = (work.right - prev_w).max(work.left);
    let left = if to_right {
        (panel.right + pgap).clamp(work.left, hi)
    } else {
        (panel.left - pgap - prev_w).clamp(work.left, hi)
    };
    place_rect(left, top, prev_w, prev_h)
}

pub fn place(mode: DockAnchor, target: Option<Rect>, state: TargetState, work: Rect, scale: f64, d: Dims) -> Placement {
    let (cap_w, cap_h) = (px(d.capsule_w, scale), px(d.capsule_h, scale));
    let (panel_w, panel_h) = (px(d.panel_w, scale), px(d.panel_h, scale));
    let (prev_w, prev_h) = (px(d.preview_w, scale), px(d.preview_h, scale));
    let (gap, pgap) = (px(d.gap, scale), px(d.preview_gap, scale));
    let edge = |reason: &'static str| edge_placement(work, cap_w, cap_h, panel_w, panel_h, prev_w, prev_h, pgap, reason);

    if mode == DockAnchor::ScreenEdge {
        return edge("屏幕边缘模式");
    }
    let Some(t) = target.filter(|t| t.width() > 0 && t.height() > 0) else {
        return edge("拿不到目标窗口");
    };
    match state {
        TargetState::Normal => {}
        TargetState::Maximized => return edge("目标已最大化"),
        TargetState::Minimized => return edge("目标已最小化"),
        TargetState::Fullscreen => return edge("目标全屏"),
        TargetState::Unavailable => return edge("拿不到目标窗口"),
    }

    let cy = (t.top + t.bottom) / 2;
    // 右侧优先：间隔 + 展开面板宽度放得进工作区右边才选右侧（任务书第 3 条）。
    let panel_left = t.right + gap;
    if panel_left + panel_w <= work.right {
        let panel = place_rect(panel_left, centered_top(cy, panel_h, work), panel_w, panel_h);
        let capsule = place_rect(panel_left, centered_top(cy, cap_h, work), cap_w, cap_h);
        let preview = preview_rect(panel, true, work, prev_w, prev_h, pgap);
        return Placement { capsule, panel, preview, side: Side::Right, reason: "右侧有空间" };
    }
    // 翻到左侧：面板右缘 = 目标左缘 - 间隔，向左展开、预览在面板左。
    let panel_right = t.left - gap;
    if panel_right - panel_w >= work.left {
        let panel = place_rect(panel_right - panel_w, centered_top(cy, panel_h, work), panel_w, panel_h);
        let capsule = place_rect(panel_right - cap_w, centered_top(cy, cap_h, work), cap_w, cap_h);
        let preview = preview_rect(panel, false, work, prev_w, prev_h, pgap);
        return Placement { capsule, panel, preview, side: Side::Left, reason: "右侧放不下，翻到左侧" };
    }
    edge("两侧都放不下")
}

#[cfg(test)]
mod tests {
    use super::*;

    // tokens.json 的实际值：胶囊 40×64、面板宽 208、4 行高 192、预览 300×180、间距 8。
    const DIMS: Dims = Dims { capsule_w: 40.0, capsule_h: 64.0, panel_w: 208.0, panel_h: 192.0, preview_w: 300.0, preview_h: 180.0, gap: 8.0, preview_gap: 8.0 };
    const WORK: Rect = Rect { left: 0, top: 0, right: 2560, bottom: 1392 };
    const R: fn(i32, i32, i32, i32) -> Rect = Rect::new;

    struct Case {
        name: &'static str,
        target: Option<Rect>,
        state: TargetState,
        scale: f64,
        capsule: Rect,
        panel: Rect,
        preview: Rect,
        side: Side,
    }

    #[test]
    fn placement_table() {
        let edge_cap = R(2520, 664, 2560, 728);
        let edge_panel = R(2352, 600, 2560, 792);
        let edge_prev = R(2044, 600, 2344, 780);
        let cases = [
            // 右侧有空间：目标 [600,300,1500,900]，坞在其右侧外、与目标垂直居中。
            Case { name: "right_space", target: Some(R(600, 300, 1500, 900)), state: TargetState::Normal, scale: 1.0,
                   capsule: R(1508, 568, 1548, 632), panel: R(1508, 504, 1716, 696), preview: R(1724, 504, 2024, 684), side: Side::Right },
            // 右侧放不下（2408+208>2560）翻左侧：面板右缘贴目标左缘-间隔，向左展开。
            Case { name: "flip_left", target: Some(R(1500, 300, 2400, 900)), state: TargetState::Normal, scale: 1.0,
                   capsule: R(1452, 568, 1492, 632), panel: R(1284, 504, 1492, 696), preview: R(976, 504, 1276, 684), side: Side::Left },
            // 两侧都放不下：目标横跨大半屏，退回屏幕边缘。
            Case { name: "both_no_room_edge", target: Some(R(100, 300, 2460, 900)), state: TargetState::Normal, scale: 1.0,
                   capsule: edge_cap, panel: edge_panel, preview: edge_prev, side: Side::ScreenEdge },
            // 最大化 / 全屏 / 最小化 / 拿不到目标：全部退回屏幕边缘。
            Case { name: "maximized_edge", target: Some(R(0, 0, 2560, 1392)), state: TargetState::Maximized, scale: 1.0,
                   capsule: edge_cap, panel: edge_panel, preview: edge_prev, side: Side::ScreenEdge },
            Case { name: "fullscreen_edge", target: Some(R(0, 0, 2560, 1440)), state: TargetState::Fullscreen, scale: 1.0,
                   capsule: edge_cap, panel: edge_panel, preview: edge_prev, side: Side::ScreenEdge },
            Case { name: "minimized_edge", target: Some(R(600, 300, 1500, 900)), state: TargetState::Minimized, scale: 1.0,
                   capsule: edge_cap, panel: edge_panel, preview: edge_prev, side: Side::ScreenEdge },
            Case { name: "no_target_edge", target: None, state: TargetState::Unavailable, scale: 1.0,
                   capsule: edge_cap, panel: edge_panel, preview: edge_prev, side: Side::ScreenEdge },
            // 靠近工作区底边：胶囊与面板上下超出时夹回工作区内。
            Case { name: "clamp_bottom", target: Some(R(600, 1350, 1500, 1392)), state: TargetState::Normal, scale: 1.0,
                   capsule: R(1508, 1328, 1548, 1392), panel: R(1508, 1200, 1716, 1392), preview: R(1724, 1200, 2024, 1380), side: Side::Right },
            // 同一目标在 125% / 150% 下的换算（间隔 8→10/12，尺寸整体只换算一次）。
            Case { name: "dpi_125", target: Some(R(600, 300, 1500, 900)), state: TargetState::Normal, scale: 1.25,
                   capsule: R(1510, 560, 1560, 640), panel: R(1510, 480, 1770, 720), preview: R(1780, 480, 2155, 705), side: Side::Right },
            Case { name: "dpi_150", target: Some(R(600, 300, 1500, 900)), state: TargetState::Normal, scale: 1.5,
                   capsule: R(1512, 552, 1572, 648), panel: R(1512, 456, 1824, 744), preview: R(1836, 456, 2286, 726), side: Side::Right },
        ];
        for c in &cases {
            let p = place(DockAnchor::Group, c.target, c.state, WORK, c.scale, DIMS);
            assert_eq!((p.capsule, p.panel, p.preview, p.side), (c.capsule, c.panel, c.preview, c.side), "case={}", c.name);
        }
    }

    #[test]
    fn screen_edge_mode_ignores_target_and_keeps_original_geometry() {
        let p = place(DockAnchor::ScreenEdge, Some(R(600, 300, 1500, 900)), TargetState::Normal, WORK, 1.0, DIMS);
        assert_eq!(p.side, Side::ScreenEdge);
        assert_eq!(p.reason, "屏幕边缘模式");
        // 与 dock::rect_for 在原单测里的期望一致（面板 2352,600；胶囊 2520,664）。
        assert_eq!(p.panel.fmt(), "[2352,600,2560,792]");
        assert_eq!(p.capsule.fmt(), "[2520,664,2560,728]");
    }

    #[test]
    fn fallback_reasons_are_specific() {
        let t = Some(R(600, 300, 1500, 900));
        assert_eq!(place(DockAnchor::Group, t, TargetState::Maximized, WORK, 1.0, DIMS).reason, "目标已最大化");
        assert_eq!(place(DockAnchor::Group, t, TargetState::Minimized, WORK, 1.0, DIMS).reason, "目标已最小化");
        assert_eq!(place(DockAnchor::Group, Some(R(100, 300, 2460, 900)), TargetState::Normal, WORK, 1.0, DIMS).reason, "两侧都放不下");
        assert_eq!(place(DockAnchor::Group, t, TargetState::Normal, WORK, 1.0, DIMS).reason, "右侧有空间");
    }
}
