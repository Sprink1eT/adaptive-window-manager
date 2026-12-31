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
        let hr = f(self.0, e, cache.0, &mut p);
        if hr < 0 {
            println!("LAB HR {i} {hr}");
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
        Ok(Some(Node {
            parent,
            role: self.number(30003),
            off: self.number(30022),

            ctl: self.number(30016),
            enabled: self.number(30010),
            exp: self.number(30070),
            sel: self.number(30079),
            toggle: self.number(30086),
            id: self.runtime(),
            pos,
            sc: [self.number(30057), self.number(30058)],
            view: [self.percent(30054), self.percent(30056)],
        }))
    }
    unsafe fn filter(&self, condition: &Com) -> Result<()> {
        let f: unsafe extern "system" fn(P, P) -> i32 = mem::transmute(self.slot(9));
        if f(self.0, condition.0) < 0 {
            Err("filter")
        } else {
            Ok(())
        }
    }
    unsafe fn cached(&self, index: usize) -> Result<Vec<Com>> {
        let children: unsafe extern "system" fn(P, *mut P) -> i32 = mem::transmute(self.slot(19));
        let mut p = ptr::null_mut();
        if children(self.0, &mut p) < 0 {
            return Err("cached-children");
        }
        if p.is_null() {
            return Ok(vec![]);
        }
        let arr = Com(p);
        let length: unsafe extern "system" fn(P, *mut i32) -> i32 = mem::transmute(arr.slot(3));
        let at: unsafe extern "system" fn(P, i32, *mut P) -> i32 = mem::transmute(arr.slot(4));
        let mut n = 0;
        if length(arr.0, &mut n) < 0 || n < 0 || n as usize > index {
            return Err("children-limit");
        }
        let mut out = Vec::new();
        for j in 0..n {
            p = ptr::null_mut();
            if at(arr.0, j, &mut p) < 0 || p.is_null() {
                return Err("child");
            }
            out.push(Com(p))
        }
        Ok(out)
    }
    unsafe fn hold(&self) -> Com {
        let f: unsafe extern "system" fn(P) -> u32 = mem::transmute(self.slot(1));
        f(self.0);
        Com(self.0)
    }
    unsafe fn fresh(&self, cache: &Com) -> Result<Com> {
        let f: unsafe extern "system" fn(P, P, *mut P) -> i32 = mem::transmute(self.slot(9));
        let mut p = ptr::null_mut();
        if f(self.0, cache.0, &mut p) < 0 || p.is_null() {
            Err("fresh")
        } else {
            Ok(Com(p))
        }
    }
    unsafe fn percent(&self, k: i32) -> i32 {
        let v = self.property(k);
        if v.vt != 5 {
            return -1;
        }
        let x = f64::from_bits(v.v[0]);
        if !(0.0..=100.0).contains(&x) {
            -1
        } else {
            (x * 1000.0).round() as i32
        }
    }
}

