//! 由脱敏的控件几何推断“栏数”。输入只有控件类型、层级、可见性与矩形，没有任何文本。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }
    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub depth: u8,
    /// 控件类型名（如 "Pane"），不是控件文本
    pub kind: &'static str,
    pub offscreen: bool,
    pub rect: Rect,
}

/// 能代表“一栏”的容器类控件；按钮、文本等不参与。
const COLUMN_KINDS: [&str; 7] = ["Pane", "Group", "List", "Tree", "Tab", "Document", "Table"];
/// 候选栏至少占窗口宽 12%、高 40%，过滤掉工具条和零碎面板
const MIN_WIDTH_PCT: i32 = 12;
const MIN_HEIGHT_PCT: i32 = 40;
/// 两个候选的水平重叠超过较窄者的 50% 视为同一栏
const SAME_COLUMN_OVERLAP_PCT: i32 = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inference {
    Columns(u8),
    /// 读到了控件但没有足够结构可判断（不假设一栏）
    Unknown(&'static str),
}

pub fn infer_columns(window: Rect, nodes: &[Node]) -> Inference {
    let (ww, wh) = (window.width(), window.height());
    if ww == 0 || wh == 0 {
        return Inference::Unknown("窗口矩形无效");
    }
    let mut spans: Vec<(i32, i32)> = nodes
        .iter()
        .filter(|n| !n.offscreen && n.depth >= 1 && COLUMN_KINDS.contains(&n.kind))
        .filter(|n| n.rect.width() * 100 >= ww * MIN_WIDTH_PCT && n.rect.height() * 100 >= wh * MIN_HEIGHT_PCT)
        // 几乎占满整窗的容器是外壳，不是一栏
        .filter(|n| n.rect.width() * 100 < ww * 92)
        .map(|n| (n.rect.left, n.rect.right))
        .collect();
    if spans.is_empty() {
        return Inference::Unknown("无足够容器结构");
    }
    spans.sort_unstable();
    let mut columns: Vec<(i32, i32)> = Vec::new();
    for (l, r) in spans {
        match columns.last_mut() {
            Some(last) if overlap_pct(*last, (l, r)) >= SAME_COLUMN_OVERLAP_PCT => {
                last.0 = last.0.min(l);
                last.1 = last.1.max(r);
            }
            _ => columns.push((l, r)),
        }
    }
    Inference::Columns(columns.len().min(u8::MAX as usize) as u8)
}

fn overlap_pct(a: (i32, i32), b: (i32, i32)) -> i32 {
    let overlap = (a.1.min(b.1) - a.0.max(b.0)).max(0);
    let narrower = (a.1 - a.0).min(b.1 - b.0).max(1);
    overlap * 100 / narrower
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: Rect = Rect { left: 0, top: 0, right: 1200, bottom: 800 };
    fn pane(l: i32, r: i32) -> Node {
        Node { depth: 2, kind: "Pane", offscreen: false, rect: Rect { left: l, top: 0, right: r, bottom: 700 } }
    }

    #[test]
    fn three_side_by_side_panes_are_three_columns() {
        let nodes = [pane(0, 300), pane(300, 800), pane(800, 1200)];
        assert_eq!(infer_columns(WIN, &nodes), Inference::Columns(3));
    }

    #[test]
    fn nested_overlapping_containers_count_once() {
        let nodes = [pane(0, 400), pane(10, 390), pane(400, 1200)];
        assert_eq!(infer_columns(WIN, &nodes), Inference::Columns(2));
    }

    #[test]
    fn offscreen_and_tiny_nodes_are_ignored() {
        let mut hidden = pane(0, 600);
        hidden.offscreen = true;
        let strip = Node { depth: 2, kind: "Pane", offscreen: false, rect: Rect { left: 0, top: 0, right: 1200, bottom: 30 } };
        let button = Node { kind: "Button", ..pane(0, 600) };
        assert_eq!(infer_columns(WIN, &[hidden, strip, button]), Inference::Unknown("无足够容器结构"));
    }

    #[test]
    fn full_width_shell_is_not_a_column() {
        assert_eq!(infer_columns(WIN, &[pane(0, 1200)]), Inference::Unknown("无足够容器结构"));
    }
}
