use super::ribbon::Edge;
use wm_core::frame_geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Anchor {
    pub frame: Rect,
    pub work: Rect,
    pub maximized: bool,
    pub dpi: i32,
    pub count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub full: Rect,
    pub edge: Edge,
    pub folded: bool,
}
impl Place {
    pub fn rect(self, hovered: bool, menu_open: bool) -> Rect {
        // 鼠标从标签移进菜单后仍要保留完整的返回路径。
        if self.folded && !hovered && !menu_open {
            let height = (self.full.height / 6).max(4);
            // 缩起时仍贴住锚窗或屏幕，不把整段标题栏盖住。
            let width = (height * 12).max(self.full.width / 3).min(self.full.width);
            Rect {
                x: self.full.x + (self.full.width - width) / 2,
                y: self.full.y
                    + if self.edge == Edge::Top {
                        self.full.height - height
                    } else {
                        0
                    },
                width,
                height,
            }
        } else {
            self.full
        }
    }
}
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}
/// 尽量保持仍合法的位置。锁定者由外层优先占位，展开后的完整区域也提前保留。
impl Anchor {
    pub fn place(self, taken: &[Rect]) -> Option<Place> {
        let Self {
            frame: f,
            work: w,
            dpi,
            count,
            ..
        } = self;
        if !(96..=768).contains(&dpi) || !(2..=16).contains(&count) {
            return None;
        }
        let scale = |n| (n * dpi + 48) / 96;
        let thick = scale(24);
        let minimum = scale(40 + 20 * count as i32);
        let length = (f.width / 4).clamp(scale(100), scale(260)).max(minimum);
        // 四组共享折叠行时，居中的首组两侧各需容纳两枚标签。
        // 预留 2 px 间隙；仍需保证每个成员都有可辨认的展开命中区。
        let length = if self.maximized {
            length.min(w.width.saturating_sub(8) / 5).max(minimum)
        } else {
            length
        };
        let right = w.x.checked_add(w.width)?;
        let bottom = w.y.checked_add(w.height)?;
        let end = f.x.checked_add(f.width)?;
        let base = f.y.checked_add(f.height)?;
        if f.x >= right
            || f.y >= bottom
            || end <= w.x
            || base <= w.y
            || w.width < length
            || w.height < thick
        {
            return None;
        }
        let center =
            f.x.saturating_add((f.width - length) / 2)
                .clamp(w.x, right - length);
        let outside = f.y.saturating_sub(thick);
        let small = f.width < length;
        let mut positions = Vec::new();
        if !self.maximized && !small {
            if outside >= w.y {
                positions.push((
                    Rect {
                        x: f.x
                            .saturating_add(scale(8).min(f.width - length))
                            .clamp(w.x, right - length),
                        y: outside,
                        width: length,
                        height: thick,
                    },
                    false,
                    false,
                ));
            }
            if w.height >= length && f.height >= length {
                for x in [f.x.saturating_sub(thick), end] {
                    if x >= w.x && x <= right - thick {
                        positions.push((
                            Rect {
                                x,
                                y: f.y.clamp(w.y, bottom - length),
                                width: thick,
                                height: length,
                            },
                            true,
                            false,
                        ));
                    }
                }
            }
        }
        positions.push((
            Rect {
                x: center,
                y: outside.clamp(w.y, bottom - thick),
                width: length,
                height: thick,
            },
            false,
            true,
        ));
        for (origin, vertical, folded) in positions {
            // 最多四组，每个障碍只需考察它的两个端点。
            let mut candidates = vec![origin];
            for r in taken {
                if vertical {
                    for y in [
                        r.y.saturating_sub(length + 2),
                        r.y.saturating_add(r.height + 2),
                    ] {
                        candidates.push(Rect { y, ..origin });
                    }
                } else {
                    for x in [
                        r.x.saturating_sub(length + 2),
                        r.x.saturating_add(r.width + 2),
                    ] {
                        candidates.push(Rect { x, ..origin });
                    }
                }
            }
            candidates.sort_by_key(|r| r.x.abs_diff(origin.x).max(r.y.abs_diff(origin.y)));
            for r in candidates {
                if r.x >= w.x
                    && r.y >= w.y
                    && r.x <= right - r.width
                    && r.y <= bottom - r.height
                    && !taken.iter().any(|other| overlaps(*other, r))
                {
                    return Some(Place {
                        full: r,
                        edge: if vertical {
                            if r.x < f.x {
                                Edge::Left
                            } else {
                                Edge::Right
                            }
                        } else if folded && outside < w.y {
                            Edge::Bottom
                        } else {
                            Edge::Top
                        },
                        folded,
                    });
                }
            }
        }
        None
    }
}

/// 菜单和标签用同一工作区与 DPI。绘制和命中共用两行矩形，内边距与行距不可点击。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MenuLayout {
    pub bounds: Rect,
    pub rows: [Rect; 2],
    pub font: i32,
}

