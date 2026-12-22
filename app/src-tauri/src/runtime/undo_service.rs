//! 撤销服务：包装 76 的 `UndoHistory<WindowIdentity, WindowSnapshot>`
//! （泛型参数为真实后端类型），把计数映射到 77 的 `UndoState`，
//! 并保留 `retry_required` 相位真实的匿名失败原因。
//!
//! 恢复执行拆成 `begin → 取项 → 锁外恢复 → confirm` 的步进接口：
//! 调用方在两次持锁之间执行 Win32 恢复，绝不持本服务锁调平台代码。

use std::collections::VecDeque;

use wm_core::undo_history::{Error as HistoryError, Token, UndoHistory, UndoPhaseKind};

/// 与底层历史同容量的恢复模式队列上限（防无界增长，逐组对齐）。
const MAX_GROUP_MODES: usize = 20;

use crate::ipc::error::IpcError;
use crate::ipc::types::{UndoFailure, UndoPhase, UndoState};

use super::logging::sanitize_code;
use super::window_ids::WindowIdRegistry;

#[cfg(test)]
#[path = "tests/exit_restore.rs"]
mod exit_restore;

pub(super) const BUSY_REASON: &str = "undo_in_progress";

/// 单写者撤销服务；所有方法在调用方持锁下同步执行（短操作）。
pub struct UndoService<K, S> {
    history: UndoHistory<K, S>,
    registry: WindowIdRegistry<K>,
    /// 仅 `retry_required` 相位非 `None`（77 相位不变量）。
    last_failure: Option<UndoFailure>,
    /// 本轮恢复中最近一项失败；进入 `retry_required` 时提升为 `last_failure`。
    round_failure: Option<UndoFailure>,
    /// 恢复尝试凭证：取项时由历史签发，确认时交回，期间禁止再取项。
    attempt_token: Option<Token>,
    /// 逐已提交组的恢复模式（true=不还原）：与历史栈后进先出对齐，
    /// 使自动适配组进入待重试后重试仍保持不还原（#168 返修 P2-3）。
    group_modes: VecDeque<bool>,
    /// 本轮恢复模式（begin_undo/begin_retry 时从队列或重试槽取出）。
    round_no_restore: bool,
    /// 待重试轮模式（进 RetryRequired 时保存，重试时恢复）。
    retry_no_restore: bool,
    /// 已提交组序号（与 group_modes 同队列同序）：M3a 提示按它绑定撤销组，
    /// 只撤绑定组、绝不误撤最新组（#170）。重启清零、跨会话不可比。
    group_ids: VecDeque<u64>,
    /// 下一个组序号发号器（已发出的最大值；首组为 1）。
    next_group_seq: u64,
    /// 当前/最近一轮恢复的组序号（begin 时落、轮末保留供调用方对账）。
    last_restore_group: Option<u64>,
    /// 待重试组的组序号（仅 retry_required 时有值）。
    retry_group: Option<u64>,
}

impl<K: Eq + Clone, S: Clone> Default for UndoService<K, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Clone, S: Clone> UndoService<K, S> {
    pub fn new() -> Self {
        Self {
            history: UndoHistory::default(),
            registry: WindowIdRegistry::new(),
            last_failure: None,
            round_failure: None,
            attempt_token: None,
            group_modes: VecDeque::new(),
            round_no_restore: false,
            retry_no_restore: false,
            group_ids: VecDeque::new(),
            next_group_seq: 0,
            last_restore_group: None,
            retry_group: None,
        }
    }

    /// 最新已提交组序号（栈顶）；无历史返回 None（M3a 绑定组是否仍最新据此判）。
    pub fn latest_group_id(&self) -> Option<u64> {
        self.group_ids.back().copied()
    }

    /// 当前/最近一轮恢复的组序号：外部撤销消耗绑定组后提示同步据此对账。
    pub fn restore_group_id(&self) -> Option<u64> {
        self.last_restore_group
    }

    /// 待重试组的组序号：放弃/重试收尾提示时与提示绑定组比对。
    pub fn retry_group_id(&self) -> Option<u64> {
        self.retry_group
    }

    /// 当前相位（77 相位表判别用）。
    pub fn phase(&self) -> UndoPhaseKind {
        self.history.summary().phase
    }

