//! 只用当前请求的身份与布局应答布防。
#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) token: u64,
    pub(crate) returned_at_ms: u64,
    pub(crate) cards: [[u32; 2]; 2],
    pub(crate) pending_revision: bool,
    pub(crate) complete: bool,
    pub(crate) button_hit: bool,
    pub(crate) host_and_separation_valid: bool,
    pub(crate) undo_selected: bool,
    pub(crate) gap_lower_hit: bool,
    pub(crate) pending_height: bool,
    pub(crate) animating: bool,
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
    let Some(sample) = sample else {
        return LayoutDecision::Unverified;
    };
    if layout_failure(sample, token, deadline_ms).is_some() {
        LayoutDecision::Unverified
    } else if sample.pending_height || sample.animating {
        LayoutDecision::PendingHeight
    } else if sample.pending_revision {
        LayoutDecision::PendingRevision
    } else {
        LayoutDecision::Ready
    }
}

pub(crate) fn layout_failure(sample: Sample, token: u64, deadline_ms: u64) -> Option<&'static str> {
    let [[old_slot, old_alias], [current_slot, current_alias]] = sample.cards;
    if sample.token != token || sample.returned_at_ms >= deadline_ms {
        Some("stack_layout_late_or_unmatched_reply")
    } else if (old_slot, current_slot) != (0, 1)
        || old_alias == 0
        || current_alias == 0
        || old_alias == current_alias
    {
        Some("stack_layout_card_identity")
    } else if sample.animating {
        None
    } else if !sample.host_and_separation_valid {
        Some("stack_layout_host_or_overlap")
    } else if sample.pending_height {
        None
    } else if !sample.complete {
        Some("stack_layout_clipped")
    } else if !sample.button_hit {
        Some("stack_layout_button_unhittable")
    } else if !sample.undo_selected && !sample.gap_lower_hit {
        Some("stack_layout_gap_passthrough_unverified")
    } else {
        None
    }
}

pub(crate) fn host_height_advanced(same_anchor: bool, earlier: i32, observed: i32) -> Option<bool> {
    (same_anchor && earlier > 0 && observed >= earlier).then_some(observed > earlier)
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StageEvidence<T> {
    Ready(T),
    Retry(&'static str),
    Reject(&'static str),
}

pub(crate) fn resolve_stage<T>(evidence: StageEvidence<T>, basis_moved: bool) -> StageEvidence<T> {
    match evidence {
        StageEvidence::Ready(_) if basis_moved => {
            StageEvidence::Retry("stack_layout_basis_transition")
        }
        evidence => evidence,
    }
}
