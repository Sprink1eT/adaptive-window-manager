mod after;
mod choice;
mod desktop;
mod job;
mod model;
mod native;
mod observe;
mod platform;
mod uia;
mod worker;
use crate::{desktop::Undo, job::Job, observe::Ids, platform::*, worker::Worker};
use std::{
    io::{self, Write},
    sync::Arc,
    time::Instant,
};
type Result<T> = std::result::Result<T, &'static str>;

fn trial(job: &Job, exe: &str, start: Instant, fast: bool) -> Result<()> {
    let t = Arc::new(job.target(exe, fast)?);
    let mut guard = Undo::begin(&t)?;
    let original = guard.original;
    let s = original.size();
    let limit = t.room(&original)?;
    let mut count = 0;
    let mut ids = Ids::default();
    let mut state = original;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        let birth = Instant::now();
        let worker = (!fast).then(|| Worker::start(t.clone()));
        println!("LAB STEP 0 {} {} {} {} 0 0", s[0], s[1], s[0], s[1]);
        let input = ids.capture(&t, &worker, state, limit, 0)?;
        count += 1;
        let plan = input.plan();
        let mut goals = input.schedule(plan);
        for line in choice::report(&input) {
            println!("{line}")
        }
        // Driver-only stress sweep. This is always AFTER the proposed move,
        // independent of the estimator. It cannot supply first-open data.
        if !fast && original.place.show == 1 && unsafe { GetWindowLongW(t.h, -16) } & 0x40000 != 0 {
            for [x, y] in [
                [90, 100],
                [75, 100],
                [60, 100],
                [54, 100],
                [75, 74],
                [100, 72],
                [100, 100],
            ] {
                let goal = [
                    (s[0] * x / 100).max(280).min(s[0]),
                    (s[1] * y / 100).max(220).min(s[1]),
                ];
                println!("LAB DOWN {} {} {}", goals.len(), goal[0], goal[1]);
                goals.push(goal)
            }
        }
        ok(guard.calls == 0 && t.state()? == original, "premature")?;
        println!(
            "LAB SEAL {} {} {} {}",
            guard.calls,
            goals.len(),
            birth.elapsed().as_micros(),
            start.elapsed().as_millis()
        );
        io::stdout().flush().map_err(|_| "log")?;
        let mut verified = false;
        for (i, &goal) in goals.iter().enumerate().skip(1) {
            ok(start.elapsed().as_secs() < 84, "budget")?;
            let wh = std::array::from_fn(|k| original.window()[k] + goal[k] - s[k]);
            let before = guard.calls;
            let tick = Instant::now();
            if i == 1 {
                pause(if fast { 60 } else { 320 });
                ok(guard.calls == 0 && t.state()? == original, "still")?;
            } else if i == 2 && !verified {
                // Do not act on an unstable opening even in the trial. Later
                // exploration is a separate, explicit driver-only experiment.
                pause(if fast { 60 } else { 320 });
            } else if i <= 3 {
                state = guard.once(state, wh)?;
            } else {
                state = guard.ramp(state, wh)?;
            }
            let elapsed = tick.elapsed().as_micros();
            let [w, h] = state.size();
            println!(
                "LAB STEP {i} {} {} {w} {h} {} {elapsed}",
                goal[0],
                goal[1],
                guard.calls - before
            );
            let x = ids.capture(&t, &worker, state, [limit[0].max(w), limit[1].max(h)], i)?;
            count += 1;
            if i == 1 {
                verified = x.plan()[0] == plan[0];
                println!(
                    "LAB STILL {} {} {}",
                    verified as u8,
                    (input.local == x.local) as u8,
                    (input.items == x.items) as u8
                );
            }
            if i == 2 {
                ok(guard.calls <= 1, "multiple")?;
                let v = after::assess(plan[0], &input, &x);
                println!(
                    "LAB AFTER {}",
                    v.iter().map(i32::to_string).collect::<Vec<_>>().join(" ")
                );
            }
            if i == 3 {
                ok(state == original, "early-restore")?;
            }
        }
        ok(count == goals.len(), "short")
    }))
    .unwrap_or(Err("panic"));
    let restored = guard.restore();
    println!(
        "LAB RESTORE {} {} {} {}",
        restored.is_ok() as u8,
        guard.calls,
        guard.changed,
        count
    );
    restored?;
    result
}
fn run() -> Result<()> {
    for (k, v) in [
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
        ("GITHUB_REF", "refs/heads/codex/693-first-open"),
        ("GITHUB_ACTOR", "Sprink1eT"),
        ("GITHUB_TRIGGERING_ACTOR", "Sprink1eT"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_EVENT_NAME", "push"),
    ] {
        ok(std::env::var(k).as_deref() == Ok(v), "guard")?;
    }
    dpi()?;
    let start = Instant::now();
    let w = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("hint")?;
    let h = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .ok_or("hint")?;
    let image = std::env::args().nth(3).ok_or("image")?;
    let fast = match std::env::args().nth(4).as_deref() {
        Some("light") => true,
        Some("full" | "normal") => false,
        _ => return Err("channel"),
    };
    let args = std::env::args().skip(5).collect::<Vec<_>>();
    let job = Job::new(
        &args,
        [w, h],
        std::env::args().nth(4).as_deref() == Some("normal"),
    )?;
    println!("LAB HINT {w} {h}");
    let res = trial(&job, &image, start, fast);
    job.finish()?;
    println!("LAB EXIT 1 {}", start.elapsed().as_millis());
    res
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    if let Err(e) = run() {
        println!("LAB STOP {e}");
        std::process::exit(3)
    }
    println!("LAB DONE 1");
}
