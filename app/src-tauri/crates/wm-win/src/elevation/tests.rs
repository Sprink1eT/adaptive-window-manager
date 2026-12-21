use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use wm_core::elevation::{IntegrityLevel, ProcessPrivilege};

fn privilege(integrity: IntegrityLevel, ui_access: bool) -> ProcessPrivilege {
    ProcessPrivilege {
        integrity,
        ui_access,
    }
}

fn medium() -> ProcessPrivilege {
    privilege(IntegrityLevel::MEDIUM, false)
}

fn high() -> ProcessPrivilege {
    privilege(IntegrityLevel::HIGH, false)
}

fn query_error(api: &'static str, last_error: u32) -> ElevationQueryError {
    ElevationQueryError { api, last_error }
}

#[derive(Default)]
struct Fake {
    self_results: RefCell<VecDeque<Result<ProcessPrivilege, ElevationQueryError>>>,
    open_results: RefCell<VecDeque<Result<OpenedProcess, ElevationQueryError>>>,
    privilege_results: RefCell<VecDeque<Result<ProcessPrivilege, ElevationQueryError>>>,
    window_pids: RefCell<VecDeque<u32>>,
    closed_count: RefCell<usize>,
}

impl Fake {
    fn with_self(result: Result<ProcessPrivilege, ElevationQueryError>) -> Self {
        let fake = Self::default();
        fake.self_results.replace([result].into());
        fake
    }

    fn target_ok(target: ProcessPrivilege) -> Self {
        let fake = Self::with_self(Ok(medium()));
        fake.open_results.replace([Ok(OpenedProcess(1))].into());
        fake.privilege_results.replace([Ok(target)].into());
        fake
    }
}

impl ElevationApi for Fake {
    fn self_privilege_raw(&self) -> Result<ProcessPrivilege, ElevationQueryError> {
        self.self_results
            .borrow_mut()
            .pop_front()
            .expect("fake 本进程权限队列已用完")
    }

    fn open_process(&self, _pid: u32) -> Result<OpenedProcess, ElevationQueryError> {
        self.open_results
            .borrow_mut()
            .pop_front()
            .expect("fake 打开进程队列已用完")
    }

    fn privilege_of_opened(
        &self,
        _opened: &OpenedProcess,
    ) -> Result<ProcessPrivilege, ElevationQueryError> {
        self.privilege_results
            .borrow_mut()
            .pop_front()
            .expect("fake 目标权限队列已用完")
    }

    fn close_process(&self, _opened: &OpenedProcess) {
        *self.closed_count.borrow_mut() += 1;
    }

    fn window_pid(&self, _hwnd: HWND) -> u32 {
        self.window_pids.borrow_mut().pop_front().unwrap_or(0)
    }
}

#[test]
fn 打开进程被拒绝_归访问拒绝拦截() {
    let fake = Fake::with_self(Ok(medium()));
    fake.open_results
        .replace([Err(query_error("OpenProcess", ERROR_ACCESS_DENIED.0))].into());
    let cache = OnceLock::new();
    let check = check_process_with(&fake, 42, &cache);
    assert_eq!(
        check,
        ElevationCheck::AccessDenied {
            api: "OpenProcess",
            last_error: ERROR_ACCESS_DENIED.0,
        }
    );
    assert!(check.is_elevated_block());
}

#[test]
fn 旧版反例四_pid为零或参数无效归进程已消失() {
    // pid == 0 时不打开进程，直接归已消失，绝不误报成提权窗口。
    let fake = Fake::default();
    let cache = OnceLock::new();
    let check = check_process_with(&fake, 0, &cache);
    assert_eq!(check, ElevationCheck::ProcessGone);
    assert!(!check.is_elevated_block());

    let fake = Fake::with_self(Ok(medium()));
    fake.open_results
        .replace([Err(query_error("OpenProcess", ERROR_INVALID_PARAMETER.0))].into());
    let cache = OnceLock::new();
    let check = check_process_with(&fake, 42, &cache);
    assert_eq!(check, ElevationCheck::ProcessGone);
    assert!(!check.is_elevated_block());
}

