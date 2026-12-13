//! 事务式撤销历史，平台负责采集和恢复快照。
use std::{collections::VecDeque, sync::Arc};

/// 不透明凭证。引用身份保证跨实例和过期调用不能混淆。
#[derive(Clone, Debug)]
pub struct Token(Arc<()>);

/// 操作失败，状态保持不变。
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// 有未完成操作。
    Busy,
    /// 凭证无效。
    InvalidToken,
    /// 没有可恢复项目。
    Empty,
    /// 项目不存在。
    InvalidItem,
    /// 本轮完成，需显式重试或放弃失败项。
    RetryRequired,
    /// 容量必须大于零。
    InvalidCapacity,
}
struct Group<K, S> {
    token: Token,
    items: Vec<(K, S)>,
}
enum Active<K, S> {
    Pending(Group<K, S>),
    Restoring {
        group: Group<K, S>,
        attempt: Option<Token>,
        failed: Vec<(K, S)>,
        round: Token,
    },
}
/// 本轮失败快照及其重试凭证。
pub type RetryState<'a, K, S> = (&'a Token, &'a [(K, S)]);

/// 撤销状态机相位（77 契约 `UndoState.phase` 的纯逻辑对应物）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoPhaseKind {
    /// 无活跃组。
    Idle,
    /// 待决组已开始，尚未提交或回滚。
    Pending,
    /// 正在逐项恢复已提交组或回滚组。
    Restoring,
    /// 本轮全部项已确认且存在失败项，须显式重试或放弃。
    RetryRequired,
}

/// 只读撤销状态摘要，各计数严格遵守 77 契约 `UndoState::validate()` 不变量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UndoSummary {
    /// 是否有可撤销的已提交组；仅 `Idle` 且历史非空时为真。
    pub can_undo: bool,
    /// 当前相位。
    pub phase: UndoPhaseKind,
    /// 已提交组数。
    pub history_depth: usize,
    /// 活跃组未确认项数；`Idle` 与 `RetryRequired` 时为 0。
    pub active_item_count: usize,
    /// 当前失败集项数；仅 `RetryRequired` 时大于 0，其余相位恒为 0。
    pub failed_count: usize,
}

