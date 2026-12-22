//! ADR 0013 / #209：单个后端会话的选择轮次。维护成员资格、顺序和活动组。
//! 调用方在同一串行区传入当下的单调毫秒、已核实的实例和完整的活动组。
//! 前台回读、通知与资源由接线层负责，成员身份绝不能放进选态通知。

use crate::auto_fit_policy::WindowInstance;
use std::collections::HashMap;

const TIMEOUT_MS: u64 = 30_000;
const MAX_GROUPS: usize = 4;

mod groups;
pub use groups::{
    Change, Group, GroupError, GroupId, GroupRevision, GroupSession, Groups, Recheck,
};

/// 普通及受保护均要求存活、身份、权限与保护状态已核实。未核实不得降为普通。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Ordinary(WindowInstance),
    Protected(WindowInstance),
    Desktop,
    Excluded,
    Unknown,
    Elevated,
    FullscreenBlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Ready,
    PartialKeys,
    HintFailed,
}

/// 仅供原生短提示，不能作为选态事件交付。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Owned,
    Full,
    Desktop,
    Excluded,
    Unknown,
    Elevated,
    FullscreenBlocked,
    PartialKeys,
    HintFailed,
}

impl Target {
    /// 资源申请前与最终进入时共用，拒绝首窗时不能短暂占用模式键。
    pub fn check_first(self, groups: &Groups) -> Result<WindowInstance, Notice> {
        if groups.retired() {
            return Err(Notice::Unknown);
        }
        let id = self.eligible(groups)?;
        if groups.active().len() >= MAX_GROUPS {
            return Err(Notice::Full);
        }
        Ok(id)
    }
    fn eligible(self, groups: &Groups) -> Result<WindowInstance, Notice> {
        let id = match self {
            Self::Ordinary(id) | Self::Protected(id) => id,
            Self::Desktop => return Err(Notice::Desktop),
            Self::Excluded => return Err(Notice::Excluded),
            Self::Unknown => return Err(Notice::Unknown),
            Self::Elevated => return Err(Notice::Elevated),
            Self::FullscreenBlocked => return Err(Notice::FullscreenBlocked),
        };
        if groups.active().iter().any(|g| g.members.contains(&id)) {
            return Err(Notice::Owned);
        }
        Ok(id)
    }
}

