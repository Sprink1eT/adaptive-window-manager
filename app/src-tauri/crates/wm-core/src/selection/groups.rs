//! #293：原生会话持有的完整目录。不给标签暴露组标识或全局版本。
//! 只有 Selection 确认能建组，失效与移出共用同一条清退路径。

use super::WindowInstance;
use std::sync::Arc;

const MAX_VERSION: u64 = (1 << 53) - 1;

/// 进程内身份。旧请求持有原分配，组解散、下标移动或重开会话均不能复用。
#[derive(Clone, Debug)]
pub struct GroupId(Arc<()>);

impl PartialEq for GroupId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GroupId {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRevision {
    pub id: GroupId,
    pub version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub revision: GroupRevision,
    pub members: Vec<WindowInstance>,
    pub current: Option<WindowInstance>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Removed,
    /// 墓碑只保留最终标识和版本，不再持有成员或当前项。
    Dissolved(GroupRevision),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recheck {
    Verified(WindowInstance),
    Lost,
    Uncertain,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GroupError {
    StaleState,
    /// 原移出意图仍须报 stale_state，另行交付清退变化。
    StaleAfterInvalidation(Change),
    MemberNotFound,
    /// 此会话不能再提交，宿主须退役会话。
    VersionExhausted,
}

/// 生命周期源接入时绑定，不能在旧回调出队后再从当前目录补取。
#[derive(Clone)]
pub struct GroupSession(Arc<()>);

#[derive(Default)]
pub struct Groups {
    session: Arc<()>,
    active: Vec<Group>,
    list_version: u64,
    retired: bool,
}

impl Groups {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn session(&self) -> GroupSession {
        GroupSession(self.session.clone())
    }

    /// 只读，按创建顺序。不得把下标用作操作目标。
    pub fn active(&self) -> &[Group] {
        &self.active
    }

    pub fn list_version(&self) -> u64 {
        self.list_version
    }

    /// 包括 Enter 提交时的耗尽。宿主必须在交付终态后销毁目录和所有绑定。
    pub fn retired(&self) -> bool {
        self.retired
    }

    fn advance(&mut self) -> Result<(), GroupError> {
        // 每个组的版本始终不超过目录版本，每次提交每组最多前进一步。
        if self.list_version >= MAX_VERSION {
            self.retired = true;
            return Err(GroupError::VersionExhausted);
        }
        self.list_version += 1;
        Ok(())
    }

    /// 调用者刚在同一独占借用下重验身份、归属及容量。
    pub(super) fn confirm(
        &mut self,
        members: Vec<WindowInstance>,
        foreground: Option<WindowInstance>,
    ) -> Result<(), GroupError> {
        self.advance()?;
        self.project(foreground);
        self.active.push(Group {
            revision: GroupRevision {
                id: GroupId(Arc::new(())),
                version: 1,
            },
            current: foreground.filter(|id| members.contains(id)),
            members,
        });
        Ok(())
    }

    /// 只接受同一时刻的一次已核实前台回读。没有命中就清空，绝不猜测下一项。
    pub fn observe_foreground(
        &mut self,
        foreground: Option<WindowInstance>,
    ) -> Result<(), GroupError> {
        if self
            .active
            .iter()
            .any(|g| g.current != foreground.filter(|id| g.members.contains(id)))
        {
            self.advance()?;
            self.project(foreground);
        }
        Ok(())
    }

    fn project(&mut self, foreground: Option<WindowInstance>) {
        for group in &mut self.active {
            let current = foreground.filter(|id| group.members.contains(id));
            if group.current != current {
                group.current = current;
                group.revision.version += 1;
            }
        }
    }

    fn locate(&self, expected: &GroupRevision) -> Result<usize, GroupError> {
        self.active
            .iter()
            .position(|g| &g.revision == expected)
            .ok_or(GroupError::StaleState)
    }

    pub fn dissolve(&mut self, expected: &GroupRevision) -> Result<Change, GroupError> {
        let index = self.locate(expected)?;
        self.advance()?;
        let mut revision = self.active.remove(index).revision;
        revision.version += 1;
        Ok(Change::Dissolved(revision))
    }

    /// 先校验目标组、版本和成员，再向宿主复核身份。竞态失效要清退原实例，
    /// 但不能把旧意图报告为移出成功，更不能转投另一组或新一代窗口。
    pub fn remove(
        &mut self,
        expected: &GroupRevision,
        member: WindowInstance,
        recheck: impl FnOnce(WindowInstance) -> Recheck,
    ) -> Result<Change, GroupError> {
        let index = self.locate(expected)?;
        if !self.active[index].members.contains(&member) {
            return Err(GroupError::MemberNotFound);
        }
        match recheck(member) {
            Recheck::Verified(id) if id == member => self.evict(index, member),
            Recheck::Lost => Err(GroupError::StaleAfterInvalidation(
                self.evict(index, member)?,
            )),
            // 短暂无法核实或复核结果指向无关实例，均不足以证明原实例已失效。
            Recheck::Uncertain | Recheck::Verified(_) => Err(GroupError::StaleState),
        }
    }

    /// 宿主送入已确认失效的精确实例，与是否正在收集新一轮无关。
    pub fn invalidate(
        &mut self,
        source: &GroupSession,
        member: WindowInstance,
    ) -> Result<Option<Change>, GroupError> {
        if !Arc::ptr_eq(&source.0, &self.session) {
            return Err(GroupError::StaleState);
        }
        let Some(index) = self.active.iter().position(|g| g.members.contains(&member)) else {
            return Ok(None);
        };
        self.evict(index, member).map(Some)
    }

    fn evict(&mut self, index: usize, member: WindowInstance) -> Result<Change, GroupError> {
        if self.active[index].members.len() == 2 {
            return self.dissolve(&self.active[index].revision.clone());
        }
        self.advance()?;
        let group = &mut self.active[index];
        group.members.retain(|&id| id != member);
        if group.current == Some(member) {
            group.current = None;
        }
        group.revision.version += 1;
        Ok(Change::Removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auto_fit_policy::WindowId, selection::Selection};

    #[test]
    fn loss_propagates_exhaustion_without_partial_commit() {
        let mut groups = Groups::new();
        let id = |n| WindowInstance {
            window_id: WindowId::new(n).unwrap(),
            generation: 1,
        };
        groups.confirm(vec![id(1), id(2)], None).unwrap();
        groups.list_version = MAX_VERSION;
        let result = Selection::default().invalidate(0, &groups.session(), id(1), &mut groups);
        assert_eq!(result, Err(GroupError::VersionExhausted));
        assert_eq!(groups.list_version(), MAX_VERSION);
        assert_eq!(groups.active()[0].members, [id(1), id(2)]);
    }

    #[test]
    fn exhausted_enter_must_retire_session_not_restart_it() {
        use crate::selection::{Event, Phase, Setup, Target};
        let mut groups = Groups::new();
        let id = |n| WindowInstance {
            window_id: WindowId::new(n).unwrap(),
            generation: 1,
        };
        groups.confirm(vec![id(3), id(4)], Some(id(4))).unwrap();
        let old = groups.active().to_vec();
        groups.list_version = MAX_VERSION;
        let mut s = Selection::default();
        let a = Target::Ordinary(id(1));
        let b = Target::Protected(id(2));
        s.start(0, a, Setup::Ready, &groups);
        s.apply(1, 1, Event::Foreground(b), &mut groups);
        let checked = [(id(1), a), (id(2), b)].into();
        let update = s.apply(1, 2, Event::Enter(&checked, Some(id(2))), &mut groups);
        assert_eq!(update.changed.unwrap().phase, Phase::Cancelled);
        assert_eq!(groups.active(), old);
        assert_eq!(groups.list_version(), MAX_VERSION);
        assert!(groups.retired());
        assert!(s.start(3, a, Setup::Ready, &groups).changed.is_none());
    }
}
