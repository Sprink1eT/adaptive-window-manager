//! 真实 Win32 DPI 后端：线程上下文查询与进程 PMv2 设置。

use super::{DpiAwarenessLevel, DpiBackend};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
    DPI_AWARENESS_CONTEXT_UNAWARE, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
};

pub(super) struct Win32DpiBackend;

impl DpiBackend for Win32DpiBackend {
    fn set_pm_v2_hresult(&self) -> u32 {
        // 只能在创建窗口前成功一次；失败码原样回传，交给上层按回读级别判定。
        let result =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        match result {
            Ok(()) => 0,
            Err(error) => error.code().0 as u32,
        }
    }

    fn current_level(&self) -> DpiAwarenessLevel {
        level_from_context(unsafe { GetThreadDpiAwarenessContext() })
    }
}

/// 五个已知上下文常量与级别的对照表；用相等比较而非裸数值比对，
/// 避免系统将来改变句柄编码时我们误判。
const KNOWN_CONTEXTS: [(DPI_AWARENESS_CONTEXT, DpiAwarenessLevel); 5] = [
    (
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DpiAwarenessLevel::PerMonitorAwareV2,
    ),
    (
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
        DpiAwarenessLevel::PerMonitorAware,
    ),
    (
        DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
        DpiAwarenessLevel::SystemAware,
    ),
    (DPI_AWARENESS_CONTEXT_UNAWARE, DpiAwarenessLevel::Unaware),
    (
        DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
        DpiAwarenessLevel::UnawareGdiScaled,
    ),
];

/// 把任一线程上下文精确映射到已知级别；不认识的一律 `Unknown`（Fail-Closed）。
pub(super) fn level_from_context(context: DPI_AWARENESS_CONTEXT) -> DpiAwarenessLevel {
    for (known, level) in KNOWN_CONTEXTS {
        if unsafe { AreDpiAwarenessContextsEqual(context, known) }.as_bool() {
            return level;
        }
    }
    DpiAwarenessLevel::Unknown
}
