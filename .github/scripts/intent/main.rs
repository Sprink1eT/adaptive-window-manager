mod desktop;
mod job;
mod model;
mod native;
mod platform;
mod signals;
mod uia;
mod worker;
use crate::{desktop::Undo, job::Job, platform::*, worker::Worker};
use std::{sync::Arc, time::Instant};
type Result<T> = std::result::Result<T, &'static str>;
// These are TEST interventions, never linked into the prediction binary.
// a and b have identical stimuli up to the first choice, then complementary choices.
// c has a different order and load. 0 means no operation.
fn program(arm: &str) -> [i32; 20] {
    let seq = [1, 1, 1, 1, 2, 2, 2, 2, 1, 2, 1, 2, 1, 1, 0, 0, 2, 1, 2, 2];
    match arm {
        "a" => seq,
        // Paired measurement diagnostic. Identical order on two inert input types.
        "d" | "e" => [1, 2, 1, 2, 1, 1, 2, 1, 2, 1, 0, 0, 1, 2, 1, 2, 1, 1, 2, 1],
        "b" => seq.map(|x| if x == 0 { 0 } else { 3 - x }),
        _ => [2, 1, 2, 1, 2, 1, 2, 1, 2, 1, 0, 0, 1, 1, 2, 2, 2, 1, 1, 2],
    }
}
fn observe(w: &Worker, guard: &mut Undo, start: Instant, arm: &str, n: &mut usize) -> Result<()> {
    let original = guard.original;
    let mut state = original;
    let mut last = None;
    let mut task = 0;
    let seq = program(arm);
    for i in 0..26 {
        ok(start.elapsed().as_secs() < 84, "budget")?;
        let change = match i {
            1 => Some([53, 100]),
            2 => Some([100, 53]),
            3 => Some([68, 72]),
            25 => Some([100, 100]),
            _ => None,
        };
        if let Some(f) = change {
            let s = original.size();
            let target =
                std::array::from_fn(|k| original.window()[k] - s[k] + (s[k] * f[k] + 50) / 100);
            state = guard.ramp(state, target)?;
        }
        if i >= 5 && i <= 24 && task == 0 && i >= 9 {
            continue;
        }
        let code = if (5..=24).contains(&i) { seq[i - 5] } else { 0 };
        let action = if code == 0 || task == 0 {
            0
        } else if task == 1 {
            code
        } else {
            code + 2
        };
        let outcome = if let Some(s) = &last {
            w.action(guard.t, state, s, action)?
        } else {
            model::Outcome::default()
        };
        pause(130);
        let current = w.shot(guard.t, state)?;
        current.publish(last.as_ref(), *n);
        if i == 4 {
            let axes = current.native().axes();
            task = if state.fg != guard.t.h {
                0
            } else if axes {
                1
            } else if current.tabs() >= 2 {
                2
            } else {
                0
            };
            println!("LAB PANEL {task}");
        }
        println!(
            "LAB TRUTH {} {i} {action} {} {} {}",
            *n, outcome.attempted, outcome.ack, outcome.changed
        );
        last = Some(current);
        *n += 1;
    }
    Ok(())
}
fn trial(job: &Job, exe: &str, start: Instant, arm: &str) -> Result<()> {
    let t = Arc::new(job.target(exe)?);
    let mut undo = Undo::begin(&t)?;
    let worker = Worker::start(t.clone());
    let mut count = 0;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        observe(&worker, &mut undo, start, arm, &mut count)
    }))
    .unwrap_or(Err("panic"));
    let restored = undo.restore();
    println!(
        "LAB RESTORE {} {} {} {}",
        restored.is_ok() as u8,
        undo.calls,
        undo.changed,
        count
    );
    restored?;
    result?;
    ok(count >= 10 && undo.changed > 0, "no-range")
}
fn run() -> Result<()> {
    for (k, v) in [
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
        ("GITHUB_REF", "refs/heads/codex/691-task-intent"),
        ("GITHUB_ACTOR", "Sprink1eT"),
        ("GITHUB_TRIGGERING_ACTOR", "Sprink1eT"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_EVENT_NAME", "push"),
    ] {
        ok(std::env::var(k).as_deref() == Ok(v), "guard")?;
    }
    dpi()?;
    let start = Instant::now();
    let arm = std::env::args().nth(1).ok_or("arm")?;
    ok(matches!(arm.as_str(), "a" | "b" | "c" | "d" | "e"), "arm")?;
    let args = std::env::args().skip(2).collect::<Vec<_>>();
    let job = Job::new(&args)?;
    let res = trial(&job, &args[0], start, &arm);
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
