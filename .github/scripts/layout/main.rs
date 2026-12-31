mod bridge;
mod desktop;
mod envelope;
mod events;
mod job;
mod model;
mod native;
mod platform;
mod predict;
mod track;
mod uia;
mod worker;
use crate::{desktop::Undo, events::Listen, job::Job, model::Tree, platform::*, worker::Worker};
use std::{
    io::{self, Write},
    sync::Arc,
    time::Instant,
};
type Result<T> = std::result::Result<T, &'static str>;
// Same sequence for every application. Each goal is frozen before any writes.
// Include repeated shapes approached from both sides and pairs of similar area.
const GRID: [[i32; 2]; 19] = [
    [100, 100],
    [100, 100],
    [87, 100],
    [76, 100],
    [67, 100],
    [55, 100],
    [48, 100],
    [67, 100],
    [87, 100],
    [100, 100],
    [100, 79],
    [100, 56],
    [76, 73],
    [67, 83],
    [55, 100],
    [76, 56],
    [76, 73],
    [100, 100],
    [100, 100],
];
fn frame(n: &Option<Listen>, i: usize, k: u8) -> Result<()> {
    if let Some(listener) = n {
        let [a, b, c, d, e, f] = listener.take()?;
        println!("LAB EVENTS {i} {k} {a} {b} {c} {d} {e} {f}");
    }
    Ok(())
}
fn trial(job: &Job, exe: &str, start: Instant, mode: &str) -> Result<()> {
    let t = Arc::new(job.target(exe)?);
    let mut guard = Undo::begin(&t)?;
    let original = guard.original;
    let mut state = original;
    let s = original.size();
    let mut goals = GRID.map(|p| std::array::from_fn(|j| (s[j] * p[j] + 50) / 100));
    if mode == "still" {
        goals = [s; 19];
    }
    let degraded = std::cell::Cell::new(false);
    let mut count = 0;
    let mut listening = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        let watch = matches!(mode, "watch" | "listen" | "pulse");
        let points = matches!(mode, "watch" | "points" | "pulse");
        let worker = (mode != "bare").then(|| Worker::start(t.clone()));
        let mut prev = None;
        let mut frozen = None;
        let mut identity = None;
        for i in 0..goals.len() {
            let goal = goals[i];
            ok(start.elapsed().as_secs() < 87, "budget")?;
            let at = Instant::now();
            let wh = std::array::from_fn(|k| original.window()[k] - s[k] + goal[k]);
            let before = guard.calls;
            if mode == "still" {
                pause(if i < 2 { 260 } else { 630 });
                ok(guard.calls == 0 && t.state()? == original, "still-change")?;
                println!("LAB AT {i} {}", start.elapsed().as_millis());
            } else if i >= 2 {
                state = guard.ramp(state, wh)?
            } else {
                pause(if mode == "pulse" && i == 1 { 4300 } else { 260 })
            }
            let elapsed = at.elapsed().as_micros();
            frame(&listening, i, 0)?;
            if watch && i > 0 {
                uia::subscribe::take(i, 0);
            }
            let [w, h] = state.size();
            let [x, y] = state.window();
            println!(
                "LAB STEP {i} {} {} {w} {h} {x} {y} {} {elapsed}",
                goal[0],
                goal[1],
                guard.calls - before
            );
            count += 1;
            let Some(ref worker) = worker else {
                pause(180);
                continue;
            };
            let read = |method: u8, keep: bool| -> Result<Tree> {
                // Only navigation unavailability can fall back. Never ignore safety errors.
                if !degraded.get() || method == 1 || method == 3 {
                    match worker.shot(&t, state, method, keep) {
                        Err("navigate" | "root") if method == 0 || method == 2 => {
                            println!("LAB FALLBACK {i} {method}");
                            if method == 0 {
                                degraded.set(true)
                            }
                        }
                        r => return r,
                    }
                }
                if method == 2 {
                    return Ok(Tree {
                        cut: true,
                        ..Tree::default()
                    });
                }
                worker.shot(&t, state, 1, keep)
            };
            let reference = matches!(i, 0 | 1 | 3 | 6 | 10 | 12 | 17);
            let first_walk = reference && ((mode == "swap") ^ (i % 2 == 1));
            let mark = Instant::now();
            let native = native::read(&t, state, Some(i))?;
            let own = identity.get_or_insert((native.h, native.tid, native.kind));
            let valid = *own == (native.h, native.tid, native.kind);
            let local = if i > 0 {
                read(3, false)?
            } else {
                Tree::default()
            };
            let mut walk = if first_walk {
                Some(read(1, false)?)
            } else {
                None
            };
            let a = read(0, i == 0)?;
            let first_us = mark.elapsed().as_micros();
            if reference && walk.is_none() {
                walk = Some(read(1, false)?)
            }
            if matches!(i, 0 | 6 | 12 | 17) {
                let c = read(2, false)?;
                track::compare(i, 2, &a, &c)
            }
            if let Some(ref g) = walk {
                track::compare(i, 1, &a, g)
            }
            pause(95);
            let b = read(0, false)?;
            let now = mark.elapsed().as_micros();
            let same = native == native::read(&t, state, None)?;
            track::compare(i, 0, &a, &a);
            track::compare(i, 4, &a, &b);
            if i > 0 {
                track::compare(i, 3, &a, &local)
            }
            let stable = a.consistent(&b);
            println!(
                "LAB STATUS {i} {} {} {} {} {first_us} {now} {}",
                valid as u8,
                same as u8,
                stable.index().len(),
                stable.cut as u8,
                first_walk as u8
            );
            track::extra(i, &stable, state.size());
            if i == 0 {
                ok(guard.calls == 0 && state == original, "premature")?;
                let base = if same {
                    native.clone()
                } else {
                    native::Facts::default()
                };
                let z = track::freeze(&stable, s, &base);
                if mode == "pulse" {
                    envelope::refine(&z.input, &mut goals);
                }
                for line in predict::freeze(&z.input, &goals) {
                    println!("{line}")
                }
                let (style, answers) = base.estimates(&t, &goals, s, original.dpi);
                for line in bridge::predictions(&z.input, &goals, style, &answers) {
                    println!("{line}")
                }
                for line in envelope::forecasts(&z.input, &goals) {
                    println!("{line}")
                }
                let pass = base.kind == 0 || base == native::read(&t, state, None)?;
                ok(pass && state == t.state()?, "query-effect")?;
                for line in predict::predict(&z.input, &goals) {
                    println!("{line}")
                }
                println!(
                    "LAB SEAL {} {} {} {}",
                    guard.calls,
                    z.input.areas.len(),
                    goals.len(),
                    pass as u8
                );
                io::stdout().flush().map_err(|_| "log")?;
                frozen = Some(z);
                listening = Some(Listen::begin(t.clone())?);
                if watch {
                    let b = worker.shot(&t, state, 10, false)?;
                    println!("LAB SUB 1 {}", b.us);
                }
            }
            if let Some(ref z) = frozen {
                z.publish(i, state.size(), &stable, &local, prev.as_ref());
                if mode == "still" {
                    track::inventory(i, &stable, state.size());
                }
                if mode == "audit" && matches!(i, 0 | 1 | 3 | 6 | 17) {
                    track::inventory(i, &stable, state.size());
                    worker.shot(&t, state, 30 + i as u8, false)?;
                }
                if points
                    && !degraded.get()
                    && (matches!(i, 0 | 2 | 3 | 4 | 5 | 6 | 11 | 12 | 15 | 17)
                        || (mode == "pulse" && i == 1))
                {
                    let sample = worker.shot(&t, state, 5, false)?;
                    track::compare(i, 5, &stable, &sample);
                    z.points(i, &stable, &sample);
                }
            }
            prev = Some(stable);
            frame(&listening, i, 1)?;
            if watch {
                uia::subscribe::take(i, 1);
            }
        }
        if watch {
            let b = worker
                .as_ref()
                .ok_or("reader")?
                .shot(&t, state, 11, false)?;
            println!("LAB SUB 0 {}", b.us);
        }
        Ok(())
    }))
    .unwrap_or(Err("panic"));
    let closed = if let Some(mut l) = listening {
        l.finish()
    } else {
        Ok(())
    };
    let restored = guard.restore();
    println!(
        "LAB RESTORE {} {} {} {} {}",
        restored.is_ok() as u8,
        guard.calls,
        guard.changed,
        count,
        closed.is_ok() as u8
    );
    restored?;
    closed?;
    result?;
    if mode == "still" {
        ok(
            count == GRID.len() && guard.calls == 0 && guard.changed == 0,
            "still-change",
        )
    } else {
        ok(count == GRID.len() && guard.changed > 0, "no-range")
    }
}
fn run() -> Result<()> {
    for (k, v) in [
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
        ("GITHUB_REF", "refs/heads/codex/692-first-layout"),
        ("GITHUB_ACTOR", "Sprink1eT"),
        ("GITHUB_TRIGGERING_ACTOR", "Sprink1eT"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_EVENT_NAME", "push"),
    ] {
        ok(std::env::var(k).as_deref() == Ok(v), "guard")?;
    }
    dpi()?;
    let start = Instant::now();
    let mode = std::env::args().nth(1).ok_or("mode")?;
    ok(
        matches!(
            mode.as_str(),
            "base" | "swap" | "bare" | "watch" | "listen" | "points" | "pulse" | "audit" | "still"
        ),
        "mode",
    )?;
    let args = std::env::args().skip(2).collect::<Vec<_>>();
    let job = Job::new(&args)?;
    let res = trial(&job, &args[0], start, &mode);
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
