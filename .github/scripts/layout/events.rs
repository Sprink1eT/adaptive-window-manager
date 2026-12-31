//! Dedicated out-of-context listener. No injected component, keyboard or mouse hook.
//! Only aggregate layout-related signals on this test process and window.
use crate::{job::Target, platform::*, Result};
use std::{
    cell::RefCell,
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};
type Notify = unsafe extern "system" fn(H, u32, H, i32, i32, u32, u32);
#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(
        lo: u32,
        hi: u32,
        module: H,
        cb: Notify,
        pid: u32,
        tid: u32,
        flags: u32,
    ) -> H;
    fn UnhookWinEvent(h: H) -> i32;
    fn PeekMessageW(msg: *mut u8, hwnd: H, lo: u32, hi: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const u8) -> i32;
    fn DispatchMessageW(msg: *const u8) -> isize;
}
type Counts = [u32; 6];
thread_local! {static BUCKET:RefCell<(H,u32,Counts)>=const {RefCell::new((0,0,[0;6]))};}
unsafe extern "system" fn notice(_: H, e: u32, h: H, obj: i32, child: i32, _: u32, _: u32) {
    if h == 0 {
        return;
    }
    BUCKET.with(|cell| {
        let (root, pid, _) = *cell.borrow();
        if owner(h).0 != pid || (h != root && GetAncestor(h, 2) != root) {
            return;
        }
        let slot = match e {
            0x8002 => 0,
            0x8003 => 1,
            0x8004 => 2,
            0x800a => 3,
            0x800b if h == root && obj == 0 && child == 0 => 4,
            0x800b => 5,
            _ => return,
        };
        if let Ok(mut b) = cell.try_borrow_mut() {
            b.2[slot] = b.2[slot].saturating_add(1)
        }
    })
}
pub struct Listen {
    send: mpsc::Sender<bool>,
    recv: mpsc::Receiver<Counts>,
    join: Option<thread::JoinHandle<bool>>,
}
impl Listen {
    pub fn begin(t: Arc<Target>) -> Result<Self> {
        t.check()?;
        let (send, rx) = mpsc::channel();
        let (tx, recv) = mpsc::channel();
        let join = thread::spawn(move || unsafe {
            BUCKET.with(|c| *c.borrow_mut() = (t.h, t.pid, [0; 6]));
            let a = SetWinEventHook(0x8002, 0x8004, 0, notice, t.pid, 0, 2);
            let b = SetWinEventHook(0x800a, 0x800b, 0, notice, t.pid, 0, 2);
            let mut ready = a != 0 && b != 0;
            if ready {
                ready = tx.send([0; 6]).is_ok()
            }
            while ready {
                let mut msg = [0u64; 8];
                for _ in 0..192 {
                    let p = msg.as_mut_ptr().cast::<u8>();
                    if PeekMessageW(p, 0, 0, 0, 1) == 0 {
                        break;
                    }
                    TranslateMessage(p);
                    DispatchMessageW(p);
                }
                match rx.recv_timeout(Duration::from_millis(3)) {
                    Ok(true) => {
                        let n = BUCKET.with(|cell| std::mem::take(&mut cell.borrow_mut().2));
                        if tx.send(n).is_err() {
                            break;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    _ => break,
                }
            }
            let a_ok = a != 0 && UnhookWinEvent(a) != 0;
            let b_ok = b != 0 && UnhookWinEvent(b) != 0;
            ready && a_ok && b_ok
        });
        recv.recv_timeout(Duration::from_secs(3))
            .map_err(|_| "listen")?;
        Ok(Self {
            send,
            recv,
            join: Some(join),
        })
    }
    pub fn take(&self) -> Result<Counts> {
        self.send.send(true).map_err(|_| "listener")?;
        self.recv
            .recv_timeout(Duration::from_secs(1))
            .map_err(|_| "notification")
    }
    pub fn finish(&mut self) -> Result<()> {
        let _ = self.send.send(false);
        if let Some(join) = self.join.take() {
            ok(join.join().unwrap_or(false), "unhook")?
        }
        Ok(())
    }
}
impl Drop for Listen {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