#[test]
fn 令牌读取被拒绝与其他错误分开归类() {
    for (api, last_error, expected) in [
        (
            "OpenProcessToken",
            ERROR_ACCESS_DENIED.0,
            ElevationCheck::AccessDenied {
                api: "OpenProcessToken",
                last_error: ERROR_ACCESS_DENIED.0,
            },
        ),
        (
            "GetTokenInformation",
            ERROR_ACCESS_DENIED.0,
            ElevationCheck::AccessDenied {
                api: "GetTokenInformation",
                last_error: ERROR_ACCESS_DENIED.0,
            },
        ),
        (
            "GetTokenInformation",
            1234,
            ElevationCheck::QueryFailed {
                api: "GetTokenInformation",
                last_error: 1234,
            },
        ),
    ] {
        let fake = Fake::with_self(Ok(medium()));
        fake.open_results.replace([Ok(OpenedProcess(1))].into());
        fake.privilege_results
            .replace([Err(query_error(api, last_error))].into());
        let cache = OnceLock::new();
        let check = check_process_with(&fake, 42, &cache);
        assert_eq!(check, expected);
        assert_eq!(
            check.is_elevated_block(),
            matches!(expected, ElevationCheck::AccessDenied { .. })
        );
        // 已打开的进程句柄在令牌失败时也必须关掉。
        assert_eq!(*fake.closed_count.borrow(), 1);
    }
}

#[test]
fn 本进程读取失败归查询失败且不缓存脏值() {
    let fake = Fake::default();
    fake.self_results
        .replace([Err(query_error("OpenProcessToken", 5)), Ok(medium())].into());
    let cache = OnceLock::new();
    assert_eq!(
        self_privilege_with(&fake, &cache),
        Err(query_error("OpenProcessToken", 5))
    );
    // 失败没有入缓存：紧接着的重试能读到成功值，而不是吃到第一次的脏结果。
    assert_eq!(self_privilege_with(&fake, &cache), Ok(medium()));

    // 走完整检查路径时，本进程读取失败同样归 QueryFailed 而非 AccessDenied。
    let fake = Fake::with_self(Err(query_error("OpenProcessToken", 5)));
    let cache = OnceLock::new();
    let check = check_process_with(&fake, 42, &cache);
    assert_eq!(
        check,
        ElevationCheck::QueryFailed {
            api: "OpenProcessToken",
            last_error: 5,
        }
    );
    assert!(!check.is_elevated_block());
}

#[test]
fn 本进程权限成功后缓存() {
    let fake = Fake::with_self(Ok(medium()));
    let cache = OnceLock::new();
    assert_eq!(self_privilege_with(&fake, &cache), Ok(medium()));
    // 队列已空：第二次必须命中缓存才不 panic。
    assert_eq!(self_privilege_with(&fake, &cache), Ok(medium()));
}

#[test]
fn 两边对比_可写与被拦截() {
    let fake = Fake::target_ok(medium());
    let cache = OnceLock::new();
    let check = check_process_with(&fake, 42, &cache);
    assert_eq!(check, ElevationCheck::Writable);
    assert!(!check.is_elevated_block());
    assert_eq!(*fake.closed_count.borrow(), 1);

    let fake = Fake::target_ok(high());
    let cache = OnceLock::new();
    let check = check_process_with(&fake, 42, &cache);
    assert_eq!(
        check,
        ElevationCheck::BlockedByUipi {
            self_privilege: medium(),
            target_privilege: high(),
        }
    );
    assert!(check.is_elevated_block());
}

#[test]
fn 窗口取不到进程_归进程已消失() {
    let fake = Fake::default();
    fake.window_pids.replace([0].into());
    let cache = OnceLock::new();
    let hwnd = HWND(std::ptr::without_provenance_mut(1));
    let check = check_window_with(&fake, hwnd, &cache);
    assert_eq!(check, ElevationCheck::ProcessGone);
    assert!(!check.is_elevated_block());
}

#[test]
fn selection_rejects_high_even_when_host_is_elevated() {
    for (host, target, expected) in [
        (high(), high(), true),
        (high(), medium(), false),
        (medium(), privilege(IntegrityLevel::MEDIUM, true), true),
    ] {
        let fake = Fake::target_ok(target);
        fake.self_results.replace([Ok(host)].into());
        assert_eq!(
            selection_blocked_with(&fake, 42, &OnceLock::new()),
            Some(expected)
        );
        assert_eq!(*fake.closed_count.borrow(), 1);
    }
    let fake = Fake::with_self(Ok(medium()));
    fake.open_results
        .replace([Err(query_error("OpenProcess", ERROR_ACCESS_DENIED.0))].into());
    assert_eq!(
        selection_blocked_with(&fake, 42, &OnceLock::new()),
        Some(true)
    );
    let failed = Fake::with_self(Err(query_error("self", 1)));
    assert_eq!(selection_blocked_with(&failed, 42, &OnceLock::new()), None);
}
