use adaptive_wm::ipc::auto_fit::{AutoFitToastPhase, AutoFitToastSnapshot};

pub(crate) fn same_round(expected: &AutoFitToastSnapshot, actual: &AutoFitToastSnapshot) -> bool {
    actual.session_id == expected.session_id
        && actual.toast_id == expected.toast_id
        && actual.toast_seq == expected.toast_seq
}

pub(crate) fn shown_round(expected: &AutoFitToastSnapshot, actual: &AutoFitToastSnapshot) -> bool {
    same_round(expected, actual) && actual.phase == AutoFitToastPhase::Shown
}

pub(crate) fn refresh_layout(
    sampled: &AutoFitToastSnapshot,
    current: &AutoFitToastSnapshot,
) -> Result<bool, &'static str> {
    if !shown_round(sampled, current) {
        return Err("stack_layout_round_or_phase_changed");
    }
    Ok(sampled.revision != current.revision)
}

pub(crate) const SECOND_LAUNCH_MAX_MS: u64 = 5000;
pub(crate) const STABLE_SAMPLES: u32 = 3;
const TIMED_MIN_MS: u64 = 4500;

pub(crate) struct StableFirst<T> {
    prior: Option<(u64, T)>,
    count: u32,
}

impl<T> Default for StableFirst<T> {
    fn default() -> Self {
        Self {
            prior: None,
            count: 0,
        }
    }
}

impl<T: Copy + PartialEq> StableFirst<T> {
    pub(crate) fn observe(&mut self, sample: Option<T>, revision: u64) -> Option<T> {
        let sample = sample.map(|value| (revision, value));
        self.count = match sample {
            None => 0,
            Some(_) if sample == self.prior => self.count + 1,
            Some(_) => 1,
        };
        self.prior = sample;
        sample
            .filter(|_| self.count >= STABLE_SAMPLES)
            .map(|(_, value)| value)
    }
}

pub(crate) fn second_launch_due(
    issued_at: u64,
    now: u64,
    undo: bool,
) -> Result<bool, &'static str> {
    let age = now.checked_sub(issued_at).ok_or("stack_clock_regressed")?;
    if age > SECOND_LAUNCH_MAX_MS {
        return Err("stack_second_launch_window");
    }
    Ok(undo || age >= TIMED_MIN_MS)
}

pub(crate) fn undo_launch_live(
    witnessed: &AutoFitToastSnapshot,
    current: &AutoFitToastSnapshot,
    ready_at: u64,
    now: u64,
) -> Result<(), &'static str> {
    second_launch_due(witnessed.issued_at_ms, now, true)?;
    if now < ready_at || !shown_round(witnessed, current) || witnessed.revision != current.revision
    {
        return Err("stack_first_witness_changed");
    }
    if !current.expires_at_ms.is_some_and(|expiry| now < expiry) {
        return Err("stack_toast_already_expired");
    }
    Ok(())
}

pub(crate) fn pair_overlaps(
    first: &AutoFitToastSnapshot,
    second: &AutoFitToastSnapshot,
    expiry: u64,
    undo_witness_at: Option<u64>,
) -> bool {
    let earliest =
        undo_witness_at.unwrap_or_else(|| first.issued_at_ms.saturating_add(TIMED_MIN_MS));
    first.session_id == second.session_id
        && first.toast_id != second.toast_id
        && earliest <= second.issued_at_ms
        && second.issued_at_ms < expiry
}
