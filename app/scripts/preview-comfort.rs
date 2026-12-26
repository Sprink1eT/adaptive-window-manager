//! 独立网页的内存接口。只提交模拟几何和示例应用自己声明的范围，不接触真实桌面。
use std::cell::Cell;
use wm_core::{
    frame_geometry::Rect,
    layout::{
        window_comfort::{
            evaluate_window_comfort, ComfortInput, DecisionKind, DisplayConstraints,
            EvidenceSufficiency, SizeBand, VerifiedDisplayConstraints,
        },
        Size,
    },
};

thread_local! {
    // 单线程 Wasm。调用方在下次计算前复制五个整数，不持有 Rust 堆上的对象。
    static OUTPUT: Cell<[i32; 5]> = const { Cell::new([0; 5]) };
}

#[no_mangle]
pub extern "C" fn recommend(
    work_width: i32,
    work_height: i32,
    dpi: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    supplied: i32,
    min_w: i32,
    min_h: i32,
    from_w: i32,
    from_h: i32,
    to_w: i32,
    to_h: i32,
) -> *const [i32; 5] {
    // 缺项或冲突时不退回外框建议，避免演示“明知放不下仍然调整”。
    let display_constraints = match supplied {
        0 if [min_w, min_h, from_w, from_h, to_w, to_h] == [0; 6] => DisplayConstraints::Unknown,
        1 if min_w <= from_w && min_h <= from_h => {
            let size = |width, height| Size { width, height };
            DisplayConstraints::Verified(VerifiedDisplayConstraints {
                min_usable: size(min_w, min_h),
                max_useful: None,
                preferred_band: Some(SizeBand {
                    min: size(from_w, from_h),
                    max: size(to_w, to_h),
                }),
                coupled_options: Vec::new(),
            })
        }
        _ => return std::ptr::null(),
    };
    let Ok(result) = evaluate_window_comfort(&ComfortInput {
        work_area: Rect {
            x: 0,
            y: 0,
            width: work_width,
            height: work_height,
        },
        current_frame: Rect {
            x,
            y,
            width,
            height,
        },
        dpi,
        app_min_size: None,
        display_constraints,
        preference: Default::default(),
    }) else {
        return std::ptr::null();
    };
    let supported = match result.evidence {
        EvidenceSufficiency::InsufficientVisualOnly => supplied == 0,
        EvidenceSufficiency::Sufficient => supplied == 1,
        EvidenceSufficiency::Conflicting => false,
    };
    if !supported {
        return std::ptr::null();
    }
    let kind = match result.decision {
        DecisionKind::KeepOriginal => 1,
        DecisionKind::AdjustPositionOnly => 2,
        DecisionKind::VisualSuggestionOnly if supplied == 0 => 3,
        DecisionKind::AdjustSizeAndPosition if supplied == 1 => 3,
        _ => return std::ptr::null(),
    };
    let r = result.recommended_frame;
    OUTPUT.with(|out| {
        out.set([kind, r.x, r.y, r.width, r.height]);
        out.as_ptr()
    })
}
