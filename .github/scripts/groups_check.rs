// One-shot hosted check. No input injection or foreground actions.
use std::{
    env,
    path::PathBuf,
    process::ExitCode,
    sync::mpsc::*,
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::HRESULT,
    Win32::{System::Threading::GetCurrentThreadId, UI::Input::KeyboardAndMouse::*},
};
use wm_core::hotkey::{BindingTable, HotkeyCombo};
use wm_win::{
    hotkey::{HotkeyLogEntry, HotkeyLogger, RebindOutcome},
    selection::native::{run_groups, GroupCommand, GroupControl},
};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetProcessWindowStation() -> isize;
    fn GetThreadDesktop(tid: u32) -> isize;
    fn OpenInputDesktop(flags: u32, inherit: i32, rights: u32) -> isize;
    fn CloseDesktop(desk: isize) -> i32;
    fn GetUserObjectInformationW(
        h: isize,
        index: i32,
        p: *mut u16,
        len: u32,
        used: *mut u32,
    ) -> i32;
}
fn named(h: isize, expected: &str) -> bool {
    let mut buf = [0u16; 128];
    let mut used = 0;
    h != 0
        && unsafe { GetUserObjectInformationW(h, 2, buf.as_mut_ptr(), 256, &mut used) } != 0
        && buf
            .into_iter()
            .take_while(|v| *v != 0)
            .eq(expected.encode_utf16())
}
fn isolated() -> bool {
    let d = env::var("AWM_TEST_DESKTOP").unwrap_or_default();
    let s = d.as_bytes();
    if s.len() != 38
        || !s.starts_with(b"AWM")
        || !s[3..6].iter().all(u8::is_ascii_digit)
        || !s[6..]
            .iter()
            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
    {
        return false;
    }
    unsafe {
        let h = OpenInputDesktop(0, 0, 1);
        if h == 0 {
            return false;
        }
        let ok = named(GetProcessWindowStation(), "WinSta0")
            && named(GetThreadDesktop(GetCurrentThreadId()), &d)
            && named(h, &d);
        CloseDesktop(h) != 0 && ok
    }
}
struct Silent;
impl HotkeyLogger for Silent {
    fn record_hotkey_event(&self, _: &HotkeyLogEntry) {}
}
const WAIT: Duration = Duration::from_secs(3);
fn claim(c: HotkeyCombo) -> windows::core::Result<()> {
    unsafe {
        RegisterHotKey(
            None,
            901,
            HOT_KEY_MODIFIERS(c.register_modifiers(false).into()),
            c.vk().into(),
        )
    }
}
fn probe(c: HotkeyCombo, held: bool) -> Option<()> {
    isolated().then_some(())?;
    match claim(c) {
        Ok(()) => {
            unsafe { UnregisterHotKey(None, 901) }.ok()?;
            (!held).then_some(())
        }
        Err(e) => (held && e.code() == HRESULT::from_win32(1409)).then_some(()),
    }
}
fn check(stage: &mut u8) -> Option<()> {
    for (k, v) in [
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
    ] {
        (env::var(k).ok()? == v).then_some(())?;
    }
    let root = PathBuf::from(env::var_os("AWM_TEST_ROOT")?);
    let temp = PathBuf::from(env::var_os("RUNNER_TEMP")?);
    (temp.is_absolute()
        && root.starts_with(&temp)
        && root == env::var_os("LOCALAPPDATA")?
        && root == env::var_os("APPDATA")?
        && isolated())
    .then_some(())?;
    let (root, temp) = (root.canonicalize().ok()?, temp.canonicalize().ok()?);
    (root != temp
        && root.starts_with(temp)
        && root.is_dir()
        && wm_win::ensure_and_verify_pm_v2().is_pm_v2_verified())
    .then_some(())?;
    let chord = |key: &str| HotkeyCombo::parse_persistent(&format!("Ctrl+Alt+{key}")).ok();
    let keys @ [start, next, back, dot, comma] = [
        chord("G")?,
        chord("N")?,
        chord("P")?,
        chord(".")?,
        chord(",")?,
    ];
    for key in keys {
        probe(key, false)?;
    }
    let forward = BindingTable::from([("cycle_stack".into(), next)]);
    let reverse = BindingTable::from([("cycle_stack_back".into(), back)]);
    let initial = forward.clone();
    let (send, changes) = channel();
    let (ready, started) = channel();
    let (life, stop) = channel::<()>();
    *stage = 2;
    let worker = thread::Builder::new()
        .spawn(move || {
            if !isolated() {
                return false;
            }
            let end = Instant::now() + Duration::from_secs(15);
            let ctl = GroupControl {
                initial,
                changes,
                logger: &Silent,
                permission: &|| None,
                idle: &|| true,
            };
            run_groups(
                &[],
                ctl,
                |busy| {
                    let _ = ready.send(!busy);
                },
                || {
                    !matches!(stop.try_recv(), Err(TryRecvError::Empty))
                        || Instant::now() >= end
                        || !isolated()
                },
            )
            .is_ok()
        })
        .ok()?;
    let result = (|| {
        started.recv_timeout(WAIT).ok()?.then_some(())?;
        let (tx, rx) = channel();
        send.send(GroupCommand::Snapshot(tx)).ok()?;
        (rx.recv_timeout(WAIT).ok()? == forward).then_some(())?;
        probe(start, true)?;
        probe(next, true)?;
        probe(back, false)?;
        probe(dot, false)?;
        probe(comma, false)?;
        let rebind = |table| {
            isolated().then_some(())?;
            let (tx, rx) = channel();
            send.send(GroupCommand::Rebind(table, tx)).ok()?;
            rx.recv_timeout(WAIT).ok()?.ok()
        };
        *stage = 3;
        matches!(rebind(reverse.clone())?, RebindOutcome::Applied { active } if active == reverse)
            .then_some(())?;
        probe(next, false)?;
        probe(back, true)?;
        *stage = 4;
        isolated().then_some(())?;
        claim(next).ok()?;
        let conflict = rebind(forward);
        unsafe { UnregisterHotKey(None, 901) }.ok()?;
        matches!(conflict?, RebindOutcome::RolledBack { active, failed_action, failed_combo, last_error: 1409 }
            if active == reverse && failed_action == "cycle_stack" && failed_combo == next).then_some(())?;
        probe(next, false)?;
        probe(back, true)
    })();
    drop(life);
    let until = Instant::now() + WAIT;
    while !worker.is_finished() && Instant::now() < until {
        thread::sleep(Duration::from_millis(20));
    }
    if !worker.is_finished() || !worker.join().ok()? {
        *stage = 5;
        return None;
    }
    result?;
    *stage = 5;
    for key in keys {
        probe(key, false)?;
    }
    Some(())
}
fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    let mut stage = 1;
    if check(&mut stage).is_some() {
        println!("PASS {stage}");
        ExitCode::SUCCESS
    } else {
        println!("FAIL {stage}");
        ExitCode::FAILURE
    }
}
