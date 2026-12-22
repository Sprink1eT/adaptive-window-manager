//! #293 选择模式的原生资源，供同一后端会话的消息线程串行驱动。
//! 前台源负责核实 Target；持有整个组目录的独占借用直到 Enter 提交。
//! 终态交付前先清理并上报未释放键数，脱敏短提示 notice 只在原生侧消费。

mod intent;
pub mod native;

use crate::hotkey::{HotkeyBackend, MAX_HOTKEY_ID, MIN_HOTKEY_ID};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, VIRTUAL_KEY, VK_BACK, VK_ESCAPE, VK_RETURN,
};
use wm_core::auto_fit_policy::WindowInstance;
use wm_core::selection::{
    Change, Event, GroupError, GroupSession, Groups, Phase, Selection, Setup, Snapshot, Target,
    Update,
};

/// 选择专用的独占接收者。裸句柄或借用常驻引擎都不能保证退役。
pub trait SelectionBackend: HotkeyBackend {
    /// 立即永久停用接收者，移交所有注销失败的 ID 并尝试销毁接收者。
    /// 只有已确认全部释放才返回 true。否则必须由比会话长寿的所有者
    /// 保留接收者及 ID、上报并接管清理，即使调用来自 Drop 也不得丢失。
    fn retire_receiver(&mut self, failed_ids: Vec<i32>) -> bool;
}

/// 平台调用均在同一线程，不得重入。所有异步回调在源头绑定会话和轮次。
pub trait SelectionHost {
    /// 单调毫秒，绝不使用排队时刻或墙钟。
    fn now_ms(&self) -> u64;
    /// 核实同一代实例的存活、权限及保护状态，不确定时返回 Unknown。
    fn recheck(&mut self, member: WindowInstance) -> Target;
    /// 建立或更新“已选 N，Esc 取消”。无法保证持续可见且不激活时返回 false。
    fn show_count_and_escape_no_activate(&mut self, count: usize) -> bool;
    /// 包括建立到一半的资源。撤除、释放必须幂等。
    fn release_hint(&mut self);
    /// 取代原来的单次回调，失败也可能残留部分资源。
    fn arm_timer(&mut self, round: u64, deadline_ms: u64) -> bool;
    fn stop_timer(&mut self);
    /// Enter 的逐窗重验期间若失去提示或窗口代次连续性，提交前必须取消。
    fn commit_foreground(&mut self) -> Commit;
}

pub enum Commit {
    Interrupted,
    Stable(Option<WindowInstance>),
}

#[derive(Clone, Copy)]
pub enum Input {
    Foreground(Target),
    /// 仅专用消息窗口收到的 WM_HOTKEY 注册 ID。
    Hotkey(i32),
    Timer {
        deadline_ms: u64,
    },
    /// 持续提示失效、可处理异常。
    Cancel,
}

#[derive(Default, Debug, PartialEq, Eq)]
#[must_use]
pub struct Outcome {
    pub update: Update,
    /// 曾有注销失败，专用接收者已永久停用，即使兜底清理成功也不能复用。
    pub receiver_retired: bool,
    /// 退役时未确认释放、已移交接收者所有者的键数。
    pub unreleased_keys: usize,
}

/// 每个会话独占一个专用消息接收者，绝不能与常驻 HotkeyEngine 共用 ID 空间。
pub struct SelectionSession<B: SelectionBackend, H: SelectionHost> {
    selection: Selection,
    backend: B,
    host: H,
    next_id: i32,
    held: Vec<(i32, VIRTUAL_KEY)>,
    closed: bool,
    retired: Option<usize>,
}

impl<B: SelectionBackend, H: SelectionHost> SelectionSession<B, H> {
    pub fn new(backend: B, host: H) -> Self {
        Self {
            selection: Selection::default(),
            backend,
            host,
            next_id: MIN_HOTKEY_ID,
            held: vec![],
            closed: false,
            retired: None,
        }
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        self.selection.snapshot()
    }

    fn outcome(&self, update: Update) -> Outcome {
        Outcome {
            update,
            receiver_retired: self.retired.is_some(),
            unreleased_keys: self.retired.unwrap_or(0),
        }
    }

    fn setup(&mut self) -> Setup {
        if !self.host.show_count_and_escape_no_activate(1) {
            return Setup::HintFailed;
        }
        // 不回绕复用，避免队列里尚未分发的旧 WM_HOTKEY 误操作新轮。
        for vk in [VK_BACK, VK_RETURN, VK_ESCAPE] {
            let id = self.next_id;
            if id > MAX_HOTKEY_ID
                || self
                    .backend
                    .register(id, MOD_NOREPEAT.0, u32::from(vk.0))
                    .is_err()
            {
                return Setup::PartialKeys;
            }
            self.held.push((id, vk));
            self.next_id += 1;
        }
        Setup::Ready
    }

