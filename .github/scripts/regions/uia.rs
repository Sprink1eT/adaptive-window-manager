//! x64 SDK interface slots, cached numeric properties only. No text/Name/Value.
use crate::{model::*, Result};
use std::{collections::VecDeque, ffi::c_void, mem, ptr, time::Instant};
type P = *mut c_void;
#[repr(C)]
struct Variant {
    vt: u16,
    res: [u16; 3],
    v: [u64; 2],
}
#[link(name = "oleaut32")]
extern "system" {
    fn SafeArrayGetDim(a: P) -> u32;
    fn SafeArrayGetElemsize(a: P) -> u32;
    fn SafeArrayGetLBound(a: P, axis: u32, value: *mut i32) -> i32;
    fn SafeArrayGetUBound(a: P, axis: u32, value: *mut i32) -> i32;
    fn SafeArrayGetElement(a: P, index: *const i32, value: *mut i32) -> i32;
    fn VariantClear(v: *mut Variant) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn WindowFromPoint(p: i64) -> usize;
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: P, model: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const u8,
        outer: P,
        context: u32,
        iid: *const u8,
        result: *mut P,
    ) -> i32;
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Com(P);
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let f: unsafe extern "system" fn(P) -> u32 = mem::transmute(self.slot(2));
            f(self.0);
        }
    }
}
impl Drop for Variant {
    fn drop(&mut self) {
        unsafe {
            VariantClear(self);
        }
    }
}
impl Com {
    unsafe fn slot(&self, i: usize) -> P {
        *(*(self.0 as *mut *mut P)).add(i)
    }
    unsafe fn get(&self, i: usize) -> Result<Com> {
        let f: unsafe extern "system" fn(P, *mut P) -> i32 = mem::transmute(self.slot(i));
        let mut p = ptr::null_mut();
        if f(self.0, &mut p) < 0 || p.is_null() {
            Err("interface")
        } else {
            Ok(Com(p))
        }
    }
    unsafe fn set(&self, i: usize, val: i32) -> Result<()> {
        let f: unsafe extern "system" fn(P, i32) -> i32 = mem::transmute(self.slot(i));
        if f(self.0, val) < 0 {
            Err("cache")
        } else {
            Ok(())
        }
    }
    unsafe fn navigate(&self, i: usize, e: P, cache: &Com) -> Result<Option<Com>> {
        let f: unsafe extern "system" fn(P, P, P, *mut P) -> i32 = mem::transmute(self.slot(i));
        let mut p = ptr::null_mut();
        if f(self.0, e, cache.0, &mut p) < 0 {
            return Err("navigate");
        }
        Ok(if p.is_null() { None } else { Some(Com(p)) })
    }
    unsafe fn property(&self, id: i32) -> Variant {
        let f: unsafe extern "system" fn(P, i32, i32, *mut Variant) -> i32 =
            mem::transmute(self.slot(13));
        let mut v: Variant = mem::zeroed();
        if f(self.0, id, 1, &mut v) < 0 {
            return mem::zeroed();
        }
        v
    }
    unsafe fn number(&self, id: i32) -> i32 {
        let v = self.property(id);
        match v.vt {
            3 | 19 => v.v[0] as i32,
            11 => i32::from(v.v[0] as u16 != 0),
            _ => -1,
        }
    }
    unsafe fn runtime(&self) -> Vec<i32> {
        let v = self.property(30000);
        let a = v.v[0] as P;
        if v.vt != 0x2003 || a.is_null() || SafeArrayGetDim(a) != 1 || SafeArrayGetElemsize(a) != 4
        {
            return vec![];
        }
        let (mut l, mut u) = (0, 0);
        if SafeArrayGetLBound(a, 1, &mut l) < 0
            || SafeArrayGetUBound(a, 1, &mut u) < 0
            || u < l
            || u.abs_diff(l) > 63
        {
            return vec![];
        }
        let mut out = vec![];
        for k in l..=u {
            let mut v = 0;
            if SafeArrayGetElement(a, &k, &mut v) < 0 {
                return vec![];
            }
            out.push(v);
        }
        out
    }
    unsafe fn read(&self, parent: usize, pid: u32, origin: [i32; 2]) -> Result<Option<Node>> {
        if self.number(30002) as u32 != pid {
            return Ok(None);
        }
        if self.number(30019) == 1 {
            return Err("protected-control");
        }
        let f: unsafe extern "system" fn(P, *mut [i32; 4]) -> i32 = mem::transmute(self.slot(75));
        let mut r = [0i32; 4];
        let pos = if f(self.0, &mut r) >= 0 && r[2] > r[0] && r[3] > r[1] {
            Rect {
                x: r[0].saturating_sub(origin[0]),
                y: r[1].saturating_sub(origin[1]),
                w: r[2].saturating_sub(r[0]),
                h: r[3].saturating_sub(r[1]),
            }
        } else {
            Rect::default()
        };
        let h = self.number(30020);
        Ok(Some(Node {
            parent,
            role: self.number(30003),
            off: self.number(30022),
            ctl: self.number(30016),
            focus: self.number(30008),
            enabled: self.number(30010),
            selected: self.number(30079),
            invoke: self.number(30031),
            hit: 0,
            sc_known: i32::from(self.number(30057) >= 0) + 2 * i32::from(self.number(30058) >= 0),
            exp: self.number(30070),
            id: self.runtime(),
            native: if h == -1 { 0 } else { h as u32 as usize },
            pos,
            scroll: i32::from(self.number(30057) == 1) + 2 * i32::from(self.number(30058) == 1),
        }))
    }
}
pub struct Reader {
    cache: Com,
    walker: Com,
    automation: Com,
    _apartment: Apartment,
}
impl Reader {
    pub fn new() -> Result<Self> {
        unsafe {
            if CoInitializeEx(ptr::null_mut(), 0) < 0 {
                return Err("mta");
            }
            let apartment = Apartment;
            let cls = [
                0xa4, 0xdb, 0x48, 0xff, 0xef, 0x60, 0x01, 0x42, 0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef,
                0x59, 0x4e,
            ];
            let iid = [
                0x7d, 0xe5, 0xcb, 0x30, 0xd0, 0xd9, 0x2a, 0x45, 0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48,
                0x25, 0xee,
            ];
            let mut p = ptr::null_mut();
            if CoCreateInstance(cls.as_ptr(), ptr::null_mut(), 1, iid.as_ptr(), &mut p) < 0
                || p.is_null()
            {
                return Err("automation");
            }
            let automation = Com(p);
            let cache = automation.get(20)?;
            cache.set(7, 1)?;
            for id in [
                30000, 30001, 30002, 30003, 30008, 30010, 30031, 30079, 30016, 30019, 30020, 30022,
                30057, 30058, 30070,
            ] {
                cache.set(3, id)?;
            }
            let walker = automation.get(16)?; // raw view, including non-control and offscreen peers
            Ok(Self {
                cache,
                walker,
                automation,
                _apartment: apartment,
            })
        }
    }
    unsafe fn witness(
        &self,
        root: usize,
        pid: u32,
        origin: [i32; 2],
        tree: &mut Tree,
        check: &impl Fn() -> Result<()>,
    ) -> Result<()> {
        // IUIAutomation::ElementFromPointBuildCache takes a POINT by value on Windows x64.
        // Query only the verified window at its own on-screen points. Never move or click.
        use crate::platform::{owner, GetAncestor};
        let f: unsafe extern "system" fn(P, i64, P, *mut P) -> i32 =
            mem::transmute(self.automation.slot(11));
        let nodes = &tree.nodes;
        let ids = unique(nodes);
        let belongs = |pt| {
            let h = WindowFromPoint(pt);
            h != 0 && GetAncestor(h, 2) == root && owner(h).0 == pid
        };
        let mut results = Vec::new();
        for i in (1..nodes.len())
            .filter(|&i| {
                nodes[i].off == 0
                    && nodes[i].pos.valid()
                    && crate::units::family(nodes, i).is_some()
            })
            .take(96)
        {
            if results.len() % 8 == 0 {
                check()?;
            }
            let r = nodes[i].pos;
            let x = origin[0].saturating_add(r.x).saturating_add(r.w / 2);
            let y = origin[1].saturating_add(r.y).saturating_add(r.h / 2);
            let pt = ((y as i64) << 32) | (x as u32 as i64);
            if !belongs(pt) {
                continue;
            }
            let mut p = ptr::null_mut();
            if f(self.automation.0, pt, self.cache.0, &mut p) < 0 || p.is_null() {
                continue;
            }
            let obj = Com(p);
            if !belongs(pt) || obj.number(30002) as u32 != pid || obj.number(30019) == 1 {
                continue;
            }
            if let Some(&j) = ids.get(obj.runtime().as_slice()) {
                let related = crate::units::lineage(nodes, j).any(|k| k == i);
                results.push((i, if related { 1 } else { 2 }));
            }
        }
        for (i, v) in results {
            tree.nodes[i].hit = v;
        }
        Ok(())
    }
    pub fn read(
        &self,
        h: usize,
        pid: u32,
        origin: [i32; 2],
        check: impl Fn() -> Result<()>,
    ) -> Result<Tree> {
        unsafe {
            check()?;
            let start = Instant::now();
            let root = self
                .automation
                .navigate(10, h as P, &self.cache)?
                .ok_or("root")?;
            let mut t = Tree::default();
            t.nodes.push(root.read(0, pid, origin)?.ok_or("owner")?);
            let mut all = vec![root];
            let mut q = VecDeque::from([(0usize, 0)]);
            let mut visits = 1;
            'tree: while let Some((idx, depth)) = q.pop_front() {
                if depth >= 32 {
                    t.cut = true;
                    continue;
                }
                let mut next = self.walker.navigate(10, all[idx].0, &self.cache);
                loop {
                    let obj = match next {
                        Ok(Some(x)) => x,
                        Ok(None) => break,
                        Err(_) => {
                            t.cut = true;
                            break;
                        }
                    };
                    if visits >= 576 {
                        t.cut = true;
                        break 'tree;
                    }
                    if visits % 16 == 0 {
                        check()?;
                    }
                    visits += 1;
                    let node = obj.read(idx, pid, origin)?;
                    next = self.walker.navigate(12, obj.0, &self.cache);
                    if let Some(node) = node {
                        q.push_back((all.len(), depth + 1));
                        all.push(obj);
                        t.nodes.push(node)
                    } else {
                        t.skips += 1;
                    }
                }
            }
            drop(all);
            check()?;
            self.witness(h, pid, origin, &mut t, &check)?;
            check()?;
            t.ms = start.elapsed().as_millis();
            Ok(t)
        }
    }
}