pub enum Event<'a> {
    Foreground(Target),
    Backspace,
    /// 同一提交点的逐实例重验。缺失、身份不符或无法核实均剔除。
    /// 第二项只取自最终前台回读，无法核实时传 None。
    Enter(&'a HashMap<WindowInstance, Target>, Option<WindowInstance>),
    /// Esc、提示中断或可处理异常统一退出。
    Cancel,
    Timer {
        deadline_ms: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Collecting,
    Cancelled,
    Confirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub round: u64,
    pub version: u64,
    pub phase: Phase,
    pub count: usize,
}

impl Snapshot {
    pub fn can_confirm(self) -> bool {
        self.phase == Phase::Collecting && self.count >= 2
    }
}

/// 仅变化时发布；终态以及建立失败时须撤提示、释放按键和计时资源。
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Update {
    pub changed: Option<Snapshot>,
    pub notice: Option<Notice>,
}

struct Round {
    snapshot: Snapshot,
    members: Vec<WindowInstance>,
    deadline_ms: u64,
    foreground: Option<WindowInstance>,
    suppressed: Option<WindowInstance>,
}

#[derive(Default)]
pub struct Selection {
    last_round: u64,
    active: Option<Round>,
}

impl Selection {
    pub fn snapshot(&self) -> Option<Snapshot> {
        self.active.as_ref().map(|r| r.snapshot)
    }

    pub fn deadline_ms(&self) -> Option<u64> {
        self.active.as_ref().map(|r| r.deadline_ms)
    }

    /// 仅供后端准备逐实例重验。
    pub fn members(&self) -> &[WindowInstance] {
        self.active.as_ref().map_or(&[], |r| &r.members)
    }

    /// 模式内再次按成组键无效。只有全部专用键及持续提示就绪才开始。
    pub fn start(&mut self, now: u64, first: Target, setup: Setup, groups: &Groups) -> Update {
        if let Some(r) = &self.active {
            return if now >= r.deadline_ms {
                self.cancel()
            } else {
                Update::default()
            };
        }
        let check = first.check_first(groups).and_then(|id| match setup {
            Setup::PartialKeys => Err(Notice::PartialKeys),
            Setup::HintFailed => Err(Notice::HintFailed),
            Setup::Ready => Ok(id),
        });
        let id = match check {
            Ok(id) => id,
            Err(reason) => {
                return Update {
                    changed: None,
                    notice: Some(reason),
                }
            }
        };
        self.last_round += 1;
        let snapshot = Snapshot {
            round: self.last_round,
            version: 1,
            phase: Phase::Collecting,
            count: 1,
        };
        self.active = Some(Round {
            snapshot,
            members: vec![id],
            deadline_ms: now.saturating_add(TIMEOUT_MS),
            foreground: Some(id),
            suppressed: None,
        });
        Update {
            changed: Some(snapshot),
            notice: None,
        }
    }

    fn cancel(&mut self) -> Update {
        let mut snapshot = self.active.take().unwrap().snapshot;
        snapshot.phase = Phase::Cancelled;
        snapshot.count = 0;
        snapshot.version += 1;
        Update {
            changed: Some(snapshot),
            notice: None,
        }
    }

    pub fn apply(&mut self, round: u64, now: u64, event: Event<'_>, groups: &mut Groups) -> Update {
        let Some(r) = &mut self.active else {
            return Update::default();
        };
        // 旧轮或旧期限的回调无权触发当前轮的超时。
        if r.snapshot.round != round
            || matches!(event, Event::Timer { deadline_ms } if deadline_ms != r.deadline_ms)
        {
            return Update::default();
        }
        if now >= r.deadline_ms {
            return self.cancel();
        }

        let mut notice = None;
        match event {
            Event::Cancel | Event::Foreground(Target::FullscreenBlocked) => return self.cancel(),
            Event::Timer { .. } => return Update::default(),
            Event::Foreground(target) => {
                // 排除项也表示实际离开；已入组的同一实例仍在前台。
                r.foreground = match target {
                    Target::Ordinary(id) | Target::Protected(id) => Some(id),
                    _ => None,
                };
                if r.foreground != r.suppressed {
                    r.suppressed = None;
                }
                match target.eligible(groups) {
                    Ok(id) if Some(id) != r.suppressed && !r.members.contains(&id) => {
                        r.members.push(id);
                        r.deadline_ms = now.saturating_add(TIMEOUT_MS);
                    }
                    Err(Notice::Owned) => notice = Some(Notice::Owned),
                    _ => {}
                }
            }
            Event::Backspace => {
                // 连续撤回其他成员也不能解除仍在前台的实例的抑制。
                if r.members.pop() == r.foreground {
                    r.suppressed = r.foreground;
                }
                r.deadline_ms = now.saturating_add(TIMEOUT_MS);
            }
            Event::Enter(checked, foreground) => {
                r.members.retain(|id| {
                    checked
                        .get(id)
                        .is_some_and(|target| target.eligible(groups) == Ok(*id))
                });
                if r.members.len() >= 2 {
                    if groups.active().len() >= MAX_GROUPS {
                        notice = Some(Notice::Full);
                    } else {
                        // 独占借用覆盖重验与占位，不交出可被重复提交的建组计划。
                        let mut snapshot = r.snapshot;
                        snapshot.phase = Phase::Confirmed;
                        snapshot.count = r.members.len();
                        snapshot.version += 1;
                        if groups
                            .confirm(std::mem::take(&mut r.members), foreground)
                            .is_err()
                        {
                            return self.cancel();
                        }
                        self.active = None;
                        return Update {
                            changed: Some(snapshot),
                            notice: None,
                        };
                    }
                }
            }
        }

        self.update_count(notice)
    }

    /// 已确认的实例失效属于来源会话，旧轮回调和空闲期同样有效。
    /// 先核对会话并清退已建组，再单独按当前轮的截止时间裁决选态。
    pub fn invalidate(
        &mut self,
        now: u64,
        source: &GroupSession,
        member: WindowInstance,
        groups: &mut Groups,
    ) -> Result<(Update, Option<Change>), GroupError> {
        let change = groups.invalidate(source, member)?;
        let update = match &mut self.active {
            None => Update::default(),
            Some(r) if now >= r.deadline_ms => self.cancel(),
            Some(r) => {
                r.members.retain(|&id| id != member);
                self.update_count(None)
            }
        };
        Ok((update, change))
    }

    fn update_count(&mut self, notice: Option<Notice>) -> Update {
        let r = self.active.as_mut().unwrap();
        let count = r.members.len();
        if count == 0 {
            return self.cancel();
        }
        if count == r.snapshot.count {
            return Update {
                changed: None,
                notice,
            };
        }
        r.snapshot.count = count;
        r.snapshot.version += 1;
        let snapshot = r.snapshot;
        Update {
            changed: Some(snapshot),
            notice,
        }
    }
}

#[cfg(test)]
mod tests;
