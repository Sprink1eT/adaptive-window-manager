//! 独立网页的内存接口。只把模拟几何提交给现有纯逻辑，不接触应用身份和桌面。
use std::cell::Cell;
use wm_core::{
    frame_geometry::Rect,
    layout::window_comfort::{
        evaluate_window_comfort, ComfortInput, DecisionKind, DisplayConstraints,
        EvidenceSufficiency,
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
) -> *const [i32; 5] {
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
        display_constraints: DisplayConstraints::Unknown,
        preference: Default::default(),
    }) else {
        return std::ptr::null();
    };
    if result.evidence != EvidenceSufficiency::InsufficientVisualOnly {
        return std::ptr::null();
    }
    let kind = match result.decision {
        DecisionKind::KeepOriginal => 1,
        DecisionKind::AdjustPositionOnly => 2,
        DecisionKind::VisualSuggestionOnly => 3,
        _ => return std::ptr::null(),
    };
    let r = result.recommended_frame;
    OUTPUT.with(|out| {
        out.set([kind, r.x, r.y, r.width, r.height]);
        out.as_ptr()
    })
}
