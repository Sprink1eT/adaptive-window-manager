use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

const PENDING: u8 = 0;
const REVOKED: u8 = 1;
const CLAIMED: u8 = 2;

#[derive(Clone)]
pub(super) struct FitWriteState(Arc<AtomicU8>);

impl FitWriteState {
    pub(super) fn pending(&self) -> bool {
        self.0.load(Ordering::Acquire) == PENDING
    }

    fn claim(&self) -> bool {
        self.0
            .compare_exchange(PENDING, CLAIMED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn revoke(&self) {
        let _ = self
            .0
            .compare_exchange(PENDING, REVOKED, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// 观察线程登记候选。消费变更可撤销尚未取得原生调用资格的单次标记。
pub struct PendingFitWriteMark(FitWriteState);

impl PendingFitWriteMark {
    pub(super) fn new() -> (Self, FitWriteState) {
        let state = FitWriteState(Arc::new(AtomicU8::new(PENDING)));
        (Self(state.clone()), state)
    }

    /// 原生适配器调用前一次性领取资格。领取只界定软件顺序，不能证明系统调用已开始。
    pub fn position_claim(&self) -> impl Fn() -> bool + use<> {
        let state = self.0.clone();
        move || state.claim()
    }

    #[cfg(test)]
    pub(super) fn claim_position(&self) -> bool {
        self.0.claim()
    }

    pub(super) fn cancel(&self) {
        self.0.revoke();
    }
}

impl Drop for PendingFitWriteMark {
    fn drop(&mut self) {
        // 已领取的标记总是保留平台调用后的保护，包括原生报错且影响未知。
        self.cancel();
    }
}

#[derive(Clone)]
pub(super) struct FitWriteMark {
    pub(super) state: FitWriteState,
    pub(super) until_ms: u64,
    pub(super) overlaps_move: bool,
}

impl FitWriteMark {
    pub(super) fn active(&self) -> bool {
        self.state.0.load(Ordering::Acquire) != REVOKED
    }

    pub(super) fn suppresses(&self, now_ms: u64) -> bool {
        self.until_ms != 0
            && now_ms <= self.until_ms
            && self.state.0.load(Ordering::Acquire) == CLAIMED
    }
}
