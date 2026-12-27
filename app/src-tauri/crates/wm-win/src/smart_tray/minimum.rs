//! 下限仅用于本次缩小。双选的主动试调及用户确认的本次试调方案可以重算，原授权仍只否决。
#[cfg(test)]
mod bounds;
#[cfg(windows)]
mod native;
#[cfg(windows)]
pub(super) use native::{checked_goal, display_matches};

use super::rules::{changed, Layout};
use wm_core::{
    frame_geometry::{outer_for_visible, FrameMargins, Rect},
    layout::{
        window_comfort::{
            evaluate_window_comfort, evaluate_window_trial, ComfortInput, DecisionKind,
            DisplayConstraints, EvidenceSufficiency,
        },
        Size,
    },
};

const UNKNOWN: &str = "无法核实应用的尺寸下限，未调整。";

fn requested(enabled: bool, before: Rect, goal: Rect) -> bool {
    enabled && (goal.width < before.width || goal.height < before.height)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Check {
    Veto,
    Reported,
    RetryTrial,
}

pub(super) fn strict(before: Rect, goal: Rect) -> Option<Check> {
    requested(true, before, goal).then_some(Check::Reported)
}

pub(super) fn policy(
    enabled: bool,
    less_resize: bool,
    original_authorization: bool,
    before: Rect,
    goal: Rect,
) -> Option<Check> {
    requested(enabled, before, goal).then_some(if less_resize && !original_authorization {
        Check::RetryTrial
    } else {
        Check::Veto
    })
}

struct Reply {
    system: [i32; 2],
    minimum: [i32; 2],
    maximum: [i32; 2],
}

fn resolve(
    layout: &Layout,
    goal: Rect,
    check: Check,
    current_outer: Rect,
    margins: FrameMargins,
    ask: impl FnOnce() -> Result<Reply, &'static str>,
) -> Result<Option<Rect>, &'static str> {
    let outer = |r| outer_for_visible(r, margins).map_err(|_| UNKNOWN);
    if !layout.valid() || outer(layout.rect())? != current_outer {
        return Err(UNKNOWN);
    }
    let goal_outer = outer(goal)?;
    let Reply {
        system,
        minimum,
        maximum,
    } = ask()?;
    // 普通新窗没有逐应用认可。每个缩小的方向都需要应用明确报告的下限，且保留一成余量。
    if check == Check::Reported {
        for (i, (old, new)) in [
            (current_outer.width, goal_outer.width),
            (current_outer.height, goal_outer.height),
        ]
        .into_iter()
        .enumerate()
        {
            if new < old
                && (minimum[i] <= system[i] || i64::from(new) * 10 < i64::from(minimum[i]) * 11)
            {
                return Err(UNKNOWN);
            }
        }
    }
    if accepts(current_outer, goal_outer, system, minimum, maximum)? {
        return Ok(Some(goal));
    }
    if check != Check::RetryTrial {
        return Ok(None);
    }
    // 只有高于系统预填的方向才有独立线索。未知轴沿用内核的最小正尺寸。
    let axis = |i: usize, hidden: i32| {
        if minimum[i] == system[i] {
            Ok(1)
        } else {
            minimum[i]
                .checked_sub(hidden)
                .filter(|&v| v > 0)
                .ok_or(UNKNOWN)
        }
    };
    let floor = Size {
        width: axis(0, current_outer.width - layout.frame[2])?,
        height: axis(1, current_outer.height - layout.frame[3])?,
    };
    let Some(revised) = recalculate(layout, goal, floor) else {
        return Ok(None);
    };
    // 最后与同一次回复在外框口径逐轴比对，不二次询问或尝试写窗。
    let result = outer(revised)?;
    Ok([result.width, result.height]
        .into_iter()
        .enumerate()
        .all(|(i, v)| (minimum[i]..=maximum[i]).contains(&v))
        .then_some(revised))
}

