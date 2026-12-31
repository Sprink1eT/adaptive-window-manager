//! All UIA references have the same MTA lifetime.
use crate::{desktop::State, job::Target, model::Tree, platform::*, uia, Result};
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
pub struct Worker {
    send: mpsc::Sender<(State, u8, bool)>,
    recv: mpsc::Receiver<Result<Tree>>,
}
impl Worker {
    pub fn start(t: Arc<Target>) -> Self {
        let (send, work) = mpsc::channel::<(State, u8, bool)>();
        let (events, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = dpi().and_then(|_| uia::Reader::new());
            while let Ok((base, mode, keep)) = work.recv() {
                let y = match &mut reader {
                    Ok(c) => c.read(
                        t.h,
                        t.pid,
                        [base.frame[0], base.frame[1]],
                        mode,
                        keep,
                        || {
                            t.check()?;
                            ok(unsafe { GetForegroundWindow() } == base.fg, "foreground")
                        },
                    ),
                    Err(e) => Err(*e),
                };
                if events.send(y).is_err() {
                    break;
                }
            }
        });
        Self { send, recv }
    }
    pub fn shot(&self, t: &Target, base: State, mode: u8, keep: bool) -> Result<Tree> {
        ok(t.state()? == base, "changed")?;
        self.send.send((base, mode, keep)).map_err(|_| "worker")?;
        let start = Instant::now();
        loop {
            let msg = self.recv.recv_timeout(Duration::from_millis(100));
            ok(t.state()? == base, "read-guard")?;
            match msg {
                Ok(x) => return x,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("reader"),
                Err(_) => ok(start.elapsed().as_secs() < 5, "timeout")?,
            }
        }
    }
}
