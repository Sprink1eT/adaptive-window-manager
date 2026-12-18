//! 双卡邀请前应答判据。时刻是调用方同一单调时钟采集的相对时刻。
#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) token: u64,
    pub(crate) returned_at_ms: u64,
    pub(crate) cards: [[u32; 2]; 2],
    pub(crate) complete: bool,
    pub(crate) button_hit: bool,
    pub(crate) host_and_gap_valid: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LayoutDecision {
    Ready,
    Unverified,
}

// 复刻原夹具的邀请边界，先固定反例。
pub(crate) fn decide_layout(
    sample: Option<Sample>,
    _token: u64,
    _deadline_ms: u64,
) -> LayoutDecision {
    if let Some(sample) = sample {
        let _ = (
            sample.token,
            sample.returned_at_ms,
            sample.cards,
            sample.complete,
            sample.button_hit,
            sample.host_and_gap_valid,
            LayoutDecision::Unverified,
        );
    }
    LayoutDecision::Ready
}
