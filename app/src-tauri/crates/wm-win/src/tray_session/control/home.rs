//! 管理窗打开失败时通知同一会话的 UI 线程。系统消息只能唤醒，不能伪造失败或占用操作槽。
use super::{Reader, Route};

impl Reader {
    pub fn home_unavailable(&self) {
        if let Ok(mut route) = self.route.0.lock() {
            if let Some(binding) = route.as_mut() {
                binding.home_failed |= (binding.wake)();
            }
        }
    }
}

impl Route {
    pub fn take_home_failure(&self) -> bool {
        self.0.lock().is_ok_and(|mut route| {
            route
                .as_mut()
                .is_some_and(|b| std::mem::take(&mut b.home_failed))
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::tray_session::channel;
    use std::sync::Arc;

    #[test]
    fn failure_wake_is_one_shot_and_does_not_survive_disconnect() {
        let (reader, publisher) = channel(|| {});
        let route = &publisher.route;
        route.attach(Arc::default(), || true);
        reader.page_closed();
        assert!(!route.take_home_failure());
        reader.home_unavailable();
        assert!(route.take_home_failure());
        assert!(!route.take_home_failure());
        assert!(route.take().is_none());
        reader.home_unavailable();
        route.disconnect();
        route.attach(Arc::default(), || true);
        assert!(!route.take_home_failure());
    }
}
