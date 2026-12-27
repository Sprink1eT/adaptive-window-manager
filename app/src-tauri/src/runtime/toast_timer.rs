//! 提示到期与失联隐藏共用一条线程。通道只通知重读，迟到的旧通知无法重设期限。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::Mutex;
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

#[derive(Default)]
pub(super) struct ToastTimer {
    worker: Mutex<Option<Worker>>,
}

struct Worker {
    wake: SyncSender<()>,
    handle: JoinHandle<()>,
}

impl ToastTimer {
    pub(super) fn notify(
        &self,
        closing: &AtomicBool,
        mut tick: impl FnMut() -> Option<Duration> + Send + 'static,
    ) -> std::io::Result<()> {
        let mut slot = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        // 与退出取走句柄共用临界区，避免清理之后又启动线程。
        if closing.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(worker) = slot.as_ref() {
            // 到期处理本身就会重算下一期限，唤醒槽留给并发的外部变化。
            if worker.handle.thread().id() != std::thread::current().id() {
                let _ = worker.wake.try_send(());
            }
            return Ok(());
        }
        let (wake, changes) = sync_channel(1);
        let handle = Builder::new()
            .name("toast-timer".into())
            .spawn(move || loop {
                let stopped = match tick() {
                    Some(wait) => matches!(
                        changes.recv_timeout(wait),
                        Err(RecvTimeoutError::Disconnected)
                    ),
                    None => changes.recv().is_err(),
                };
                if stopped {
                    break;
                }
            })?;
        *slot = Some(Worker { wake, handle });
        Ok(())
    }

    pub(super) fn stop(&self) {
        let worker = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(worker) = worker {
            // 放锁、断开唯一发送端再 join。无论正在定时还是空闲等待，都会立即醒来。
            drop(worker.wake);
            let _ = worker.handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc};

    #[test]
    fn reschedule_and_exit_interrupt_both_long_and_idle_waits() {
        for wait in [Some(Duration::from_secs(65)), None] {
            let timer = Arc::new(ToastTimer::default());
            let closing = AtomicBool::new(false);
            let (tick, ticks) = mpsc::channel();
            let timeout = Duration::from_secs(3);
            timer
                .notify(&closing, move || {
                    tick.send(std::thread::current().id()).unwrap();
                    wait
                })
                .unwrap();
            let worker = ticks.recv_timeout(timeout).unwrap();
            timer
                .notify(&closing, || panic!("不能创建第二条线程"))
                .unwrap();
            assert_eq!(ticks.recv_timeout(timeout).unwrap(), worker);
            closing.store(true, Ordering::Release);
            let stop = timer.clone();
            let (done, stopped) = mpsc::channel();
            std::thread::spawn(move || {
                stop.stop();
                done.send(()).unwrap();
            });
            stopped.recv_timeout(timeout).unwrap();
            assert_eq!(ticks.try_recv(), Err(mpsc::TryRecvError::Disconnected));
            timer
                .notify(&closing, || panic!("不能在退出后启动"))
                .unwrap();
            assert!(timer.worker.lock().unwrap().is_none());
        }
    }
    #[test]
    fn tick_leaves_the_single_wakeup_slot_for_external_changes() {
        let timer = Arc::new(ToastTimer::default());
        let signal = timer.clone();
        let (tx, rx) = mpsc::channel();
        let mut sent = false;
        timer
            .notify(&AtomicBool::new(false), move || {
                if !sent {
                    sent = true;
                    signal
                        .notify(&AtomicBool::new(false), || unreachable!())
                        .unwrap();
                    let slot = signal.worker.lock().unwrap();
                    tx.send(slot.as_ref().unwrap().wake.try_send(()).is_ok())
                        .unwrap();
                }
                None
            })
            .unwrap();
        let available = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        timer.stop();
        assert!(available);
    }
}