    /// 由 76 摘要直接映射 77 状态，保证 `validate()` 恒通过。
    pub fn undo_state(&self) -> UndoState {
        let summary = self.history.summary();
        let phase = map_phase(summary.phase);
        let last_failure = if phase == UndoPhase::RetryRequired {
            self.last_failure
                .clone()
                .or_else(|| self.round_failure.clone())
        } else {
            None
        };
        UndoState {
            can_undo: summary.can_undo,
            phase,
            history_depth: count(summary.history_depth),
            active_item_count: count(summary.active_item_count),
            failed_count: count(summary.failed_count),
            last_failure,
        }
    }

    /// 为身份分配（或取回）不透明 `windowId`。
    pub fn window_id_for(&mut self, identity: &K) -> String {
        self.registry.id_for(identity)
    }

    /// 开始待决组（fit 写前）：已有活跃组返回 `Busy`，调用方不得动窗。
    pub fn begin(&mut self) -> Result<Token, HistoryError> {
        self.history.begin()
    }

    /// 写前记录原快照并登记窗口标识，返回不透明 `windowId`。
    pub fn record(
        &mut self,
        token: &Token,
        identity: K,
        snapshot: S,
    ) -> Result<String, HistoryError> {
        let window_id = self.registry.id_for(&identity);
        self.history.record(token, identity, snapshot)?;
        Ok(window_id)
    }

    /// fit 收尾：受影响则提交该窗，未受影响则取消整组（无变化不入栈）。
    pub fn finish_fit(
        &mut self,
        token: &Token,
        identity: &K,
        affected: bool,
    ) -> Result<(), HistoryError> {
        self.finish_fit_with_mode(token, identity, affected, false)
    }

    /// 带恢复模式的 fit 收尾：自动适配组以不还原模式提交（#168 返修）。
    pub fn finish_fit_with_mode(
        &mut self,
        token: &Token,
        identity: &K,
        affected: bool,
        no_restore: bool,
    ) -> Result<(), HistoryError> {
        let affected = if affected {
            std::slice::from_ref(identity)
        } else {
            &[]
        };
        self.finish_batch(token, affected, no_restore)
    }

    /// 已核实回滚的成员不再入栈，剩余成员必须能用一次撤销恢复。
    pub(crate) fn finish_batch(
        &mut self,
        token: &Token,
        affected: &[K],
        no_restore: bool,
    ) -> Result<(), HistoryError> {
        if !affected.is_empty() {
            self.history.commit(token, affected)?;
            self.group_modes.push_back(no_restore);
            self.next_group_seq = self.next_group_seq.saturating_add(1);
            self.group_ids.push_back(self.next_group_seq);
            while self.group_modes.len() > MAX_GROUP_MODES {
                self.group_modes.pop_front();
                self.group_ids.pop_front();
            }
            Ok(())
        } else {
            self.history.cancel(token)
        }
    }

    /// 本轮恢复是否不还原（恢复循环在取项前读取一次）。
    pub(crate) fn restore_no_restore_mode(&self) -> bool {
        self.round_no_restore
    }

    /// 开始撤销最新组；相位不对按 77 相位表返回 `busy` / `undo_empty`。
    pub fn begin_undo(&mut self) -> Result<UndoState, IpcError> {
        match self.history.undo() {
            Ok(()) => {
                self.last_failure = None;
                self.round_failure = None;
                self.round_no_restore = self.group_modes.pop_back().unwrap_or(false);
                self.last_restore_group = self.group_ids.pop_back();
                Ok(self.undo_state())
            }
            Err(HistoryError::Busy) => Err(IpcError::busy(BUSY_REASON)),
            Err(HistoryError::Empty) => Err(IpcError::undo_empty()),
            Err(_) => Err(IpcError::internal()),
        }
    }

    /// 取下一恢复项（克隆快照供锁外执行）；整轮耗尽返回 `None`。
    pub fn next_restore_item(&mut self) -> Result<Option<(K, S)>, IpcError> {
        if self.attempt_token.is_some() {
            return Err(IpcError::internal());
        }
        match self.history.next_item() {
            Ok((token, identity, snapshot)) => {
                self.attempt_token = Some(token.clone());
                Ok(Some((identity.clone(), snapshot.clone())))
            }
            Err(HistoryError::RetryRequired) | Err(HistoryError::Empty) => Ok(None),
            Err(_) => Err(IpcError::internal()),
        }
    }