fn recalculate(layout: &Layout, goal: Rect, floor: Size) -> Option<Rect> {
    let current = layout.rect();
    let [x, y, width, height] = layout.area;
    let input = ComfortInput {
        work_area: Rect {
            x,
            y,
            width,
            height,
        },
        current_frame: current,
        dpi: layout.dpi as u32,
        // 保住另一轴，避免只差一点高度，却因重新采样而把宽度改得更多。
        app_min_size: Some(Size {
            width: floor.width.max(current.width.min(goal.width)),
            height: floor.height.max(current.height.min(goal.height)),
        }),
        display_constraints: DisplayConstraints::Unknown,
        preference: Default::default(),
    };
    let result = evaluate_window_trial(&input).ok()?;
    let revised = result.recommended_frame;
    if result.decision != DecisionKind::VisualSuggestionOnly
        || result.evidence != EvidenceSufficiency::InsufficientVisualOnly
        || !changed(current, revised)
        || !within_change(current, goal, revised)
    {
        return None;
    }
    // 新一轮试调从无下限重新开始。无论有无本次实际下限，复算都必须停在同一外框。
    for app_min_size in [None, Some(floor)] {
        let verified = evaluate_window_comfort(&ComfortInput {
            current_frame: revised,
            app_min_size,
            ..input.clone()
        })
        .ok()?;
        if verified.decision != DecisionKind::KeepOriginal || verified.recommended_frame != revised
        {
            return None;
        }
    }
    Some(revised)
}

fn within_change(current: Rect, goal: Rect, revised: Rect) -> bool {
    let edges = |r: Rect| {
        let [x, y, w, h] = [r.x, r.y, r.width, r.height].map(i64::from);
        [x, y, x + w, y + h, w, h]
    };
    edges(current)
        .into_iter()
        .zip(edges(goal))
        .zip(edges(revised))
        .all(|((a, b), v)| (a.min(b)..=a.max(b)).contains(&v))
}

