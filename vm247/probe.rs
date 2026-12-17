//! Isolated Windows runner fixture. No second hook and no changes to record().
//! The single real HIDE is a witnessed action, NOT a terminal queue fence.
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::core::w;
use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, HWND};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, GetThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    PeekMessageW, ShowWindow, MSG, PM_NOREMOVE, SW_HIDE, SW_SHOWNOACTIVATE, WS_OVERLAPPEDWINDOW,
};
use wm_win::window_observation::replay::{record, CaptureTarget, End, Trace};

type Verdict<T> = Result<T, &'static str>;
const RECEIPT: &str = "VM247_CONTROLLED_SEEN_UNVERIFIED";
const FAIL: &str = "VM247_STOP";
const LIMIT: Duration = Duration::from_secs(5);

fn input() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetLastInputInfo(&mut info) }.as_bool().then_some(info.dwTime)
}

fn owned(hwnd: HWND) -> bool {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == std::process::id() && tid == unsafe { GetCurrentThreadId() }
}

fn wait_quiet(stop: &AtomicBool, ms: u64) -> Verdict<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        if stop.load(SeqCst) {
            return Err("takeover");
        }
        // Service synchronous queries; do not dispatch unrelated window input.
        let _ = unsafe { PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE) };
        thread::sleep(Duration::from_millis(3));
    }
    Ok(())
}

fn gui(
    stop: Arc<AtomicBool>,
    armed: mpsc::Sender<u32>,
    open: mpsc::Receiver<()>,
    ack: mpsc::Receiver<bool>,
) -> Verdict<()> {
    let _ = unsafe { PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE) };
    armed.send(unsafe { GetCurrentThreadId() }).map_err(|_| "thread")?;
    open.recv_timeout(LIMIT).map_err(|_| "not_ready")?;
    wait_quiet(&stop, 80)?;
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(), w!("STATIC"), w!(""), WS_OVERLAPPEDWINDOW,
            30, 30, 400, 260, None, None, None, None,
        )
    }.map_err(|_| "create")?;
    let phase = (|| {
        if !owned(hwnd) || unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return Err("initial");
        }
        wait_quiet(&stop, 450)?;
        if !owned(hwnd) || stop.load(SeqCst) {
            return Err("owner");
        }
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return Err("show");
        }
        wait_quiet(&stop, 1250)?;
        if !owned(hwnd) || stop.load(SeqCst) {
            return Err("owner");
        }
        // Only HIDE of this generation. No synthetic NotifyWinEvent, no input injection.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return Err("hide");
        }
        let frozen = Instant::now();
        loop {
            if frozen.elapsed() > LIMIT || stop.load(SeqCst) || !owned(hwnd) {
                return Err("freeze");
            }
            match ack.try_recv() {
                Ok(true) => return Ok(()),
                Ok(false) | Err(mpsc::TryRecvError::Disconnected) => return Err("abort"),
                Err(mpsc::TryRecvError::Empty) => wait_quiet(&stop, 8)?,
            }
        }
    })();
    if !owned(hwnd) || unsafe { DestroyWindow(hwnd) }.is_err() || unsafe { IsWindow(hwnd) }.as_bool() {
        return Err("cleanup");
    }
    phase
}

// Explicitly separate witnessed actions from the recorder's incomplete evidence.
fn witnessed(trace: &Value) -> bool {
    if trace["version"] != 1 || trace["end"] != "time_limit" || trace["evidence_gap"] != true {
        return false;
    }
    let Some(steps) = trace["steps"].as_array() else { return false };
    let mut next = 0;
    let mut timing = [0_u64; 3];
    let mut visible = false;
    for s in steps {
        if s["generation"] != 1 || s["sample"]["role"] != "independent" {
            return false;
        }
        if s["action"] != "poll" {
            if next >= 3 || s["action"] != ["create", "show", "hide"][next] {
                return false;
            }
            let (Some(at), Some(event)) = (s["at_ms"].as_u64(), s["event_ms"].as_u64()) else {
                return false;
            };
            if event > at || at - event > 300 {
                return false;
            }
            timing[next] = event;
            visible = next == 1;
            next += 1;
        }
        if next == 0 || s["sample"]["visible"] != visible {
            return false;
        }
    }
    next == 3
        && (400..=800).contains(&timing[1].saturating_sub(timing[0]))
        && (1200..=1600).contains(&timing[2].saturating_sub(timing[1]))
}