    /// 确认当前恢复项成败；失败保留最近一项真实匿名原因，轮末进待重试相位。
    pub fn confirm_restore(
        &mut self,
        identity: &K,
        succeeded: bool,
        reason_code: Option<&str>,
    ) -> Result<UndoState, IpcError> {
        let token = self.attempt_token.take().ok_or_else(IpcError::internal)?;
        self.history
            .confirm(&token, succeeded)
            .map_err(|_| IpcError::internal())?;
        if !succeeded {
            self.round_failure = Some(UndoFailure {
                window_id: self.registry.id_for(identity),
                reason_code: sanitize_code(reason_code.unwrap_or("restore_failed")),
            });
        }
        let state = self.undo_state();
        if state.phase == UndoPhase::RetryRequired {
            self.last_failure = self.round_failure.clone();
            self.retry_no_restore = self.round_no_restore;
            self.retry_group = self.last_restore_group;
        } else if state.phase == UndoPhase::Idle {
            self.last_failure = None;
            self.round_failure = None;
            self.retry_group = None;
        }
        Ok(self.undo_state())
    }

    /// 显式重试失败集：仅 `retry_required` 相位可调，其余按相位表拒绝。
    pub fn begin_retry(&mut self) -> Result<UndoState, IpcError> {
        self.require_retry_phase()?;
        let (round, _) = self
            .history
            .retry_state()
            .map_err(|_| IpcError::internal())?;
        let round = round.clone();
        self.history
            .retry(&round)
            .map_err(|_| IpcError::internal())?;
        self.last_failure = None;
        self.round_failure = None;
        self.round_no_restore = self.retry_no_restore;
        self.last_restore_group = self.retry_group;
        Ok(self.undo_state())
    }

    /// 整批放弃失败项：返回交还的全部快照供调用方逐窗匿名记日志（不记成功）。
    pub fn abandon(&mut self) -> Result<(UndoState, Vec<String>), IpcError> {
        self.require_retry_phase()?;
        let (round, _) = self
            .history
            .retry_state()
            .map_err(|_| IpcError::internal())?;
        let round = round.clone();
        let items = self
            .history
            .abandon(&round)
            .map_err(|_| IpcError::internal())?;
        let window_ids = items
            .iter()
            .map(|(identity, _)| self.registry.id_for(identity))
            .collect();
        self.last_failure = None;
        self.round_failure = None;
        self.retry_group = None;
        Ok((self.undo_state(), window_ids))
    }

    /// retry/abandon 的相位门：`idle` → `undo_empty`，其余非待重试 → `busy`。
    fn require_retry_phase(&self) -> Result<(), IpcError> {
        match self.phase() {
            UndoPhaseKind::RetryRequired => Ok(()),
            UndoPhaseKind::Idle => Err(IpcError::undo_empty()),
            UndoPhaseKind::Pending | UndoPhaseKind::Restoring => Err(IpcError::busy(BUSY_REASON)),
        }
    }
}

fn map_phase(kind: UndoPhaseKind) -> UndoPhase {
    match kind {
        UndoPhaseKind::Idle => UndoPhase::Idle,
        UndoPhaseKind::Pending => UndoPhase::Pending,
        UndoPhaseKind::Restoring => UndoPhase::Restoring,
        UndoPhaseKind::RetryRequired => UndoPhase::RetryRequired,
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[test]
fn batch_undo_tracks_only_members_still_affected() {
    let mut service = UndoService::new();
    let token = service.begin().unwrap();
    for id in 1..=3 {
        service.record(&token, id, id * 10).unwrap();
    }
    service.finish_batch(&token, &[1, 3], true).unwrap();
    assert_eq!(service.undo_state().history_depth, 1);
    service.begin_undo().unwrap();
    assert!(service.restore_no_restore_mode());
    let mut items = vec![];
    while let Some(item) = service.next_restore_item().unwrap() {
        items.push(item);
        service.confirm_restore(&item.0, true, None).unwrap();
    }
    items.sort();
    assert_eq!(items, [(1, 10), (3, 30)]);
}