#[path = "legacy.rs"]
mod legacy;
#[path = "points.rs"]
mod points;
#[path = "subscribe.rs"]
pub mod subscribe;
pub struct Reader {
    lease: Option<subscribe::Lease>,
    held: Vec<(Vec<i32>, Com)>,
    one: Com,
    bulk: Com,
    controls: Com,
    walker: Com,
    automation: Com,
    _apartment: Apartment,
}
impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(l) = self.lease.take() {
            let _ = l.close();
        }
    }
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

            let request = |scope: i32, filter: usize| -> Result<Com> {
                let cache = automation.get(20)?;
                cache.set(7, scope)?;
                cache.filter(&automation.get(filter)?)?;
                for id in [
                    30000, 30001, 30002, 30003, 30010, 30016, 30019, 30022, 30054, 30056, 30057,
                    30058, 30070, 30079, 30086,
                ] {
                    cache.set(3, id)?;
                }
                Ok(cache)
            };
            let one = request(1, 17)?;
            let bulk = request(7, 17)?;
            let controls = request(7, 18)?;
            let walker = automation.get(16)?;
            Ok(Self {
                lease: None,
                held: vec![],
                one,
                bulk,
                controls,
                walker,
                automation,
                _apartment: apartment,
            })
        }
    }
    unsafe fn decode(
        &self,
        root: Com,
        pid: u32,
        origin: [i32; 2],
        walk: bool,
        check: &impl Fn() -> Result<()>,
    ) -> Result<(Tree, Vec<Com>)> {
        let mut t = Tree::default();
        t.nodes.push(root.read(0, pid, origin)?.ok_or("owner")?);
        let mut all = vec![root];
        let mut queue = VecDeque::from([(0usize, 0usize)]);
        let mut visits = 1;
        const LIMIT: usize = 640;
        'tree: while let Some((i, d)) = queue.pop_front() {
            if d >= 32 {
                t.cut = true;
                continue;
            }
            let mut cached = if walk {
                vec![]
            } else {
                match all[i].cached(LIMIT - visits) {
                    Ok(c) => c,
                    Err(_) => {
                        t.cut = true;
                        break;
                    }
                }
            }
            .into_iter();
            let mut next = if walk {
                self.walker.navigate(10, all[i].0, &self.one)
            } else {
                Ok(cached.next())
            };
            loop {
                let obj = match next {
                    Ok(Some(c)) => c,
                    Ok(None) => break,
                    Err(_) => {
                        t.cut = true;
                        break;
                    }
                };
                if visits >= LIMIT {
                    t.cut = true;
                    break 'tree;
                }
                if visits % 24 == 0 {
                    check()?
                }
                visits += 1;
                let node = obj.read(i, pid, origin)?;
                next = if walk {
                    self.walker.navigate(12, obj.0, &self.one)
                } else {
                    Ok(cached.next())
                };
                if let Some(n) = node {
                    queue.push_back((all.len(), d + 1));
                    all.push(obj);
                    t.nodes.push(n)
                } else {
                    t.skips += 1
                }
            }
        }
        check()?;
        Ok((t, all))
    }
    // Method 0 full cache, 1 old per-element walk, 2 Control View, 3 local refresh.
    pub fn read(
        &mut self,
        h: usize,
        pid: u32,
        origin: [i32; 2],
        method: u8,
        keep: bool,
        check: impl Fn() -> Result<()>,
    ) -> Result<Tree> {
        check()?;
        let start = Instant::now();
        unsafe {
            if (30..49).contains(&method) {
                legacy::inventory(method - 30, h, pid, &check)?;
                return Ok(Tree::default());
            }
            if method == 10 || method == 11 {
                if method == 10 {
                    self.lease = Some(subscribe::Lease::new(&self.automation, h, &self.one)?);
                } else if let Some(v) = self.lease.take() {
                    v.close()?;
                }
                return Ok(Tree {
                    us: start.elapsed().as_micros(),
                    ..Default::default()
                });
            }
            let cache = match method {
                1 => &self.one,
                2 => &self.controls,
                _ => &self.bulk,
            };
            if method == 3 {
                let mut result = Tree::default();
                for (id, com) in &self.held {
                    check()?;
                    let Ok(obj) = com.fresh(cache) else {
                        result.cut = true;
                        continue;
                    };
                    let (tree, _) = self.decode(obj, pid, origin, false, &check)?;
                    if tree.nodes[0].id != *id {
                        result.cut = true;
                        continue;
                    }
                    result.cut |= tree.cut;
                    result.skips += tree.skips;
                    let offset = result.nodes.len();
                    result.nodes.extend(tree.nodes.into_iter().map(|mut x| {
                        x.parent += offset;
                        x
                    }));
                }
                result.us = start.elapsed().as_micros();
                return Ok(result);
            }
            let root = self.automation.navigate(10, h as P, cache)?.ok_or("root")?;
            let (mut t, all) = self.decode(root, pid, origin, method == 1, &check)?;
            if keep {
                let ids = t.index();
                self.held.clear();
                for (i, n) in t.nodes.iter().enumerate().skip(1) {
                    if n.container()
                        && n.off == 0
                        && n.pos.valid()
                        && ids.get(n.id.as_slice()) == Some(&i)
                        && !t
                            .lineage(i)
                            .skip(1)
                            .any(|j| self.held.iter().any(|p| p.0 == t.nodes[j].id))
                    {
                        self.held.push((n.id.clone(), all[i].hold()));
                        if self.held.len() == 5 {
                            break;
                        }
                    }
                }
            }
            drop(all);
            if method == 5 {
                t.hits = self.sample(h, pid, origin, &t, &check)?;
            }
            check()?;
            t.us = start.elapsed().as_micros();
            Ok(t)
        }
    }
}