fn validate(trace: Trace) -> Verdict<()> {
    let mut bytes = Vec::new();
    trace.write_json(&mut bytes).map_err(|_| "json")?;
    let model: Value = serde_json::from_slice(&bytes).map_err(|_| "schema")?;
    if !witnessed(&model) {
        return Err("unwitnessed");
    }
    let replay = || {
        Trace::read_json(&bytes).map_err(|_| "decode")?.replay().map_err(|_| "replay")
    };
    let first = replay()?;
    if first != replay()? || first.evidence_complete || first.end != End::TimeLimit
        || !first.decisions.iter().any(|d| d.reason == "new_window_appeared" && d.generation == 1)
    {
        return Err("unverified");
    }
    Ok(())
}

fn probe() -> Verdict<()> {
    if std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || std::env::var("GITHUB_REPOSITORY").as_deref() != Ok("Sprink1eT/adaptive-window-manager")
        || std::env::var("GITHUB_REF").as_deref() != Ok("refs/heads/test/247-vm-probe")
        || !wm_win::ensure_and_verify_pm_v2().is_pm_v2_verified()
    {
        return Err("environment");
    }
    let package = std::env::var("VM247_PACKAGE").map_err(|_| "identity")?;
    let mut dup = HANDLE::default();
    unsafe {
        let this = GetCurrentProcess();
        DuplicateHandle(this, this, this, &mut dup, 0, false, DUPLICATE_SAME_ACCESS)
    }.map_err(|_| "process")?;
    let process = unsafe { OwnedHandle::from_raw_handle(dup.0) };
    let baseline = input().ok_or("input")?;
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let watch = {
        let (stop, done) = (stop.clone(), done.clone());
        thread::spawn(move || {
            let clock = Instant::now();
            while !done.load(SeqCst) {
                if clock.elapsed().as_secs() >= 15 || input() != Some(baseline) {
                    stop.store(true, SeqCst);
                    break;
                }
                thread::sleep(Duration::from_millis(4));
            }
        })
    };
    let (armed, thread_id) = mpsc::channel();
    let (go, start) = mpsc::channel();
    let (release, ack) = mpsc::channel();
    let owner = {
        let stop = stop.clone();
        thread::spawn(move || gui(stop, armed, start, ack))
    };
    let result = (|| {
        let raw = owner.as_raw_handle();
        let tid = thread_id.recv_timeout(LIMIT).map_err(|_| "handshake")?;
        if tid == 0 || unsafe { GetThreadId(HANDLE(raw)) } != tid {
            return Err("thread");
        }
        let target = CaptureTarget {
            process: process.as_handle(),
            gui_thread: owner.as_handle(),
            package_full_name: &package,
            // Clean VM profile: no user overrides; the built-in deny list remains active.
            local_only_apps: &[],
        };
        let trace = record(target, Duration::from_millis(3400), || {
            go.send(()).map_err(|_| wm_win::window_observation::replay::CaptureError::ScopeUnverified)
        }, || stop.load(SeqCst)).map_err(|_| "record")?;
        validate(trace)
    })();
    let _ = release.send(result.is_ok() && !stop.load(SeqCst));
    drop(go);
    let clean = owner.join().map_err(|_| "gui");
    done.store(true, SeqCst);
    watch.join().map_err(|_| "monitor")?;
    if stop.load(SeqCst) || input() != Some(baseline) {
        return Err("takeover");
    }
    result?;
    clean??;
    Ok(())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    match std::panic::catch_unwind(probe) {
        Ok(Ok(())) => println!("{RECEIPT}"),
        Ok(Err(reason)) => { println!("{FAIL}_{reason}"); std::process::exit(1); }
        Err(_) => { println!("{FAIL}_fault"); std::process::exit(1); }
    }
}

#[test]
fn witness_rejects_adverse_traces() {
    use serde_json::json;
    let step = |action: &str, t: u64, visible: bool| json!({
        "generation":1,"sample":{"role":"independent", "visible":visible},
        "action":action,"at_ms":t,"event_ms":t
    });
    let good = json!({"version":1,"end":"time_limit","evidence_gap":true,"steps":[
        step("create",100,false), step("show",550,true), step("hide",1800,false)
    ]});
    assert!(witnessed(&good));
    let mut x = good.clone();
    x["steps"][2]["generation"] = json!(2);
    assert!(!witnessed(&x));
    let mut x = good.clone();
    x["steps"].as_array_mut().unwrap().pop();
    assert!(!witnessed(&x));
    let mut x = good.clone();
    x["end"] = json!("user_takeover");
    assert!(!witnessed(&x));
    let mut x = good;
    x["evidence_gap"] = json!(false);
    assert!(!witnessed(&x));
}