    fn release(&mut self) {
        self.host.stop_timer();
        let failed_ids: Vec<_> = self
            .held
            .drain(..)
            .map(|(id, _)| id)
            .filter(|&id| self.backend.unregister(id).is_err())
            .collect();
        self.host.release_hint();
        if !failed_ids.is_empty() {
            // 退役可能已销毁消息窗口，此后连 shutdown / Drop 也不能再用旧 ID 注销。
            self.closed = true;
            let count = failed_ids.len();
            let released = self.backend.retire_receiver(failed_ids);
            self.retired = Some(if released { 0 } else { count });
        }
    }

    pub fn start(&mut self, first: Target, groups: &mut Groups) -> Outcome {
        if self.closed {
            return self.outcome(Update::default());
        }
        if self.snapshot().is_some() {
            // 重按成组键也要经过同一截止裁决，但不能再占键或重置提示。
            let update = self
                .selection
                .start(self.host.now_ms(), first, Setup::Ready, groups);
            return self.finish(update, groups, false);
        }
        if let Err(reason) = first.check_first(groups) {
            return self.outcome(Update {
                changed: None,
                notice: Some(reason),
            });
        }
        let setup = self.setup();
        let update = self
            .selection
            .start(self.host.now_ms(), first, setup, groups);
        if setup != Setup::Ready {
            self.release();
        }
        self.finish(update, groups, true)
    }

    /// 生命周期源持有建立时的会话凭据。失效不依附任何选择轮次，
    /// 即使轮次已结束，也要把组变化或退役错误交回宿主。
    pub fn invalidate(
        &mut self,
        source: &GroupSession,
        member: WindowInstance,
        groups: &mut Groups,
    ) -> Result<(Outcome, Option<Change>), GroupError> {
        if self.closed {
            return Err(GroupError::StaleState);
        }
        let (update, change) =
            self.selection
                .invalidate(self.host.now_ms(), source, member, groups)?;
        Ok((self.finish(update, groups, false), change))
    }

    /// 事件携带来源轮次；相同会话不回绕复用注册 ID，耗尽则拒绝新轮。
    pub fn handle(&mut self, round: u64, input: Input, groups: &mut Groups) -> Outcome {
        if self.snapshot().is_none_or(|s| s.round != round) {
            return self.outcome(Update::default());
        }
        let deadline = self.selection.deadline_ms().unwrap();
        let checked;
        let event = match input {
            Input::Foreground(target) => Event::Foreground(target),
            Input::Cancel => Event::Cancel,
            Input::Timer { deadline_ms } if deadline_ms == deadline => Event::Timer { deadline_ms },
            Input::Timer { .. } => return self.outcome(Update::default()),
            Input::Hotkey(id) => match self
                .held
                .iter()
                .find(|&&(held, _)| held == id)
                .map(|&(_, vk)| vk)
            {
                Some(VK_BACK) => Event::Backspace,
                Some(VK_RETURN) if self.host.now_ms() >= deadline => Event::Cancel,
                Some(VK_RETURN) => {
                    checked = self
                        .selection
                        .members()
                        .iter()
                        .map(|&id| (id, self.host.recheck(id)))
                        .collect();
                    match self.host.commit_foreground() {
                        Commit::Stable(foreground) => Event::Enter(&checked, foreground),
                        Commit::Interrupted => Event::Cancel,
                    }
                }
                Some(VK_ESCAPE) => Event::Cancel,
                _ => return self.outcome(Update::default()),
            },
        };
        // 放在逐窗重验之后，耗时跨过截止也不能提交。
        let update = self
            .selection
            .apply(round, self.host.now_ms(), event, groups);
        let rearm =
            matches!(input, Input::Timer { .. }) || self.selection.deadline_ms() != Some(deadline);
        self.finish(update, groups, rearm)
    }

    fn finish(&mut self, mut update: Update, groups: &mut Groups, rearm: bool) -> Outcome {
        if let Some(snapshot) = self.snapshot() {
            let refresh = update.changed.is_some() && snapshot.version > 1;
            if (refresh && !self.host.show_count_and_escape_no_activate(snapshot.count))
                || (rearm
                    && !self
                        .host
                        .arm_timer(snapshot.round, self.selection.deadline_ms().unwrap()))
            {
                update =
                    self.selection
                        .apply(snapshot.round, self.host.now_ms(), Event::Cancel, groups);
            }
        }
        if update.changed.is_some_and(|s| s.phase != Phase::Collecting) {
            self.release();
        }
        self.outcome(update)
    }

    /// 在销毁专用消息窗口前调用。已退役的接收者由其所有者独占清理。
    pub fn shutdown(&mut self, groups: &mut Groups) -> Outcome {
        self.closed = true;
        if let Some(snapshot) = self.snapshot() {
            return self.handle(snapshot.round, Input::Cancel, groups);
        }
        self.outcome(Update::default())
    }
}

impl<B: SelectionBackend, H: SelectionHost> Drop for SelectionSession<B, H> {
    fn drop(&mut self) {
        if self.snapshot().is_some() || !self.held.is_empty() {
            self.release();
        }
    }
}

#[cfg(test)]
mod tests;
