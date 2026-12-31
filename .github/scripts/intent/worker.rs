use crate::{
    desktop::State,
    job::Target,
    model::*,
    native::Window,
    platform::*,
    signals::{Sample, Scan},
    uia, Result,
};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
enum Response {
    Shot(Tree),
    Action(Outcome),
}
pub struct Worker {
    send: mpsc::Sender<(State, i32)>,
    recv: mpsc::Receiver<Result<Response>>,
}
impl Worker {
    pub fn start(t: Arc<Target>) -> Self {
        let (send, work) = mpsc::channel::<(State, i32)>();
        let (events, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = dpi().and_then(|_| uia::Reader::new());
            let mut last: Option<uia::Snapshot> = None;
            while let Ok((base, request)) = work.recv() {
                let check = || {
                    t.check()?;
                    ok(unsafe { GetForegroundWindow() } == base.fg, "foreground")
                };
                let response = if request == 0 {
                    match &reader {
                        Ok(c) => c
                            .read(t.h, t.pid, [base.frame[0], base.frame[1]], check)
                            .map(|snap| {
                                let tree = snap.tree.clone();
                                last = Some(snap);
                                Response::Shot(tree)
                            }),
                        Err(e) => Err(*e),
                    }
                } else if let Some(prev) = &last {
                    prev.drive(request, t.pid, base.size(), || {
                        ok(t.state()? == base && base.fg == t.h, "action-guard")
                    })
                    .map(Response::Action)
                } else {
                    Err("no-snapshot")
                };
                if events.send(response).is_err() {
                    break;
                }
            }
        });
        Self { send, recv }
    }
    fn query(&self, t: &Target, base: State, req: i32) -> Result<Response> {
        ok(t.state()? == base, "moved")?;
        self.send.send((base, req)).map_err(|_| "worker")?;
        let start = Instant::now();
        loop {
            let r = self.recv.recv_timeout(Duration::from_millis(120));
            ok(t.state()? == base, "read-guard")?;
            match r {
                Ok(x) => return x,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("reader"),
                Err(_) => ok(start.elapsed().as_secs() < 4, "timeout")?,
            }
        }
    }
    pub fn shot(&self, t: &Target, state: State) -> Result<Sample> {
        let read = || {
            let native = Window::sample(t, &state)?;
            let Response::Shot(tree) = self.query(t, state, 0)? else {
                return Err("wrong-reply");
            };
            Ok(Scan { tree, native })
        };
        let a = read()?;
        pause(85);
        let b = read()?;
        Ok(Sample {
            size: state.size(),
            a,
            b,
        })
    }
    pub fn action(&self, t: &Target, state: State, s: &Sample, k: i32) -> Result<Outcome> {
        if k == 0 {
            return Ok(Outcome::default());
        }
        ok(state.fg == t.h && t.state()? == state, "action-boundary")?;
        if k == 1 || k == 2 {
            return s.native().drive((k - 1) as usize, t, state);
        }
        let Response::Action(o) = self.query(t, state, k)? else {
            return Err("wrong-ack");
        };
        Ok(o)
    }
}