impl MenuLayout {
    pub fn at(a: Anchor, place: Place, [x, y]: [i32; 2]) -> Option<Self> {
        let w = a.work;
        let r = place.full;
        let px = |n| (n * a.dpi + 48) / 96;
        let (width, height) = (px(176), px(76));
        if width > w.width || height > w.height {
            return None;
        }
        let max_x = w.x.checked_add(w.width)?.checked_sub(width)?;
        let max_y = w.y.checked_add(w.height)?.checked_sub(height)?;
        // 优先向窗口一侧展开，另一侧也放不下时不覆盖发起点击的标签。
        let (x, y) = if place.edge.vertical() {
            let left = r.x.checked_sub(width).filter(|&v| v >= w.x);
            let right = r.x.checked_add(r.width).filter(|&v| v <= max_x);
            let side = if place.edge == Edge::Left {
                right.or(left)
            } else {
                left.or(right)
            }?;
            (side, y.saturating_sub(height / 2).clamp(w.y, max_y))
        } else {
            let below = r.y.checked_add(r.height).filter(|&v| v <= max_y);
            let above = r.y.checked_sub(height).filter(|&v| v >= w.y);
            (
                x.saturating_sub(width / 2).clamp(w.x, max_x),
                below.or(above)?,
            )
        };
        let (pad, gap) = (px(3), px(2));
        let split = (height - gap) / 2;
        let rows = [(pad, split), (split + gap, height - pad)].map(|(top, bottom)| Rect {
            x: pad,
            y: top,
            width: width - 2 * pad,
            height: bottom - top,
        });
        Some(Self {
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
            rows,
            font: px(14),
        })
    }

    pub fn hit(self, x: i32, y: i32) -> Option<usize> {
        let x = x.checked_sub(self.bounds.x)?;
        let y = y.checked_sub(self.bounds.y)?;
        self.rows
            .iter()
            .position(|r| (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn anchor() -> Anchor {
        Anchor {
            frame: Rect {
                x: 320,
                y: 240,
                width: 640,
                height: 540,
            },
            work: Rect {
                x: 0,
                y: 0,
                width: 1280,
                height: 960,
            },
            maximized: false,
            dpi: 96,
            count: 3,
        }
    }
    #[test]
    fn adjacent_and_coincident_groups_keep_independent_expanded_targets() {
        for maximized in [false, true] {
            let a = Anchor {
                maximized,
                ..anchor()
            };
            let mut occupied = vec![];
            for _ in 0..4 {
                let p = a.place(&occupied).unwrap();
                assert_eq!(p.folded, maximized);
                assert!(!occupied.iter().any(|&r| overlaps(r, p.full)));
                occupied.push(p.full);
            }
        }
    }
    #[test]
    fn review_four_maximized_pairs_share_a_1280_px_work_area() {
        let a = Anchor {
            frame: anchor().work,
            maximized: true,
            count: 2,
            ..anchor()
        };
        let mut taken = vec![];
        for _ in 0..4 {
            let p = a.place(&taken).expect("四组都应可达");
            assert!(p.folded);
            assert!(!taken.iter().any(|&other| overlaps(p.full, other)));
            taken.push(p.full);
        }
    }
    #[test]
    fn menu_keeps_a_folded_tab_expanded_and_adjacent_until_close() {
        let a = Anchor {
            maximized: true,
            ..anchor()
        };
        let p = a.place(&[]).unwrap();
        assert_eq!(p.rect(false, false).height, 4);
        assert_eq!(p.rect(false, true), p.rect(true, false));
        let r = p.rect(false, true);
        let menu = MenuLayout::at(a, p, [r.x + 10, r.y + 12]).unwrap();
        assert_eq!(menu.bounds.y, r.y + r.height);
        assert_eq!(r.height, 24);
    }

    #[test]
    fn vertical_menu_touches_both_sides_at_the_clicked_height() {
        let mut a = anchor();
        a.frame.y = 0;
        for (x, edge) in [(320, Edge::Left), (0, Edge::Right)] {
            a.frame.x = x;
            let p = a.place(&[]).unwrap();
            assert_eq!(p.edge, edge);
            for y in [10, p.full.height / 2, p.full.height - 10] {
                let m = MenuLayout::at(a, p, [p.full.x + 10, y]).unwrap().bounds;
                assert!((m.y..m.y + m.height).contains(&y));
                assert_eq!(m.y, (y - m.height / 2).max(0));
                if edge == Edge::Left {
                    assert_eq!(p.full.x + p.full.width, m.x);
                } else {
                    assert_eq!(m.x + m.width, p.full.x);
                }
            }
        }
    }

    #[test]
    fn menu_font_padding_and_inert_gap_scale_together() {
        for (dpi, font, pad, gap) in [(96, 14, 3, 2), (144, 21, 5, 3), (192, 28, 6, 4)] {
            let a = Anchor { dpi, ..anchor() };
            let p = a.place(&[]).unwrap();
            let m = MenuLayout::at(a, p, [p.full.x, p.full.y]).unwrap();
            let Rect { x, y, .. } = m.bounds;
            assert_eq!(m.font, font);
            assert_eq!(m.hit(x + pad - 1, y + pad), None);
            assert_eq!(m.hit(x + pad, y + pad), Some(0));
            let end = y + m.rows[0].y + m.rows[0].height;
            for i in 0..gap {
                assert_eq!(m.hit(x + pad, end + i), None);
            }
            assert_eq!(m.hit(x + pad, end + gap), Some(1));
        }
    }

    #[test]
    fn a_work_area_can_fit_the_tab_without_fitting_the_menu() {
        let tiny = Rect {
            x: -100,
            y: 0,
            width: 100,
            height: 24,
        };
        let a = Anchor {
            frame: tiny,
            work: tiny,
            maximized: true,
            ..anchor()
        };
        let p = a.place(&[]).unwrap();
        assert_eq!(MenuLayout::at(a, p, [-50, 4]), None);
        assert_eq!(p.rect(true, false), tiny);
    }
}
