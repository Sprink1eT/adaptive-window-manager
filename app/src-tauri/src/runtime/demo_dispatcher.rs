//! 演示请求分发器：热键回调（消息线程）与工作线程之间的无阻塞通道。

use std::sync::{mpsc::Sender, Mutex};

/// 工作线程请求：热键回调只投递、不执行（消息泵绝不能等窗口写入）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DemoRequest {
    Fit,
    Undo,
    Stop,
}

/// 演示请求分发器：热键回调（消息线程）与工作线程之间的无阻塞通道。
pub struct DemoDispatcher {
    sender: Mutex<Option<Sender<DemoRequest>>>,
}

impl DemoDispatcher {
    pub fn new() -> Self {
        Self {
            sender: Mutex::new(None),
        }
    }

    pub(crate) fn attach(&self, sender: Sender<DemoRequest>) {
        if let Ok(mut slot) = self.sender.lock() {
            *slot = Some(sender);
        }
    }

    /// 投递一个演示动作；工作线程未启动时返回 `false`（回调侧只记日志）。
    pub fn request(&self, action: &str) -> bool {
        let request = match action {
            "fit" => DemoRequest::Fit,
            "undo" => DemoRequest::Undo,
            _ => return false,
        };
        let sender = self.sender.lock().map(|slot| slot.clone()).ok().flatten();
        let Some(sender) = sender else { return false };
        sender.send(request).is_ok()
    }

    /// 取走发送端并发停止信号（退出清理时调用，幂等）。
    pub(crate) fn stop(&self) {
        let sender = self
            .sender
            .lock()
            .map(|mut slot| slot.take())
            .ok()
            .flatten();
        if let Some(sender) = sender {
            let _ = sender.send(DemoRequest::Stop);
        }
    }
}

impl Default for DemoDispatcher {
    fn default() -> Self {
        Self::new()
    }
}
