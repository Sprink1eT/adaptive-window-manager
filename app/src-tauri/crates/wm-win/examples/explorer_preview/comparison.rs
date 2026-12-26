//! 只把工作区、可见框和 DPI 交给算法。预览不保留句柄、应用标识或设备名。
use wm_core::frame_geometry::Rect;
use wm_core::layout::window_comfort::{
    evaluate_window_comfort, ComfortInput, DecisionKind, DisplayConstraints, EvidenceSufficiency,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub area: Rect,
    pub frame: Rect,
    pub dpi: u32,
}

pub struct Comparison {
    pub sample: Sample,
    pub suggested: Rect,
    pub headline: &'static str,
}

pub fn compare(first: Sample, last: Sample) -> Option<Comparison> {
    if first != last || !(48..=768).contains(&first.dpi) {
        return None;
    }
    let result = evaluate_window_comfort(&ComfortInput {
        work_area: first.area,
        current_frame: first.frame,
        dpi: first.dpi,
        app_min_size: None,
        display_constraints: DisplayConstraints::Unknown,
        preference: Default::default(),
    })
    .ok()?;
    if result.evidence != EvidenceSufficiency::InsufficientVisualOnly {
        return None;
    }
    let headline = match result.decision {
        DecisionKind::KeepOriginal => "暂时保留原样",
        DecisionKind::AdjustPositionOnly => "宽高不变，只比较位置",
        DecisionKind::VisualSuggestionOnly => "可以试试另一种尺寸",
        _ => return None,
    };
    Some(Comparison {
        sample: first,
        suggested: result.recommended_frame,
        headline,
    })
}

impl Comparison {
    /// 两张图使用同一坐标系，越出工作区的部分也要完整可见。
    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        let edges = |r: Rect| {
            let (x, y) = (f64::from(r.x), f64::from(r.y));
            (x, y, x + f64::from(r.width), y + f64::from(r.height))
        };
        let mut all = edges(self.sample.area);
        for frame in [self.sample.frame, self.suggested] {
            let (x, y, right, bottom) = edges(frame);
            all = (
                all.0.min(x),
                all.1.min(y),
                all.2.max(right),
                all.3.max(bottom),
            );
        }
        all
    }

    pub fn dimensions(&self, frame: Rect) -> String {
        let area = self.sample.area;
        format!(
            "{} × {} px    左 {}    上 {}",
            frame.width,
            frame.height,
            i64::from(frame.x) - i64::from(area.x),
            i64::from(frame.y) - i64::from(area.y)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Sample {
        Sample {
            area: Rect {
                x: -2560,
                y: 40,
                width: 2560,
                height: 1400,
            },
            frame: Rect {
                x: -2561,
                y: 290,
                width: 1280,
                height: 900,
            },
            dpi: 96,
        }
    }

    #[test]
    fn changed_target_or_invalid_dpi_cannot_be_presented() {
        let a = sample();
        let mut b = a;
        b.frame.x += 1;
        assert!(compare(a, b).is_none());
        let bad = Sample { dpi: 0, ..a };
        assert!(compare(bad, bad).is_none());
    }

    #[test]
    fn partial_overhang_keeps_scale_and_relative_origin_on_left_monitor() {
        let a = sample();
        let view = compare(a, a).unwrap();
        assert_eq!(view.bounds(), (-2561., 40., 0., 1440.));
        assert_eq!(
            view.suggested,
            Rect {
                x: -2560,
                ..a.frame
            }
        );
        assert!(view.dimensions(a.frame).contains("左 -1"));
        assert_eq!(view.headline, "宽高不变，只比较位置");
    }

    #[test]
    fn one_extra_pixel_on_an_unknown_window_does_not_force_a_preset() {
        let mut a = sample();
        a.area = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 984,
        };
        a.frame = Rect {
            x: 0,
            y: 142,
            width: 1280,
            height: 700,
        };
        let fits = compare(a, a).unwrap().suggested;
        assert_eq!(fits, a.frame);
        a.frame.width += 1;
        let preview = compare(a, a).unwrap();
        assert_eq!(preview.suggested, fits);
        assert_eq!(preview.headline, "可以试试另一种尺寸");
    }

    #[test]
    fn unknown_layout_offers_only_a_visual_alternative_then_stops() {
        let mut a = sample();
        a.dpi = 144;
        a.frame = Rect {
            x: -1900,
            y: 230,
            width: 720,
            height: 500,
        };
        let first = compare(a, a).unwrap();
        assert_eq!(first.headline, "可以试试另一种尺寸");
        a.frame = first.suggested;
        let next = compare(a, a).unwrap();
        assert_eq!(next.headline, "暂时保留原样");
        assert_eq!(next.suggested, a.frame);
    }
}