// 两边都是同一缩放下的物理外框。系统预填值没有提供独立于系统的应用线索。
fn accepts(
    current: Rect,
    goal: Rect,
    system: [i32; 2],
    minimum: [i32; 2],
    maximum: [i32; 2],
) -> Result<bool, &'static str> {
    let current = [current.width, current.height];
    let goal = [goal.width, goal.height];
    for i in 0..2 {
        if minimum[i] < system[i] || minimum[i] > current[i] || maximum[i] < current[i].max(goal[i])
        {
            return Err(UNKNOWN);
        }
    }
    Ok(!(0..2).any(|i| minimum[i] > system[i] && goal[i] < minimum[i]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart_tray::rules::{coords, suggest_trial};

    const CURRENT: Rect = Rect {
        x: -900,
        y: 32,
        width: 900,
        height: 720,
    };
    const SYSTEM: [i32; 2] = [136, 39];
    const MAX: [i32; 2] = [1920, 1080];
    const MARGINS: FrameMargins = FrameMargins {
        left: 5,
        top: 0,
        right: 7,
        bottom: 8,
    };

    fn sample() -> Layout {
        Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "sample.exe".into(),
            class: "Main".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            area: [0, 0, 1024, 720],
            frame: [22, 12, 980, 695],
            dpi: 96,
        }
    }

    #[test]
    fn unlisted_windows_require_explicit_limits_and_headroom_on_each_shrinking_axis() {
        let t = sample();
        let start = t.rect();
        let outer = outer_for_visible(start, MARGINS).unwrap();
        let goal = Rect {
            width: 885,
            height: 670,
            ..start
        };
        let attempt = |minimum| {
            resolve(
                &t,
                goal,
                strict(start, goal).unwrap(),
                outer,
                MARGINS,
                || {
                    Ok(Reply {
                        system: SYSTEM,
                        minimum,
                        maximum: MAX,
                    })
                },
            )
        };
        assert_eq!(strict(start, start), None);
        assert_eq!(
            strict(
                start,
                Rect {
                    width: 981,
                    ..start
                }
            ),
            None
        );
        for reply in [SYSTEM, [480, 39], [136, 300], [860, 300], [480, 650]] {
            assert_eq!(attempt(reply), Err(UNKNOWN));
        }
        assert_eq!(attempt([480, 300]), Ok(Some(goal)));
    }

    #[test]
    fn combined_trial_can_recalculate_but_original_authorization_only_vetoes() {
        let layout = sample();
        let start = layout.rect();
        let original = suggest_trial(&layout, true).unwrap();
        let outer = outer_for_visible(start, MARGINS).unwrap();
        assert_eq!(coords(original), [143, 14, 737, 682]);
        let attempt = |less, auto, minimum| {
            let check = policy(true, less, auto, start, original).unwrap();
            resolve(&layout, original, check, outer, MARGINS, || {
                Ok(Reply {
                    system: SYSTEM,
                    minimum,
                    maximum: MAX,
                })
            })
            .unwrap()
            .map(coords)
        };
        assert_eq!(policy(false, true, false, start, original), None);
        assert_eq!(attempt(false, false, [794, 694]), None);
        assert_eq!(attempt(true, true, [794, 694]), None);
        assert_eq!(attempt(true, false, SYSTEM), Some(coords(original)));
        // 不可见部分合计宽 12、高 8。可见下限 782 × 686，不直接把下限当目标。
        assert_eq!(attempt(true, false, [794, 39]), Some([121, 14, 782, 682]));
        assert_eq!(attempt(true, false, [136, 694]), Some([143, 12, 737, 686]));
        let accepted = attempt(true, false, [794, 694]).unwrap();
        assert_eq!(accepted, [120, 12, 783, 686]);
        let rect = |frame| {
            Layout {
                frame,
                ..layout.clone()
            }
            .rect()
        };
        let trial = crate::smart_tray::rules::Rule::approved(&layout, rect(accepted));
        assert!(trial.accepts_trial(&layout, rect(accepted)));
        for changed_minimum in [SYSTEM, [794, 695]] {
            assert!(!attempt(true, false, changed_minimum)
                .is_some_and(|frame| trial.accepts_trial(&layout, rect(frame))));
        }
        assert_eq!(attempt(true, false, [outer.width, outer.height]), None);
        let failed = |rect| {
            resolve(&layout, original, Check::RetryTrial, rect, MARGINS, || {
                Err("超时")
            })
        };
        assert_eq!(failed(outer), Err("超时"));
        // 外框已变化时甚至不应发送询问。
        assert_eq!(failed(Rect { x: 0, ..outer }), Err(UNKNOWN));
    }

    #[test]
    fn keep_the_other_axis_and_refuse_extra_motion_on_a_scaled_display() {
        let mut layout = Layout {
            area: [-1536, 0, 1536, 816],
            frame: [-1488, 0, 1446, 815],
            dpi: 120,
            ..sample()
        };
        let floor = Size {
            width: 1100,
            height: 775,
        };
        let goal = suggest_trial(&layout, true).unwrap();
        assert_eq!(coords(goal), [-1321, 16, 1105, 773]);
        assert_eq!(
            recalculate(&layout, goal, floor).map(coords),
            Some([-1322, 15, 1107, 775])
        );
        // 第二扇窗的原建议不改上沿，重算可能从 y=27 移到 15，应停下。
        layout.frame = [-1498, 27, 1493, 784];
        let goal = suggest_trial(&layout, true).unwrap();
        assert_eq!(goal.y, 27);
        assert_eq!(recalculate(&layout, goal, floor), None);
    }

    #[test]
    fn ask_only_when_opted_in_and_at_least_one_axis_shrinks() {
        let larger = Rect {
            width: 920,
            height: 740,
            ..CURRENT
        };
        let narrower = Rect {
            width: 899,
            ..larger
        };
        assert!(!requested(false, CURRENT, narrower));
        assert!(!requested(true, CURRENT, CURRENT));
        assert!(!requested(true, CURRENT, Rect { x: -860, ..CURRENT }));
        assert!(!requested(true, CURRENT, larger));
        assert!(requested(true, CURRENT, narrower));
        assert!(requested(
            true,
            CURRENT,
            Rect {
                height: 719,
                ..larger
            }
        ));
    }

    #[test]
    fn compare_both_axes_of_outer_bounds_including_exact_limit() {
        let goal = outer_for_visible(
            Rect {
                width: 724,
                height: 580,
                ..CURRENT
            },
            MARGINS,
        )
        .unwrap();
        let permits = |minimum| accepts(CURRENT, goal, SYSTEM, minimum, MAX);
        assert_eq!(permits(SYSTEM), Ok(true));
        assert_eq!(permits([736, 588]), Ok(true));
        assert_eq!(permits([737, 39]), Ok(false));
        assert_eq!(permits([136, 589]), Ok(false));
        assert_eq!(permits([737, 589]), Ok(false));
        assert_eq!(permits([135, 589]), Err(UNKNOWN));
        assert_eq!(permits([737, 721]), Err(UNKNOWN));
        assert_eq!(
            accepts(CURRENT, goal, SYSTEM, [737, 588], [736, 720]),
            Err(UNKNOWN)
        );
    }
}
