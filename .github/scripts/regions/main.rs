mod desktop;
mod impact;
mod job;
mod model;
mod native;
mod platform;
mod regions;
mod report;
mod scoring;
mod uia;
mod units;
use crate::{
    desktop::{State, Undo},
    job::{Job, Target},
    model::*,
    platform::*,
};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
type Result<T> = std::result::Result<T, &'static str>;
const PLAN: [[i32; 2]; 16] = [
    [100, 100],
    [100, 100],
    [86, 100],
    [75, 100],
    [65, 100],
    [56, 100],
    [46, 100],
    [56, 100],
    [65, 100],
    [75, 100],
    [86, 100],
    [100, 100],
    [100, 74],
    [100, 50],
    [100, 74],
    [100, 100],
];
struct Worker {
    send: mpsc::Sender<State>,
    recv: mpsc::Receiver<Result<Tree>>,
}
impl Worker {
    fn start(t: Arc<Target>) -> Self {
        let (send, work) = mpsc::channel::<State>();
        let (events, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = dpi().and_then(|_| uia::Reader::new());
            while let Ok(base) = work.recv() {
                let shot = match &reader {
                    Ok(client) => client.read(t.h, t.pid, [base.frame[0], base.frame[1]], || {
                        t.check()?;
                        ok(unsafe { GetForegroundWindow() } == base.fg, "foreground")
                    }),
                    Err(e) => Err(*e),
                };
                if events.send(shot).is_err() {
                    break;
                }
            }
        });
        Self { send, recv }
    }
    fn read(&self, t: &Target, base: State) -> Result<(Tree, Children)> {
        ok(t.state()? == base, "movement")?;
        let children = t.children(&base)?;
        self.send.send(base).map_err(|_| "worker")?;
        let start = Instant::now();
        loop {
            let r = self.recv.recv_timeout(Duration::from_millis(110));
            ok(t.state()? == base, "during-read")?;
            match r {
                Ok(q) => {
                    let mut tree = q?;
                    tree.audit = native::audit(t, &children)?;
                    ok(t.state()? == base, "during-audit")?;
                    return Ok((tree, children));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("worker"),
                _ => {}
            }
            ok(start.elapsed().as_secs() < 4, "timeout")?;
        }
    }
}
fn observe(w: &Worker, guard: &mut Undo, start: Instant, points: &mut Vec<Pair>) -> Result<()> {
    let original = guard.original;
    let mut area = [0; 10];
    area[0] = 40;
    ok(
        unsafe { GetMonitorInfoW(original.mon, &mut area) } != 0,
        "monitor",
    )?;
    let [ow, oh] = original.window();
    let test = guard.ramp(original, [ow - 12, oh])?;
    let goal = room(
        original.size()[0],
        test.size()[0],
        area[7] - original.frame[2],
    );
    let base = guard.ramp(test, [ow + goal - original.size()[0], oh])?;
    let span = base.window()[0] - ow;
    ok(
        span >= 0 && (span == 0 || base.frame[2] <= area[7]),
        "outside-work",
    )?;
    println!(
        "LAB RANGE {} {} {} {}",
        original.size()[0],
        test.size()[0],
        base.size()[0],
        guard.calls
    );
    let mut last = base;
    for (i, scale) in PLAN.iter().enumerate() {
        ok(start.elapsed().as_secs() < 81, "budget")?;
        let dims = base.size();
        let outer = base.window();
        let mut wanted =
            std::array::from_fn(|k| outer[k] - dims[k] + (dims[k] * scale[k] + 50) / 100);
        if span > 0 {
            wanted[0] = ow + (span * (scale[0] - 46) + 27) / 54;
        }
        let pre = guard.calls;
        last = guard.ramp(last, wanted)?;
        println!(
            "LAB STEP {i} {} {} {} {} {} {} {} {}",
            wanted[0],
            wanted[1],
            last.window()[0],
            last.window()[1],
            last.size()[0],
            last.size()[1],
            guard.calls - pre,
            guard.changed
        );
        let (a, c) = w.read(guard.t, last)?;
        pause(145);
        let (b, d) = w.read(guard.t, last)?;
        points.push(Pair {
            size: last.size(),
            trees: [a, b],
            children: [c, d],
        });
    }
    if span > 0 {
        guard.ramp(last, original.window())?;
    }
    Ok(())
}
fn trial(job: &Job, exe: &str, start: Instant) -> Result<()> {
    let t = Arc::new(job.target(exe)?);
    let mut undo = Undo::begin(&t)?;
    let worker = Worker::start(t.clone());
    let mut data = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        observe(&worker, &mut undo, start, &mut data)
    }))
    .unwrap_or(Err("panic"));
    let restored = undo.restore();
    println!(
        "LAB RESTORE {} {} {} {}",
        restored.is_ok() as u8,
        undo.calls,
        undo.changed,
        data.len()
    );
    restored?;
    if !data.is_empty() {
        report::report(&data);
    }
    result?;
    ok(
        undo.changed > 0 && data[6].size[0] < data[0].size[0] && data[13].size[1] < data[0].size[1],
        "no-range",
    )
}
fn run() -> Result<()> {
    for (k, v) in [
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
        ("GITHUB_REF", "refs/heads/codex/690-region-impact"),
        ("GITHUB_ACTOR", "Sprink1eT"),
        ("GITHUB_TRIGGERING_ACTOR", "Sprink1eT"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_EVENT_NAME", "push"),
    ] {
        ok(std::env::var(k).as_deref() == Ok(v), "guard")?;
    }
    dpi()?;
    let start = Instant::now();
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let job = Job::new(&args)?;
    let res = trial(&job, &args[0], start);
    job.finish()?;
    println!("LAB EXIT 1 {}", start.elapsed().as_millis());
    res
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    if let Err(e) = run() {
        println!("LAB STOP {e}");
        std::process::exit(3);
    }
    println!("LAB DONE 1");
}
