//! 只记录最近一次会改变授权的指令序号。撤销、查看菜单和偏好变动
//! 不改变恢复范围，不能仅因队列变长而吞掉一次有效确认。
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

#[derive(Default)]
pub(super) struct Changes(Arc<AtomicU64>);

pub(super) struct Consent {
    shown: u64,
    latest: Arc<AtomicU64>,
}

impl Changes {
    pub fn invalidate(&self, sequence: u64) {
        self.0.store(sequence, Ordering::Release);
    }

    pub fn for_display(&self, shown: u64) -> Consent {
        Consent {
            shown,
            latest: self.0.clone(),
        }
    }
}

impl Consent {
    pub fn current(&self) -> bool {
        self.latest.load(Ordering::Acquire) <= self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revocation_before_during_or_after_the_prompt_blocks_the_old_resume() {
        let changes = Changes::default();
        let prompt = changes.for_display(3);
        changes.invalidate(4);
        assert!(!prompt.current());
        // 已发送撤回，但面板还没收到该回报。
        assert!(!changes.for_display(3).current());
        let queued = changes.for_display(4);
        assert!(queued.current());
        changes.invalidate(5);
        assert!(!queued.current());
    }

    #[test]
    fn unrelated_work_does_not_revoke_or_revive_consent() {
        let changes = Changes::default();
        changes.invalidate(2);
        let offered = changes.for_display(6);
        assert!(offered.current());
        changes.invalidate(10);
        assert!(!offered.current());
        assert!(changes.for_display(12).current());
    }
}
