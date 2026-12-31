//! Second, independent path rooted at OBJID_CLIENT. Count numeric semantics only.
//! Ask neither name nor value. Never invoke actions. Reject foreign window owners.
use super::{Com, Variant, P};
use crate::{platform::*, Result};
use std::{
    collections::{BTreeMap, VecDeque},
    mem, ptr,
    time::Instant,
};
const IID: [u8; 16] = [
    0xe0, 0x36, 0x87, 0x61, 0x3d, 0x3c, 0xcf, 0x11, 0x81, 0x0c, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
#[link(name = "oleacc")]
extern "system" {
    fn AccessibleObjectFromWindow(h: H, obj: u32, id: *const u8, out: *mut P) -> i32;
    fn AccessibleChildren(
        obj: P,
        start: i32,
        count: i32,
        children: *mut Variant,
        used: *mut i32,
    ) -> i32;
    fn WindowFromAccessibleObject(obj: P, h: *mut H) -> i32;
}
#[repr(C)]
struct ChildId {
    vt: u16,
    res: [u16; 3],
    v: [u64; 2],
}
fn child(id: i32) -> ChildId {
    ChildId {
        vt: 3,
        res: [0; 3],
        v: [id as u32 as u64, 0],
    }
}
unsafe fn numeric(a: &Com, slot: usize, id: i32) -> Option<i32> {
    let f: unsafe extern "system" fn(P, ChildId, *mut Variant) -> i32 =
        mem::transmute(a.slot(slot));
    let mut q: Variant = mem::zeroed();
    if f(a.0, child(id), &mut q) == 0 && q.vt == 3 {
        Some(q.v[0] as i32)
    } else {
        None
    }
}
unsafe fn position(a: &Com, id: i32, frame: [i32; 4]) -> bool {
    let f: unsafe extern "system" fn(P, *mut i32, *mut i32, *mut i32, *mut i32, ChildId) -> i32 =
        mem::transmute(a.slot(22));
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    f(a.0, &mut x, &mut y, &mut w, &mut h, child(id)) == 0
        && w > 0
        && h > 0
        && x >= frame[0]
        && y >= frame[1]
        && x.saturating_add(w) <= frame[2]
        && y.saturating_add(h) <= frame[3]
}
unsafe fn object(p: P) -> Option<Com> {
    let query: unsafe extern "system" fn(P, *const u8, *mut P) -> i32 =
        mem::transmute(*(*(p as *mut *mut P)));
    let mut v = ptr::null_mut();
    if query(p, IID.as_ptr(), &mut v) == 0 && !v.is_null() {
        Some(Com(v))
    } else {
        None
    }
}
#[derive(Default)]
struct Totals {
    seen: i32,
    unresolved: i32,
    other: i32,
    cut: bool,
    roles: BTreeMap<i32, [i32; 2]>,
}
impl Totals {
    unsafe fn one(&mut self, a: &Com, id: i32, frame: [i32; 4]) -> Result<()> {
        self.seen += 1;
        let state = numeric(a, 14, id);
        ok(
            state.is_none_or(|x| x & 0x20000000 == 0),
            "protected-control",
        )?;
        let Some(k) = numeric(a, 13, id).filter(|v| (1..=64).contains(v)) else {
            self.unresolved += 1;
            return Ok(());
        };
        let row = self.roles.entry(k).or_default();
        row[0] += 1;
        row[1] += i32::from(state.is_some_and(|x| x & 0x18000 == 0) && position(a, id, frame));
        Ok(())
    }
}
pub(super) unsafe fn inventory(
    i: u8,
    h: H,
    pid: u32,
    check: &impl Fn() -> Result<()>,
) -> Result<()> {
    let start = Instant::now();
    let mut frame = [0; 4];
    ok(
        DwmGetWindowAttribute(h, 9, frame.as_mut_ptr(), 16) >= 0,
        "alt-frame",
    )?;
    let mut t = Totals::default();
    let mut root = ptr::null_mut();
    let hr = AccessibleObjectFromWindow(h, 0xffff_fffc, IID.as_ptr(), &mut root);
    let mut q = VecDeque::new();
    if hr == 0 && !root.is_null() {
        q.push_back((Com(root), 0))
    } else {
        t.cut = true
    }
    let timeout = || start.elapsed().as_millis() >= 1850;
    while let Some((a, depth)) = q.pop_front() {
        check()?;
        if t.seen >= 500 || timeout() {
            t.cut = true;
            break;
        }
        let mut at = 0;
        if WindowFromAccessibleObject(a.0, &mut at) != 0
            || at == 0
            || owner(at).0 != pid
            || GetAncestor(at, 2) != h
        {
            t.other += 1;
            continue;
        }
        t.one(&a, 0, frame)?;
        let mut total = 0;
        let len: unsafe extern "system" fn(P, *mut i32) -> i32 = mem::transmute(a.slot(8));
        if len(a.0, &mut total) != 0 || total < 0 {
            t.cut = true;
            continue;
        }
        if total == 0 {
            continue;
        }
        if depth >= 25 || total > 400 {
            t.cut = true;
            continue;
        }
        let mut buf: Vec<Variant> = (0..total).map(|_| mem::zeroed()).collect();
        let mut n = 0;
        if AccessibleChildren(a.0, 0, total, buf.as_mut_ptr(), &mut n) < 0
            || !(0..=total).contains(&n)
        {
            t.cut = true;
            continue;
        }
        t.cut |= n != total;
        for v in buf.iter().take(n as usize) {
            if t.seen as usize + q.len() >= 500 || timeout() {
                t.cut = true;
                break;
            }
            check()?;
            if v.vt == 3 && v.v[0] as i32 > 0 {
                t.one(&a, v.v[0] as i32, frame)?
            } else if v.vt == 9 && v.v[0] != 0 {
                if let Some(nested) = object(v.v[0] as P) {
                    q.push_back((nested, depth + 1))
                } else {
                    t.other += 1
                }
            } else {
                t.other += 1
            }
        }
    }
    check()?;
    println!(
        "LAB ALT {i} {hr} {} {} {} {} {}",
        start.elapsed().as_micros(),
        t.seen,
        t.unresolved,
        t.other,
        t.cut as u8
    );
    for (k, [n, m]) in t.roles {
        println!("LAB LEGACY {i} {k} {n} {m}")
    }
    Ok(())
}
