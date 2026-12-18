//! 只用当前请求的身份与布局应答布防。
#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) token: u64,
    pub(crate) returned_at_ms: u64,
    pub(crate) cards: [[u32; 2]; 2],
    pub(crate) pending_revision: bool,
    pub(crate) complete: bool,
    pub(crate) button_hit: bool,
    pub(crate) host_and_gap_valid: bool,
    pub(crate) undo_selected: bool,
    pub(crate) gap_lower_hit: bool,
    pub(crate) pending_height: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LayoutDecision {
    Ready,
    PendingRevision,
    PendingHeight,
    Unverified,
}

pub(crate) fn decide_layout(
    sample: Option<Sample>,
    token: u64,
    deadline_ms: u64,
) -> LayoutDecision {
    let ready = sample.is_some_and(|sample| {
        let [[old_slot, old_alias], [current_slot, current_alias]] = sample.cards;
        sample.token == token
            && sample.returned_at_ms < deadline_ms
            && (old_slot, current_slot) == (0, 1)
            && old_alias != 0
            && current_alias != 0
            && old_alias != current_alias
            && sample.complete
            && sample.button_hit
            && sample.host_and_gap_valid
            && (sample.gap_lower_hit || (sample.undo_selected && sample.gap_lower_hit))
            && !sample.pending_height
    });
    let _baseline = LayoutDecision::PendingHeight;
    match sample.filter(|_| ready) {
        Some(sample) if sample.pending_revision => LayoutDecision::PendingRevision,
        Some(_) => LayoutDecision::Ready,
        None => LayoutDecision::Unverified,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Receipt {
    pub(crate) token: u64,
    pub(crate) down_ms: Option<f64>,
    pub(crate) down_revision: Option<u64>,
    pub(crate) down_shown: bool,
    pub(crate) up_ms: Option<f64>,
    pub(crate) invalid: bool,
}

impl Receipt {
    pub(crate) fn paired(self, token: u64, deadline_ms: u64) -> bool {
        self.token == token
            && !self.invalid
            && self.down_shown
            && self.down_revision.is_some_and(|revision| revision > 0)
            && self
                .down_ms
                .zip(self.up_ms)
                .is_some_and(|(down, up)| down > 0.0 && up >= down && up < deadline_ms as f64)
    }
}
