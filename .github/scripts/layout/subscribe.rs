//! MTA UIA event subscription. Static COM identities outlive late notifications.
//! No retained sender, values, text, ids or input. Only counters are incremented.
use super::{Com, P};
use crate::Result;
use std::{
    mem, ptr,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
type Id = [u8; 16];
const STRUCT: Id = [
    0x4e, 0x1b, 0x1d, 0xe8, 0xc5, 0x11, 0xf8, 0x42, 0x97, 0x54, 0xe7, 0x03, 0x6c, 0x79, 0xf0, 0x54,
];
const PROP: Id = [
    0xd4, 0x37, 0xcd, 0x40, 0x56, 0xc7, 0x0c, 0x4b, 0x8c, 0x6f, 0xbd, 0xdf, 0xee, 0xb1, 0x3b, 0x50,
];
const UNK: Id = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
#[repr(C)]
struct Table<F> {
    query: unsafe extern "system" fn(P, *const Id, *mut P) -> i32,
    add: unsafe extern "system" fn(P) -> u32,
    release: unsafe extern "system" fn(P) -> u32,
    notify: F,
}
#[repr(C)]
struct Watch<F: 'static> {
    table: &'static Table<F>,
    refs: AtomicU32,
}
#[repr(C)]
struct InputVariant([u64; 3]); // SDK VARIANT by value. Borrowed, do not clear.
type OnStructure = unsafe extern "system" fn(P, P, i32, P) -> i32;
type OnProperty = unsafe extern "system" fn(P, P, i32, InputVariant) -> i32;
static COUNTS: [AtomicU32; 9] = [const { AtomicU32::new(0) }; 9];
static TABLE_S: Table<OnStructure> = Table {
    query,
    add,
    release,
    notify: structure,
};
static TABLE_P: Table<OnProperty> = Table {
    query,
    add,
    release,
    notify: property,
};
static S: Watch<OnStructure> = Watch {
    table: &TABLE_S,
    refs: AtomicU32::new(1),
};
static P_HANDLER: Watch<OnProperty> = Watch {
    table: &TABLE_P,
    refs: AtomicU32::new(1),
};
fn is_struct(p: P) -> bool {
    p == ptr::addr_of!(S) as P
}
fn refs(p: P) -> &'static AtomicU32 {
    if is_struct(p) {
        &S.refs
    } else {
        &P_HANDLER.refs
    }
}
unsafe extern "system" fn query(p: P, iid: *const Id, out: *mut P) -> i32 {
    if out.is_null() || iid.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = ptr::null_mut();
    let id = if is_struct(p) { STRUCT } else { PROP };
    if *iid == id || *iid == UNK {
        add(p);
        *out = p;
        0
    } else {
        0x80004002u32 as i32
    }
}
unsafe extern "system" fn add(p: P) -> u32 {
    refs(p).fetch_add(1, Relaxed).wrapping_add(1)
}
unsafe extern "system" fn release(p: P) -> u32 {
    refs(p).fetch_sub(1, Relaxed).wrapping_sub(1)
}
unsafe extern "system" fn structure(_: P, _: P, k: i32, _: P) -> i32 {
    let i = match k {
        0 => 6,
        1 => 7,
        _ => 8,
    };
    COUNTS[i].fetch_add(1, Relaxed);
    0
}
unsafe extern "system" fn property(_: P, _: P, k: i32, _: InputVariant) -> i32 {
    let i = match k {
        30001 => 0,
        30010 => 1,
        30022 => 2,
        30070 => 3,
        30054 | 30056 | 30057 | 30058 => 4,
        _ => 5,
    };
    COUNTS[i].fetch_add(1, Relaxed);
    0
}
pub fn take(i: usize, k: u8) {
    let v = COUNTS.each_ref().map(|n| n.swap(0, Relaxed) as i32);
    println!("LAB UI {i} {k} {}", crate::predict::numbers(&v));
}
pub struct Lease(Com);
impl Lease {
    pub(super) unsafe fn new(c: &Com, h: usize, request: &Com) -> Result<Lease> {
        let root = c.navigate(10, h as P, request)?.ok_or("subscribe-root")?;
        let a: unsafe extern "system" fn(P, P, i32, P, P) -> i32 = mem::transmute(c.slot(37));
        let b: unsafe extern "system" fn(P, P, i32, P, P, *mut i32, i32) -> i32 =
            mem::transmute(c.slot(34));
        let mut props = [30001, 30010, 30022, 30070, 30054, 30056, 30057, 30058];
        let first = a(c.0, root.0, 7, ptr::null_mut(), ptr::addr_of!(S) as P);
        // Descendants only. A move of the title window is not evidence of a control change.
        let second = b(
            c.0,
            root.0,
            4,
            ptr::null_mut(),
            ptr::addr_of!(P_HANDLER) as P,
            props.as_mut_ptr(),
            props.len() as i32,
        );
        println!("LAB BIND {first} {second}");
        Ok(Lease(c.hold()))
    }
    pub fn close(self) -> Result<()> {
        let v = self.clear();
        println!("LAB UNBIND {v}");
        if v < 0 {
            Err("unbind")
        } else {
            Ok(())
        }
    }
    fn clear(&self) -> i32 {
        unsafe {
            let f: unsafe extern "system" fn(P) -> i32 = mem::transmute(self.0.slot(41));
            f(self.0 .0)
        }
    }
}
