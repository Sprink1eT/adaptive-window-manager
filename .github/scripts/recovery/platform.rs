//! Windows x64 ABI. The probe only writes its own job's verified test window.
#![allow(non_snake_case)]
use crate::Result;
pub type H = usize;
pub type Box4 = [i32; 4];
#[derive(Default, Copy, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Placement {
    pub len: u32,
    pub flags: u32,
    pub show: u32,
    pub pts: [i32; 4],
    pub rect: Box4,
}
#[repr(C)]
#[derive(Default)]
pub struct Proc {
    pub process: H,
    pub thread: H,
    pub pid: u32,
    pub tid: u32,
}
#[repr(C)]
#[derive(Default)]
pub struct Gui {
    pub size: u32,
    pub flags: u32,
    pub active: H,
    pub focus: H,
    pub capture: H,
    pub menu: H,
    pub mover: H,
    pub caret: H,
    pub rect: Box4,
}
#[link(name = "user32")]
extern "system" {
    pub fn SetThreadDpiAwarenessContext(ctx: isize) -> H;
    pub fn GetWindowThreadProcessId(h: H, pid: *mut u32) -> u32;
    pub fn GetWindow(h: H, kind: u32) -> H;
    pub fn GetAncestor(h: H, kind: u32) -> H;
    pub fn IsWindowVisible(h: H) -> i32;
    pub fn IsHungAppWindow(h: H) -> i32;
    pub fn IsWindowEnabled(h: H) -> i32;
    pub fn GetWindowDisplayAffinity(h: H, v: *mut u32) -> i32;
    pub fn GetWindowRect(h: H, r: *mut Box4) -> i32;
    pub fn GetWindowPlacement(h: H, r: *mut Placement) -> i32;
    pub fn GetDpiForWindow(h: H) -> u32;
    pub fn GetForegroundWindow() -> H;
    pub fn GetLastInputInfo(last: *mut [u32; 2]) -> i32;
    pub fn GetGUIThreadInfo(tid: u32, info: *mut Gui) -> i32;
    pub fn GetMonitorInfoW(m: H, info: *mut [i32; 10]) -> i32;
    pub fn GetWindowLongW(h: H, index: i32) -> i32;
    pub fn MonitorFromWindow(h: H, kind: u32) -> H;
    pub fn EnumWindows(cb: unsafe extern "system" fn(H, H) -> i32, param: H) -> i32;
    pub fn SetWindowPos(h: H, after: H, x: i32, y: i32, w: i32, hgt: i32, flags: u32) -> i32;
}
#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmGetWindowAttribute(h: H, id: u32, ptr: *mut i32, len: u32) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn CloseHandle(h: H) -> i32;
    pub fn GetTickCount64() -> u64;
    pub fn GetCurrentProcess() -> H;
    pub fn CreateJobObjectW(sa: H, name: H) -> H;
    pub fn SetInformationJobObject(j: H, kind: u32, ptr: *const u8, len: u32) -> i32;
    pub fn QueryInformationJobObject(j: H, kind: u32, ptr: *mut u8, len: u32, used: H) -> i32;
    pub fn AssignProcessToJobObject(j: H, p: H) -> i32;
    pub fn IsProcessInJob(p: H, j: H, v: *mut i32) -> i32;
    pub fn TerminateJobObject(j: H, exit: u32) -> i32;
    pub fn CreateProcessW(
        name: *const u16,
        cmd: *mut u16,
        ps: H,
        ts: H,
        inherit: i32,
        flags: u32,
        env: H,
        dir: H,
        si: *mut u8,
        pi: *mut Proc,
    ) -> i32;
    pub fn TerminateProcess(p: H, exit: u32) -> i32;
    pub fn ResumeThread(t: H) -> u32;
    pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> H;
    pub fn QueryFullProcessImageNameW(p: H, flags: u32, buf: *mut u16, len: *mut u32) -> i32;
    pub fn GetProcessTimes(
        p: H,
        birth: *mut u64,
        exit: *mut u64,
        kernel: *mut u64,
        user: *mut u64,
    ) -> i32;
    pub fn WaitForSingleObject(h: H, ms: u32) -> u32;
}
#[link(name = "advapi32")]
extern "system" {
    pub fn OpenProcessToken(p: H, access: u32, h: *mut H) -> i32;
    pub fn GetTokenInformation(h: H, key: u32, data: *mut u8, size: u32, used: *mut u32) -> i32;
    pub fn EqualSid(a: H, b: H) -> i32;
}
pub fn ok(x: bool, s: &'static str) -> Result<()> {
    if x {
        Ok(())
    } else {
        Err(s)
    }
}
pub struct Owned(pub H);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn owner(h: H) -> (u32, u32) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(h, &mut pid) };
    (pid, tid)
}
pub fn dpi() -> Result<()> {
    ok(unsafe { SetThreadDpiAwarenessContext(-4) } != 0, "dpi")
}
pub fn birth(p: H) -> Result<u64> {
    unsafe {
        let (mut b, mut e, mut k, mut u) = (0, 0, 0, 0);
        ok(
            GetProcessTimes(p, &mut b, &mut e, &mut k, &mut u) != 0
                && WaitForSingleObject(p, 0) == 258,
            "expired",
        )?;
        Ok(b)
    }
}
pub fn peer(p: H) -> Result<u32> {
    unsafe {
        fn token(p: H) -> Result<Owned> {
            let mut t = 0;
            ok(unsafe { OpenProcessToken(p, 8, &mut t) } != 0, "open-token")?;
            Ok(Owned(t))
        }
        fn value(h: H, k: u32) -> Result<u32> {
            let (mut data, mut size) = (0u32, 0);
            ok(
                unsafe { GetTokenInformation(h, k, (&mut data as *mut u32).cast(), 4, &mut size) }
                    != 0
                    && size == 4,
                "token",
            )?;
            Ok(data)
        }
        let (a, b) = (token(GetCurrentProcess())?, token(p)?);
        let (mut x, mut y, mut n) = ([0usize; 32], [0usize; 32], 0);
        let level = value(b.0, 20)?;
        ok(
            level <= value(a.0, 20)?
                && value(a.0, 26)? == 0
                && value(b.0, 26)? == 0
                && GetTokenInformation(a.0, 1, x.as_mut_ptr().cast(), 256, &mut n) != 0
                && GetTokenInformation(b.0, 1, y.as_mut_ptr().cast(), 256, &mut n) != 0
                && EqualSid(x[0], y[0]) != 0,
            "boundary",
        )?;
        Ok(level)
    }
}
pub fn pause(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}