/// 单写者历史，待决快照独立于已提交历史。
pub struct UndoHistory<K, S> {
    capacity: usize,
    history: VecDeque<Group<K, S>>,
    active: Option<Active<K, S>>,
}
impl<K: Eq, S> Default for UndoHistory<K, S> {
    fn default() -> Self {
        Self::new(20).expect("默认容量非零")
    }
}
impl<K: Eq, S> UndoHistory<K, S> {
    /// 创建指定容量的历史。
    pub fn new(capacity: usize) -> Result<Self, Error> {
        if capacity == 0 {
            return Err(Error::InvalidCapacity);
        }
        Ok(Self {
            capacity,
            history: VecDeque::new(),
            active: None,
        })
    }
    /// 已提交步数。
    pub fn len(&self) -> usize {
        self.history.len()
    }
    /// 是否没有已提交历史。
    pub fn is_empty(&self) -> bool {
        self.history.is_empty()
    }
    /// 只读摘要：恢复轮中途的失败项不计入 `failed_count`，
    /// 只有整轮耗尽后进入 `RetryRequired` 相位才暴露失败集计数，
    /// 与 77 契约「非 `retry_required` 相位 `failedCount` 恒为 0」一致。
    pub fn summary(&self) -> UndoSummary {
        let history_depth = self.history.len();
        match &self.active {
            None => UndoSummary {
                can_undo: !self.history.is_empty(),
                phase: UndoPhaseKind::Idle,
                history_depth,
                active_item_count: 0,
                failed_count: 0,
            },
            Some(Active::Pending(group)) => UndoSummary {
                can_undo: false,
                phase: UndoPhaseKind::Pending,
                history_depth,
                active_item_count: group.items.len(),
                failed_count: 0,
            },
            Some(Active::Restoring {
                group,
                attempt,
                failed,
                ..
            }) if group.items.is_empty() && attempt.is_none() && !failed.is_empty() => {
                UndoSummary {
                    can_undo: false,
                    phase: UndoPhaseKind::RetryRequired,
                    history_depth,
                    active_item_count: 0,
                    failed_count: failed.len(),
                }
            }
            Some(Active::Restoring { group, .. }) => UndoSummary {
                can_undo: false,
                phase: UndoPhaseKind::Restoring,
                history_depth,
                active_item_count: group.items.len(),
                failed_count: 0,
            },
        }
    }
    fn token() -> Token {
        Token(Arc::new(()))
    }
    fn matches(a: &Token, b: &Token) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }
    /// 开始待决组。
    pub fn begin(&mut self) -> Result<Token, Error> {
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        let token = Self::token();
        self.active = Some(Active::Pending(Group {
            token: token.clone(),
            items: Vec::new(),
        }));
        Ok(token)
    }
    fn pending(&mut self, token: &Token) -> Result<&mut Group<K, S>, Error> {
        match &mut self.active {
            Some(Active::Pending(group)) if Self::matches(&group.token, token) => Ok(group),
            _ => Err(Error::InvalidToken),
        }
    }
    /// 在修改窗口之前记录原状态，重复身份保留首快照。
    pub fn record(&mut self, token: &Token, key: K, snapshot: S) -> Result<(), Error> {
        let group = self.pending(token)?;
        if !group.items.iter().any(|(k, _)| *k == key) {
            group.items.push((key, snapshot));
        }
        Ok(())
    }
    /// 提交受影响子集；未知身份拒绝且保留待决状态。
    pub fn commit(&mut self, token: &Token, affected: &[K]) -> Result<(), Error> {
        let group = self.pending(token)?;
        if affected
            .iter()
            .any(|key| !group.items.iter().any(|(k, _)| k == key))
        {
            return Err(Error::InvalidItem);
        }
        let Some(Active::Pending(mut group)) = self.active.take() else {
            unreachable!()
        };
        group.items.retain(|(key, _)| affected.contains(key));
        if !group.items.is_empty() {
            if self.history.len() == self.capacity {
                self.history.pop_front();
            }
            self.history.push_back(group);
        }
        Ok(())
    }
    /// 仅当窗口未变化时取消。
    pub fn cancel(&mut self, token: &Token) -> Result<(), Error> {
        self.pending(token)?;
        self.active = None;
        Ok(())
    }
    /// 开始回滚待决组。
    pub fn rollback(&mut self, token: &Token) -> Result<(), Error> {
        self.pending(token)?;
        let Some(Active::Pending(group)) = self.active.take() else {
            unreachable!()
        };
        self.active = if group.items.is_empty() {
            None
        } else {
            Some(Active::Restoring {
                group,
                attempt: None,
                failed: Vec::new(),
                round: Self::token(),
            })
        };
        Ok(())
    }
    /// 开始撤销最新组。
    pub fn undo(&mut self) -> Result<(), Error> {
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        let group = self.history.pop_back().ok_or(Error::Empty)?;
        self.active = Some(Active::Restoring {
            group,
            attempt: None,
            failed: Vec::new(),
            round: Self::token(),
        });
        Ok(())
    }
    /// 借出下一项和唯一尝试凭证，确认前禁止再次取出。
    pub fn next_item(&mut self) -> Result<(Token, &K, &S), Error> {
        match &mut self.active {
            Some(Active::Restoring { group, attempt, .. })
                if attempt.is_none() && !group.items.is_empty() =>
            {
                let token = Self::token();
                *attempt = Some(token.clone());
                let (key, snapshot) = &group.items[0];
                Ok((token, key, snapshot))
            }
            Some(Active::Restoring {
                attempt: Some(_), ..
            }) => Err(Error::Busy),
            Some(Active::Restoring { .. }) => Err(Error::RetryRequired),
            _ => Err(Error::Empty),
        }
    }
    /// 成功后移除该项，失败后保留以供重试。
    pub fn confirm(&mut self, token: &Token, succeeded: bool) -> Result<(), Error> {
        let Some(Active::Restoring {
            group,
            attempt,
            failed,
            ..
        }) = &mut self.active
        else {
            return Err(Error::InvalidToken);
        };
        let Some(expected) = attempt else {
            return Err(Error::InvalidToken);
        };
        if !Self::matches(expected, token) {
            return Err(Error::InvalidToken);
        }
        let item = group.items.remove(0);
        if !succeeded {
            failed.push(item);
        }
        *attempt = None;
        if group.items.is_empty() && failed.is_empty() {
            self.active = None;
        }
        Ok(())
    }
    /// 本轮结束后读取失败项及本轮凭证。
    pub fn retry_state(&self) -> Result<RetryState<'_, K, S>, Error> {
        match &self.active {
            Some(Active::Restoring {
                group,
                attempt: None,
                failed,
                round,
            }) if group.items.is_empty() && !failed.is_empty() => Ok((round, failed)),
            Some(Active::Restoring { .. }) => Err(Error::Busy),
            _ => Err(Error::Empty),
        }
    }
    /// 显式开始新一轮，仅处理前一轮失败项。
    pub fn retry(&mut self, token: &Token) -> Result<(), Error> {
        let (expected, _) = self.retry_state()?;
        if !Self::matches(expected, token) {
            return Err(Error::InvalidToken);
        }
        let Some(Active::Restoring {
            group,
            failed,
            round,
            ..
        }) = &mut self.active
        else {
            unreachable!()
        };
        group.items = std::mem::take(failed);
        *round = Self::token();
        Ok(())
    }
    /// 确认放弃本轮所有失败项，并交还完整快照供调用方报告。
    pub fn abandon(&mut self, token: &Token) -> Result<Vec<(K, S)>, Error> {
        let (expected, _) = self.retry_state()?;
        if !Self::matches(expected, token) {
            return Err(Error::InvalidToken);
        }
        let Some(Active::Restoring { failed, .. }) = self.active.take() else {
            unreachable!()
        };
        Ok(failed)
    }
}
