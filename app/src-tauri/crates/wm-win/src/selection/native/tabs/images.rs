//! 全进程至多一个读图任务，四组各十六扇窗口。队列空了就退出，不常驻或阻塞编组线程。
use super::{icon::Icon, resource, Group, Host};
use crate::window_snapshot::WindowIdentity;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock, Weak},
};
use wm_core::auto_fit_policy::WindowInstance;

type Source = (WindowInstance, WindowIdentity, i32);
struct Job {
    source: Source,
    reply: Weak<OnceLock<Icon>>,
}
struct Queue {
    running: bool,
    jobs: VecDeque<Job>,
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    running: false,
    jobs: VecDeque::new(),
});

fn enqueue(job: Job) {
    let Ok(mut queue) = QUEUE.lock() else { return };
    if queue.jobs.len() >= 64 {
        queue.jobs.retain(|j| j.reply.strong_count() != 0);
        if queue.jobs.len() >= 64 {
            return;
        }
    }
    queue.jobs.push_back(job);
    if !queue.running {
        queue.running = std::thread::Builder::new()
            .name("group-icons".into())
            .spawn(read_pending)
            .is_ok();
        if !queue.running {
            queue.jobs.clear();
        }
    }
}

fn read_pending() {
    loop {
        // 文件访问和 GDI 都在锁外。即使停用后立刻重启，也不能叠加多个后台读取线程。
        let job = {
            let Ok(mut queue) = QUEUE.lock() else { return };
            let Some(job) = queue.jobs.pop_front() else {
                queue.running = false;
                return;
            };
            job
        };
        if job.reply.strong_count() == 0 {
            continue;
        }
        let (_, identity, side) = job.source;
        if let Some(image) = resource::read(identity, side) {
            if let Some(slot) = job.reply.upgrade() {
                let _ = slot.set(image);
            }
        }
    }
}

struct Member {
    source: Source,
    pending: Arc<OnceLock<Icon>>,
}

#[derive(Default)]
pub(super) struct Images {
    members: Vec<Option<Member>>,
    pub icons: Vec<Option<Icon>>,
}

impl Images {
    // 只有本轮逐个通过隐私和权限复核后才收图。动画帧只用此前已收妥的像素。
    pub fn sync(&mut self, host: &Host, group: &Group, private: &[bool], side: i32) -> bool {
        if side == 0 || !host.allowed() {
            let changed = !self.icons.is_empty();
            *self = Self::default();
            return changed;
        }
        let sources: Vec<_> = group
            .members
            .iter()
            .zip(private)
            .map(|(&member, &masked)| {
                if masked {
                    return None;
                }
                Some((member, host.source.identity_for(member)?, side))
            })
            .collect();
        self.collect(sources, enqueue)
    }

    fn collect(&mut self, sources: Vec<Option<Source>>, mut submit: impl FnMut(Job)) -> bool {
        let mut changed = !self
            .members
            .iter()
            .map(|m| m.as_ref().map(|m| m.source))
            .eq(sources.iter().copied());
        if changed {
            // 隐私翻转只撤回对应成员。重新授权也新建接收端，旧图不能复活。
            let mut previous = std::mem::take(self);
            for source in sources {
                let Some(source) = source else {
                    self.members.push(None);
                    self.icons.push(None);
                    continue;
                };
                if let Some(i) = previous
                    .members
                    .iter()
                    .position(|entry| entry.as_ref().is_some_and(|m| m.source == source))
                {
                    self.members.push(previous.members[i].take());
                    self.icons.push(previous.icons[i].take());
                } else {
                    let pending = Arc::new(OnceLock::new());
                    submit(Job {
                        source,
                        reply: Arc::downgrade(&pending),
                    });
                    self.members.push(Some(Member { source, pending }));
                    self.icons.push(None);
                }
            }
        }
        for (entry, icon) in self.members.iter_mut().zip(&mut self.icons) {
            let Some(member) = entry else { continue };
            if let Some(image) = Arc::get_mut(&mut member.pending).and_then(OnceLock::take) {
                *icon = Some(image);
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_core::auto_fit_policy::WindowId;
    #[test]
    fn privacy_change_retires_just_that_members_images_even_if_it_returns() {
        let source = |n| {
            Some((
                WindowInstance {
                    window_id: WindowId::new(n).unwrap(),
                    generation: 1,
                },
                WindowIdentity::for_test(n as usize, 2, 3, 4),
                14,
            ))
        };
        let (a, b) = (source(1), source(2));
        let mut jobs = vec![];
        let mut images = Images::default();
        assert!(images.collect(vec![a, b], |j| jobs.push(j)));
        let old_a = jobs.remove(0);
        let image = || Icon::decode(1, &[0x2266aa], &[0x2266aa]).unwrap();
        assert!(jobs
            .pop()
            .unwrap()
            .reply
            .upgrade()
            .unwrap()
            .set(image())
            .is_ok());
        assert!(images.collect(vec![None, b], |_| panic!()));
        assert!(images.icons[1].is_some());
        assert!(images.collect(vec![a, b], |j| jobs.push(j)));
        assert_eq!(jobs.len(), 1);
        assert!(old_a.reply.upgrade().is_none());
        assert!(images.icons[0].is_none());
        assert!(jobs
            .pop()
            .unwrap()
            .reply
            .upgrade()
            .unwrap()
            .set(image())
            .is_ok());
        assert!(images.collect(vec![a, b], |_| panic!()));
        assert!(images.icons[0].is_some());
        assert!(images.collect(vec![None, b], |_| panic!()));
        assert!(images.icons[0].is_none() && images.icons[1].is_some());
    }
}
