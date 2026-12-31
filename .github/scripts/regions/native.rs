//! External witness, isolated from all UIA grouping and tracking.
//! Only scalar, read-only messages to standard control classes of our own test process.
//! No text, pointers in the target, activation, menu opening or input.
use crate::{job::Target, model::*, platform::*, Result};
use std::time::{Duration, Instant};

#[link(name = "user32")]
extern "system" {
    fn GetClassNameW(h: H, name: *mut u16, n: i32) -> i32;
    fn GetWindowLongW(h: H, index: i32) -> i32;
    fn GetClientRect(h: H, r: *mut Box4) -> i32;
    fn GetScrollInfo(h: H, axis: i32, info: *mut [i32; 7]) -> i32;
    fn SendMessageTimeoutW(
        h: H,
        msg: u32,
        w: H,
        l: isize,
        flags: u32,
        ms: u32,
        out: *mut H,
    ) -> isize;
}
fn page(h: H, axis: i32) -> i32 {
    let mut a = [28, 2, 0, 0, 0, 0, 0]; // SIF_PAGE
    if unsafe { GetScrollInfo(h, axis, &mut a) } != 0 && a[4] > 0 {
        a[4]
    } else {
        -1
    }
}
fn kind(h: H) -> i32 {
    let mut s = [0u16; 80];
    let n = unsafe { GetClassNameW(h, s.as_mut_ptr(), 80) };
    if !(1..80).contains(&n) {
        return 0;
    }
    match String::from_utf16_lossy(&s[..n as usize])
        .to_ascii_lowercase()
        .as_str()
    {
        "syslistview32" if unsafe { GetWindowLongW(h, -16) } & 3 == 1 => 1, // LVS_REPORT
        "sysheader32" => 2,
        "edit" if unsafe { GetWindowLongW(h, -16) } & 4 != 0 => 3, // ES_MULTILINE
        "toolbarwindow32" => 4,
        "systabcontrol32" => 5,
        _ => 0,
    }
}
pub fn audit(t: &Target, children: &Children) -> Result<Vec<Audit>> {
    let start = Instant::now();
    let mut out = Vec::new();
    let mut keys: Vec<_> = children.keys().copied().collect();
    keys.sort_unstable();
    for h in keys {
        if start.elapsed() > Duration::from_millis(240) || out.len() >= 16 {
            break;
        }
        let child = &children[&h];
        if !child.shown || !child.pos.valid() {
            continue;
        }
        let own = || {
            owner(h) == (t.pid, child.tid)
                && unsafe { GetAncestor(h, 2) == t.h && IsWindowVisible(h) != 0 }
        };
        if !own() {
            continue;
        }
        let k = kind(h);
        if k == 0 {
            continue;
        }
        t.check()?;
        let scalar = |msg| -> i32 {
            if !own() || kind(h) != k {
                return -1;
            }
            let mut value = 0;
            if unsafe { SendMessageTimeoutW(h, msg, 0, 0, 0x23, 32, &mut value) } == 0
                || value > 1_000_000
            {
                -1
            } else {
                value as i32
            }
        };
        let (count, top, capacity) = match k {
            1 => (scalar(0x1004), scalar(0x1027), scalar(0x1028)), // LVM_GETITEMCOUNT, GETTOPINDEX, GETCOUNTPERPAGE
            2 => (scalar(0x1200), -1, -1),                         // HDM_GETITEMCOUNT
            3 => (scalar(0xba), scalar(0xce), -1), // EM_GETLINECOUNT, GETFIRSTVISIBLELINE
            4 => (scalar(0x418), -1, -1),          // TB_BUTTONCOUNT
            _ => (scalar(0x1304), -1, -1),         // TCM_GETITEMCOUNT
        };
        let mut r = [0; 4];
        if unsafe { GetClientRect(h, &mut r) } == 0 {
            continue;
        }
        let (v, x) = (page(h, 1), page(h, 0));
        if own() && kind(h) == k {
            out.push(Audit {
                handle: h,
                kind: k,
                count,
                top,
                page: capacity,
                v,
                h: x,
                w: r[2],
                ht: r[3],
            });
        }
    }
    Ok(out)
}
