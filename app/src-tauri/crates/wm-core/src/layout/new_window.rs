//! 单个新窗只从现有空闲工作区选择位置。
use crate::frame_geometry::{validate, Rect};

fn right(rect: Rect) -> i32 {
    rect.x + rect.width
}

fn bottom(rect: Rect) -> i32 {
    rect.y + rect.height
}

pub fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    validate(a).ok()?;
    validate(b).ok()?;
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let r = right(a).min(right(b));
    let b = bottom(a).min(bottom(b));
    (r > x && b > y).then(|| Rect {
        x,
        y,
        width: r - x,
        height: b - y,
    })
}

pub struct FreeSpace {
    work: Rect,
    areas: Vec<Rect>,
}

impl FreeSpace {
    /// 后台把遮挡从工作区切除。四向片段可以交叠，保留跨越切线的空闲区域。
    pub fn prepare(work: Rect, obstacles: impl IntoIterator<Item = Rect>) -> Option<Self> {
        validate(work).ok()?;
        let mut areas = vec![work];
        for obstacle in obstacles {
            let mut next = Vec::new();
            for area in areas {
                let Some(overlap) = intersection(area, obstacle) else {
                    next.push(area);
                    continue;
                };
                next.extend(
                    [
                        Rect {
                            width: overlap.x - area.x,
                            ..area
                        },
                        Rect {
                            x: right(overlap),
                            width: right(area) - right(overlap),
                            ..area
                        },
                        Rect {
                            height: overlap.y - area.y,
                            ..area
                        },
                        Rect {
                            y: bottom(overlap),
                            height: bottom(area) - bottom(overlap),
                            ..area
                        },
                    ]
                    .into_iter()
                    .filter(|slot| slot.width > 0 && slot.height > 0),
                );
            }
            areas = Vec::new();
            for slot in next {
                if areas
                    .iter()
                    .any(|&area| intersection(area, slot) == Some(slot))
                {
                    continue;
                }
                areas.retain(|&area| intersection(slot, area) != Some(area));
                areas.push(slot);
                if areas.len() > 128 {
                    return None;
                }
            }
        }
        Some(Self { work, areas })
    }

    /// 原生矩形已合适时保持原状。弱位置偏好仅用于排序等距的无新增遮挡候选。
    pub fn select(&self, native: Rect, preferred: Option<(i32, i32)>) -> Option<Rect> {
        validate(native).ok()?;
        if self
            .areas
            .iter()
            .any(|&area| intersection(area, native) == Some(native))
        {
            return None;
        }
        self.nearest(native, preferred)
    }

    /// 原尺寸已合适或能平移到空闲区时不缩放。仅在无法容纳时考虑经核实的尺寸。
    pub fn select_with_size(&self, native: Rect, preferred: super::Size) -> Option<Rect> {
        validate(native).ok()?;
        if self
            .areas
            .iter()
            .any(|&area| intersection(area, native) == Some(native))
        {
            return None;
        }
        self.nearest(native, None).or_else(|| {
            if !preferred.valid()
                || preferred.width > native.width
                || preferred.height > native.height
            {
                return None;
            }
            self.nearest(
                Rect {
                    width: preferred.width,
                    height: preferred.height,
                    ..native
                },
                None,
            )
        })
    }

    fn nearest(&self, native: Rect, preferred: Option<(i32, i32)>) -> Option<Rect> {
        let distance = |rect: Rect, point: (i32, i32)| {
            u64::from(rect.x.abs_diff(point.0)) + u64::from(rect.y.abs_diff(point.1))
        };
        self.areas
            .iter()
            .filter(|area| area.width >= native.width && area.height >= native.height)
            .map(|&area| Rect {
                x: native.x.clamp(area.x, right(area) - native.width),
                y: native.y.clamp(area.y, bottom(area) - native.height),
                width: native.width,
                height: native.height,
            })
            .min_by_key(|&rect| {
                (
                    distance(rect, (native.x, native.y)),
                    preferred.map_or(0, |point| distance(rect, point)),
                    rect.y,
                    rect.x,
                )
            })
            .filter(|&rect| intersection(self.work, rect) == Some(rect))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn preserves_clear_native_rect_and_moves_overlapping_rect_with_original_size() {
        let space = FreeSpace::prepare(rect(-100, 0, 100, 100), [rect(-100, 0, 50, 50)]).unwrap();
        assert_eq!(space.select(rect(-50, 5, 30, 30), None), None);
        assert_eq!(
            space.select(rect(-70, 5, 30, 30), None),
            Some(rect(-50, 5, 30, 30))
        );
        assert_eq!(space.select(rect(-99, 0, 99, 99), None), None);
    }

    #[test]
    fn weak_position_breaks_ties_without_causing_an_unnecessary_move() {
        let space = FreeSpace::prepare(rect(0, 0, 100, 100), [rect(0, 0, 50, 50)]).unwrap();
        assert_eq!(
            space.select(rect(30, 30, 20, 20), Some((0, 50))),
            Some(rect(30, 50, 20, 20))
        );
        assert_eq!(space.select(rect(50, 0, 20, 20), Some((0, 50))), None);
    }

    #[test]
    fn size_reference_is_only_used_when_translation_cannot_clear_obstacles() {
        let space = FreeSpace::prepare(rect(0, 0, 100, 100), [rect(0, 0, 60, 100)]).unwrap();
        let size = super::super::Size {
            width: 35,
            height: 45,
        };
        assert_eq!(space.select_with_size(rect(60, 0, 40, 60), size), None);
        assert_eq!(
            space.select_with_size(rect(45, 0, 40, 60), size),
            Some(rect(60, 0, 40, 60))
        );
        assert_eq!(
            space.select_with_size(rect(30, 0, 70, 60), size),
            Some(rect(60, 0, 35, 45))
        );
        assert_eq!(space.select_with_size(rect(0, 0, 70, 30), size), None);
    }
}
