use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// 写前自写保护的所有权。放弃写入或命令未送达时，析构只撤回这个标记。
pub struct PendingFitWriteMark(Option<Arc<AtomicBool>>);

impl PendingFitWriteMark {
    pub(super) fn new() -> (Self, Arc<AtomicBool>) {
        let cancelled = Arc::new(AtomicBool::new(false));
        (Self(Some(cancelled.clone())), cancelled)
    }

    /// 最后一次准入后必须保留保护，覆盖实际调用及其回声，包括调用报错的情况。
    pub fn keep(mut self) {
        self.0 = None;
    }

    pub(super) fn cancel(&self) {
        if let Some(cancelled) = &self.0 {
            cancelled.store(true, Ordering::Release);
        }
    }
}

impl Drop for PendingFitWriteMark {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Clone)]
pub(super) struct FitWriteMark {
    pub(super) cancelled: Arc<AtomicBool>,
    pub(super) until_ms: u64,
    pub(super) overlaps_move: bool,
}

impl FitWriteMark {
    pub(super) fn active(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
    }

    pub(super) fn suppresses(&self, now_ms: u64) -> bool {
        self.until_ms != 0 && now_ms <= self.until_ms && self.active()
    }
}
