//! 只回答最近一笔自动处理发生了什么。提示不能代替原窗口上的实时身份与布局复核。
use super::{Arc, Mutex, Publisher, Reader};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Weak,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnchangedReason {
    SameFrame,
    BelowMinimum,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomaticOutcome {
    // 包括被尺寸下限和许可范围拦下，不能据此推断窗口已经合适。
    Unchanged(Option<UnchangedReason>),
    Adjusted,
    Unconfirmed,
    Restored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastAutomatic {
    pub outcome: AutomaticOutcome,
    /// 只能提示切回原窗尝试复核。没有当前前台身份，不能据此执行撤销。
    pub recheck_original: bool,
}

pub(super) type Latest = Arc<Mutex<Weak<Summary>>>;

pub(crate) struct Summary {
    outcome: AutomaticOutcome,
    recheck: AtomicBool,
}

#[cfg(any(windows, test))]
impl AutomaticOutcome {
    // 只有新窗处理成功且这扇窗留下了核实的写后快照才算已调整。
    // 部分接受或待核对也可能留有快照，单看快照存在会误报成功。
    pub(crate) fn evaluated(
        completed: bool,
        readback: Option<bool>,
        reason: Option<UnchangedReason>,
    ) -> Self {
        match (completed, readback) {
            (true, None) => Self::Unchanged(reason),
            (true, Some(true)) => Self::Adjusted,
            _ => Self::Unconfirmed,
        }
    }
}

#[cfg(any(windows, test))]
impl Summary {
    pub(crate) fn new(outcome: AutomaticOutcome) -> Self {
        Self {
            outcome,
            recheck: AtomicBool::new(outcome == AutomaticOutcome::Adjusted),
        }
    }

    pub(crate) fn allows_recheck(&self) -> bool {
        self.outcome == AutomaticOutcome::Adjusted && self.recheck.load(Ordering::Acquire)
    }

    pub(crate) fn withdraw_hint(&self) -> bool {
        self.recheck.swap(false, Ordering::AcqRel)
    }
}

impl Publisher {
    // 模式重置也在持锁期间调用这里，通知必须等所有锁都释放后再发。
    pub(crate) fn capture(&self, summary: Option<&Arc<Summary>>) {
        if let Ok(mut slot) = self.latest.lock() {
            *slot = summary.map(Arc::downgrade).unwrap_or_default();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecentAutomatic {
    Unavailable,
    Empty,
    Recorded(LastAutomatic),
}

impl Reader {
    pub fn last_automatic(&self) -> Option<LastAutomatic> {
        match self.recent_automatic() {
            RecentAutomatic::Recorded(record) => Some(record),
            _ => None,
        }
    }

    pub fn recent_automatic(&self) -> RecentAutomatic {
        // 与 publish_policy 同序持锁，不能在断开或重置前后拼出“没有记录”。
        let Ok(policy) = self.mode.lock() else {
            return RecentAutomatic::Unavailable;
        };
        if Self::labels(*policy).0 == "unavailable" {
            return RecentAutomatic::Unavailable;
        }
        let Ok(latest) = self.latest.lock() else {
            return RecentAutomatic::Unavailable;
        };
        let Some(record) = latest.upgrade() else {
            return RecentAutomatic::Empty;
        };
        RecentAutomatic::Recorded(LastAutomatic {
            outcome: record.outcome,
            recheck_original: record.recheck.load(Ordering::Acquire),
        })
    }
}
