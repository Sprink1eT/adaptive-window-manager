//! 冻结请求到达时的那笔匿名回执。菜单排队期间不能换成更新的调整。
use super::{mpsc, Action, Arc, AtomicBool, Mode, Ordering, Reader, Request};
use crate::tray_session::Summary;
use std::{sync::Weak, time::Instant};

pub(super) struct Intent {
    summary: Weak<Summary>,
    at: Instant,
}

impl Reader {
    pub fn request_undo(
        &self,
        live: Arc<AtomicBool>,
        page: usize,
    ) -> Result<mpsc::Receiver<&'static str>, &'static str> {
        self.request(live, |mode| {
            (page != 0 && matches!(mode, Mode::Listed | Mode::Global))
                .then_some(Action::Undo { page })
        })
    }

    pub(super) fn undo_intent(&self) -> Result<Intent, &'static str> {
        let summary = self.latest.lock().map_err(|_| "unavailable")?.clone();
        if !summary.upgrade().is_some_and(|s| s.allows_recheck()) {
            return Err("empty");
        }
        Ok(Intent {
            summary,
            at: Instant::now(),
        })
    }
}

// 选择以后直到写窗那一刻，仍要能发现关页或引擎断开。
pub(crate) struct Lease(Arc<AtomicBool>, Arc<AtomicBool>);

impl Lease {
    pub fn valid(&self) -> bool {
        self.0.load(Ordering::Acquire) && self.1.load(Ordering::Acquire)
    }
}

impl Request {
    pub fn undo_lease(&self) -> Lease {
        Lease(self.live.clone(), self.connected.clone())
    }

    pub fn matches_undo(&self, summary: &Arc<Summary>) -> bool {
        self.undo.as_ref().is_some_and(|i| {
            Weak::ptr_eq(&i.summary, &Arc::downgrade(summary)) && summary.allows_recheck()
        })
    }

    pub fn can_open_undo(&self, foreground: usize) -> bool {
        self.action == Action::Undo { page: foreground }
            && self
                .undo
                .as_ref()
                .is_some_and(|i| i.at.elapsed().as_millis() < 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray_session::{channel, AutomaticOutcome::Adjusted};

    #[test]
    fn undo_requires_the_original_summary_live_page_and_shared_slot() {
        let (reader, publisher) = channel(|| {});
        publisher.route.attach(Arc::default(), || true);
        let live = Arc::new(AtomicBool::new(true));
        publisher.publish(Some(Mode::Paused), false);
        assert_eq!(
            reader.request_undo(live.clone(), 42).unwrap_err(),
            "conflict"
        );
        publisher.publish(Some(Mode::Listed), false);
        assert_eq!(reader.request_undo(live.clone(), 42).unwrap_err(), "empty");
        let first = Arc::new(Summary::new(Adjusted));
        publisher.capture(Some(&first));
        let reply = reader.request_undo(live.clone(), 42).unwrap();
        let second = Arc::new(Summary::new(Adjusted));
        publisher.capture(Some(&second));
        let request = publisher.route.take().unwrap();
        assert!(request.can_open_undo(42));
        assert!(!request.can_open_undo(43));
        assert!(request.matches_undo(&first));
        assert!(!request.matches_undo(&second));
        assert_eq!(
            reader.request_pause(true, live.clone()).unwrap_err(),
            "conflict"
        );
        first.withdraw_hint();
        assert!(!request.matches_undo(&first));
        let lease = request.undo_lease();
        assert!(lease.valid());
        live.store(false, Ordering::Release);
        assert!(!lease.valid());
        request.finish("unavailable");
        assert_eq!(reply.recv().unwrap(), "unavailable");
    }
}
