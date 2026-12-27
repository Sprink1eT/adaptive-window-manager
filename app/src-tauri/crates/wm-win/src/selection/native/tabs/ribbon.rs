//! 以签的长边为横轴。绘制和点击始终使用同一帧的圆角边界，包括变宽途中。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Edge {
    #[default]
    Top,
    Left,
    Right,
    Bottom,
}
impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hit {
    Member(usize),
    Menu(usize),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Span {
    pub lo: i32,
    pub hi: i32,
}
impl Span {
    pub fn mid(self) -> i32 {
        (self.lo + self.hi) / 2
    }
    fn contains(self, x: i32) -> bool {
        (self.lo..self.hi).contains(&x)
    }
}

#[derive(Clone, Default, Debug)]
pub(super) struct Ribbon {
    pub blocks: Vec<Span>,
    pub menu: Option<Span>,
    pub edge: Edge,
    pub cross: Span,
    pub radius: i32,
    pub selected: Option<usize>,
    pub center: i32,
    pub line: bool,
    pub unit: i32,
}

impl Ribbon {
    pub fn new(
        edge: Edge,
        line: bool,
        length: i32,
        thickness: i32,
        count: usize,
        selected: Option<usize>,
    ) -> Self {
        // 复用交互预览 strip.ts 的 24/3/2/16 和 2:1 分配。末尾不足整除的像素给当前项。
        let scaled = |n| (n * thickness + 12) / 24;
        let pad = if line { 0 } else { scaled(3) };
        let gap = if line {
            (thickness / 2).max(1)
        } else {
            scaled(2)
        };
        let menu = (!line && selected.is_some()).then_some(Span {
            lo: length - pad - scaled(16),
            hi: length - pad,
        });
        let room = menu.map_or(length - pad, |m| m.lo - gap) - pad - (count as i32 - 1) * gap;
        let width = room / (count as i32 + i32::from(selected.is_some()));
        let mut lo = pad;
        let mut blocks = Vec::with_capacity(count);
        for i in 0..count {
            let span = if selected == Some(i) {
                room - width * (count as i32 - 1)
            } else if i + 1 == count && selected.is_none() {
                length - pad - lo
            } else {
                width
            };
            blocks.push(Span { lo, hi: lo + span });
            lo += span + gap;
        }
        Self {
            center: selected.map_or(0, |i| blocks[i].mid()),
            blocks,
            edge,
            menu,
            line,
            selected,
            radius: if line { thickness / 2 } else { scaled(4) },
            cross: Span {
                lo: pad,
                hi: thickness - pad,
            },
            unit: scaled(1).max(1),
        }
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (along, cross) = if self.edge.vertical() { (y, x) } else { (x, y) };
        if self.line || !self.cross.contains(cross) {
            return None;
        }
        if self.menu.is_some_and(|m| m.contains(along)) {
            return self.selected.map(Hit::Menu);
        }
        let i = self.blocks.iter().position(|b| b.contains(along))?;
        (self.coverage(self.blocks[i], along, cross) >= 0.5).then_some(Hit::Member(i))
    }

    /// 圆角只在四角求距离。亮边和命中都不扩大实际可见的矩形。
    pub fn coverage(&self, span: Span, along: i32, cross: i32) -> f32 {
        let r = self.radius.min((span.hi - span.lo) / 2);
        let u = (along - span.lo).min(span.hi - 1 - along);
        let v = (cross - self.cross.lo).min(self.cross.hi - 1 - cross);
        if u >= r || v >= r {
            return 1.;
        }
        let a = (r - u) as f32 - 0.5;
        let b = (r - v) as f32 - 0.5;
        (r as f32 + 0.5 - (a * a + b * b).sqrt()).clamp(0., 1.)
    }
}

pub(super) struct Transition {
    pub start: u64,
    pub from: Ribbon,
}
impl Transition {
    pub const DURATION: u64 = 220;
    /// 中途改向以实际显示的宽度为起点。读数沿两块中心移动，不绘制两套读数。
    pub fn frame(&self, end: &Ribbon, elapsed: u64) -> (Ribbon, f32) {
        let step = 1.
            - (1. - elapsed as f32 / Self::DURATION as f32)
                .clamp(0., 1.)
                .powi(3);
        let mix = |a: i32, b: i32| a + ((b - a) as f32 * step).round() as i32;
        let mut frame = end.clone();
        frame.center = mix(self.from.center, end.center);
        for (block, prev) in frame.blocks.iter_mut().zip(&self.from.blocks) {
            block.lo = mix(prev.lo, block.lo);
            block.hi = mix(prev.hi, block.hi);
        }
        (frame, step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_blocks_and_menu_keep_their_own_hit_regions_during_switches() {
        for edge in [Edge::Top, Edge::Left, Edge::Right, Edge::Bottom] {
            for n in 2..=16 {
                let strip = |i| Ribbon::new(edge, false, 40 + 20 * n as i32, 24, n, Some(i));
                let change = Transition {
                    start: 0,
                    from: strip(0),
                };
                let end = strip(n - 1);
                assert!(end.blocks[n - 1].hi - end.blocks[n - 1].lo >= 36);
                for t in [0, 24, 65, 180, Transition::DURATION] {
                    let (r, _) = change.frame(&end, t);
                    let hit = |a, c| {
                        if edge.vertical() {
                            r.hit(c, a)
                        } else {
                            r.hit(a, c)
                        }
                    };
                    for (i, span) in r.blocks.iter().enumerate() {
                        assert_eq!(hit(span.mid(), 12), Some(Hit::Member(i)));
                        assert_eq!(hit(span.lo, 3), None);
                        assert_eq!(hit(span.hi, 12), None);
                    }
                    assert_eq!(hit(r.menu.unwrap().mid(), 12), Some(Hit::Menu(n - 1)));
                }
            }
        }
        assert!(Ribbon::new(Edge::Bottom, true, 48, 4, 3, Some(1))
            .hit(12, 2)
            .is_none());
    }
}
