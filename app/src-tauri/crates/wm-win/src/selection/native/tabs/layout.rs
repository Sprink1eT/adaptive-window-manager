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
    pub fn rect(self, expand: bool) -> Rect {
        if self.folded && !expand {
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

pub(super) fn segment(length: i32, index: usize, count: usize) -> (i32, i32) {
    let n = count as i32;
    let i = index as i32;
    let room = length - 6 - 2 * (n - 1);
    (3 + room * i / n + 2 * i, 3 + room * (i + 1) / n + 2 * i)
}
pub(super) fn hit(length: i32, point: i32, count: usize) -> Option<usize> {
    (0..count).find(|&i| {
        let (lo, hi) = segment(length, i, count);
        (lo..hi).contains(&point)
    })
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
    fn side_prefers_left_then_right_and_gap_is_inert() {
        let mut a = anchor();
        a.frame.y = 0;
        let left = a.place(&[]).unwrap();
        assert!(left.edge == Edge::Left && left.full.x < a.frame.x);
        a.frame.x = 0;
        let right = a.place(&[]).unwrap();
        assert!(right.edge == Edge::Right && right.full.x >= a.frame.width);
        assert_eq!(hit(160, 1, 3), None);
        let (_, end) = segment(160, 0, 3);
        assert_eq!(hit(160, end, 3), None);
        assert_eq!(hit(160, end + 2, 3), Some(1));
    }
}
