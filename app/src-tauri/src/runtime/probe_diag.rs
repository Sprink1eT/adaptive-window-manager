//! 写前探针失败的脱敏诊断载体（#168 L2）：只携带稳定码与同次交互信号的
//! 布尔/毫秒切片，绝不携带标题、路径、按键内容或裸句柄。
#[cfg(windows)]
use wm_win::window_observation::GateProbeFailure;

/// 同次交互信号的脱敏切片（字段仅诊断码与布尔/毫秒值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoFitInteractionDiag {
    pub detail_code: &'static str,
    pub signals_complete: bool,
    pub gui_present: bool,
    pub in_move_size: Option<bool>,
    pub focused: Option<bool>,
    pub caret_visible: Option<bool>,
    pub last_input_age_ms: Option<u32>,
    pub typing_idle_ms: u32,
}

/// 写前探针失败：稳定原因码 + 可选同次交互诊断（无信号时绝不伪造）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoFitProbeError {
    pub reason_code: String,
    pub interaction: Option<AutoFitInteractionDiag>,
}

impl AutoFitProbeError {
    /// 未实现平台的失败关闭默认（与既有 trait 默认口径一致）。
    pub(crate) fn unsupported() -> Self {
        Self {
            reason_code: "unsupported_platform".to_owned(),
            interaction: None,
        }
    }
}

#[cfg(windows)]
impl From<GateProbeFailure> for AutoFitProbeError {
    /// 透传同次 `interaction_signals`：诊断码与各字段均取自同一次构建留痕，
    /// 不在此或任何上层重复查询信号。
    fn from(failure: GateProbeFailure) -> Self {
        let interaction = failure.interaction_diag_code().and_then(|detail| {
            failure
                .interaction_signals
                .map(|signals| AutoFitInteractionDiag {
                    detail_code: detail,
                    signals_complete: signals.signals_complete,
                    gui_present: signals.gui.is_some(),
                    in_move_size: signals.gui.map(|gui| gui.in_move_size),
                    focused: signals.gui.map(|gui| gui.focused),
                    caret_visible: signals.gui.map(|gui| gui.caret_visible),
                    last_input_age_ms: signals.last_input_age_ms,
                    typing_idle_ms: failure.typing_idle_ms,
                })
        });
        Self {
            reason_code: failure.reason.reason_code().to_owned(),
            interaction,
        }
    }
}
